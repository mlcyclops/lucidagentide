// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/importer.ts — P9.7: feed a parsed third-party chat export (ChatGPT / Claude)
// through the SAME fail-closed, gated distiller the live chat uses. Every imported USER message
// is scanned; only clean, trusted messages contribute facts (keystone #2 — a poisoned old
// transcript can't sneak instructions into the personalization store). Assistant messages are
// never distilled (the profile is built from the user's own words). Provenance: facts carry
// source_session_id = `import:<vendor>` so the knowledge graph shows where they came from.

import { createHash } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { distillTurn, heuristicExtractor, type Extractor } from "./distiller.ts";
import { ScanUnavailableError, type ScannerClient } from "../security/scanner_client.ts";
import type { Telemetry } from "../telemetry/events.ts";
import type { PersonalScope, PersonalStore } from "./store.ts";
import type { ImportedConversation, ImportVendor } from "./import_adapters.ts";

export interface ImportSummary {
  vendor: ImportVendor;
  conversations: number; // conversations seen
  messages: number; // user messages scanned
  learned: number; // facts remembered
  blocked: number; // user messages the gate refused (suspicious/quarantined source)
  skipped: number; // user messages NOT processed because maxMessages was hit (never silent)
  extractor: "heuristic" | "model"; // which extractor ran (for the UI summary)
  cancelled?: boolean; // the run was canceled mid-flight (facts learned so far are kept, fail-safe)
  failed?: string; // why the run stopped before its end, in words for the user (facts learned so far are kept)
}

/** How long an import waits for a scanner that has not answered: a slow computer can need this to start one. */
export const SCANNER_WAIT_MS = 60_000;
const NOT_STARTED = "The security scanner did not answer, so the import did not start. Nothing was imported. Try the import again in a minute.";
const stoppedAfter = (messages: number): string =>
  `The security scanner stopped answering, so the import stopped after ${messages} messages. What was learned up to there is saved. Import the same file again for the rest.`;

/** Whether the scanner answers within `waitMs`. It is asked about no text, so the first message of an import is
 *  not refused for a scanner that is still starting. */
async function scannerAnswers(scanner: ScannerClient, waitMs: number, signal?: AbortSignal): Promise<boolean> {
  const until = Date.now() + waitMs;
  for (let left = waitMs; left > 0 && !signal?.aborted; left = until - Date.now()) {
    try {
      await scanner.scan("", undefined, { timeoutMs: left, signal });
      return true;
    } catch (e) {
      if (e instanceof ScanUnavailableError && e.answered) return true; // it is there; each message is judged on its own
      await delay(Math.min(250, left), undefined, { signal }).catch(() => {});
    }
  }
  return false;
}

// P-KG-INGEST.1 (ADR-0076): a per-message progress tick, so a long import can show a live countdown
// instead of freezing silently for ~25 minutes.
export interface ImportProgressTick {
  conversations: number;      // conversations finished
  totalConversations: number;
  messages: number;           // user messages processed so far
  totalMessages: number;      // user messages that WILL be processed (after the cap)
  learned: number;            // facts remembered so far
  blocked: number;            // messages the gate refused so far
}

/** Import normalized conversations into one unlocked store + compartment. The store is saved
 *  ONCE at the end (distillTurn defers its per-turn writes). Best-effort per message: a refused
 *  message blocks only that message. A scanner that gives no answer is not a refusal: the run waits
 *  for it, asks once more, and then stops as failed. A message an earlier run of the same vendor
 *  learned from is left alone, so the same file can be imported again without doubles. */
export async function importConversations(
  store: PersonalStore,
  scanner: ScannerClient,
  conversations: ImportedConversation[],
  opts: { vendor: ImportVendor; scope: PersonalScope; extract?: Extractor; extractorKind?: "heuristic" | "model"; maxMessages?: number; telemetry?: Telemetry; onProgress?: (tick: ImportProgressTick) => void; signal?: AbortSignal; scannerWaitMs?: number },
): Promise<ImportSummary> {
  const extract = opts.extract ?? heuristicExtractor;
  const extractor = opts.extractorKind ?? "heuristic";
  const cap = opts.maxMessages ?? Infinity; // bound model-mode cost; Infinity for the free heuristic
  const sessionId = `import:${opts.vendor}`;
  const waitMs = opts.scannerWaitMs ?? SCANNER_WAIT_MS;
  const done = new Set(store.graph().facts.filter((f) => f.source_session_id === sessionId && f.scope === opts.scope).map((f) => f.provenance_artifact_id));
  // Only the user's own words teach, and only those no earlier run learned from.
  const todo = conversations.map((c) => c.messages.flatMap((m) => {
    if (m.role !== "user" || !m.text.trim()) return [];
    const source = `msg:${createHash("sha256").update(m.text).digest("hex")}`;
    return done.has(source) ? [] : [{ text: m.text, source }];
  }));
  // Count the user messages we'll actually process (after the cap) so the UI can show a real countdown.
  const totalUserMsgs = todo.reduce((n, c) => n + c.length, 0);
  const totalMessages = Math.min(totalUserMsgs, cap === Infinity ? totalUserMsgs : cap);
  let messages = 0, learned = 0, blocked = 0, skipped = 0, idx = 0, cancelled = false;
  const tick = () => opts.onProgress?.({ conversations: idx, totalConversations: conversations.length, messages, totalMessages, learned, blocked });
  let failed: string | undefined;
  tick(); // emit an initial 0/total so the UI can render immediately
  const answers = !totalMessages || await scannerAnswers(scanner, waitMs, opts.signal);
  if (!answers) {
    if (opts.signal?.aborted) cancelled = true;
    else failed = NOT_STARTED;
  }
  for (const convo of answers ? todo : []) {
    if (opts.signal?.aborted) { cancelled = true; break; }
    const runId = `${sessionId}:${idx}`;
    for (const m of convo) {
      // P-KG-INGEST.5 (ADR-0264): check EVERY message, not just conversation boundaries. In model mode one
      // conversation can be hundreds of slow completions, so a boundary-only check made Stop look dead.
      if (opts.signal?.aborted) { cancelled = true; break; }
      if (messages >= cap) { skipped++; continue; } // over the cap — count it, never drop silently
      messages++;
      try {
        // The signal also reaches the model call itself, so Stop interrupts the in-flight extraction
        // instead of waiting for it to finish.
        if (done.has(m.source)) { tick(); continue; } // the same words earlier in this file
        const turn = { userText: m.text, scope: opts.scope, sessionId, runId, extract, persist: false, signal: opts.signal, sourceArtifactId: m.source };
        let r = await distillTurn(store, scanner, turn);
        // No answer is no verdict: ask once more, with the time a starting scanner needs.
        if (r.noAnswer) r = await distillTurn(store, scanner, { ...turn, wait: { timeoutMs: waitMs, signal: opts.signal } });
        if (r.noAnswer) {
          messages--;
          if (opts.signal?.aborted) cancelled = true;
          else failed = stoppedAfter(messages);
          break;
        }
        if (r.learned) done.add(m.source);
        learned += r.learned;
        if (r.blocked) blocked++;
      } catch { blocked++; } // fail-closed: an unscannable message teaches nothing
      tick(); // per-message so the countdown is smooth even within one long conversation
    }
    idx++;
    tick();
    if (cancelled || failed) break;
  }
  if (learned) store.save(); // one re-encrypt+write for the entire import (incl. a canceled run's partial facts)
  opts.telemetry?.emit("personal_facts_imported", { vendor: opts.vendor, scope: opts.scope, extractor, conversations: idx, messages, learned, blocked, skipped });
  return { vendor: opts.vendor, conversations: conversations.length, messages, learned, blocked, skipped, extractor, cancelled, ...(failed ? { failed } : {}) };
}
