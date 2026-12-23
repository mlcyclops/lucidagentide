// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Runs every case of short_answers_cases.json against the ORIGINAL desktop/acp_backend.ts (complete, warmSpare) and a
// scripted omp (harness/mcp/testing/fake_acp_steps.ts), and records what the side process was sent, the answers and
// the end. tests/short_answers.rs runs the same cases natively and compares.
// Regenerate from the repo root: bun native/crates/lucid-models/diff/short_answers.ts
// The backend is one per process, so each case runs in its own.
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";

import type { Step, StepScript } from "../../../../harness/mcp/testing/fake_acp_steps.ts";

interface Ask { ask: string; text_only?: boolean; model?: string; fallback?: string; idle_ms?: number; images?: { data: string; mimeType: string }[]; cancel?: "before" | "prompt" | "writing"; with?: Ask }
interface Case extends Pick<StepScript, "agent"> {
  /** How each answer ends in Rust; the original says nothing about it. Absent: Done. */
  ends?: string[];
  /** What Rust does otherwise, over the recorded result. */
  differs?: { why: string };
  name: string; prompts: Record<string, Step[]>; run: (Ask | { warm: string })[]; gate?: "missing";
  limits?: { handshake?: number; session?: number; complete?: number }; offered?: string[]; active?: string;
}

const REPO = join(import.meta.dir, "..", "..", "..", "..");
const CASES = JSON.parse(readFileSync(join(import.meta.dir, "short_answers_cases.json"), "utf8")) as Case[];

async function until(pred: () => boolean): Promise<void> {
  const end = Date.now() + 20_000;
  while (!pred()) { if (Date.now() > end) throw new Error("not reached in time"); await Bun.sleep(5); }
}
const alive = (pid: number): boolean => { try { process.kill(pid, 0); return true; } catch { return false; } };

async function runCase(c: Case, root: string): Promise<unknown> {
  const ws = join(root, "ws");
  // The three constants of acp_backend.ts, by their values: nothing else in a completion uses these durations.
  const scaled = new Map<number | undefined, number | undefined>([[20_000, c.limits?.handshake], [30_000, c.limits?.session], [180_000, c.limits?.complete]]);
  const real = globalThis.setTimeout;
  globalThis.setTimeout = ((f: () => void, ms?: number, ...a: []) => real(f, scaled.get(ms) ?? ms, ...a)) as typeof setTimeout;
  if (c.gate === "missing") {
    Bun.plugin({ name: "no gate", setup: (b) => { b.onLoad({ filter: /desktop\/repo_root\.ts$/ }, ({ path }) => ({ loader: "ts", contents: readFileSync(path, "utf8").replace("return r.proven ? join(r.root, ...KEYSTONE) : null;", "return null;") })); } });
  }
  const { backend } = await import("../../../../desktop/acp_backend.ts");
  // What a chat session would have left there.
  Object.assign(backend, { configOptions: [{ id: "model", currentValue: c.active ?? "", options: (c.offered ?? []).map((value) => ({ value })) }] });

  type Line = { pid: number; side: boolean; start?: { args: string[]; cwd: string; env: Record<string, string | null> }; method?: string; params?: object; reply?: object };
  const trace = (): Line[] => existsSync(process.env.FAKE_ACP_TRACE!) ? readFileSync(process.env.FAKE_ACP_TRACE!, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l) as Line).filter((l) => l.side) : [];
  const count = (method: string): number => trace().filter((l) => l.method === method).length;

  const answers: unknown[] = [];
  const ask = async (a: Ask): Promise<void> => {
    const at = answers.push(null) - 1;
    const stop = new AbortController();
    const phases: unknown[] = [];
    const prompts = count("session/prompt");
    let second: Promise<void> | undefined;
    if (a.cancel === "before") stop.abort();
    const answer = backend.complete("SYSTEM", a.ask, {
      model: a.model, fallbackModel: a.fallback, idleMs: a.idle_ms, noMcp: a.text_only, images: a.images, signal: stop.signal,
      onModel: (m) => phases.push({ model: m ?? null }),
      onPhase: (p) => {
        if (phases.at(-1) !== p) phases.push(p);
        if (p === "queued") writeFileSync(join(process.env.FAKE_ACP_DIR!, "queued"), "");
        if (p === "writing" && a.cancel === "writing") stop.abort();
        if (p === "writing" && a.with) second = ask(a.with);
      },
    });
    if (a.cancel === "prompt") { await until(() => count("session/prompt") > prompts); stop.abort(); }
    answers[at] = { text: (await answer).toWellFormed(), phases };
    await second;
  };
  for (const r of c.run) { if ("warm" in r) await backend.warmSpare(r.warm); else await ask(r); }

  // session/close is sent without waiting: wait until every session a live process was asked to close arrived there.
  const util = (backend as unknown as { utilAcp: { isDead: boolean; stop(): Promise<boolean> } | null }).utilAcp;
  const opened = trace().filter((l) => l.method === "session/new").length;
  const spare = (backend as unknown as { spare: unknown }).spare ? 1 : 0;
  const lost = c.agent?.new && c.agent.new !== "as_id" ? opened : 0;
  const died = new Set(trace().map((l) => l.pid)).size - (util && !util.isDead ? 1 : 0);
  if (util && !util.isDead && !died) await until(() => count("session/close") === opened - spare - lost);
  if (util && !util.isDead && died) await until(() => trace().at(-1)?.method === "session/close");
  if (util && !(await util.stop())) throw new Error("the side process did not stop");
  await (backend as unknown as { acp: { stop(): Promise<boolean> } | null }).acp?.stop();

  const lines = trace();
  const pids = [...new Set(lines.map((l) => l.pid))];
  await until(() => !pids.some(alive));
  const tidy = <T>(v: T): T => JSON.parse(JSON.stringify(v).replaceAll(root, "<root>").replaceAll(realpathSync(REPO), "<repo>").replace(/lucid-shopping-[0-9a-f]{16}/g, "lucid-shopping")) as T;
  const digest = (v: { text: string }): object => v.text.length > 2000 ? { ...v, text: { length: v.text.length, letters: [...new Set(v.text)].join("") } } : v;
  return tidy({
    answers: (answers as { text: string }[]).map(digest),
    starts: lines.flatMap((l) => (l.start ? [{ ...l.start, env: { ...l.start.env, LUCID_IDENTITY: l.start.env.LUCID_IDENTITY === hostname() ? "<host>" : l.start.env.LUCID_IDENTITY } }] : [])),
    sent: lines.flatMap((l) => (l.method ? [{ process: pids.indexOf(l.pid), method: l.method, params: l.params }] : [])),
    replies: lines.flatMap((l) => (l.reply ? [l.reply] : [])),
  });
}

const only = process.argv[2];
if (only) {
  const c = CASES.find((x) => x.name === only)!;
  const out = await runCase(c, process.env.LUCID_CASE_ROOT!);
  writeFileSync(join(process.env.LUCID_CASE_ROOT!, "out.json"), JSON.stringify(out));
  process.exit(0);
}

const one = async (c: Case): Promise<[string, unknown]> => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-short-")));
  try {
    for (const d of ["home/.omp", "ws", "signals", "bin"]) mkdirSync(join(root, d), { recursive: true });
    const settings = join(root, "home", ".omp", "lucid-gui.json");
    writeFileSync(settings, JSON.stringify({ workspace: join(root, "ws"), lastModel: "p/chat", asksageOnly: !!c.offered, mcpServers: [{ name: "docs", url: "http://127.0.0.1:9/mcp", transport: "http", enabled: true }] }));
    writeFileSync(join(root, "steps.json"), JSON.stringify({ agent: c.agent, prompts: c.prompts }));
    const omp = join(root, "omp");
    appendFileSync(omp, `#!/bin/sh\n[ "$1" = --version ] && exit 0\nexec "${process.execPath}" "${join(REPO, "harness", "mcp", "testing", "fake_acp_agent.ts")}" "$@"\n`);
    chmodSync(omp, 0o755);
    // An empty PATH, so the scripted omp is started the same way on every machine.
    const p = Bun.spawn([process.execPath, import.meta.path, c.name], {
      cwd: root, stdin: "ignore", stdout: "ignore", stderr: "pipe",
      env: { PATH: join(root, "bin"), HOME: join(root, "home"), LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_CASE_ROOT: root, FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: join(root, "steps.json"), FAKE_ACP_TRACE: join(root, "trace"), FAKE_ACP_DIR: join(root, "signals") },
    });
    const err = await new Response(p.stderr).text();
    if ((await p.exited) !== 0) throw new Error(`${c.name}: ${err}`);
    return [c.name, { case: c, ts: JSON.parse(readFileSync(join(root, "out.json"), "utf8")) }];
  } finally { rmSync(root, { recursive: true, force: true }); }
};
const results: [string, unknown][] = [];
for (let i = 0; i < CASES.length; i += 6) results.push(...await Promise.all(CASES.slice(i, i + 6).map(one)));
writeFileSync(join(import.meta.dir, "..", "tests", "fixtures", "short_answers.json"), JSON.stringify(Object.fromEntries(results), null, 1) + "\n");
console.log(`${results.length} cases`);
