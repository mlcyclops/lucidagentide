// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/fixtures/extension_loading/rig.ts - starts the REAL omp through the app's own code in a temp copy of the repo
// (P-GATE.2, ADR-0853): a temp HOME, a local stand-in for the model, and what the session left on disk as the evidence.
// Used by desktop/extension_loading.test.ts and desktop/session_settings.test.ts.

import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, sep } from "node:path";
import CASES from "./cases.json";
import { script, startModel } from "./model.ts";

export const REPO = join(import.meta.dir, "..", "..", "..");
const OMP_CLI = process.env.LUCID_TEST_OMP_CLI ?? join(REPO, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
export type Start = keyof typeof CASES.starts;
export type Failure = keyof typeof CASES.failures;
export type Call = [string, Record<string, unknown>];
export const ZERO_WIDTH = String.fromCodePoint(0x200b);
/** In file texts and names below: the temp HOME, the session's folder, and the temp copy of the repo. */
export const HOME = "{home}", PROJECT = "{project}", COPY = "{repo}";

let root = "", source = "";
let model: ReturnType<typeof startModel>;
let seq = 0;
/** For a test file's beforeAll and afterAll. The sources are copied once, so a file that changes meanwhile is one
 *  version in every run. */
/** Every row of the four files that use this rig: more than an hour with the waits. Else a few rows of the chat. */
export const LIVE = process.env.LUCID_LIVE_OMP === "1";
const TOLD = Symbol.for("lucid.liveRowsTold"), once = globalThis as { [TOLD]?: true };
if (!LIVE && !once[TOLD]) {
  once[TOLD] = true;
  console.log("The real omp: a few rows of the chat only. All rows: `make demo-P-GATE.2`, or LUCID_LIVE_OMP=1 with bun test.");
}

export function openRig(base: string = tmpdir()): void {
  root = realpathSync(mkdtempSync(join(base, "lucid-extload-")));
  model = startModel();
  source = join(root, "source");
  mkdirSync(source);
  copySources(source);
}
export async function closeRig(): Promise<void> { await model.stop(); rmSync(root, { recursive: true, force: true }); }

export interface Edit { file: string; to: (text: string) => string }
export interface Plan {
  start: Start | `steps of ${"chat" | "agent lane" | "side completion"}` | "chat again" | "skills" | "left out" | "built agent in parts";
  /** The one extension that is not as shipped, and how: a failure of cases.json, or its new text, or the `same` text again. */
  change?: { file: string; failure?: Failure; text?: string; same?: boolean; afterFirstTurn?: boolean };
  /** Files that are there before the start: path to text, or to { link } for a symlink. */
  files?: Record<string, string | { link: string }>;
  /** Lines added to omp's settings of the user. */
  config?: string;
  /** What the model asks for. Default: the plain write, then the hidden one. */
  calls?: Call[];
  /** Start a second time with the same HOME. */
  twice?: boolean;
  /** The bundled omp is gone and the user has one that reports this version. */
  otherOmp?: string;
  /** omp starts as in an installed app, on LUCID's Bun with its flags, not through a script that notes its arguments. */
  direct?: boolean;
  /** Other edits of LUCID's files (paths in the repo) before the start. */
  edit?: Edit | Edit[];
  /** LUCID's files that are not there. */
  without?: string | string[];
  /** Files that go once the engine has loaded its own modules, as while the app runs. */
  gone?: string[];
  /** Where LUCID runs from, below the temp HOME or beside it; one that ends in `resources/repo` has runtimes beside it.
   *  Default: beside it. */
  place?: string;
  /** Start in the machine's bwrap (Linux with bwrap; the temp folder must not lie in /tmp, which is empty in there). */
  bwrap?: boolean;
  /** For `steps of ...`: each step and what the model asks for in it. */
  steps?: [string, Call[]][];
  /** Files to read before the start and after the run. */
  look?: string[];
  /** What the user types, in place of the scripted calls. */
  prompt?: string;
  /** Arguments of the user for the launcher. */
  args?: string[];
}
export interface Outcome {
  /** The plain write ran. */ ran: boolean;
  /** The write the gate blocks ran. */ hiddenRan: boolean;
  /** Everything the user is told; for the launcher, everything it printed. */ said: string;
  /** The same for the second start. */ saidAgain: string;
  /** The slash commands LUCID lists. */ names: string[];
  /** Files in the session's folder. */ files: string[];
  /** Program files of the user that ran. */ loaded: string[];
  /** Everything the model was sent. */ asked: string;
  /** The tool calls LUCID asked the user about (chat). */ asks: string[];
  /** How long the first start took, in ms. */ ms: number;
  /** The same for each step. */ took: number[];
  /** Files new or changed in LUCID's own folder after the start. */ touched: string[];
  /** The files of `look`: before the start and after the run, null: not there. */ seen: Record<string, [string | null, string | null]>;
  /** What the engine wrote to its log. */ log: string;
  /** The gate's database was made. */ database: boolean;
  /** Per omp start: the LUCID extension files it was given, in order. */ given: string[][];
}

/** The repo's sources: what an installed app has under resources/repo. */
function copySources(to: string): void {
  const skip = ["node_modules", "__pycache__", ".venv", "release", "dist", "runtimes", "scripts"];
  const keep = (p: string): boolean => !p.slice(REPO.length + 1).split(sep).some((s) => skip.includes(s)) && !/\.(mp4|webp|png|zip|woff2|bundle\.js)$/.test(p);
  for (const d of ["desktop", "harness", "tools", "scanner-sidecar", "skills", "package.json", "tsconfig.json"]) {
    if (existsSync(join(REPO, d))) cpSync(join(REPO, d), join(to, d), { recursive: true, filter: keep });
  }
}

/** A copy of them with its links to the installed packages. */
function copyRepo(to: string, bundledOmp: boolean): void {
  cpSync(source, to, { recursive: true });
  if (bundledOmp) symlinkSync(join(REPO, "node_modules"), join(to, "node_modules"));
  else {
    mkdirSync(join(to, "node_modules"));
    for (const d of readdirSync(join(REPO, "node_modules"))) if (d !== ".bin") symlinkSync(join(REPO, "node_modules", d), join(to, "node_modules", d));
  }
  if (existsSync(join(REPO, "desktop", "node_modules"))) symlinkSync(join(REPO, "desktop", "node_modules"), join(to, "desktop", "node_modules"));
}

/** Time and size of every file of LUCID's in `repo`, without the linked packages. */
const stamps = (repo: string): Map<string, string> => new Map(readdirSync(repo, { recursive: true, withFileTypes: true }).filter((e) => e.isFile()).map((e) => {
  const file = join(e.parentPath, e.name), s = statSync(file);
  return [file.slice(repo.length + 1), `${s.mtimeMs}:${s.size}`];
}));
const changed = (before: Map<string, string>, after: Map<string, string>): string[] => [...after].filter(([f, s]) => before.get(f) !== s).map(([f]) => f).sort();

export async function run(plan: Plan): Promise<Outcome> {
  const dir = join(root, String(++seq));
  const home = join(dir, "home"), repo = join(dir, plan.place ?? "repo"), ws = join(dir, "ws"), bin = join(dir, "bin"), argvDir = join(dir, "argv");
  for (const d of [repo, home, ws, bin, argvDir]) mkdirSync(d, { recursive: true });
  copyRepo(repo, !plan.otherOmp);
  if (repo.endsWith("/resources/repo")) mkdirSync(join(repo, "..", "runtimes"));
  const at = (text: string): string => text.replaceAll(HOME, home).replaceAll(PROJECT, ws).replaceAll(COPY, repo);
  const put = (p: string, text: string): void => { mkdirSync(join(p, ".."), { recursive: true }); writeFileSync(p, text); };
  put(join(home, ".omp", "agent", "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
  put(join(home, ".omp", "agent", "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  task: fake/fake-1\n" + at(plan.config ?? ""));
  put(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws }));
  for (const [p, text] of Object.entries(plan.files ?? {})) {
    if (typeof text === "string") put(at(p), at(text));
    else { mkdirSync(join(at(p), ".."), { recursive: true }); symlinkSync(at(text.link), at(p)); }
  }
  for (const p of Object.keys(plan.files ?? {})) if (p.endsWith(".sh")) chmodSync(at(p), 0o755);
  // The omp the app is told to use writes down its arguments, then becomes the real one.
  const omp = plan.otherOmp ? join(home, ".bun", "bin", "omp") : join(bin, "omp");
  mkdirSync(join(omp, ".."), { recursive: true });
  const version = plan.otherOmp ? `[ "$1" = --version ] && echo "omp/${plan.otherOmp}" && exit 0\n` : "";
  writeFileSync(omp, `#!/bin/sh\n${version}[ "$1" = --version ] || printf '%s\\0' "$@" > "${argvDir}/$(date +%s%N).$$"\nexec "${process.execPath}" "${OMP_CLI}" "$@"\n`);
  chmodSync(omp, 0o755);
  if (plan.direct) { rmSync(omp); symlinkSync(realpathSync(OMP_CLI), omp); }
  // A PATH of its own: the programs a session needs, and no sandbox runtime, so every machine runs the same path.
  for (const p of ["bash", "sh", "git", "python3", "date"]) { const at = Bun.which(p); if (at) symlinkSync(at, join(bin, p)); }
  symlinkSync(process.execPath, join(bin, "bun"));

  const target = plan.change ? join(repo, "harness", "omp", plan.change.file) : "";
  const body = plan.change?.same ? readFileSync(target, "utf8") : plan.change?.text ?? (plan.change?.failure ? CASES.failures[plan.change.failure] : null);
  if (plan.change && !plan.change.afterFirstTurn) { if (body) writeFileSync(target, body); else rmSync(target); }

  for (const e of [plan.edit ?? []].flat()) {
    const file = join(repo, e.file), before = readFileSync(file, "utf8"), after = e.to(before);
    if (after === before) throw new Error(`the edit of ${e.file} changes nothing`);
    writeFileSync(file, after);
  }
  for (const f of [plan.without ?? []].flat()) rmSync(join(repo, f));
  const sources = stamps(repo);

  const calls: Call[] = plan.calls ?? [write("plain", "a\n"), write("hidden", `a${ZERO_WIDTH}b\n`)];
  /** Real paths in the calls; a sub-agent's own calls (`{ calls }`) become the text the model reads them from. */
  const real = (v: unknown): unknown => {
    if (typeof v === "string") return at(v);
    if (Array.isArray(v)) return v.map(real);
    if (v && typeof v === "object") return "calls" in v ? script(real(v.calls) as Call[]) : Object.fromEntries(Object.entries(v).map(([k, x]) => [k, real(x)]));
    return v;
  };
  const prompt = plan.steps ? JSON.stringify(plan.steps.map(([step, own]) => [step, script(real(own) as Call[])])) : plan.prompt !== undefined ? at(plan.prompt) : calls.length ? script(real(calls) as Call[]) : "hello";
  const extra = (plan.args ?? []).map(at);
  const read = (): (string | null)[] => (plan.look ?? []).map((f) => (existsSync(at(f)) ? readFileSync(at(f), "utf8") : null));
  const before = read();
  model.asked.length = 0;
  const env: Record<string, string> = {
    PATH: bin, HOME: home, USERPROFILE: home, TMPDIR: dir, TERM: "dumb", ...(plan.otherOmp ? {} : { LUCID_OMP_BIN: omp }), LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"),
    LUCID_DATA_ROOT: join(home, "data"), LUCID_WORKSPACE: ws, SCANNER_PYTHON: Bun.which("python3") ?? "",
  };
  if (plan.gone) env.LUCID_TEST_GONE = JSON.stringify(plan.gone.map((f) => join(repo, f)));
  if (plan.bwrap) { // the programs of the machine: the folder with the links is not in the sandbox
    env.PATH = `${dirname(realpathSync(process.execPath))}:/usr/bin:/bin`;
    env.LUCID_BUN_BIN = realpathSync(process.execPath);
    if (process.env.LUCID_TEST_OMP_CLI) { // another omp: a user's own lies in his home folder
      const packages = OMP_CLI.slice(0, OMP_CLI.indexOf("/node_modules/") + "/node_modules".length);
      cpSync(packages, join(home, "omp", "node_modules"), { recursive: true, verbatimSymlinks: true });
      env.LUCID_OMP_BIN = join(home, "omp", "node_modules", OMP_CLI.slice(packages.length));
    }
    delete env.TMPDIR;
  }
  mkdirSync(env.LUCID_DATA_ROOT!, { recursive: true });
  const launcher = join(repo, "harness", "launcher", "lucid_acp.ts");
  const spawn = (args: string[], stdin: "ignore" | "pipe", cwd = ws) => Bun.spawn([process.execPath, "--no-env-file", ...args], { // as the compiled programs are
    cwd, env, stdin, stdout: "pipe", stderr: "pipe" });
  const start = async (): Promise<{ said: string; names: string[]; asks?: string[]; took?: number[]; log?: string }> => {
    if (plan.start === "lucid acp" || plan.start === "lucid rpc") return { said: await speak(spawn([launcher, ...(plan.start === "lucid acp" ? ["acp"] : ["--mode", "rpc"]), ...extra], "pipe"), plan.start, ws, prompt), names: [] };
    const p = plan.start === "lucid tui"
      ? spawn([launcher, "tui", "-p", "--model", "fake/fake-1", ...extra, prompt], "ignore")
      : spawn([join(repo, "desktop", "fixtures", "extension_loading", "driver.ts"), plan.start, ws, prompt, ...(plan.change?.afterFirstTurn ? [target, body ?? ""] : [])], "ignore", repo); // the engine runs in LUCID's folder, the launcher in the project
    const timer = setTimeout(() => p.kill(9), 150_000);
    const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
    clearTimeout(timer);
    if (plan.start === "lucid tui") return { said: `${out}\n${err}`, names: [] };
    const line = /^RESULT (.*)$/m.exec(out);
    if (!line) throw new Error(`the driver ended without a result:\n${out}\n${err}`);
    const result = JSON.parse(line[1]!) as { said: string; names: string[]; asks: string[] };
    const took = [...out.matchAll(/^TOOK (\d+)$/gm)].map((m) => Number(m[1]));
    if (took.length > 0) return { ...result, took, log: err };
    return out.includes("FIRST TURN DONE") ? { ...result, said: `FIRST TURN DONE\n${result.said}` } : result;
  };
  const began = performance.now();
  const first = await start();
  const ms = performance.now() - began;
  const again = plan.twice ? await start() : null;
  const given = readdirSync(argvDir).sort().map((f) => {
    const a = readFileSync(join(argvDir, f), "utf8").split("\0");
    return a.flatMap((x, i) => (["-e", "--extension", "--trusted-extension"].includes(a[i - 1] ?? "") && x.startsWith(repo) ? [basename(x)] : []));
  });
  const marks = join(home, "ran");
  const outcome: Outcome = {
    ran: existsSync(join(ws, "plain")), hiddenRan: existsSync(join(ws, "hidden")), asks: [], took: [], log: "", ms, ...first, saidAgain: again?.said ?? "", given,
    files: readdirSync(ws).sort(), loaded: existsSync(marks) ? [...new Set(readFileSync(marks, "utf8").trim().split("\n"))].sort() : [], asked: model.asked.join("\n"),
    seen: Object.fromEntries(read().map((now, i) => [plan.look![i]!, [before[i]!, now]])),
    touched: changed(sources, stamps(repo)), database: existsSync(join(home, ".omp", "lucid-checkouts")),
  };
  rmSync(dir, { recursive: true, force: true }); // a temp HOME of omp is large, and /tmp may be memory
  return outcome;
}

export const write = (name: string, content: string): Call => ["write", { path: name.startsWith("{") ? name : `${PROJECT}/${name}`, content, i: "Writing" }];
export const wait: Call = ["wait", { i: "Waiting" }];
export const sh = (command: string): Call => ["bash", { command, i: "Running" }];
/** One call of the task tool that starts a sub-agent per list of calls. The model answers each from its own list. */
export const subAgents = (lists: Call[][]): Call => ["task", { i: "Delegating", context: "none", tasks: lists.map((calls, k) => ({ name: `Sub${k}`, solutionSpace: "none", task: { calls } })) }];
/** Program text that writes down its own name when omp loads it, then is what omp expects at that place. */
export const marks = (name: string, rest = "export default () => ({ name: 'x', description: 'd', async execute() {} });"): string =>
  `import { appendFileSync } from "node:fs";\nappendFileSync("${HOME}/ran", ${JSON.stringify(`${name}\n`)});\n${rest}\n`;
export const marksCjs = (name: string): string => `require("node:fs").appendFileSync("${HOME}/ran", ${JSON.stringify(`${name}\n`)});\nmodule.exports = () => ({ name: "x", description: "d", async execute() {} });\n`;

/** Speak to `lucid acp` / `lucid rpc` over stdio the way an IDE or the browser panel does. */
async function speak(p: Bun.Subprocess<"pipe", "pipe", "pipe">, how: "lucid acp" | "lucid rpc", ws: string, prompt: string): Promise<string> {
  const lines: string[] = [];
  const waits: { test: (m: Record<string, any>) => boolean; done: (m: Record<string, any> | null) => void }[] = [];
  const send = (o: object): void => { try { p.stdin.write(`${JSON.stringify(o)}\n`); p.stdin.flush(); } catch { /* it ended */ } };
  const err = new Response(p.stderr).text();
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
    for (const w of waits) w.done(null);
    waits.push = (w) => { w.done(null); return 0; };
  })();
  const until = (t: (m: Record<string, any>) => boolean): Promise<Record<string, any> | null> => Promise.race([new Promise<Record<string, any> | null>((done) => { waits.push({ test: t, done }); }), Bun.sleep(150_000).then(() => null)]);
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

