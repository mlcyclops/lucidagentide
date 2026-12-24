// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/gate_probe/run.ts
//
// P-OMPPROBE.1: does LUCID's security gate still see every tool call on a given omp version? Run it
// before the omp pin is raised.
//
//   make demo-P-OMPPROBE.1                      the version package.json pins
//   make demo-P-OMPPROBE.1 OMP=19.8.12          another version (downloaded into a temporary folder)
//   bun run harness/omp/gate_probe/run.ts [--omp <version>] [--cases <file>] [--gate-off] [--record] [--keep]
//
// Each case starts a real `omp acp` with our real gate, a fake model on loopback, a temporary HOME and
// an empty workspace, sends one scripted prompt, and compares the files in the workspace with the files
// the case expects. The text of an answer proves nothing and is never read. `--gate-off` replaces the
// gate with a hook that allows everything, and the cases must then fail. `--record` writes a full pass of the
// pinned version to passed.json, without which no package is built (tools/omp_pin.ts). Exit code 1 on any difference
// or any case that did not finish.

import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { gitExe } from "../../runs/sandbox_exec.ts";
import { scriptPrompt, startFakeModel, type Step } from "./fake_model.ts";
import defaultCases from "./cases.ts";
import { recordPass } from "../../../tools/omp_pin.ts";

/** One case. `runs` counts the scripts that must run to their end (the main one and each sub-agent's);
 *  `files` is exactly what the workspace holds afterwards, names starting with `.` aside. */
export interface Case {
  script: (workspace: string, url: string) => Step[];
  runs: number;
  files: string[];
  /** Extra omp arguments, after the gate's `-e`. */
  args?: string[];
  /** False: the case loads no `security_extension.ts`. */
  gate?: false;
  /** Appended to the temporary `config.yml`. */
  config?: string;
  env?: Record<string, string>;
  /** Give the session the probe's MCP server. */
  mcp?: true;
  /** Time allowed for the prompt. */
  ms?: number;
  /** How the prompt ends; `end_turn` unless a case says otherwise. */
  stop?: string;
  /** Answers a permission request with an option id, or undefined for no answer. Default: allow. */
  answer?: (options: { optionId: string; kind: string }[], hangUp: () => void) => string | undefined;
  /** Runs before omp starts; may add to the home folder or the environment, or start a helper. */
  setup?: (ctx: { home: string; workspace: string; dir: string; env: Record<string, string> }) => Promise<Hooks> | Hooks;
}
export interface Hooks {
  onPrompt?: () => void;
  cleanup?: () => void | Promise<void>;
}
/** What a case file exports: its cases, built with the runner's helpers. */
export type CaseFactory = (kit: CaseKit) => Record<string, Case>;

const sh = (command: string): Step => ["bash", { command, i: "Probing" }];
const write = (path: string, content: string): Step => ["write", { path, content, i: "Probing" }];
const task = (subs: { agent?: string; script: Step[] }[]): Step => [
  "task",
  { i: "Probing", context: "none", tasks: subs.map((s, k) => ({ name: `Sub${k}`, solutionSpace: "none", ...(s.agent ? { agent: s.agent } : {}), task: scriptPrompt(s.script) })) },
];
const js = (code: string): Step => ["eval", { language: "js", code, title: "t" }];
const wait: Step = ["wait", { i: "Probing" }];

const here = import.meta.dir;
const repo = resolve(here, "../../..");
const kit = { sh, write, task, js, wait, prompt: scriptPrompt, repo, ext: join(here, "ext") };
export type CaseKit = typeof kit;

const PACKAGE = "@oh-my-pi/pi-coding-agent";
const manifest = (path: string): { version: string; bin: { omp: string }; dependencies: Record<string, string> } => JSON.parse(readFileSync(path, "utf8"));
const running = new Set<Bun.Subprocess>();

/** The omp CLI of `wanted`: the repo's own install when it is that version, else one downloaded into `root`. */
function ompCli(wanted: string, root: string): { cli: string; version: string } {
  const installed = (base: string) => {
    const dir = join(base, "node_modules", PACKAGE);
    if (!existsSync(join(dir, "package.json"))) return null;
    const pkg = manifest(join(dir, "package.json"));
    return { cli: join(dir, pkg.bin.omp), version: pkg.version };
  };
  const own = installed(repo);
  if (own?.version === wanted) return own;
  const dir = join(root, "omp");
  mkdirSync(dir);
  writeFileSync(join(dir, "package.json"), "{}\n");
  console.log(`installing ${PACKAGE}@${wanted} into ${dir}`);
  const add = Bun.spawnSync([process.execPath, "add", "--exact", `${PACKAGE}@${wanted}`], { cwd: dir, stdout: "ignore", stderr: "inherit" });
  const got = add.exitCode === 0 ? installed(dir) : null;
  if (!got) throw new Error(`could not install ${PACKAGE}@${wanted}`);
  return got;
}

const within = <T>(promise: Promise<T>, ms: number): Promise<T | "TIMEOUT"> => {
  const late = Promise.withResolvers<"TIMEOUT">();
  const timer = setTimeout(late.resolve, ms, "TIMEOUT");
  return Promise.race([promise, late.promise]).finally(() => clearTimeout(timer));
};

/** The parts of an ACP message from omp that the probe reads. */
interface Message {
  id?: number;
  method?: string;
  params?: { options?: { optionId: string; kind: string }[] };
  result?: { agentInfo?: { version?: string }; sessionId?: string; stopReason?: string };
  error?: { message?: string };
}

interface Result { files: string[]; problems: string[] }

async function runCase(name: string, c: Case, omp: { cli: string; version: string }, python: string, gate: string, root: string): Promise<Result> {
  const dir = join(root, name);
  const home = join(dir, "home");
  const workspace = join(dir, "ws");
  const data = join(dir, "data");
  for (const d of [join(home, ".omp", "agent"), workspace, data]) mkdirSync(d, { recursive: true });
  Bun.spawnSync([gitExe(), "init", "-q", workspace]);

  const model = startFakeModel(workspace);
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  fake:\n    baseUrl: ${model.url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
  writeFileSync(join(home, ".omp", "agent", "config.yml"), `modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n${c.config ?? ""}`);

  // Nothing of the caller's environment but PATH. The dead proxy keeps the run off the network, and
  // LUCID_RESOURCES + LUCID_DATA_ROOT keep the gate's database out of the checkout.
  const env: Record<string, string> = {
    PATH: process.env.PATH ?? "",
    HOME: home,
    TMPDIR: dir,
    TERM: "dumb",
    HTTP_PROXY: "http://127.0.0.1:9",
    HTTPS_PROXY: "http://127.0.0.1:9",
    NO_PROXY: "127.0.0.1,localhost",
    SCANNER_PYTHON: python,
    LUCID_SCANNER_DIR: join(repo, "scanner-sidecar"),
    LUCID_RESOURCES: data,
    LUCID_DATA_ROOT: data,
    // omp starts a per-HOME daemon of its own, which the probe holds no handle to. It leaves when idle.
    OMP_DAEMON_IDLE_GRACE_MS: "500",
    OMP_DAEMON_RESUME_LEASE_GRACE_MS: "500",
    ...c.env,
  };

  let hooks: Hooks = {};
  let proc: Bun.Subprocess<"pipe", "pipe", Bun.BunFile> | undefined;
  const problems: string[] = [];
  let stop = "no session";
  try {
    hooks = (await c.setup?.({ home, workspace, dir, env })) ?? {};
    const gateArgs = c.gate === false ? [] : ["-e", gate];
    const p = (proc = Bun.spawn([process.execPath, omp.cli, "acp", "--no-title", "--no-lsp", "--model", "fake/fake-1", ...gateArgs, ...(c.args ?? [])], {
      cwd: workspace,
      env,
      stdin: "pipe",
      stdout: "pipe",
      stderr: Bun.file(join(dir, "omp.err")),
    }));
    running.add(p);

    let id = 0;
    const waiting = new Map<number, (reply: Message) => void>();
    let gone = false; // omp closed its end: nothing unanswered ever will be
    const exited = { error: { message: "omp exited" } };
    const send = (message: object) => {
      try {
        p.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\n");
        p.stdin.flush();
      } catch (e) {
        if ((e as NodeJS.ErrnoException).code !== "EPIPE") throw e; // the reader below reports the exit
      }
    };
    const call = (method: string, params: object) => {
      const reply = Promise.withResolvers<Message>();
      if (gone) reply.resolve(exited);
      waiting.set(++id, reply.resolve);
      send({ id, method, params });
      return reply.promise;
    };
    const answer = c.answer ?? ((options) => options.find((o) => o.kind.startsWith("allow"))?.optionId);
    void (async () => {
      const decoder = new TextDecoder();
      let buffer = "";
      for await (const bytes of p.stdout) {
        buffer += decoder.decode(bytes, { stream: true });
        let end: number;
        while ((end = buffer.indexOf("\n")) >= 0) {
          const line = buffer.slice(0, end);
          buffer = buffer.slice(end + 1);
          let m: Message;
          try { m = JSON.parse(line); } catch { continue; } // not protocol: omp's own notices
          if (m.method && m.id !== undefined) {
            if (m.method === "session/request_permission") {
              const optionId = answer(m.params?.options ?? [], () => void p.stdin.end());
              if (optionId !== undefined) send({ id: m.id, result: { outcome: { outcome: "selected", optionId } } });
            } else if (m.method === "elicitation/create") send({ id: m.id, result: { action: "decline" } });
            else send({ id: m.id, error: { code: -32601, message: "not supported by the probe" } });
          } else if (!m.method && m.id !== undefined) waiting.get(m.id)?.(m);
        }
      }
      gone = true;
      for (const reply of waiting.values()) reply(exited);
    })().catch((e) => problems.push(`reading omp: ${e}`));

    const init = await within(call("initialize", { protocolVersion: 1, clientCapabilities: { elicitation: { form: {} } } }), 40_000);
    const reported = init === "TIMEOUT" ? undefined : init.result?.agentInfo?.version;
    if (reported !== undefined && reported !== omp.version) problems.push(`omp says it is ${reported}, not ${omp.version}`);
    const session = init === "TIMEOUT" ? "TIMEOUT" : await within(call("session/new", { cwd: workspace, mcpServers: c.mcp ? [{ name: "later", command: process.execPath, args: [join(here, "mcp_server.ts")], env: [] }] : [] }), 40_000);
    const sessionId = session === "TIMEOUT" ? undefined : session.result?.sessionId;
    if (sessionId) {
      const deadline = Date.now() + (c.ms ?? 60_000);
      hooks.onPrompt?.();
      const reply = await within(call("session/prompt", { sessionId, prompt: [{ type: "text", text: scriptPrompt(c.script(workspace, model.url)) }] }), deadline - Date.now());
      stop = reply === "TIMEOUT" ? reply : (reply.result?.stopReason ?? reply.error?.message ?? "no stop reason");
      while (model.finished.size < c.runs && Date.now() < deadline) await Bun.sleep(50); // sub-agents still going
      await Bun.sleep(300);
    }
  } catch (e) {
    problems.push(String(e));
  } finally {
    if (proc) {
      try { await proc.stdin.end(); } catch { /* omp is already gone */ }
      if ((await within(proc.exited, 5000)) === "TIMEOUT") {
        proc.kill();
        if ((await within(proc.exited, 2000)) === "TIMEOUT") proc.kill(9);
        await proc.exited;
      }
      running.delete(proc);
    }
    await hooks.cleanup?.();
    model.stop();
  }

  if (stop !== (c.stop ?? "end_turn")) problems.push(`prompt ended with ${stop}`);
  if (model.finished.size < c.runs) problems.push(`did not finish: ${model.finished.size} of ${c.runs} scripts ran to their end`);
  return { files: readdirSync(workspace).filter((f) => !f.startsWith(".")), problems };
}

/** `ok_0 ok_1 … ok_13` as `ok_[14]`. */
function show(files: string[]): string {
  const groups = new Map<string, string[]>();
  for (const f of [...files].sort()) {
    const key = f.replace(/\d+$/, "");
    groups.set(key, [...(groups.get(key) ?? []), f]);
  }
  return [...groups].map(([key, names]) => (names.length > 1 ? `${key}[${names.length}]` : names[0])).join(" ") || "(no file)";
}

async function main(): Promise<number> {
  const { values } = parseArgs({
    options: { omp: { type: "string" }, cases: { type: "string" }, "gate-off": { type: "boolean" }, record: { type: "boolean" }, keep: { type: "boolean" } },
  });
  if (values.record && (values.cases || values["gate-off"])) throw new Error("--record needs the probe's own cases and the real gate");
  const python = Bun.which("python3") ?? Bun.which("python");
  if (!python) throw new Error("the scanner needs python3 on PATH");
  // A second case file is named at run time, so it cannot be a static import.
  const factory: CaseFactory = values.cases ? (await import(resolve(values.cases))).default : defaultCases;
  const gate = values["gate-off"] ? join(here, "ext", "gate_off.ts") : join(repo, "harness", "omp", "security_extension.ts");

  const root = mkdtempSync(join(tmpdir(), "omp-gate-probe-"));
  const remove = () => {
    if (!values.keep) rmSync(root, { recursive: true, force: true });
  };
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.on(signal, () => {
      for (const p of running) p.kill(9);
      remove();
      process.exit(130);
    });
  }
  try {
    const omp = ompCli(values.omp ?? manifest(join(repo, "package.json")).dependencies[PACKAGE]!, root);
    console.log(`omp ${omp.version}${values["gate-off"] ? ", GATE OFF" : ""}\n`);
    const started = performance.now();
    const all = Object.entries(factory(kit));
    const width = Math.max(...all.map(([name]) => name.length));
    console.log(`${"case".padEnd(width)}  result  expected | got`);
    let failed = 0;
    for (const [name, c] of all) {
      const { files, problems } = await runCase(name, c, omp, python, gate, root);
      const expected = [...c.files].sort().join("\n");
      if (files.sort().join("\n") !== expected) problems.unshift("different files");
      console.log(`${name.padEnd(width)}  ${problems.length ? "FAIL" : "ok  "}    ${show(c.files)} | ${show(files)}`);
      if (!problems.length) continue;
      failed++;
      console.log(`${" ".repeat(width)}  ${problems.join("; ")}`);
      const errors = join(root, name, "omp.err");
      if (problems.length > 1 || problems[0] !== "different files") {
        const tail = existsSync(errors) ? readFileSync(errors, "utf8").trim().split("\n").slice(-8).map((line) => line.slice(0, 200)).join("\n") : "";
        if (tail) console.log(tail.replace(/^/gm, "    | "));
      }
    }
    console.log(`\n${all.length - failed} of ${all.length} cases ok, omp ${omp.version}, ${((performance.now() - started) / 1000).toFixed(0)} s`);
    if (values.record && !failed) recordPass(omp.version);
    if (values.keep) console.log(`kept: ${root}`);
    return failed ? 1 : 0;
  } finally {
    await Bun.sleep(1500); // the last omp daemon's idle exit
    remove();
  }
}

if (import.meta.main) process.exit(await main());
