// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_omp_daemon.test.ts - omp runs a session's named services, language servers, tool servers and
// browser in a daemon. A contained session has one of its own: what it starts is contained like the session, and it
// reaches the daemon of no other session. The live rows run a real omp in a real bwrap, with a model that asks for
// fixed tool calls.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { getDaemonDir, getDaemonRuntimeDir } from "@oh-my-pi/pi-utils";
import { ompLaunch } from "../../desktop/omp_bin.ts";
import { inWorkspace, lucidStart } from "../../desktop/start_folder.ts";
import type { ProfileCaps } from "./profiles.ts";
import { BwrapBackend, NoopBackend, ompDaemonElsewhere, ompDaemonFolders, prepareOmpDaemon, resolveBackend, SeatbeltBackend, seatbeltProfile, wrapForProfile, type SandboxBackend, type SandboxCtx } from "./sandbox_exec.ts";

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
  const mine = ompDaemonFolders("bwrap", process.env.HOME ?? "/");
  expect(mine).toContain(getDaemonDir());
  expect(mine).toContain(dirname(getDaemonRuntimeDir("/x")));
});

test("they lie below each root omp can have in the home folder or by XDG_STATE_HOME, whichever source names it", () => {
  const home = folder("env-home"), state = folder("env-state"), own = under(join(home, ".omp"));
  const of = (env: Record<string, string> = {}) => ompDaemonFolders("bwrap", home, { HOME: home, ...env });
  expect(of()).toEqual(own);
  expect(of({ PI_CONFIG_DIR: ".pi", XDG_STATE_HOME: state, OMP_DAEMON_DIR: "/srv/d" })).toEqual([...own, ...under(join(home, ".pi"))]);
  for (const v of ["../x", "."]) expect(of({ PI_CONFIG_DIR: v })).toEqual([...own, ...under(join(home, v))]); // outside the home folder, and that folder
  mkdirSync(join(state, "omp")); // omp takes the state folder once this is there: a mount must not make it
  mkdirSync(join(home, ".local/state/omp"), { recursive: true });
  for (const p of ["work/agent", "a"]) mkdirSync(join(home, ".omp/profiles", p), { recursive: true });
  const profiles = ["a", "work"].map((p) => join(home, ".omp/profiles", p, "run/daemons")), usual = under(join(home, ".local/state/omp"));
  expect(of()).toEqual([...own, ...profiles, ...usual]);
  writeFileSync(join(home, ".omp/profiles/work/agent/.env"), "OMP_CONFIG_DIR=.other\n");
  writeFileSync(join(home, ".env"), `XDG_STATE_HOME=${state}\n`);
  expect(of()).toEqual([...own, ...profiles, ...under(join(home, ".other")), ...under(join(state, "omp")), ...usual]);
  // The env files of another root's profiles count as well.
  mkdirSync(join(home, ".other/profiles/p/agent"), { recursive: true });
  writeFileSync(join(home, ".other/profiles/p/agent/.env"), "OMP_DAEMON_DIR=/srv/p\n");
  expect(ompDaemonElsewhere("bwrap", home, { HOME: home, PI_CONFIG_DIR: ".other" })).toBe("/srv/p");
});

test("a daemon folder that OMP_DAEMON_DIR puts elsewhere cannot be hidden: the contained start is refused, whichever source sets it", () => {
  const home = folder("else/home"), workspace = folder("else/ws"), backends = [new BwrapBackend(() => true, () => true), new SeatbeltBackend(() => true, () => true)];
  const start = (backend: SandboxBackend) => wrapForProfile({ argv: ["/usr/bin/true"], caps: CAPS, ctx: { home, workspace }, resolution: { ok: true, backend, disclosed: !backend.isolates } });
  const refused = (v: string): void => {
    for (const b of backends) expect(start(b)).toEqual({ action: "refuse", reason: expect.stringContaining(`OMP_DAEMON_DIR sets omp's daemon folder to ${v}`) });
    expect(start(new NoopBackend()).action).toBe("spawn");
  };
  for (const v of [join(home, "d"), home, workspace, "/etc/x", "relative", join(home, ".omp/agent")]) {
    process.env.OMP_DAEMON_DIR = v;
    try { refused(v); } finally { delete process.env.OMP_DAEMON_DIR; }
  }
  process.env.OMP_DAEMON_DIR = join(home, ".omp/run/daemon"); // its usual place, as a session inside a session has it
  try { for (const b of backends) expect(start(b).action).toBe("spawn"); } finally { delete process.env.OMP_DAEMON_DIR; }
  // A relative value is refused also where it leads to the usual place from here. omp folds `..`, `//` and `.` in the
  // text, and does not ask the disk where a link leads.
  mkdirSync(join(home, ".omp/run/daemon/sub"), { recursive: true });
  for (const [link, to] of [["L", "sub"], ["N", "none"]] as const) symlinkSync(join(home, ".omp/run/daemon", to), join(home, link));
  const relative = `${"../".repeat(64)}${join(home, ".omp/run/daemon").slice(1)}`;
  expect(existsSync(relative)).toBe(true);
  for (const v of [relative, ...["L/../x", "L/../x/", "N/../x", "L//..//x", ".omp/run/daemon/../x", ".omp/run/daemon/../../../d/"].map((b) => `${home}/${b}`)]) {
    process.env.OMP_DAEMON_DIR = v;
    try { refused(v); } finally { delete process.env.OMP_DAEMON_DIR; }
  }
  for (const v of ["L", ".omp/run/daemon/", ".omp//run/./daemon/x", "d/../.omp/run/daemon", "L/../.omp/run/daemon/"]) {
    process.env.OMP_DAEMON_DIR = `${home}/${v}`;
    try { for (const b of backends) expect(start(b).action, v).toBe("spawn"); } finally { delete process.env.OMP_DAEMON_DIR; }
  }
  mkdirSync(join(home, ".omp/profiles/work"), { recursive: true });
  for (const f of [".env", ".omp/.env", ".omp/profiles/work/.env"]) {
    writeFileSync(join(home, f), `OMP_DAEMON_DIR=${home}/${f}.d\n`);
    refused(`${home}/${f}.d`);
    rmSync(join(home, f));
  }
});

/** The plan of a start in `home`, or null when it is refused. */
function planned(backend: SandboxBackend, home: string, daemonDir?: string): string[] | null {
  const d = wrapForProfile({ argv: ["/usr/bin/true"], caps: CAPS, ctx: { home, workspace: folder("one-list/ws"), proxy: PROXY, daemonDir }, resolution: { ok: true, backend, disclosed: false } });
  return d.action === "spawn" ? d.plan.args : null;
}

test.each([["bwrap", new BwrapBackend(() => true, () => true)], ["Seatbelt", new SeatbeltBackend(() => true, () => true)]] as const)("a folder a daemon is told to use is covered by the plan, or the start is refused: %s", (name, backend) => {
  const home = folder(`one-list/${name}`), run = join(home, ".omp/run"), own = join(run, "contained/1-a");
  for (const d of ["contained/x", "daemons/x", "session-owners"]) mkdirSync(join(run, d), { recursive: true });
  mkdirSync(join(home, ".omp/profiles/work/run/daemons/x"), { recursive: true });
  /** Whether the plan hides `d`: a mount over it or above it, or a deny that no later rule takes back. */
  const hidden = (args: string[], d: string): boolean => name === "bwrap"
    ? mounts(args).filter(([, to]) => `${d}/`.startsWith(`${to}/`)).at(-1)?.[0] === "--tmpfs"
    : [...args[1]!.matchAll(/\((deny|allow) file\* \(subpath (".*?")\)\)/g)].filter(([, , p]) => `${d}/`.startsWith(`${JSON.parse(p!)}/`)).at(-1)?.[1] === "deny";
  const names = ["daemon", "daemon/x", "daemons", "daemons/x", "contained", "contained/x", "contained/1-b", "collab-hosts", "session-owners", "daemon-contained", "."];
  const told = [...names.map((n) => join(run, n)), run, join(home, ".omp"), join(home, ".omp/profiles/work/run/daemons/x"), join(home, ".pi/run/daemon"), join(home, "d")];
  let covered = 0;
  for (const d of told) for (const source of ["environment", ".env", ".omp/.env"]) {
    if (source === "environment") process.env.OMP_DAEMON_DIR = d; else writeFileSync(join(home, source), `OMP_DAEMON_DIR=${d}\n`);
    try {
      const args = planned(backend, home, own);
      if (args !== null) { covered++; expect(hidden(args, d), `${d} (${source}) is accepted and not covered`).toBe(true); }
    } finally { delete process.env.OMP_DAEMON_DIR; if (source !== "environment") rmSync(join(home, source)); }
  }
  expect(covered).toBeGreaterThanOrEqual(6); // the usual place at least, from every source
});

test("a daemon folder that is a link to another folder refuses the start; a linked root does not", () => {
  const home = folder("links/home"), other = folder("links/other"), backend = new BwrapBackend(() => true, () => true);
  const start = () => wrapForProfile({ argv: ["/usr/bin/true"], caps: CAPS, ctx: { home, workspace: folder("links/ws") }, resolution: { ok: true, backend, disclosed: false } });
  symlinkSync(other, join(home, ".omp"));
  mkdirSync(join(other, "profiles/x"), { recursive: true });
  expect(start().action).toBe("spawn");
  for (const [link, at] of [["run", "profiles/x/run"], ["daemons", "profiles/x/run/daemons"]] as const) {
    mkdirSync(dirname(join(other, at)), { recursive: true });
    symlinkSync(folder("links/gate"), join(other, at));
    expect(start(), link).toEqual({ action: "refuse", reason: expect.stringContaining(`omp's daemon folder ${join(home, ".omp/profiles/x/run/daemons")} is a link to another folder`) });
    prepareOmpDaemon(home, "linux"); // nothing is made through it
    expect(readdirSync(join(root, "links/gate"))).toEqual([]);
    rmSync(join(other, at));
  }
  // A link to nothing counts by the place it names, also through another one.
  mkdirSync(join(other, "profiles/x/run"), { recursive: true });
  symlinkSync("/newroot/etc/x", join(folder("links/run"), "daemons"));
  for (const to of ["/newroot/etc/x", "../../../../gate/new", join(root, "links/run/daemons")]) {
    rmSync(join(other, "profiles/x/run/daemons"), { recursive: true, force: true });
    symlinkSync(to, join(other, "profiles/x/run/daemons"));
    expect(start().action, to).toBe("refuse");
  }
  // The usual folder through a link to nothing yet: OMP_DAEMON_DIR may name it by the place the link names.
  const fresh = folder("links/fresh"), later = join(root, "links/later/run/daemon");
  mkdirSync(join(fresh, ".omp/run"), { recursive: true });
  symlinkSync(later, join(fresh, ".omp/run/daemon"));
  expect(ompDaemonElsewhere("bwrap", fresh, { HOME: fresh, OMP_DAEMON_DIR: later })).toBeNull();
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

  test("a home folder that is not there yet, below a link, is covered by its name like one that is", () => {
    const link = join(root, "later-link"), home = join(link, "home");
    symlinkSync(folder("later-disk"), link);
    const got = mounts(plan({ home, workspace: folder("ws") }).args);
    for (const d of under(join(home, ".omp"))) expect(got).toContainEqual(["--tmpfs", d]);
    expect(got).toContainEqual(["--bind", join(home, ".omp/run")]);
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

  test("through a link nothing is made or removed, and the start is refused", () => {
    const home = folder("mac-link"), there = folder("mac-link-there"), old = folder(`mac-link-there/${Bun.spawnSync(["/usr/bin/true"]).pid}-old`);
    const week = new Date(Date.now() - 8 * 86_400_000);
    utimesSync(old, week, week);
    symlinkSync(there, join(folder("mac-link/.omp/run"), "contained"));
    expect(prepareOmpDaemon(home, "darwin")).toBeUndefined();
    expect(readdirSync(there)).toEqual([basename(old)]);
    expect(planned(new SeatbeltBackend(() => true, () => true), home)).toBeNull();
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
// The CI step that has a sandbox sets LUCID_BOTH_PROGRAMS: nothing missing may skip there.
if (!box && process.env.LUCID_BOTH_PROGRAMS) throw new Error("no sandbox can be built on this machine");
if (!box && process.platform !== "win32") console.error("skipped: the rows with a real omp need a working sandbox (bubblewrap, or macOS outside another sandbox)");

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
  /** Writes where the caller runs, the daemon token it sees and, for a service, its process and its daemon's to `<marks>/<name>`. */
  const look = (marks: string, name: string) => `{ ${PLACE}; cat "\${OMP_DAEMON_DIR:-$HOME/.omp/run/daemon}/token"; echo; echo $$ $PPID; } > ${marks}/${name}`;
  const shell = (marks: string, name: string): Call => ["bash", { command: look(marks, name), i: "Looking" }];
  const served: string[] = [];
  const service = (marks: string, name: string, secs: number): Call => {
    served.push(join(marks, name));
    return ["bash", { command: `${look(marks, name)}; echo it-is-up; sleep ${secs}`, name, ready: { log: "it-is-up", timeout: 30 }, i: "Serving" }];
  };
  const seen = (marks: string, name: string) => { const [ns, token] = readFileSync(join(marks, name), "utf8").split("\n"); return { ns, token }; };

  // What `omp -p` serves outlives it, so the services and their daemons end here, while their folders are still there.
  afterAll(async () => {
    const pids = served.filter((f) => existsSync(f)).flatMap((f) => readFileSync(f, "utf8").trim().split("\n").at(-1)!.split(" ").map(Number));
    // Only a process that is still omp's: an ended one's number may be another's by now.
    const left = () => pids.filter((pid) => Bun.spawnSync(["ps", "-ww", "-o", "command=", "-p", String(pid)]).stdout.toString().includes("empty_bunfig.toml"));
    for (const signal of ["SIGTERM", "SIGKILL"] as const) {
      for (const pid of left()) try { process.kill(pid, signal); } catch { /* it has ended */ }
      for (let i = 0; i < 50 && left().length > 0; i++) await Bun.sleep(100);
    }
    expect(left()).toEqual([]);
  });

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

  test("a root that only an env file names is hidden, and the session's own daemon is still the usual one", async () => {
    const home = folder("envfile", "home"), ws = folder("envfile", "ws"), theirs = folder("envfile", "home/.pi/run/daemon");
    writeFileSync(join(home, ".env"), "PI_CONFIG_DIR=.pi\nOMP_DAEMON_TCP=127.0.0.1:9\n");
    writeFileSync(join(theirs, "token"), "host");
    const look: Call = ["bash", { command: `ls -A ${theirs}; echo listed; touch ${theirs}/daemon.sock`, i: "Looking" }];
    const said = await session(home, ws, true, [shell(ws, "shell"), service(ws, "inside", 1), look]);
    // On Linux the folder is there and empty; on macOS it can be neither listed nor written to.
    const [listing, touching] = said[2]!.split("listed");
    if (MAC) for (const answer of [listing, touching]) expect(answer).toContain("Operation not permitted");
    else expect(listing).toBe("");
    expect(listing).not.toContain("token");
    expect(seen(ws, "inside").ns).toBe(seen(ws, "shell").ns!);
    expect(readdirSync(theirs)).toEqual(["token"]);
  });

  test("a daemon told to use a folder of another session's name is refused, or its token cannot be read", () => {
    const home = folder("told", "home"), ws = folder("told", "ws");
    prepareOmpDaemon(home);
    for (const below of ["contained/x", "daemons/x", "daemon/x"]) for (const source of ["environment", "env file"]) {
      const theirs = folder("told", "home/.omp/run", below), token = join(theirs, "token");
      writeFileSync(token, "host");
      if (source === "environment") process.env.OMP_DAEMON_DIR = theirs; else writeFileSync(join(home, ".omp/.env"), `OMP_DAEMON_DIR=${theirs}\n`);
      try {
        const d = wrapForProfile({ argv: ["/bin/sh", "-c", `echo ran; cat ${token}`], caps: CAPS, ctx: { home, workspace: ws, proxy: PROXY }, resolution: { ok: true, backend: box!, disclosed: false } });
        if (d.action === "refuse") continue;
        const said = Bun.spawnSync([d.plan.cmd, ...d.plan.args]).stdout.toString();
        expect(said, `${below} (${source})`).toBe("ran\n");
      } finally { delete process.env.OMP_DAEMON_DIR; rmSync(join(home, ".omp/.env"), { force: true }); }
    }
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
