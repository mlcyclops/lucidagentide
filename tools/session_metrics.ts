// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/session_metrics.ts
//
// DuckDB-FREE session / context / KV-cache / spend metrics, read from omp session .jsonl (+ the sqlite
// rate-limit budget). Extracted from memory_data.ts (which imports + RE-EXPORTS everything here, so it
// stays the single source of truth) so the fail-closed `lucid` launcher can compute `lucid stats`
// WITHOUT loading the DuckDB native addon that memory_data pulls in for its harness / AI-LOC views.
// (P-NVIM.3, ADR-0155)

import { homedir } from "node:os";
import { join } from "node:path";
import { closeSync, existsSync, openSync, readFileSync, readSync, statSync } from "node:fs";
import { Database as Sqlite } from "bun:sqlite";
import { open } from "node:fs/promises";
import { listSubagentFiles, sessionFilesSync } from "./session_files.ts";
import { claudeReleaseFor } from "../desktop/claude_releases.ts";

// ── model context windows (tokens) ────────────────────────────────────────────
// Keyed by the SHORT model id (provider prefix stripped). Keep in sync with
// desktop/renderer/app.ts MODEL_CTX. omp's reported window is unreliable for the
// AskSage gateway models, so this map is the source of truth for the denominator.
export const CTX_WINDOW: Record<string, number> = {
  // P-MODEL.2: keep in sync with desktop/renderer/app.ts MODEL_CTX (that comment points here too).
  // P-MODEL.13 (ADR-0867): Claude 5.x windows come from desktop/claude_releases.ts (see ctxWindow), so a newer
  // Claude release is not read against the 200K default; only the older Claude ids are listed here.
  "gpt-6-astra": 1_000_000, "claude-opus-4-8": 1_000_000, "claude-opus-4-7": 1_000_000,
  "claude-opus-4-6": 1_000_000, "claude-sonnet-4-6": 1_000_000, "claude-sonnet-4-5": 1_000_000,
  "claude-haiku-4-5": 200_000,
  "gpt-5.2": 256_000, "gpt-5.5": 256_000, "gpt-5.4": 256_000, "gpt-5.1": 256_000, "gpt-5": 256_000,
  "gpt-5-mini": 256_000, "gpt-4.1": 1_000_000, "gpt-o3": 200_000, "gpt-o3-mini": 200_000, "gpt-o4-mini": 200_000,
  "google-claude-45-opus": 200_000, "google-claude-45-sonnet": 200_000,
  "aws-bedrock-claude-45-sonnet-gov": 200_000, "claude-opus-4": 200_000, "claude-sonnet-4": 200_000,
  "google-gemini-3.1-pro-com": 1_000_000, "google-gemini-3.5-flash-gov": 1_000_000,
  "google-gemini-2.5-pro": 1_000_000, "google-gemini-2.5-flash": 1_000_000,
  // P-MODEL.8: Gemini 4 Argon and 3.8 Flash on the API-key route (`google/…`): 1M input per Google's
  // /v1beta/models (outputTokenLimit 32,768 for Argon, 65,536 for Flash).
  "gemini-4-argon": 1_000_000, "gemini-3.8-flash": 1_000_000,
  // Gemini 4 Neon / Hydrogen / Carbon (omp 19.4.1 google catalog): 1,048,576 context, 262,144 max output.
  // Amazon Ergo 1.0 (OpenRouter `amazon/ergo-1.0`, its own Local Provider): 1,048,576 context, 131,072 max output.
  "gemini-4-neon": 1_048_576, "gemini-4-hydrogen": 1_048_576, "gemini-4-carbon": 1_048_576, "amazon/ergo-1.0": 1_048_576,
  // P-MODEL.12 (ADR-0828): GPT-6.3 Astra's window depends on the route, so only route-qualified keys: 922K on Codex
  // (acp_config.yml opens it), 272K on the OpenAI API without extended context. Other routes take omp's own value.
  "openai-codex/gpt-6.3-astra": 922_000, "openai/gpt-6.3-astra": 272_000,
  "rag": 256_000,
};
export const shortModelId = (m: string): string => m.replace(/^anthropic\//, "").replace(/^asksage-[a-z]+\//, "");
// The bare-id fallback matches app.ts modelCtx: `google/gemini-4-argon` otherwise never hit its row.
export const ctxWindow = (model: string): number =>
  CTX_WINDOW[shortModelId(model)] ?? CTX_WINDOW[model] ?? CTX_WINDOW[model.replace(/^[^/]*\//, "")] ?? claudeReleaseFor(model)?.ctx ?? 200_000;
/** P-MODEL.12 (ADR-0828): a parsed session's window. The route-qualified id first, so a window that depends on the
 *  route (GPT-6.3 Astra) is read for the route the session ran on; ctxWindow falls back to the bare id otherwise. */
export const sessionCtxWindow = (s: { model: string; provider?: string }): number =>
  ctxWindow(s.provider && !s.model.includes("/") ? `${s.provider}/${s.model}` : s.model);

// ── omp session transcript ────────────────────────────────────────────────────
export interface Turn {
  prompt: number; // input + cacheRead + cacheWrite  (= context occupancy that turn)
  output: number;
  cacheRead: number;
  cacheWrite: number;
  input: number;
  cost: number;
}
export interface Session {
  path: string;
  cwd: string;
  started: string;
  model: string;
  /** The provider of the last assistant message (omp's `message.provider`), when it named one. */
  provider?: string;
  turns: Turn[];
}

/** Newest session whose `session.cwd` matches our cwd; else newest overall. */
// P-PERF.3: the sessions dir grows without bound (thousands of .jsonl files). Re-walking + re-stat-ing them all
// on every memory-snapshot poll is a multi-second SYNCHRONOUS block that stalls the server event loop — and the
// model's reply streaming with it. Cache the per-transcript parse (by mtime) so repeat
// polls are cheap; a new session/turn shows on the next mtime change.
// P-PERF.IDLE1: the file list is the shared incremental index (tools/session_files.ts): after its one build a call
// re-stats only what changed, never the whole tree, and line one is read from a bounded head, never the whole file.
const _parseCache = new Map<string, { mtime: number; s: Session }>();
/** P-PERF.IDLE1: bytes read to find a transcript's first line. */
const FIRST_LINE_BYTES = 64 * 1024;

export function findSession(explicit?: string): string | undefined {
  if (explicit) return existsSync(explicit) ? explicit : undefined;
  const root = join(homedir(), ".omp", "agent", "sessions");
  if (!existsSync(root)) return undefined;
  const cwd = process.cwd();
  const files = sessionFilesSync(root);
  const buf = Buffer.allocUnsafe(FIRST_LINE_BYTES);
  for (const { p } of files) {
    try {
      const fd = openSync(p, "r");
      let first: string;
      try { first = buf.toString("utf8", 0, readSync(fd, buf, 0, FIRST_LINE_BYTES, 0)).split("\n", 1)[0] ?? ""; }
      finally { closeSync(fd); }
      const o = JSON.parse(first);
      if (o?.type === "session" && o.cwd === cwd) return p;
    } catch {
      /* skip */
    }
  }
  return files[0]?.p;
}

/** Resolve an omp session id (Snowflake) to its on-disk `.jsonl` transcript, if present. Session
 *  files are named `<timestamp>_<sessionId>.jsonl`, so we match the id within the filename and return
 *  the most-recently-modified hit. This lets the live UI anchor the memory snapshot to the ACTIVE chat
 *  session rather than falling back to `findSession`'s cwd match — which picks by `process.cwd()` (the
 *  app's dir) while chats actually run in the user's selected workspace, so the fallback can lock onto
 *  a stale, empty session and show "0 turns" with empty gauges. */
export function sessionPathById(id: string | null | undefined): string | undefined {
  if (!id) return undefined;
  const root = join(homedir(), ".omp", "agent", "sessions");
  if (!existsSync(root)) return undefined;
  return sessionFilesSync(root).find((x) => x.name.includes(id))?.p; // P-PERF.IDLE1: the shared index, already newest-first
}

/** P-COST.1: bytes first read from the end of a transcript by costSince; doubled until the turn's start is in them. */
const TAIL_BYTES = 1024 * 1024;
/** The cost of the model answers in `path` since `since`; null when there are none. */
async function answersSince(path: string, since: number): Promise<number | null> {
  const h = await open(path, "r");
  try {
    const { size } = await h.stat();
    for (let bytes = TAIL_BYTES; ; bytes *= 2) {
      const from = Math.max(0, size - bytes), buf = Buffer.alloc(size - from);
      const { bytesRead } = await h.read(buf, 0, buf.length, from);
      const lines = buf.toString("utf8", 0, bytesRead).split("\n").slice(from > 0 ? 1 : 0); // the first one is cut
      let cost: number | null = null, before = from === 0;
      for (let i = lines.length - 1; i >= 0; i--) {
        const line = lines[i]!, at = Date.parse(/"timestamp":"([^"]{20,40})"/.exec(line.slice(0, 400))?.[1] ?? "");
        if (at < since) { before = true; break; }
        if (!line.includes('"usage"')) continue;
        try { const u = JSON.parse(line)?.message?.usage; if (u) cost = (cost ?? 0) + (Number(u.cost?.total) || 0); } catch { /* a torn line */ }
      }
      if (before) return cost;
    }
  } finally { await h.close(); }
}
/** P-COST.1: what a session and its subagents spent since `since` (epoch ms), from their transcripts. omp's own figure,
 *  `usage_update.cost`, is the session's running total, so it says nothing about one turn. null: not known. */
export async function costSince(session: string | undefined, since: number): Promise<number | null> {
  if (!session) return null;
  try {
    let cost = await answersSince(session, since);
    for (const s of await listSubagentFiles(session)) {
      if (s.mtimeMs < since) continue;
      const c = await answersSince(s.p, since);
      if (c !== null) cost = (cost ?? 0) + c;
    }
    return cost;
  } catch { return null; }
}

export function parseSession(path: string): Session {
  // P-PERF.3: re-parse a (possibly large) transcript only when it actually changed — repeat polls reuse the parse.
  let mtime = 0; try { mtime = statSync(path).mtimeMs; } catch { /* fall through to a parse attempt */ }
  const hit = _parseCache.get(path);
  if (hit && mtime && hit.mtime === mtime) return hit.s;
  const s: Session = { path, cwd: "?", started: "?", model: "?", turns: [] };
  for (const line of readFileSync(path, "utf8").split("\n")) {
    if (!line) continue;
    let o: any;
    try {
      o = JSON.parse(line);
    } catch {
      continue;
    }
    if (o.type === "session") {
      s.cwd = o.cwd ?? s.cwd;
      s.started = o.timestamp ?? s.started;
    } else if (o.type === "model_change" && o.model) {
      s.model = o.model;
      s.provider = undefined;
    } else if (o.type === "message" && o.message?.usage) {
      const u = o.message.usage;
      if (o.message.model) { s.model = o.message.model; s.provider = typeof o.message.provider === "string" ? o.message.provider : undefined; }
      const input = u.input ?? 0,
        cacheRead = u.cacheRead ?? 0,
        cacheWrite = u.cacheWrite ?? 0;
      s.turns.push({
        prompt: input + cacheRead + cacheWrite,
        output: u.output ?? 0,
        cacheRead,
        cacheWrite,
        input,
        cost: u.cost?.total ?? 0,
      });
    }
  }
  if (mtime) { _parseCache.set(path, { mtime, s }); if (_parseCache.size > 24) _parseCache.delete([..._parseCache.keys()][0]!); }
  return s;
}
// ── rate-limit budget (omp agent.db) ──────────────────────────────────────────
export interface Budget {
  label: string;
  used: number;
  status: string;
  resetsAt: number | null;
}
// P-PERF.3: this opens omp's agent.db and runs a correlated subquery over usage_history EVERY call — measured
// at ~2s as that table grows, and it's on the memory-snapshot poll path, so it blocked model streaming. Budgets
// only change once per turn, so cache the result for a short TTL. omp still updates within the TTL.
let _rlCache: { at: number; data: Budget[] | null } | null = null;
const _RL_TTL_MS = 8_000;

/** Fix (2026-08-25): make the last-seen figures HONEST before anyone renders or warns on them.
 *  usage_history only grows when omp actually talks to a provider, so the newest row per label can be
 *  arbitrarily old — the field bug: an OAuth account hit `exhausted` (used=1.0) in late July, its 7-day
 *  window reset Aug 6, no newer row was ever written, and the GUI toasted "at 100%" on every launch
 *  for weeks. A row whose window ALREADY RESET carries no current information: drop it. Also
 *  normalizes omp's seconds-epoch `resets_at` to ms (the renderer compared it as ms — "resets now"),
 *  and dedupes label ties (two rows can share max(recorded_at)). Pure, unit-tested. */
export function liveBudgets(rows: Budget[], nowMs: number): Budget[] {
  const out: Budget[] = [];
  const seen = new Set<string>();
  for (const r of rows) {
    const resetsAt = r.resetsAt == null ? null : (r.resetsAt < 1e12 ? r.resetsAt * 1000 : r.resetsAt);
    if (resetsAt !== null && resetsAt <= nowMs) continue; // the window ended - the figure is history, not status
    if (seen.has(r.label)) continue; // ties on max(recorded_at); rows arrive used-desc, keep the hottest
    seen.add(r.label);
    out.push({ ...r, resetsAt });
  }
  return out;
}

export function rateLimits(): Budget[] | null {
  if (_rlCache && Date.now() - _rlCache.at < _RL_TTL_MS) return _rlCache.data;
  const stamp = (data: Budget[] | null): Budget[] | null => { _rlCache = { at: Date.now(), data }; return data; };
  const p = join(homedir(), ".omp", "agent", "agent.db");
  if (!existsSync(p)) return stamp(null);
  try {
    const db = new Sqlite(p, { readonly: true });
    try {
      const rows = db
        .query(
          `select label, used_fraction as used, status, resets_at as resetsAt
           from usage_history u
           where recorded_at = (select max(recorded_at) from usage_history u2 where u2.label = u.label)
           order by used_fraction desc`,
        )
        .all() as Budget[];
      return stamp(liveBudgets(rows, Date.now()));
    } finally {
      db.close();
    }
  } catch {
    return stamp(null);
  }
}

// ── lean session stats (P-NVIM.3, ADR-0155) ──────────────────────────────────
// The GUI Memory-inspector numbers (spend + KV-cache % + context-fill) for the current / most-recent omp
// session, computed from the session .jsonl ONLY (no DuckDB, no omp subprocess) so `lucid stats` can be
// polled cheaply from an editor statusline.
export interface SessionStats {
  path: string;
  model: string;
  turns: number;
  window: number;
  current: number;
  peak: number;
  contextFill: number;
  /** Per-turn context occupancy (input+cacheRead+cacheWrite per turn) — feeds the editor sparkline. */
  prompts: number[];
  cache: { read: number; write: number; fresh: number; hit: number };
  cost: number;
  started: string;
}

export function sessionStats(sessionArg?: string): SessionStats | null {
  const sp = findSession(sessionArg);
  if (!sp) return null;
  const s = parseSession(sp);
  const win = sessionCtxWindow(s);
  const prompts = s.turns.map((t) => t.prompt);
  const read = s.turns.reduce((a, t) => a + t.cacheRead, 0);
  const write = s.turns.reduce((a, t) => a + t.cacheWrite, 0);
  const fresh = s.turns.reduce((a, t) => a + t.input, 0);
  const cost = s.turns.reduce((a, t) => a + t.cost, 0);
  const hit = read + write + fresh > 0 ? read / (read + write + fresh) : 0;
  const current = prompts.at(-1) ?? 0;
  return {
    path: sp.replace(homedir(), "~"),
    model: s.model,
    turns: s.turns.length,
    window: win,
    current,
    peak: prompts.length ? Math.max(...prompts) : 0,
    contextFill: win > 0 ? current / win : 0,
    prompts,
    cache: { read, write, fresh, hit },
    cost,
    started: s.started,
  };
}

const pct = (x: number): string => `${Math.round(x * 100)}%`;
const ktok = (n: number): string => (n >= 1000 ? `${(n / 1000).toFixed(n >= 100_000 ? 0 : 1)}k` : String(n));

/** Human-readable one-screen summary for `lucid stats` (no --json). */
export function formatStats(s: SessionStats | null, budgets?: Budget[] | null): string {
  if (!s) return "lucid: no omp session found yet (start one with `lucid`).\n";
  const lines = [
    "Lucid session metrics",
    `  model    ${s.model}   ·   turns ${s.turns}`,
    `  spend    $${s.cost.toFixed(4)}`,
    `  cache    ${pct(s.cache.hit)} hit  (read ${ktok(s.cache.read)} · write ${ktok(s.cache.write)} · fresh ${ktok(s.cache.fresh)})`,
    `  context  ${pct(s.contextFill)}  (${ktok(s.current)} / ${ktok(s.window)}, peak ${ktok(s.peak)})`,
  ];
  if (budgets && budgets.length) lines.push(`  budgets  ${budgets.map((b) => `${b.label} ${pct(b.used)}`).join(" · ")}`);
  lines.push(`  session  ${s.path}`);
  return lines.join("\n") + "\n";
}
