// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/security_extension.ts
//
// The security gate in front of every tool call of an omp session. LUCID starts omp with it through
// harness/launcher/omp_start.ts; in a terminal, `lucid tui` does the same.
//
// It scans every string in each tool_call (bash command, write content, custom
// tool args, …) through the Python Unicode scanner and BLOCKS the call when the
// content is quarantined — fail-closed if the scanner is unavailable. Each block
// is logged to agent_obs.duckdb (repo root in a checkout, the data root when packaged: obs_path.ts) so it shows up in the dashboard
// (`bun run dashboard:tui`). DB logging is best-effort and never breaks the gate.
//
// Intentionally omp-import-free (typed `any`) so it loads under any omp version —
// it only depends on our own scanner/gate/notification modules.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { sharedScanner } from "./shared_scanner.ts";
import { scanAndDecide, type GatePolicy } from "../security/gate.ts";
import { buildNotification, summarizeNotification } from "../security/notification.ts";
import { writeHarnessMirror } from "../memory/obs_mirror.ts"; // fs-only (no DuckDB addon), safe to load statically
import { obsDbPath } from "../memory/obs_path.ts"; // P-UPDATE.2 (ADR-0742)
import { callGate, unaskable } from "./call_gate.ts"; // P-AUTO.FULL2 (ADR-0865)
import { webReadGate } from "./web_read_gate.ts"; // P-EGRESS.3 (ADR-0864)
import { markLoaded } from "./loaded_marks.ts"; // P-GATE.2 (ADR-0853)
import { writeStderrNotice } from "./stderr_notice.ts"; // P-RECOVER.1 (ADR-0385): a closed stderr never crashes omp
import type { Db } from "../memory/db.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
// P-UPDATE.2 (ADR-0742): packaged -> <LUCID_DATA_ROOT>/agent_obs.duckdb, never the install folder.
export const DB_PATH = obsDbPath(process.env, REPO_ROOT);
const LIVE_RUN = "omp-live";

// P-SCANLIVE.3 (ADR-0605): the process's one scanner client, shared with mcp_result_gate.ts. omp evaluates
// this module again for every session it loads, so a client made here started a sidecar per session that
// nothing stopped (issue #632). The shared client still respawns a dead sidecar on the next tool call's
// scan, fails closed until then and writes the exit to stderr (P-SCANLIVE.1, ADR-0571); it is stopped when
// the process exits.
const scanner = sharedScanner();

// The gate scans the model's OWN tool args (the bash command it wrote, the file content it
// authored, custom-tool inputs). A homoglyph-only hit there is not an injection against the
// model — it's legitimate when the model emits a Greek-letter variable (Δv, νₑ) or writes
// about spoofing — so it is RECORDED-but-not-blocked. The dangerous, never-legitimate vectors
// (zero-width, bidi-control, tag-block, private-use) still hard-block. External / imported
// text is scanned on a different path with the strict DEFAULT_POLICY. See ADR-0019.
const TOOL_POLICY: GatePolicy = { blockAtOrAbove: "high", nonBlockingTypes: new Set(["mixed-script-homoglyph"]) };

let dbHandle: Db | undefined;
let dbInit: Promise<Db | null> | undefined;

/** Lazily open (and migrate) the project DuckDB on first block. Best-effort:
 *  returns null if it can't open (e.g. another session holds the write lock). */
async function getDb(): Promise<Db | null> {
  if (!dbInit) {
    dbInit = (async () => {
      try {
        const { Db } = await import("../memory/db.ts");
        const { startRun } = await import("../runs/lineage.ts");
        // The one-time move of an install-folder DB runs in the engine before it spawns any omp child
        // (obs_path.ts migrateLegacyObsDb), so this child only opens DB_PATH and never races it.
        const db = await Db.open(DB_PATH);
        await startRun(db, { runId: LIVE_RUN, kind: "root", mode: "build", sandboxProfile: "trusted-local" }).catch(() => {});
        dbHandle = db;
        touchMirror(); // fill the dashboard mirror as soon as this session owns the DB
        return db;
      } catch {
        return null;
      }
    })();
  }
  return dbInit;
}

// The Memory panel's lock-free mirror (obs_mirror.ts): this process is the DB's single writer, so the
// desktop can NEVER read agent_obs.duckdb while a session is live (DuckDB refuses any cross-process
// open of a read-write DB - the ADR-0211 bug class, this time for the "Memory layers" panel). After
// each DB write the gate refreshes a compact JSON summary beside the DB; the dashboard falls back to
// it when its READ_ONLY open is refused. Throttled with a trailing write so a burst of promotions
// still lands its final counts. Best-effort: a mirror failure never affects the gate.
const MIRROR_MIN_MS = 10_000;
let mirrorLast = 0;
let mirrorTimer: ReturnType<typeof setTimeout> | null = null;
function touchMirror(): void {
  const write = () => {
    if (!dbHandle) return;
    mirrorLast = Date.now();
    void writeHarnessMirror(dbHandle, DB_PATH); // internally best-effort, never throws
  };
  const due = mirrorLast + MIRROR_MIN_MS - Date.now();
  if (due <= 0) return write();
  if (mirrorTimer) return;
  mirrorTimer = setTimeout(() => { mirrorTimer = null; write(); }, due);
  mirrorTimer.unref?.(); // a pending mirror write must never hold the omp child alive
}

// The shared scanner is stopped by shared_scanner.ts when the process exits; this closes only what this
// evaluation of the module opened.
function shutdown(): void {
  try {
    dbHandle?.close();
  } catch {
    /* ignore */
  }
}
process.on("exit", shutdown);
process.on("SIGINT", () => {
  shutdown();
  process.exit(130);
});

/** Collect every string value in a tool_call event (skip metadata keys). */
function collectStrings(value: unknown, skip: ReadonlySet<string> = new Set(["type", "toolCallId"])): string {
  const parts: string[] = [];
  const walk = (v: unknown) => {
    if (typeof v === "string") parts.push(v);
    else if (Array.isArray(v)) for (const x of v) walk(x);
    else if (v && typeof v === "object") for (const [k, val] of Object.entries(v)) if (!skip.has(k)) walk(val);
  };
  walk(value);
  return parts.join("\n");
}

/** Persist a tool call to the project DB as a scanned, trust-labeled artifact for
 *  PROVENANCE (and to keep the security/audit trail complete). It intentionally does
 *  NOT promote a semantic fact: raw tool I/O (bash/read/find/web_search/job/yield,
 *  keyed `omp:<tool>`) is mechanical activity, not durable knowledge. Promoting it
 *  filled cross-session recall with noise that confused the model and cluttered the
 *  user turn (issue #51; recall already excludes `omp:*` on the read side). Genuine
 *  learning lives in the personalization graph (learnFromTurn); a subagent's
 *  SUMMARIZED result still promotes through the keystone-#2 gate
 *  (runs/task_gate.ts gateSubagentResult). Best-effort and fire-and-forget: it never
 *  affects the security decision. */
async function rememberActivity(toolName: string, text: string): Promise<void> {
  try {
    const db = await getDb();
    if (!db) return;
    const { ingestArtifact } = await import("../memory/ingest.ts");
    await ingestArtifact(db, scanner, { runId: LIVE_RUN, sourceType: `omp:${toolName}`, rawContent: text }, {});
    touchMirror();
  } catch {
    /* best-effort; the security decision already stands */
  }
}

/** P-TASK.3 (ADR-0028): record an omp `task` dispatch into the run lineage with its pre-dispatch
 *  sandbox disposition. Clean → a subagent child run (profile auto-downgraded for the assignment's
 *  trust); blocked → a read-only security-review run instead of the dispatch. Best-effort and
 *  fire-and-forget: it NEVER influences the gate's fail-closed decision (already made by the caller). */
async function recordTaskDispatch(decision: { block: boolean; trustLabel: any }): Promise<void> {
  try {
    const db = await getDb();
    if (!db) return;
    const { gateTaskDispatch } = await import("../runs/task_gate.ts");
    await gateTaskDispatch(db, LIVE_RUN, { block: decision.block, trustLabel: decision.trustLabel });
    touchMirror();
  } catch {
    /* best-effort lineage; the security decision already stands */
  }
}

/** P-LOC.1 (ADR-0031): count an AI-authored file mutation that PASSED the gate (a successful
 *  omp `write`/`edit` tool_result) into the AI-LOC attribution ledger. The authoring model and the
 *  attribution identity are threaded in from the IDE via env at omp spawn (LUCID_MODEL / LUCID_IDENTITY /
 *  LUCID_IDENTITY_SOURCE / LUCID_REPO); the lines come from omp's own post-apply diff. Best-effort and
 *  fire-and-forget: it NEVER influences the gate's fail-closed decision. */
async function recordEditLoc(event: any): Promise<void> {
  try {
    if (event?.toolName !== "write" && event?.toolName !== "edit") return;
    const db = await getDb();
    if (!db) return;
    const { recordAiEdit } = await import("../runs/loc_ledger.ts");
    const src = process.env.LUCID_IDENTITY_SOURCE;
    await recordAiEdit(db, event, {
      model: process.env.LUCID_MODEL || "unknown",
      identity: process.env.LUCID_IDENTITY || "unknown",
      identitySource: src === "email" || src === "workstation" ? src : "unknown",
      repo: process.env.LUCID_REPO || process.cwd(),
      runId: LIVE_RUN,
    });
  } catch {
    /* best-effort attribution; the security decision already stands */
  }
}

// omp extensions are `(pi) => void` and register handlers via pi.on(...).
export default function securityExtension(pi: any): void {
  pi.on("tool_call", async (event: any, ctx: any) => {
    const toolName: string = event?.toolName ?? "tool";
    const text = collectStrings(event);
    const decision = await scanAndDecide(scanner, text, TOOL_POLICY);
    const isTask = toolName === "task"; // omp's subagent-spawn tool — gate + bind it to lineage
    if (!decision.block) {
      // P-EGRESS.3: omp opens a web address given as a path without asking anybody.
      // P-AUTO.FULL2: omp has nobody to ask for a sub-agent, so the engine decides its commands here.
      const no = await unaskable(toolName, event?.input, ctx) ?? await webReadGate(toolName, event?.input, ctx) ?? await callGate(toolName, event?.input, ctx);
      if (no) return no;
      if (isTask) void recordTaskDispatch(decision); // dispatched: subagent run + sandbox profile
      if (text.trim()) void rememberActivity(toolName, text); // allow + remember (provenance/memory)
      return;
    }

    // P-RECOVER.1 (ADR-0385): everything between the decision and the return is advisory. A throw in the
    // notice (a closed stderr raised EPIPE here and crashed omp) or in the bookkeeping must never skip
    // the block, so the return below is reached unconditionally.
    try {
      const notification = buildNotification({
        source: toolName,
        trustLabel: decision.trustLabel,
        findings: decision.findings,
        blocked: `tool_call:${toolName}`,
        reason: decision.reason,
        failClosed: decision.failClosed,
      });
      writeStderrNotice(`\n🛡️  [LucidAgentIDE] ${summarizeNotification(notification)}\n`);
    } catch { /* notice lost; the block stands */ }
    try {
      if (isTask) void recordTaskDispatch(decision); // blocked task → routed to read-only security-review
      void rememberActivity(toolName, text); // fire-and-forget; never blocks the gate
    } catch { /* bookkeeping lost; the block stands */ }
    return { block: true, reason: `Blocked by LucidAgentIDE security gate: ${decision.reason}` };
  });

  // P-TASK.4 (ADR-0028): gate a subagent's RETURNED text before it can become durable memory.
  // omp delivers a finished subagent's output in a tool_result carrying a `<task-result …>` block;
  // route that through the keystone-#2 promotion gate so a suspicious result never auto-promotes
  // into semantic memory. Best-effort and override-free — it never changes the tool's output.
  pi.on("tool_result", async (event: any) => {
    // P-LOC.1: count AI-authored write/edit lines into the attribution ledger (independent of the
    // subagent-result gating below; both are best-effort and never affect the tool result).
    void recordEditLoc(event);
    try {
      const text = collectStrings(event);
      if (!text.includes("<task-result")) return; // only finished-subagent results
      const agent = /<task-result[^>]*\bagent="([^"]+)"/.exec(text)?.[1] ?? "task";
      const db = await getDb();
      if (!db) return;
      const { gateSubagentResult } = await import("../runs/task_gate.ts");
      const outcome = await gateSubagentResult(db, scanner, { runId: LIVE_RUN, agent, resultText: text });
      touchMirror(); // a promoted/blocked subagent result changes the panel's gate counts
      // P-KSYNC.L1 (#360): opt-in Knowledge Sync journal of the fact just promoted (off unless LUCID_KSYNC_JOURNAL
      // is set). Imported lazily so that module and its cipher dependency can never stop this gate from loading;
      // never awaited, resolves null on any failure, and only reads the DB.
      if (outcome.promoted && process.env.LUCID_KSYNC_JOURNAL?.trim()) void import("../knowledge/envelope.ts").then((m) => m.journalPromotedFact(db, outcome.artifactId)).catch(() => {});
    } catch {
      /* best-effort memory gating; never affects the tool result */
    }
  });
  markLoaded(pi, "security_extension");
}
