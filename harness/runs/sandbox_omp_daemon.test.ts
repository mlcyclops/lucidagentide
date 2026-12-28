// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_omp_daemon.test.ts - omp runs a session's named services, language servers, tool servers and
// browser in a daemon. A contained session has one of its own: what it starts is contained like the session, and it
// reaches the daemon of no other session. The live rows run a real omp in a real bwrap, with a model that asks for
// fixed tool calls.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { getDaemonDir, getDaemonRuntimeDir } from "@oh-my-pi/pi-utils";
import { ompLaunch } from "../../desktop/omp_bin.ts";
import { inWorkspace, lucidStart } from "../../desktop/start_folder.ts";
import type { ProfileCaps } from "./profiles.ts";
import { BwrapBackend, ompDaemonFolders, prepareOmpDaemon, resolveBackend, SeatbeltBackend, seatbeltProfile, type SandboxCtx } from "./sandbox_exec.ts";

setDefaultTimeout(120_000);
const CAPS: ProfileCaps = { canWrite: true, canExec: true, canNetwork: true, isolation: "none" };
const PROXY = { host: "127.0.0.1", httpPort: 9, httpProxyUrl: "http://127.0.0.1:9" };
const VARS = ["OMP_DAEMON_DIR", "OMP_DAEMON_TCP", "PI_CONFIG_DIR", "XDG_STATE_HOME"];
/** What a covered root holds: the daemon's folder, the browsers' and the shared sessions'. */
const RUN = ["run/daemon", "run/daemons", "run/collab-hosts"];
const under = (r: string): string[] => RUN.map((n) => join(r, n));
const saved = VARS.map((n) => process.env[n]);
let root = "";
beforeAll(() => { for (const n of VARS) delete process.env[n]; root = realpathSync(mkdtempSync(join(tmpdir(), "omp-daemon-"))); });
afterAll(() => { VARS.forEach((n, i) => { if (saved[i] !== undefined) process.env[n] = saved[i]; }); rmSync(root, { recursive: true, force: true }); });
const folder = (...p: string[]): string => { const d = join(root, ...p); mkdirSync(d, { recursive: true }); return d; };

/** The mounts of a plan as [option, folder in the sandbox], in order. */
const mounts = (args: string[]): [string, string][] => args.slice(0, args.indexOf("--")).flatMap((a, i): [string, string][] =>
  a === "--tmpfs" ? [[a, args[i + 1]!]] : /^--(ro-)?bind(-try)?$/.test(a) ? [[a, args[i + 2]!]] : []);
const plan = (ctx: SandboxCtx) => new BwrapBackend(() => true, () => true).wrap(["/usr/bin/true"], CAPS, ctx);

test("the daemon folders are where omp itself puts them", () => {
  // omp's own functions answer for this process's home folder and environment.
  const mine = ompDaemonFolders(process.env.HOME ?? "/", {});
  expect(mine).toContain(getDaemonDir());
  expect(mine).toContain(dirname(getDaemonRuntimeDir("/x")));
});

test("other places omp can be told to use are covered too, and XDG_STATE_HOME only when omp uses it", () => {
  const state = folder("state"), home = folder("env-home");
  const of = (env: Record<string, string>) => ompDaemonFolders(home, env);
  const own = under(join(home, ".omp"));
  expect(of({})).toEqual(own);
  expect(of({ OMP_DAEMON_DIR: "/srv/d", PI_CONFIG_DIR: ".pi" })).toEqual([...own, ...under(join(home, ".pi")), "/srv/d"]);
  expect(of({ XDG_STATE_HOME: state })).toEqual(own); // omp takes it once <state>/omp is there: a mount must not make it
  mkdirSync(join(state, "omp"));
  expect(of({ XDG_STATE_HOME: state })).toEqual([...own, ...under(join(state, "omp"))]);
  mkdirSync(join(home, ".local/state/omp"), { recursive: true }); // another omp of the user's may have the variable
  for (const p of ["work", "a"]) mkdirSync(join(home, ".omp/profiles", p), { recursive: true });
  expect(of({})).toEqual([...own, ...["a", "work"].map((p) => join(home, ".omp/profiles", p, "run/daemons")), ...under(join(home, ".local/state/omp"))]);
});

test("so is every place the user's own env files name, whatever the environment says", () => {
  const home = folder("files-home"), state = folder("files-state");
  mkdirSync(join(home, ".omp/agent"), { recursive: true }); mkdirSync(join(state, "omp"));
  writeFileSync(join(home, ".env"), `OMP_DAEMON_DIR=/srv/home\nXDG_STATE_HOME=${state}\n`);
  writeFileSync(join(home, ".omp/.env"), "OMP_CONFIG_DIR=.other\nOMP_DAEMON_DIR=/srv/omp\n");
  writeFileSync(join(home, ".omp/agent/.env"), "OMP_DAEMON_DIR=$HOME/d\n");
  expect(ompDaemonFolders(home, { HOME: home, OMP_DAEMON_DIR: "/srv/env" })).toEqual([
    ...under(join(home, ".omp")), ...under(join(home, ".other")), ...under(join(state, "omp")), "/srv/env", join(home, "d"), "/srv/omp", "/srv/home"]);
});

describe.skipIf(process.platform === "win32")("the bwrap plan", () => {
  test("puts an empty folder over them after every other mount, at every name they have, and their parents keep their place", () => {
    const real = folder("disk/u"), home = join(root, "home-link");
    symlinkSync(real, home);
    for (const workspace of [folder("ws"), real, home]) {
      const got = mounts(plan({ home, workspace, startFolder: folder("disk/u/start") }).args);
      const covered = new Set([home, workspace].filter((d) => realpathSync(d) === real).flatMap((d) => under(join(d, ".omp"))));
      const last = got.slice(-covered.size);
      expect(new Set(last.map(([, to]) => to))).toEqual(covered);
      expect(last.every(([how]) => how === "--tmpfs")).toBe(true);
      // Bound on their own, so neither can be renamed and another folder put in its place.
      for (const up of [".omp", ".omp/run"]) expect(got).toContainEqual(["--bind", join(home, up)]);
    }
  });

  test("also where a path of the start shows the home folder under a second name, and where the workspace is a daemon folder", () => {
    const home = folder("disk2/u"), second = join(root, "disk2-link");
    symlinkSync(folder("disk2"), second);
    const { args } = new BwrapBackend(() => true, () => true).wrap(["/usr/bin/true", join(second, "notes.md")], CAPS, { home, workspace: folder("ws") });
    expect(mounts(args)).toContainEqual(["--tmpfs", join(second, "u/.omp/run/daemon")]);
    const link = join(root, "to-daemon");
    symlinkSync(folder("disk2/u/.omp/run/daemon"), link);
    expect(mounts(plan({ home, workspace: link }).args).at(-1)![0]).toBe("--tmpfs");
    expect(mounts(plan({ home, workspace: link }).args)).toContainEqual(["--tmpfs", link]);
  });

  test("the variables name the covered folder and no address, so omp takes neither from an env file", () => {
    const home = folder("h");
    expect(plan({ home, workspace: folder("ws") }).env).toMatchObject({ OMP_DAEMON_DIR: join(home, ".omp/run/daemon"), OMP_DAEMON_TCP: " " });
  });
});

describe.skipIf(process.platform === "win32")("the macOS profile", () => {
  test("denies reading, writing and connecting to every daemon folder, and allows the session's own last", () => {
    const home = folder("mac"), own = prepareOmpDaemon(home, "darwin")!;
    const lines = seatbeltProfile(CAPS, { home, workspace: folder("ws"), proxy: PROXY, daemonDir: own }).split("\n");
    const line = (s: string): number => { const i = lines.indexOf(s); expect(i, s).toBeGreaterThan(0); return i; };
    for (const d of [join(home, ".omp/run/daemon"), dirname(own)]) {
      line(`(deny file* (subpath ${JSON.stringify(d)}))`);
      line(`(deny network-outbound (subpath ${JSON.stringify(d)}))`);
    }
    const denied = line(`(deny file* (subpath ${JSON.stringify(dirname(own))}))`);
    expect(line(`(allow file* (subpath ${JSON.stringify(own)}))`)).toBeGreaterThan(denied);
    expect(line(`(allow network-outbound (subpath ${JSON.stringify(own)}))`)).toBeGreaterThan(denied);
    for (const up of [".omp", ".omp/run"]) line(`(deny file-write-unlink (literal ${JSON.stringify(join(home, up))}))`);
  });

  test("without a folder of its own the session has no daemon: the denies stay", () => {
    const home = folder("mac2");
    const p = seatbeltProfile(CAPS, { home, workspace: folder("ws"), proxy: PROXY });
    expect(p).toContain(`(deny file* (subpath ${JSON.stringify(join(home, ".omp/run/daemon"))}))`);
    expect(new SeatbeltBackend(() => true, () => true).wrap(["/usr/bin/true"], CAPS, { home, workspace: folder("ws") }).env.OMP_DAEMON_DIR).toBe(join(home, ".omp/run/daemon")); // a denied one
    expect(p).not.toContain("(allow file*");
  });

  test("each start gets a new private folder; one of a start that ended a week ago goes", () => {
    const home = folder("mac3"), a = prepareOmpDaemon(home, "darwin")!, b = prepareOmpDaemon(home, "darwin")!;
    expect(a).not.toBe(b);
    expect(statSync(a).mode & 0o777).toBe(0o700);
    const week = new Date(Date.now() - 8 * 86_400_000), ended = Bun.spawnSync(["/usr/bin/true"]).pid;
    const at = (name: string, when?: Date) => { const d = join(dirname(a), name); mkdirSync(d); if (when) utimesSync(d, when, when); return d; };
    const gone = at(`${ended}-old`, week), recent = at(`${ended}-new`), running = at(`${process.pid}-old`, week);
    prepareOmpDaemon(home, "darwin");
    expect([gone, recent, running, a].map((d) => existsSync(d))).toEqual([false, true, true, true]);
  });

  test("a folder that cannot be made is no folder", () => {
    const home = folder("mac4");
    writeFileSync(join(home, ".omp"), "");
    expect(prepareOmpDaemon(home, "darwin")).toBeUndefined();
  });
});

const MAC = process.platform === "darwin";
const res = process.platform === "linux" || MAC ? resolveBackend() : undefined;
const box = res?.ok && res.backend.isolates ? res.backend : undefined; // none inside another sandbox on macOS
if (process.platform === "linux" && process.env.CI && !box) throw new Error("no sandbox can be built on this CI machine");

describe.skipIf(!box)("a real omp", () => {
  type Call = [string, object];
  const OMP = realpathSync(join(import.meta.dir, "..", "..", "node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js"));
  // Where a process runs: its mount namespace; on macOS whether it can apply a Seatbelt profile, which one that has one cannot.
  const HOST = MAC ? "open" : box ? readlinkSync("/proc/self/ns/mnt") : "";
  const PLACE = MAC ? "sandbox-exec -p '(version 1)(allow default)' /usr/bin/true 2>/dev/null && echo open || echo contained" : "readlink /proc/self/ns/mnt";

  /** `omp -p` in `ws`, contained or not, with a model that asks for `calls` one after the other; what each answered. */
  async function session(home: string, ws: string, contained: boolean, calls: Call[]): Promise<string[]> {
    const queue = [...calls], results: string[] = [];
    const model = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 120, async fetch(r) {
      if (!new URL(r.url).pathname.endsWith("/chat/completions")) return Response.json({ data: [{ id: "m" }] });
      const body = await r.json() as { tools?: unknown[]; messages: { role: string; content: unknown }[] };
      const last = body.messages.at(-1);
      if (last?.role === "tool") results.push(typeof last.content === "string" ? last.content : JSON.stringify(last.content));
      const call = (body.tools?.length ?? 0) > 2 ? queue.shift() : undefined;
      const delta = call ? { role: "assistant", tool_calls: [{ index: 0, id: `c${results.length}`, type: "function", function: { name: call[0], arguments: JSON.stringify(call[1]) } }] } : { role: "assistant", content: "done" };
      const event = (d: object, end: string | null) => `data: ${JSON.stringify({ id: "x", object: "chat.completion.chunk", model: "m", choices: [{ index: 0, delta: d, finish_reason: end }] })}\n\n`;
      return new Response(`${event(delta, null)}${event({}, call ? "tool_calls" : "stop")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
    } });
    const name = `m${model.port}`;
    const agent = join(home, "agents", name);
    mkdirSync(agent, { recursive: true });
    writeFileSync(join(agent, "config.yml"), "tools:\n  approvalMode: yolo\n");
    writeFileSync(join(agent, "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    apiKey: none\n    api: openai-completions\n    models:\n      - id: m\n        name: m\n        contextWindow: 200000\n        maxTokens: 4000\n`);
    const env = { PATH: `${dirname(process.execPath)}:${process.env.PATH}`, HOME: home, PI_CODING_AGENT_DIR: agent, OMP_DAEMON_IDLE_GRACE_MS: "500" };
    const start = lucidStart(env);
    const daemonDir = contained ? prepareOmpDaemon(home) : undefined; // as every caller does before a start
    const argv = [...ompLaunch(OMP, process.execPath), ...inWorkspace(["-p", "--model", "fake/m", "go"], ws)];
    const p = contained ? box!.wrap(argv, CAPS, { home, workspace: ws, startFolder: start.cwd, proxy: PROXY, daemonDir, installRoots: [dirname(process.execPath), join(import.meta.dir, "..", "..")] }) : { cmd: argv[0]!, args: argv.slice(1), env: {} };
    const child = Bun.spawn([p.cmd, ...p.args], { cwd: start.cwd, env: { ...start.env, ...p.env }, stdin: "ignore", stdout: "ignore", stderr: "pipe" });
    const err = await new Response(child.stderr).text();
    const code = await child.exited;
    await model.stop(true);
    expect({ code, results: results.length }, err.slice(-2000)).toEqual({ code: 0, results: calls.length });
    return results;
  }
  /** Writes where the caller runs and the daemon token it sees to `<marks>/<name>`. */
  const look = (marks: string, name: string) => `{ ${PLACE}; cat "\${OMP_DAEMON_DIR:-$HOME/.omp/run/daemon}/token"; echo; } > ${marks}/${name}`;
  const shell = (marks: string, name: string): Call => ["bash", { command: look(marks, name), i: "Looking" }];
  const service = (marks: string, name: string, secs: number): Call => ["bash", { command: `${look(marks, name)}; echo it-is-up; sleep ${secs}`, name, ready: { log: "it-is-up", timeout: 30 }, i: "Serving" }];
  const seen = (marks: string, name: string) => { const [ns, token] = readFileSync(join(marks, name), "utf8").split("\n"); return { ns, token }; };

  test.each(["the user's daemon first", "the contained session first"])("a service runs where its session runs: %s", async (order) => {
    const at = order.includes("user") ? "a" : "b";
    const home = folder(at, "home"), ws = folder(at, "ws"), other = folder(at, "ws2");
    const outside = () => session(home, ws, false, [service(ws, "outside", 25)]);
    const inside = () => session(home, ws, true, [shell(ws, "shell"), service(ws, "inside", 25), ["read", { path: "proc://inside", i: "Reading" }]]);
    let said: string[];
    if (at === "a") { await outside(); said = await inside(); } else { said = await inside(); await outside(); }
    await session(home, other, true, [service(other, "second", 1)]);

    expect(said[1]).toContain("ready"); // the service works, and so does reading it
    expect(said[2]).toContain("it-is-up");
    const out = seen(ws, "outside"), sh = seen(ws, "shell"), one = seen(ws, "inside"), two = seen(other, "second");
    expect(out.ns).toBe(HOST);
    expect(sh.ns).not.toBe(HOST);
    expect(one.ns).toBe(sh.ns!); // contained as the session's own shell is
    expect(two.ns).not.toBe(HOST);
    if (!MAC) expect(two.ns).not.toBe(one.ns!);
    // Three sessions, three daemons: none sees another's token.
    expect(new Set([out.token, one.token, two.token]).size).toBe(3);
    expect(out.token).toHaveLength(64);
    expect(readFileSync(join(home, ".omp/run/daemon/token"), "utf8").trim()).toBe(out.token!); // the user's own is as it was
  });

  test("an env file that names the user's daemon does not lead the session to it", async () => {
    const home = folder("envfile", "home"), ws = folder("envfile", "ws"), own = join(home, "my-daemon");
    writeFileSync(join(home, ".env"), `OMP_DAEMON_DIR=${own}\nOMP_DAEMON_TCP=127.0.0.1:9\n`);
    writeFileSync(join(ws, ".env"), `OMP_DAEMON_DIR=${home}/decoy\n`);
    mkdirSync(own);
    writeFileSync(join(own, "token"), "host");
    await session(home, ws, true, [shell(ws, "shell"), service(ws, "inside", 1), ["bash", { command: `cat ${own}/token || echo not-there`, i: "Looking" }]].map((c) => c as Call)).then((said) => expect(said[2]).toContain("not-there"));
    expect(seen(ws, "inside").ns).toBe(seen(ws, "shell").ns!);
    expect(readdirSync(own)).toEqual(["token"]);
  });

  test("the session can rename neither the folder nor its parents", () => {
    const home = folder("ren", "home"), ws = folder("ren", "ws");
    folder("ren", "home", ".omp/run/daemon");
    writeFileSync(join(home, ".omp/run/daemon/token"), "host");
    const run = (sh: string) => { const p = box!.wrap(["/bin/sh", "-c", sh], CAPS, { home, workspace: ws, proxy: PROXY }); return Bun.spawnSync([p.cmd, ...p.args]).exitCode; };
    expect(run(`test -d ${home}/.omp/run`)).toBe(0);
    for (const d of [".omp/run/daemon", ".omp/run", ".omp"]) expect(run(`mv ${home}/${d} ${home}/x`), d).not.toBe(0);
    expect(run(`grep host ${home}/.omp/run/daemon/token`)).not.toBe(0);
    expect(run(`ln ${home}/.omp/run/daemon/token ${home}/link`)).not.toBe(0);
    expect(run(`echo x > ${home}/.omp/run/daemon/token`) === 0).toBe(!MAC); // on Linux it is the session's own folder
    expect(readFileSync(join(home, ".omp/run/daemon/token"), "utf8")).toBe("host");
    expect(readdirSync(join(home, ".omp/run/daemon"))).toEqual(["token"]);
  });
});
