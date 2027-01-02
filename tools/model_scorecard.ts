// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/model_scorecard.ts - P-MODEL.14 (ADR-0875): measure every model from the transcripts omp already keeps.
//
//   bun tools/model_scorecard.ts [--days 30] [--root <sessions>] [--out <scorecard.json>] [--print]
//
// Reads <root>/<project>/<session>.jsonl (main sessions, one run per user turn) and the subagent transcripts below
// each session's folder (one run each), and writes the scorecard JSON the engine plans from. The engine runs this as
// a child process: a first pass reads gigabytes and would hold its event loop. What each file gave is kept beside
// the output by size and time, so a later pass reads only transcripts that changed.
//
// Only counts, names, times and dollars are kept. No prompt, reply, path or tool output is written anywhere.

import { createReadStream } from "node:fs";
import { mkdir, readdir, readFile, rename, stat, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { buildScorecard, classifyFailure, renderScorecard, type ModelRun, type WorkKind } from "../harness/brief/model_scorecard.ts";

export const DEFAULT_DAYS = 30;
const DAY_MS = 86_400_000;
/** Bump when what a transcript yields changes: the kept results are then read again. */
const CACHE_VERSION = 2;

const EDIT_TOOLS: ReadonlySet<string> = new Set(["edit", "write", "ast_edit"]);
// The command that says whether the work holds: a test run, a typecheck, a linter, a build.
const CHECK = /\b(?:(?:bun|npm|pnpm|yarn|deno|go|cargo|dotnet|swift|flutter)\s+(?:run\s+)?(?:test|check|typecheck|lint|build|clippy|vet|analyze)\b|(?:make|just)\s+(?:test|check|typecheck|lint|build|demo)|tsc\b|vitest\b|jest\b|pytest\b|unittest\b|eslint\b|ruff\b|mypy\b|ctest\b|gradlew?\b.*(?:test|check|build|assemble)|node --check\b)/;
// A piped or chained check can end 0 while its output says it failed.
const CHECK_FAILED = /\[exit code [1-9]\d*\]|\b[1-9]\d* (?:fail|failed|failing|errors?)\b|error TS\d+|\bFAILED\b|^FAIL\b/m;

// Files changed from a shell or a script: omp sees a bash or eval call, and the work is a build all the same. Scratch
// output (/tmp, /dev/null) is not a change.
const SHELL_WRITE = /(?:^|[^<>&=\d-])>{1,2}\s*(?!&|\/dev\/null|["']?\/tmp\/|["']?\$\{?TE?MP)[\w."'$~\/\\]|\bsed\s+(?:-E\s+)?-i|\btee\s+(?!\/tmp\/)|\bgit\s+(?:commit|apply|merge|cherry-pick|rebase)\b/;
const SCRIPT_WRITE = /\bwrite_text\(|\bwriteFile(?:Sync)?\(|\bBun\.write\(|\bopen\([^)\n]*,\s*["'][wax]b?["']|^\s*(?:await\s+)?write\(/m;

interface Parsed { runs: ModelRun[]; mixed: number }

type Json = Record<string, unknown>;
const obj = (v: unknown): Json => (v && typeof v === "object" ? (v as Json) : {});
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const textOf = (content: unknown): string => (Array.isArray(content) ? content.map((c) => str(obj(c).text)).join("\n") : str(content));

function kindOf(agent: string, changed: boolean): WorkKind {
  if (/review|audit|critic/i.test(agent)) return "review";
  if (/architect|planner|designer|^plan$/i.test(agent)) return "design";
  return changed ? "build" : "explore";
}

/** Turns transcript records, fed in order, into runs. */
export class RunReader {
  readonly runs: ModelRun[] = [];
  mixed = 0;
  #subagent: boolean;
  #agent = "";
  #turns = new Map<string, number>();
  #calls = 0;
  #changed = false;
  #fails: Record<string, number> = {};
  #ran = 0;
  #passed = 0;
  #cost = 0;
  #tokens = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
  #from = 0;
  #to = 0;
  #stop = "";
  /** Checks started after a change whose result has not arrived (call ids). */
  #checks = new Set<string>();

  constructor(subagent: boolean) { this.#subagent = subagent; }

  /** Lines of any other type are skipped before they are parsed. */
  static wants(line: string): boolean {
    return /^\{"type":"(?:message|session_init|model_usage)"/.test(line) || (line.startsWith('{"type":"custom"') && line.slice(0, 60).includes('"job_result"'));
  }

  push(record: unknown): void {
    const o = obj(record), at = Date.parse(str(o.timestamp)) || 0;
    if (o.type === "session_init") { this.#agent = str(o.agent); if (this.#agent) this.#subagent = true; return; }
    if (o.type === "model_usage") { this.#spend(o.usage, at); return; }
    if (o.type === "custom") {
      const d = obj(o.data), id = str(d.toolCallId), result = obj(d.result);
      if (this.#checks.has(id)) this.#settle(id, textOf(result.content), num(obj(result.details).exitCode) !== 0);
      return;
    }
    const m = obj(o.message);
    if (m.role === "user") { if (!this.#subagent && m.attribution !== "agent") this.flush(); this.#seen(at); return; }
    if (m.role === "assistant") this.#assistant(m, at);
    else if (m.role === "toolResult") this.#result(m, at);
  }

  #seen(at: number): void { if (at) { this.#from ||= at; this.#to = at; } }

  #spend(usage: unknown, at: number): void {
    const u = obj(usage);
    this.#cost += num(obj(u.cost).total);
    for (const k of ["input", "output", "cacheRead", "cacheWrite"] as const) this.#tokens[k] += num(u[k]);
    this.#seen(at);
  }

  #assistant(m: Json, at: number): void {
    const provider = str(m.provider), model = str(m.model);
    if (provider && model) this.#turns.set(`${provider}/${model}`, (this.#turns.get(`${provider}/${model}`) ?? 0) + 1);
    this.#spend(m.usage, at);
    this.#stop = str(m.stopReason);
    for (const c of Array.isArray(m.content) ? m.content : []) {
      const call = obj(c);
      if (call.type !== "toolCall") continue;
      this.#calls++;
      if (call.name !== "bash" && call.name !== "eval") continue;
      const args = obj(call.arguments), script = str(args.command) || str(args.code);
      if (SCRIPT_WRITE.test(script) || (call.name === "bash" && SHELL_WRITE.test(script))) this.#changed = true;
      if (this.#changed && CHECK.test(script)) this.#checks.add(str(call.id));
    }
  }

  #result(m: Json, at: number): void {
    this.#seen(at);
    const tool = str(m.toolName), id = str(m.toolCallId), text = textOf(m.content), failed = m.isError === true;
    if (failed) {
      const f = classifyFailure(tool, text);
      this.#fails[`${f.cause}|${f.label}`] = (this.#fails[`${f.cause}|${f.label}`] ?? 0) + 1;
      if (f.cause === "refused") { this.#checks.delete(id); return; }
    } else if (EDIT_TOOLS.has(tool)) this.#changed = true;
    if (this.#checks.has(id) && !/^\s*\[backgrounded as /.test(text)) this.#settle(id, text, failed);
  }

  #settle(id: string, text: string, failed: boolean): void {
    this.#checks.delete(id);
    this.#ran++;
    if (!failed && !CHECK_FAILED.test(text)) this.#passed++;
  }

  /** Close the run in hand (the next user turn, or the end of the file). */
  flush(): void {
    const turns = [...this.#turns].sort((a, b) => b[1] - a[1]), total = turns.reduce((n, [, c]) => n + c, 0);
    if (total > 0 && this.#calls > 0) {
      if (turns[0]![1] / total < 0.9) this.mixed++;
      else this.runs.push({
        model: turns[0]![0], kind: kindOf(this.#agent, this.#changed), source: this.#subagent ? "subagent" : "main",
        ts: this.#to, ms: Math.max(0, this.#to - this.#from), calls: this.#calls, fails: this.#fails, checks: this.#ran, passed: this.#passed,
        providerError: this.#stop === "error", costUsd: this.#cost, tokens: this.#tokens,
      });
    }
    this.#turns = new Map(); this.#calls = 0; this.#changed = false; this.#fails = {}; this.#ran = 0; this.#passed = 0; this.#cost = 0;
    this.#tokens = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }; this.#from = 0; this.#to = 0; this.#stop = ""; this.#checks.clear();
  }
}

/** The runs of one transcript. A torn or foreign line is skipped. */
export async function readTranscript(path: string, subagent: boolean): Promise<Parsed> {
  const reader = new RunReader(subagent);
  const line = (l: string): void => {
    if (!RunReader.wants(l)) return;
    let o: unknown;
    try { o = JSON.parse(l); } catch { return; }
    reader.push(o);
  };
  let rest = "";
  for await (const chunk of createReadStream(path, { encoding: "utf8", highWaterMark: 1 << 20 })) {
    const parts = (rest + chunk).split("\n");
    rest = parts.pop()!;
    for (const l of parts) line(l);
  }
  line(rest);
  reader.flush();
  return { runs: reader.runs, mixed: reader.mixed };
}

interface Transcript { path: string; subagent: boolean; key: string }

/** Every transcript changed since `since`. Depth below the root tells a subagent's from a main session's. */
async function transcripts(root: string, since: number): Promise<Transcript[]> {
  const out: Transcript[] = [];
  const walk = async (dir: string, depth: number): Promise<void> => {
    const entries = await readdir(dir, { withFileTypes: true }).catch(() => []);
    for (const e of entries) {
      const p = join(dir, e.name);
      if (e.isDirectory()) await walk(p, depth + 1);
      else if (depth >= 1 && e.name.endsWith(".jsonl")) {
        const s = await stat(p).catch(() => null);
        if (s && s.mtimeMs >= since) out.push({ path: p, subagent: depth >= 2, key: `${s.size}:${Math.round(s.mtimeMs)}` });
      }
    }
  };
  await walk(root, 0);
  return out;
}

type Cache = Record<string, { key: string } & Parsed>;

async function writeAtomic(path: string, text: string): Promise<void> {
  await mkdir(dirname(path), { recursive: true });
  const tmp = `${path}.${process.pid}.tmp`;
  await writeFile(tmp, text, { mode: 0o600 });
  await rename(tmp, path);
}

export interface MeasureOptions { root: string; out: string; days?: number; now?: number }

/** Measure and store. Returns the scorecard and how many transcripts had to be read. */
export async function measureModels(o: MeasureOptions) {
  const now = o.now ?? Date.now(), days = o.days ?? DEFAULT_DAYS, since = now - days * DAY_MS;
  const cachePath = o.out.replace(/\.json$/, "") + ".cache.json";
  let old: Cache = {};
  try {
    const j = JSON.parse(await readFile(cachePath, "utf8")) as { v?: unknown; files?: Cache };
    if (j.v === CACHE_VERSION && j.files) old = j.files;
  } catch { /* none yet, or unreadable: read everything */ }
  const files: Cache = {};
  let read = 0;
  for (const t of await transcripts(o.root, since)) {
    const hit = old[t.path];
    if (hit?.key === t.key) { files[t.path] = hit; continue; }
    const parsed = await readTranscript(t.path, t.subagent).catch(() => null); // deleted or locked while we read
    if (parsed) { files[t.path] = { key: t.key, ...parsed }; read++; }
  }
  const all = Object.values(files);
  const card = buildScorecard(all.flatMap((f) => f.runs).filter((r) => r.ts >= since), { now, days, mixed: all.reduce((n, f) => n + f.mixed, 0) });
  await writeAtomic(cachePath, JSON.stringify({ v: CACHE_VERSION, files }));
  await writeAtomic(o.out, JSON.stringify(card));
  return { card, files: all.length, read };
}

if (import.meta.main) {
  const arg = (name: string): string | undefined => { const i = process.argv.indexOf(`--${name}`); return i > 0 ? process.argv[i + 1] : undefined; };
  const days = Number(arg("days") ?? DEFAULT_DAYS);
  if (!Number.isFinite(days) || days <= 0) { console.error("--days must be a positive number"); process.exit(2); }
  const t0 = Date.now();
  const r = await measureModels({ root: arg("root") ?? join(homedir(), ".omp", "agent", "sessions"), out: arg("out") ?? join(homedir(), ".omp", "lucid-model-scorecard.json"), days });
  console.error(`${r.card.runs} runs from ${r.files} transcripts (${r.read} read) in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  if (process.argv.includes("--print")) console.log(renderScorecard(r.card));
}
