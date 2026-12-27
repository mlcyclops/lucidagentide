// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Runs every case of agent_turn_cases.json against the ORIGINAL desktop/acp_backend.ts (prompt, resolvePermission,
// cancel) and a scripted omp (harness/mcp/testing/fake_acp_steps.ts), and records the events of each turn, what omp was
// sent, whether each answer was taken, and the counts at the end. tests/agent_turn.rs runs the same cases natively.
// Regenerate from the repo root: bun native/crates/lucid-session/diff/agent_turn.ts
// The backend is one per process, so each case runs in its own.
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { Step } from "../../../../harness/mcp/testing/fake_acp_steps.ts";

interface Answer { option?: string; then?: string; wrong_id?: string; none?: true; leave?: true; later?: true }
interface Turn { say: string; answers?: Answer[]; stop_on?: string; stop_after_answers?: true }
interface Case { name: string; mode?: "ask"; prompts: Record<string, Step[]>; run: Turn[]; limits?: { answer?: number; slow?: number } }
type Event = { type: string; id?: string; [k: string]: unknown };

const REPO = join(import.meta.dir, "..", "..", "..", "..");
const CASES = JSON.parse(readFileSync(join(import.meta.dir, "agent_turn_cases.json"), "utf8")) as Case[];

/** Without what a clock or a random number decides, and without what the port leaves out. */
function tidy(events: Event[]): Event[] {
  const out: Event[] = [];
  for (const e of events) {
    if (e.type === "progress" || e.type === "turn-snapshot") continue;
    const { elapsedMs: _elapsed, waitedMs: _waited, ...rest } = e;
    if (Array.isArray(rest.pending)) rest.pending = (rest.pending as { label: string }[]).map((p) => p.label);
    // How often a silence is reported depends on the clock.
    if (rest.type === "slow" && JSON.stringify(out.at(-1)) === JSON.stringify(rest)) continue;
    out.push(rest as Event);
  }
  return out;
}

async function runCase(c: Case, root: string): Promise<unknown> {
  // The two constants of acp_backend.ts, by their values.
  const scaled = new Map<number | undefined, number | undefined>([[300_000, c.limits?.answer], [120_000, c.limits?.slow]]);
  const real = globalThis.setTimeout;
  globalThis.setTimeout = ((f: () => void, ms?: number, ...a: []) => real(f, scaled.get(ms) ?? ms, ...a)) as typeof setTimeout;
  const { backend } = await import("../../../../desktop/acp_backend.ts");
  const { classifyCommand, execCommand, execStore, execVerdict } = await import("../../../../desktop/exec_policy.ts");
  Object.assign(backend, { configOptions: [{ id: "model", currentValue: "p/chat", options: [{ value: "p/chat" }] }], permissionMode: c.mode ?? "auto" });

  // What the classifier says of each command: an input of the port.
  const judged: Record<string, unknown> = {};
  for (const s of Object.values(c.prompts).flat()) {
    const command = "permission" in s ? execCommand(s.permission) : null;
    if (command === null) continue;
    const { key, alwaysPrompt, reason } = classifyCommand(command);
    judged[command] = { key, always_ask: alwaysPrompt, reason, allowed: execVerdict(execStore(), classifyCommand(command)) === "allow" };
  }

  const turns: unknown[] = [];
  for (const t of c.run) {
    const events: Event[] = [];
    const taken: boolean[] = [];
    const window = new AbortController();
    let asked = 0;
    let handled = 0;
    const later: (() => void)[] = [];
    let stopped = false;
    const stop = (): void => { if (!stopped) { stopped = true; backend.cancel(); } };
    await backend.prompt(t.say, (raw) => {
      const e = raw as Event;
      events.push(e);
      if (e.type === "slow") writeFileSync(join(process.env.FAKE_ACP_DIR!, "slow"), "");
      if (e.type === "permission") {
        const a = t.answers?.[asked++];
        if (!a) throw new Error(`${c.name}: a question without an answer`);
        const give = (id: string, option: string): void => { taken.push(backend.resolvePermission(id, option)); };
        // A question can be answered only after the call that reports it returned.
        real(() => {
          if (a.leave) window.abort();
          if (a.wrong_id !== undefined) give(a.wrong_id, "exec:allow-once");
          if (a.option !== undefined && a.later) later.push(() => give(e.id!, a.option!));
          else if (a.option !== undefined) { give(e.id!, a.option); while (later.length) later.shift()!(); }
          if (a.then !== undefined) give(e.id!, a.then);
          if (t.stop_after_answers && ++handled === t.answers!.length) real(stop, 50);
          if (t.stop_on === "permission") stop();
        }, 0);
      } else if (e.type === t.stop_on) stop();
    }, undefined, { signal: window.signal });
    turns.push({ events: tidy(events), taken });
  }

  type Line = { side: boolean; method?: string; params?: { prompt?: { text: string }[] }; reply?: object };
  const lines = readFileSync(process.env.FAKE_ACP_TRACE!, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l) as Line).filter((l) => !l.side);
  const sent = lines.flatMap((l): unknown[] => {
    if (l.reply) return [l.reply];
    if (l.method === "session/cancel") return ["cancel"];
    const text = l.method === "session/prompt" ? l.params?.prompt?.[0]?.text ?? "" : null;
    return text === null ? [] : [{ prompt: Object.keys(c.prompts).find((k) => text.endsWith(k)) }];
  });
  const log = join(process.env.HOME!, ".omp", "lucid-latency.jsonl");
  const counts = existsSync(log) ? readFileSync(log, "utf8").split("\n").filter(Boolean).map((l) => { const s = JSON.parse(l); return { ok: s.ok, used: s.tokensIn ?? null, cost: s.costUsd ?? null }; }) : [];
  return JSON.parse(JSON.stringify({ judged, turns, sent, counts }).replaceAll(realpathSync(join(root, "ws")), "<ws>"));
}

const only = process.argv[2];
if (only) {
  const out = await runCase(CASES.find((x) => x.name === only)!, process.env.LUCID_CASE_ROOT!);
  writeFileSync(join(process.env.LUCID_CASE_ROOT!, "out.json"), JSON.stringify(out));
  process.exit(0);
}

const one = async (c: Case): Promise<[string, unknown]> => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-turn-")));
  try {
    for (const d of ["home/.omp", "ws", "signals", "bin"]) mkdirSync(join(root, d), { recursive: true });
    const settings = join(root, "home", ".omp", "lucid-gui.json");
    writeFileSync(settings, JSON.stringify({ workspace: join(root, "ws"), lastModel: "p/chat" }));
    writeFileSync(join(root, "steps.json"), JSON.stringify({ chat: true, prompts: c.prompts }));
    const omp = join(root, "omp");
    appendFileSync(omp, `#!/bin/sh\n[ "$1" = --version ] && exit 0\nexec "${process.execPath}" "${join(REPO, "harness", "mcp", "testing", "fake_acp_agent.ts")}" "$@"\n`);
    chmodSync(omp, 0o755);
    // An empty PATH, so the scripted omp is started the same way on every machine.
    const p = Bun.spawn([process.execPath, import.meta.path, c.name], {
      cwd: root, stdin: "ignore", stdout: "ignore", stderr: "pipe",
      env: { PATH: join(root, "bin"), HOME: join(root, "home"), LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_CASE_ROOT: root, FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: join(root, "steps.json"), FAKE_ACP_TRACE: join(root, "trace"), FAKE_ACP_DIR: join(root, "signals") },
    });
    const late = setTimeout(() => p.kill(), 60_000);
    const err = await new Response(p.stderr).text();
    const code = await p.exited;
    clearTimeout(late);
    if (code !== 0) throw new Error(`${c.name}: ${err.slice(-3000)}`);
    return [c.name, { case: c, ts: JSON.parse(readFileSync(join(root, "out.json"), "utf8")) }];
  } finally { rmSync(root, { recursive: true, force: true }); }
};
const results: [string, unknown][] = [];
for (let i = 0; i < CASES.length; i += 6) results.push(...await Promise.all(CASES.slice(i, i + 6).map(one)));
writeFileSync(join(import.meta.dir, "..", "tests", "fixtures", "agent_turn.json"), JSON.stringify(Object.fromEntries(results), null, 1) + "\n");
console.log(`${results.length} cases`);
