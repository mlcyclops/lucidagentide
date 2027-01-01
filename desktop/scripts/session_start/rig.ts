// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/session_start/rig.ts - starts the REAL omp through the app's own code (driver.ts) in a temp copy of
// the repo's sources with a temp HOME and a local stand-in for the model. What the model was asked and what is on disk
// afterwards is the evidence. Every start needs a network that ends at this machine to be offline for certain:
// `unshare -rn` on Linux. Used by desktop/session_start_live.test.ts.

import { chmodSync, copyFileSync, cpSync, existsSync, linkSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, sep } from "node:path";
import { script, startModel } from "./model.ts";

const REPO = join(import.meta.dir, "..", "..", "..");
/** A folder with another omp installed (`bun add @oh-my-pi/pi-coding-agent@x` in it). Default: the one the repo pins. */
const OTHER_OMP = process.env.LUCID_TEST_OMP_INSTALL;
const CLI = join("node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
export type Call = [string, Record<string, unknown>];
const ZERO_WIDTH = String.fromCodePoint(0x200b);
/** In calls: the session's folder, and LUCID's folder. */
export const PROJECT = "{project}", LUCID = "{lucid}";

export interface Plan {
  start?: "chat" | "agent lane" | "side completion" | "built agent" | "lucid tui" | "lucid acp" | "lucid rpc";
  steps?: string[];
  /** Path in LUCID's folder to its text there; null: not there. */
  change?: Record<string, string | null>;
  /** The same, made when omp was stopped before the step "idle". */
  idleChange?: Record<string, string | null>;
  container?: boolean;
  checkoutInHome?: boolean;
  /** What the model asks for in each step, after the two writes of `step()`. */
  calls?: Call[];
  /** Files to look at afterwards (`files` below). */
  look?: string[];
  /** Run the engine from this checkout's sources (a control run). */
  from?: string;
}
export interface Outcome {
  /** The steps, from 1, whose prompt reached the model. */ prompts: number[];
  /** The steps whose plain write ran, and whose write with a zero-width space ran, which the security gate blocks. */ ran: number[]; blockedRan: number[];
  /** Per step what the user reads and the time in ms. */ steps: { said: string; ms: number }[];
  /** Files in the session's folder, with their text. */ files: Record<string, string>;
  /** The files of `Plan.look`, by the name given there: the text, "as before", or null when it is not there. */ looked: Record<string, string | null>;
  /** Everything the model was sent. */ asked: string;
  /** What the engine wrote to its own log. */ log: string;
}

export const write = (name: string, content = "a\n"): Call => ["write", { path: `${PROJECT}/${name}`, content, i: "Writing" }];
export const writeBlocked = (name: string): Call => write(name, `a${ZERO_WIDTH}b\n`);
export const sh = (command: string): Call => ["bash", { command, i: "Running" }];
export const wait: Call = ["wait", { i: "Waiting" }];
/** One call that starts a sub-agent; the model answers it from `calls`. */
export const subAgent = (calls: Call[]): Call => ["task", { i: "Delegating", context: "none", tasks: [{ name: "Sub", solutionSpace: "none", task: { calls } }] }];
const real = (v: unknown, at: (text: string) => string): unknown => {
  if (typeof v === "string") return at(v);
  if (Array.isArray(v)) return v.map((x) => real(x, at));
  if (v && typeof v === "object") return "calls" in v ? script(real(v.calls, at) as Call[]) : Object.fromEntries(Object.entries(v).map(([k, x]) => [k, real(x, at)]));
  return v;
};

let root = "", seq = 0;
export function openRig(): void { root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-start-"))); }
export function closeRig(): void { rmSync(root, { recursive: true, force: true }); }

/** The sources an installed app has under resources/repo, with the installed packages linked. */
function copyRepo(from: string, to: string): void {
  const skip = ["node_modules", "__pycache__", ".venv", "release", "dist", "runtimes", "scripts"];
  const keep = (p: string): boolean => !p.slice(from.length + 1).split(sep).some((s) => skip.includes(s)) && !/\.(mp4|webp|png|zip|woff2|bundle\.js)$/.test(p);
  for (const d of ["desktop", "harness", "tools", "scanner-sidecar", "skills", "package.json", "tsconfig.json"]) {
    if (existsSync(join(from, d))) cpSync(join(from, d), join(to, d), { recursive: true, filter: keep });
  }
  for (const d of ["node_modules", join("desktop", "node_modules")]) if (existsSync(join(REPO, d))) symlinkSync(realpathSync(join(REPO, d)), join(to, d));
  const driver = join("desktop", "scripts", "session_start");
  cpSync(join(REPO, driver), join(to, driver), { recursive: true }); // a control run of older sources
}

/** One start of LUCID with a folder, a home and a model server of its own, so runs can go side by side. */
export async function run(plan: Plan = {}): Promise<Outcome> {
  const model = startModel();
  try { return await runWith(model, plan); } finally { await model.stop(); }
}

async function runWith(model: ReturnType<typeof startModel>, plan: Plan): Promise<Outcome> {
  const dir = join(root, String(++seq));
  const home = join(dir, "home"), ws = join(dir, "ws"), bin = join(dir, "bin"), own = join(home, ".bun", "bin");
  const repo = plan.checkoutInHome ? join(home, "lucid") : join(dir, "lucid");
  for (const d of [home, ws, bin, own, repo, join(home, "data")]) mkdirSync(d, { recursive: true });
  copyRepo(realpathSync(plan.from ?? REPO), repo);
  for (const [file, text] of Object.entries(plan.change ?? {})) if (text === null) rmSync(join(repo, file)); else writeFileSync(join(repo, file), text);
  const put = (p: string, text: string): void => { mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, text); };
  put(join(home, ".omp", "agent", "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
  put(join(home, ".omp", "agent", "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  task: fake/fake-1\n");
  put(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws }));
  // bun and omp as a user has them, in the home folder, which the container shows.
  try { linkSync(process.execPath, join(own, "bun")); } catch { copyFileSync(process.execPath, join(own, "bun")); }
  chmodSync(join(own, "bun"), 0o755);
  if (OTHER_OMP) {
    const to = join(home, ".bun", "omp");
    if (Bun.spawnSync(["cp", "-al", OTHER_OMP, to]).exitCode !== 0) cpSync(OTHER_OMP, to, { recursive: true });
    symlinkSync(join(to, CLI), join(own, "omp"));
  }
  // A PATH of its own: the programs a session needs, and bwrap only for a run in the container.
  for (const p of ["bash", "sh", "git", "python3", "cat", "tr", "grep", "env", "true", "ls", "touch", ...(plan.container ? ["bwrap"] : [])]) { const program = Bun.which(p); if (program) symlinkSync(program, join(bin, p)); }

  const steps = plan.steps ?? ["new"];
  const at = (t: string): string => t.replaceAll(PROJECT, ws).replaceAll(LUCID, repo);
  const prompts = steps.map((_, i) => `STEP-${i + 1} ${script(real([write(`plain${i + 1}`), writeBlocked(`blocked${i + 1}`), ...(plan.calls ?? [])], at) as Call[])}`);
  const text = (f: string): string | null => (existsSync(at(f)) ? readFileSync(at(f), "utf8") : null);
  const before = (plan.look ?? []).map(text);
  const env: Record<string, string> = {
    PATH: `${own}:${bin}`, HOME: home, USERPROFILE: home, TMPDIR: dir, TERM: "dumb", LUCID_OMP_BIN: OTHER_OMP ? join(own, "omp") : join(repo, "node_modules", ".bin", "omp"),
    ...(process.env.LUCID_TEST_ON_DEMAND ? { LUCID_TEST_ON_DEMAND: process.env.LUCID_TEST_ON_DEMAND } : {}),
    LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"), LUCID_DATA_ROOT: join(home, "data"), LUCID_WORKSPACE: ws, SCANNER_PYTHON: Bun.which("python3") ?? "",
  };
  const start = plan.start ?? "chat";
  const spawn = (args: string[], cwd: string, stdin: "ignore" | "pipe" = "ignore") => Bun.spawn([join(own, "bun"), ...args], { cwd, env, stdin, stdout: "pipe", stderr: "pipe" });
  let result: { steps: Outcome["steps"] }, log: string;
  const launcher = join(repo, "harness", "launcher", "lucid_acp.ts");
  const began = performance.now();
  if (start === "lucid acp" || start === "lucid rpc") {
    log = await speak(spawn([launcher, ...(start === "lucid acp" ? ["acp"] : ["--mode", "rpc"])], ws, "pipe"), start, ws, prompts[0]!);
    result = { steps: [{ said: log, ms: Math.round(performance.now() - began) }] };
  } else {
    const p = start === "lucid tui" ? spawn([launcher, "tui", "-p", "--model", "fake/fake-1", prompts[0]!], ws)
      : spawn([join(repo, "desktop", "scripts", "session_start", "driver.ts"), JSON.stringify({ start, steps, prompts, ws, idleChange: plan.idleChange })], repo);
    const timer = setTimeout(() => p.kill(9), 170_000);
    const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
    clearTimeout(timer);
    log = err;
    const line = /^RESULT (.*)$/m.exec(out);
    if (start !== "lucid tui" && !line) throw new Error(`the driver ended without a result:\n${out}\n${err}`);
    result = line ? JSON.parse(line[1]!) as typeof result : { steps: [{ said: `${out}\n${err}`, ms: Math.round(performance.now() - began) }] };
  }
  const asked = model.asked.join("\n");
  const names = readdirSync(ws, { withFileTypes: true }).filter((f) => f.isFile()).map((f) => f.name);
  const having = (what: string): number[] => steps.map((_, i) => i + 1).filter((n) => names.includes(`${what}${n}`));
  const outcome: Outcome = {
    prompts: steps.map((_, i) => i + 1).filter((n) => asked.includes(`STEP-${n} `)), ran: having("plain"), blockedRan: having("blocked"), ...result,
    files: Object.fromEntries(names.map((n) => [n, readFileSync(join(ws, n), "utf8")])), asked, log,
    looked: Object.fromEntries((plan.look ?? []).map((f, i) => { const now = text(f); return [f, now !== null && now === before[i] ? "as before" : now]; })),
  };
  rmSync(dir, { recursive: true, force: true }); // a temp HOME of omp is large
  return outcome;
}

/** Speak to `lucid acp` / `lucid rpc` over stdio the way an IDE or the browser panel does. */
async function speak(p: Bun.Subprocess<"pipe", "pipe", "pipe">, how: "lucid acp" | "lucid rpc", ws: string, prompt: string): Promise<string> {
  const lines: string[] = [];
  const waits: { test: (m: Record<string, any>) => boolean; done: (m: Record<string, any> | null) => void }[] = [];
  const send = (o: object): void => { try { p.stdin.write(`${JSON.stringify(o)}\n`); p.stdin.flush(); } catch { /* it ended */ } };
  const err = new Response(p.stderr).text();
  let ended = false;
  const reading = (async () => {
    let buf = "";
    const dec = new TextDecoder();
    for await (const chunk of p.stdout) {
      buf += dec.decode(chunk, { stream: true });
      for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
        const line = buf.slice(0, i); buf = buf.slice(i + 1);
        let m: Record<string, any>;
        try { m = JSON.parse(line); } catch { lines.push(line); continue; }
        if (m.error || m.success === false) lines.push(line);
        if (m.method === "session/request_permission") send({ jsonrpc: "2.0", id: m.id, result: { outcome: { outcome: "selected", optionId: m.params.options.find((o: { kind: string }) => /allow/.test(o.kind))?.optionId } } });
        for (const w of [...waits]) if (w.test(m)) { waits.splice(waits.indexOf(w), 1); w.done(m); }
      }
    }
    ended = true;
    for (const w of waits) w.done(null);
  })();
  const until = (t: (m: Record<string, any>) => boolean): Promise<Record<string, any> | null> => ended ? Promise.resolve(null)
    : Promise.race([new Promise<Record<string, any> | null>((done) => { waits.push({ test: t, done }); }), Bun.sleep(150_000).then(() => null)]);
  if (how === "lucid acp") {
    const call = (id: number, method: string, params: object) => { const r = until((m) => m.id === id && !m.method); send({ jsonrpc: "2.0", id, method, params }); return r; };
    await call(1, "initialize", { protocolVersion: 1, clientCapabilities: { elicitation: { form: {} } } });
    const s = await call(2, "session/new", { cwd: ws, mcpServers: [] });
    if (s?.result?.sessionId) await call(3, "session/prompt", { sessionId: s.result.sessionId, prompt: [{ type: "text", text: prompt }] });
  } else {
    const end = until((m) => m.type === "agent_end" || (m.type === "response" && m.success === false));
    send({ id: "1", type: "prompt", message: prompt });
    await end;
  }
  try { p.stdin.end(); } catch { /* it ended */ }
  await Promise.race([p.exited, Bun.sleep(10_000)]); // omp ends when its input does
  p.kill();
  await Promise.race([reading, Bun.sleep(2_000)]);
  return `${lines.join("\n")}\n${await Promise.race([err, Bun.sleep(2_000).then(() => "")])}`;
}
