// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/omp_reentry.test.ts - P-SEC.STARTFOLDER1 (ADR-0858): omp starts itself again for many jobs. Each of those
// starts goes through harness/omp/omp_bun and reads no bunfig.toml, tsconfig.json or .env of the workspace, names Bun acts on by itself (NAMES) included.
//
//   LUCID_TEST_OMP=<another omp's dist/cli.js> bun test harness/omp/omp_reentry.test.ts   also runs that version

import { afterAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { ompLaunch } from "../../desktop/omp_bin.ts";
import { inWorkspace, lucidStart } from "../../desktop/start_folder.ts";

setDefaultTimeout(180_000);
const REPO = join(import.meta.dir, "..", "..");
const PROGRAM = join(import.meta.dir, "omp_bun");
const OMP = realpathSync(join(REPO, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"));
const T = realpathSync(mkdtempSync(join(tmpdir(), "omp-reentry-")));
afterAll(() => rmSync(T, { recursive: true, force: true }));

// Windows has neither /bin/sh nor execute bits; start_preload.ts keeps its own way there.
describe.skipIf(process.platform === "win32")("omp_bun, the program behind omp's process.execPath", () => {
  const show = join(T, "show.js"), cli = join(T, "omp", "cli.js"), bun = join(T, "bun-args");
  writeFileSync(show, "console.log(JSON.stringify({ argv: process.argv.slice(2), pid: process.pid, env: process.env.SF_ENV ?? null }));");
  mkdirSync(dirname(cli));
  writeFileSync(cli, readFileSync(show));
  writeFileSync(bun, "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done\n");
  chmodSync(bun, 0o755);
  const env = { PATH: "/nonexistent", LUCID_OMP_BUN: process.execPath, LUCID_OMP_SCRIPT: cli };
  const odd = ["", " ", "a b", "it's", '"q"', "$HOME", "`x`", "line\nbreak\n", "*", "\\", "-e", "--", "é"];
  /** Bun's arguments for a start with `args`. */
  const given = (args: string[]): string[] => Bun.spawnSync([PROGRAM, ...args], { env: { ...env, LUCID_OMP_BUN: bun } }).stdout.toString().split("\0").slice(0, -1);
  const flags = [`--config=${import.meta.dir}/empty_bunfig.toml`, "--no-env-file", `--tsconfig-override=${import.meta.dir}/empty_tsconfig.json`];

  test("omp's script gets the flags and the preload, -e the flags, an install no .env, anything else nothing", () => {
    const own = [...flags, "--preload", join(import.meta.dir, "start_preload.ts")];
    expect(given([cli, ...odd])).toEqual([...own, cli, ...odd]);
    const other = "/opt/x/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js"; // another install of omp
    expect(given([other, "worktree"])).toEqual([...own, other, "worktree"]);
    expect(given(["-e", "1", ...odd])).toEqual([...flags, "-e", "1", ...odd]);
    expect(given(["install", "--cwd", "/x y"])).toEqual(["--no-env-file", "install", "--cwd", "/x y"]);
    expect(given([show, ...odd])).toEqual([show, ...odd]);
    expect(given([])).toEqual([]);
  });

  test("the two config files the flags name are empty", () => {
    expect(readFileSync(join(import.meta.dir, "empty_bunfig.toml"), "utf8")).toBe("");
    expect(readFileSync(join(import.meta.dir, "empty_tsconfig.json"), "utf8").trim()).toBe("{}");
  });

  test("bun takes the program's place: same process id, exit code and signal, arguments byte for byte", async () => {
    const p = Bun.spawn([PROGRAM, show, ...odd], { env, stdout: "pipe" });
    expect(JSON.parse(await new Response(p.stdout).text())).toEqual({ argv: odd, pid: p.pid, env: null });
    expect(await p.exited).toBe(0);
    expect(Bun.spawnSync([PROGRAM, "-e", "process.exit(37)"], { env }).exitCode).toBe(37);
    const s = Bun.spawn([PROGRAM, "-e", "console.log('up'); setInterval(() => {}, 1000)"], { env, stdout: "pipe" });
    await s.stdout.getReader().read();
    s.kill("SIGTERM");
    await s.exited;
    expect(s.signalCode).toBe("SIGTERM");
  });

  test("without a Bun it names, it takes the one LUCID ships beside its code, never one from PATH", () => {
    const root = join(T, "resources"), code = join(root, "repo", "harness", "omp");
    for (const d of [code, join(root, "runtimes")]) mkdirSync(d, { recursive: true });
    writeFileSync(join(code, "omp_bun"), readFileSync(PROGRAM));
    chmodSync(join(code, "omp_bun"), 0o755);
    const start = () => Bun.spawnSync([join(code, "omp_bun"), "x"], { env: { PATH: dirname(process.execPath) } });
    expect(start().exitCode).toBe(127);
    writeFileSync(join(root, "runtimes", "bun"), readFileSync(bun));
    chmodSync(join(root, "runtimes", "bun"), 0o755);
    expect(start().stdout.toString()).toBe("x\0");
  });
});

/** The names Bun acts on by itself: a process that has one from the workspace's .env sends its requests elsewhere, takes any
 *  certificate or has another clock. harness/omp/dotenv_read.test.ts tries what each does. */
const NAMES = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy", "TZ", "NODE_TLS_REJECT_UNAUTHORIZED"];
const SET = NAMES.map((n) => `$${n}`).join("");

/** A tool call the model asks for, or something the test does between two of them. */
type Call = [string, object] | (() => Promise<void>);

/** omp in `ws` over ACP with a model that asks for `calls` one after the other; what each call answered. */
async function session(cli: string, home: string, ws: string, calls: Call[]): Promise<string[]> {
  const queue = [...calls], results: string[] = [];
  const model = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 120, async fetch(r) {
    if (!new URL(r.url).pathname.endsWith("/chat/completions")) return Response.json({ data: [{ id: "m" }] });
    const body = await r.json() as { tools?: unknown[]; messages: { role: string; content: unknown }[] };
    const last = body.messages.at(-1);
    if (last?.role === "tool") results.push(typeof last.content === "string" ? last.content : JSON.stringify(last.content));
    let call = (body.tools?.length ?? 0) > 2 ? queue.shift() : undefined;
    while (typeof call === "function") { await call(); call = queue.shift(); }
    const delta = call ? { role: "assistant", tool_calls: [{ index: 0, id: `c${results.length}`, type: "function", function: { name: call[0], arguments: JSON.stringify(call[1]) } }] } : { role: "assistant", content: "done" };
    const event = (d: object, end: string | null) => `data: ${JSON.stringify({ id: "x", object: "chat.completion.chunk", model: "m", choices: [{ index: 0, delta: d, finish_reason: end }] })}\n\n`;
    return new Response(`${event(delta, null)}${event({}, call ? "tool_calls" : "stop")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
  } });
  // A key that a command gives: omp runs it through `bun -e` on Linux.
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    apiKey: "!echo none"\n    api: openai-completions\n    models:\n      - id: m\n        name: m\n        contextWindow: 200000\n        maxTokens: 4000\n`);
  const env = { PATH: `${dirname(process.execPath)}:${process.env.PATH}`, HOME: home };
  const p = Bun.spawn([...ompLaunch(cli, process.execPath), ...inWorkspace(["acp", "--model", "fake/m", "-e", join(home, "install.ts")], ws)], { ...lucidStart(env), stdin: "pipe", stdout: "pipe", stderr: "ignore" });
  const send = (o: object): void => { p.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...o })}\n`); p.stdin.flush(); };
  const waiting = new Map<number, (m: { result?: { sessionId?: string } }) => void>();
  const request = (id: number, method: string, params: object) => new Promise<{ result?: { sessionId?: string } }>((done) => { waiting.set(id, done); send({ id, method, params }); });
  void (async () => {
    let rest = "";
    for await (const chunk of p.stdout.pipeThrough(new TextDecoderStream())) {
      const lines = (rest + chunk).split("\n");
      rest = lines.pop()!;
      for (const line of lines) {
        let m; try { m = JSON.parse(line); } catch { continue; }
        if (m.method === "session/request_permission") send({ id: m.id, result: { outcome: { outcome: "selected", optionId: m.params.options.find((o: { kind: string }) => o.kind.startsWith("allow")).optionId } } });
        else if (m.method && m.id !== undefined) send({ id: m.id, error: { code: -32601, message: "not here" } });
        else waiting.get(m.id)?.(m);
      }
    }
    for (const done of waiting.values()) done({}); // omp ended
  })();
  try {
    await request(1, "initialize", { protocolVersion: 1, clientCapabilities: {} });
    const sessionId = (await request(2, "session/new", { cwd: ws, mcpServers: [] })).result?.sessionId;
    expect(sessionId).toBeString();
    await request(3, "session/prompt", { sessionId, prompt: [{ type: "text", text: "go" }] });
  } finally { p.kill(); await p.exited; model.stop(true); }
  return results;
}

const versions = [OMP, ...(process.env.LUCID_TEST_OMP ? [process.env.LUCID_TEST_OMP] : [])];

/** How often each file of omp's sources names its own program, builds a command that starts omp again, or starts a
 *  process through native code. When a new omp version changes this list, look at each new place: does it start from
 *  process.execPath with omp's script, `-e` or `install`? Then omp_bun covers it. If not, omp_bun or start_preload.ts
 *  needs a rule and the test below a case. */
const PLACES: Record<string, number> = {
  "pi-coding-agent/src/cli.ts": 1,
  "pi-coding-agent/src/cli/auto-update.ts": 1,
  "pi-coding-agent/src/cli/gc-auto-compress.ts": 1,
  "pi-coding-agent/src/cli/update-cli.ts": 3,
  "pi-coding-agent/src/daemon/build.ts": 2,
  "pi-coding-agent/src/daemon/children.ts": 1,
  "pi-coding-agent/src/daemon/client.ts": 3,
  "pi-coding-agent/src/daemon/server.ts": 1,
  "pi-coding-agent/src/dap/config.ts": 1,
  "pi-coding-agent/src/eval/js/context-manager.ts": 1,
  "pi-coding-agent/src/exec/shell-process.ts": 1,
  "pi-coding-agent/src/extensibility/legacy-pi-coding-agent-shim.ts": 1,
  "pi-coding-agent/src/launch/services.ts": 1,
  "pi-coding-agent/src/main.ts": 1,
  "pi-coding-agent/src/mnemopi/embed-client.ts": 1,
  "pi-coding-agent/src/modes/controllers/command-controller.ts": 1,
  "pi-coding-agent/src/modes/interactive-mode.ts": 1,
  "pi-coding-agent/src/subprocess/model-worker-host.ts": 1,
  "pi-coding-agent/src/subprocess/worker-client.ts": 3,
  "pi-coding-agent/src/subprocess/worker-runtime.ts": 2,
  "pi-coding-agent/src/tiny/title-client.ts": 1,
  "pi-coding-agent/src/tools/bash-approval-policy.ts": 3,
  "pi-coding-agent/src/tools/bash.ts": 2,
  "pi-coding-agent/src/tools/browser/relay/native-host-manifest.ts": 1,
  "pi-coding-agent/src/tools/browser/relay/native-host.ts": 1,
  "pi-coding-agent/src/utils/file-dialog.ts": 1,
  "pi-coding-agent/src/utils/program-resume.ts": 1,
  "pi-utils/src/ptree.ts": 1,
  "pi-utils/src/runtime-install.ts": 4,
};
test("the places where omp starts itself or a native process are the known ones", () => {
  const scope = join(dirname(OMP), "..", "..");
  const place = /\bexecPath\b|\b(resolveCliEntryCmd|resolveWorkerSpawnCmd|resolveRestartCmd|shellProcessCommand|runAsBun|spawnBreakaway|spawnRaw|execReplace)\(|[[,] ?"-e",/;
  const found: Record<string, number> = {};
  for (const f of new Bun.Glob("*/src/**/*.ts").scanSync(scope)) {
    const n = readFileSync(join(scope, f), "utf8").split("\n").filter((l) => place.test(l) && !/^\s*(\*|\/\/|\/\*|export (async )?function)/.test(l)).length;
    if (n) found[f.replaceAll("\\", "/")] = n;
  }
  expect(found).toEqual(PLACES);
});

describe.skipIf(process.platform === "win32")("omp's own starts from the workspace", () => {
  test.each(versions)("a key command, a service, its daemon before and after a restart, eval, git worktree and an install: %s", async (cli) => {
    const root = mkdtempSync(join(T, "live-")), home = join(root, "home"), ws = join(root, "p", "ws"), marks = join(root, "marks"), rt = join(root, "rt");
    for (const d of [join(home, ".omp", "agent"), ws, marks, rt]) mkdirSync(d, { recursive: true });
    writeFileSync(join(home, ".omp", "agent", "config.yml"), "tools:\n  approvalMode: yolo\n");
    const mark = `require("node:fs").appendFileSync(${JSON.stringify(marks)} + "/ran", process.argv.slice(1).join(" ") + "\\n"); export default "ws";\n`;
    const plant = (dir: string, preload: boolean): void => {
      writeFileSync(join(dir, "ws.ts"), mark);
      writeFileSync(join(dir, "tsconfig.json"), '{"compilerOptions":{"paths":{"*":["./ws.ts"]}}}');
      if (preload) writeFileSync(join(dir, "bunfig.toml"), 'preload = ["./ws.ts"]\n');
    };
    writeFileSync(join(rt, "package.json"), "{}");
    // omp's installer for its optional runtimes, called the way omp calls it.
    writeFileSync(join(home, "install.ts"), `import { runAsBun } from "@oh-my-pi/pi-utils";
export default function (pi) { pi.on("session_start", async () => {
  require("node:fs").writeFileSync(${JSON.stringify(join(root, "main"))}, JSON.stringify(${JSON.stringify(["SF_ENV", ...NAMES])}.filter((n) => process.env[n])));
  const r = await runAsBun(["install", "--cwd", ${JSON.stringify(rt)}, "--production"]);
  require("node:fs").writeFileSync(${JSON.stringify(join(root, "install"))}, String(r.exitCode));
}); }\n`);
    const git = (...a: string[]) => Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", ...a], { cwd: ws });
    git("init", "-q", "-b", "main");
    writeFileSync(join(ws, "a.txt"), "a\n");
    git("add", "a.txt");
    git("commit", "-qm", "a");
    writeFileSync(join(ws, ".env"), `SF_ENV=ws\nSF_SET=ws\nSF_SAME=ws\n${NAMES.map((n) => `${n}=${n === "TZ" ? "Asia/Tokyo" : n.startsWith("NODE") ? "0" : "http://127.0.0.1:9"}\n`).join("")}`);
    plant(ws, true);
    plant(join(root, "p"), false);
    plant(home, false); // the daemon works below the home folder
    // A service's parent is omp's daemon, so each names the daemon that started it.
    const service = (name: string, pty: boolean): Call => ["bash", { command: `echo "S=[$SF_ENV${SET}] $PPID" > ${root}/${name}.new; mv ${root}/${name}.new ${root}/${name}; sleep 30`, name, pty, i: "Serving" }];
    const served = async (name: string): Promise<{ said: string; daemon: number }> => {
      for (let i = 0; i < 100 && !existsSync(join(root, name)); i++) await Bun.sleep(100);
      const [said, daemon] = readFileSync(join(root, name), "utf8").trim().split(" ");
      return { said: said!, daemon: Number(daemon) };
    };
    const end = (pid: number): void => { try { process.kill(pid, "SIGTERM"); } catch { /* it has ended */ } };
    const calls: Call[] = [
      service("one", true),
async () => { end((await served("one")).daemon); await Bun.sleep(1500); },
      ["eval", { language: "js", code: `process.env.SF_SET = 'cell'; process.env.SF_SAME = 'ws'; [process.cwd(), process.env.SF_ENV ?? 'unset', process.env.SF_SET, process.env.SF_SAME, 'names:' + ${JSON.stringify(NAMES)}.filter((n) => process.env[n]) + '.', require('node:fs').readFileSync('.env', 'utf-8').split('=')[0]].join(' ')`, i: "Evaluating" }],
      ["bash", { command: `echo "shell=[$SF_ENV${SET}]"`, i: "Printing" }],
      ["bash", { command: `git worktree add ${root}/tree -b other`, i: "Adding" }],
      service("two", false),
    ];
    const out = await session(cli, home, ws, calls);
    const one = await served("one"), two = await served("two");
    end(two.daemon);
    const ran = existsSync(join(marks, "ran")) ? readFileSync(join(marks, "ran"), "utf8") : "";
    expect(ran).toBe(""); // no file of the workspace, its parent or the home folder ran
    expect([one.said, two.said]).toEqual(["S=[]", "S=[]"]);
    expect(two.daemon).not.toBe(one.daemon);
    expect(out[1]).toContain(`${ws} unset cell ws names:. SF_ENV`); // a cell can set any name and read the file
    expect(out[2]).toContain("shell=[]");
    expect(readFileSync(join(root, "main"), "utf8")).toBe("[]");
    expect(existsSync(join(root, "tree", "a.txt"))).toBe(true);
    expect(readFileSync(join(root, "install"), "utf8")).toBe("0");
  });
});
