// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TERM.1 (ADR-0800): the Terminal panel's routes. Only the UI header token opens them and no agent route or tool
// reaches them; the folder policy, the environment scrub and the managed off switch apply at open; the stream
// replays and follows output; the missing sidecar is reported, never papered over. The sidecar is scripted here.

import { afterAll, describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import type { SecurityEventInput } from "./audit_export.ts";
import { CONTROLLER_ROUTES } from "./controller/routes.ts";
import { CHANNEL_ROUTES } from "./lane_channel.ts";
import type { ManagedConfig } from "./managed_config.ts";
import { encodeFrame, FRAME, TerminalHost, UNAVAILABLE, type PtyProcess } from "./terminal_host.ts";
import { endTerminal, handleTerminalRoutes, openTerminal, terminalBlocked, TERMINAL_ROUTES, type TerminalRouteDeps } from "./terminal_routes.ts";

const UI = "ui-token-0123456789abcdef0123456789abcdef";
const AGENT = "agent-token-0123456789abcdef0123456789ab";
const dirs: string[] = [];
afterAll(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });
const root = mkdtempSync(join(tmpdir(), "lucid-term-routes-"));
dirs.push(root);
const WS = join(root, "repo");
const WT = join(root, "repo.lucid-worktrees", "fix-login");
const OUTSIDE = join(root, "elsewhere");
for (const d of [WS, WT, OUTSIDE]) mkdirSync(d, { recursive: true });

interface Spawned { argv: string[]; env: Record<string, string>; writes: Uint8Array[]; send(kind: number, payload?: Uint8Array): void; finish(code: number): void }

function harness(opts: { managed?: ManagedConfig | null; binary?: string | null } = {}) {
  const spawned: Spawned[] = [];
  const events: SecurityEventInput[] = [];
  const audit = (e: SecurityEventInput): void => { events.push(e); };
  const host = new TerminalHost({
    audit,
    binary: () => (opts.binary === undefined ? "/x/lucid-pty" : opts.binary),
    spawn: (argv, env): PtyProcess => {
      let ctl!: ReadableStreamDefaultController<Uint8Array>;
      const { promise, resolve } = Promise.withResolvers<number>();
      const s: Spawned = {
        argv, env, writes: [],
        send: (kind, payload) => ctl.enqueue(encodeFrame(kind, payload)),
        finish: (code) => { try { ctl.close(); } catch { /* closed */ } resolve(code); },
      };
      spawned.push(s);
      return { write: (b) => { s.writes.push(b); }, end: () => {}, kill: () => s.finish(1), stdout: new ReadableStream({ start(c) { ctl = c; } }), exited: promise };
    },
  });
  const deps: TerminalRouteDeps = {
    uiToken: UI,
    lanes: () => [{ id: "lane-1", name: "Fix login", cwd: WT }],
    workspace: () => WS,
    managed: () => opts.managed ?? null,
    env: () => ({ ...process.env, LUCID_TOKEN: "lucid-secret", OMP_X: "o", ANTHROPIC_API_KEY: "sk-ant-secret", MY_SAVED_KEY: "saved-secret", ELECTRON_RUN_AS_NODE: "1" }),
    providerNames: () => ["MY_SAVED_KEY"],
    host,
    audit,
  };
  return { deps, host, spawned, events };
}

function req(path: string, body?: unknown, headers: Record<string, string> = { "x-lucid-token": UI }): Request {
  return new Request(`http://127.0.0.1:1${path}`, { method: body === undefined ? "GET" : "POST", headers: { "content-type": "application/json", ...headers }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });
}
async function call(deps: TerminalRouteDeps, path: string, body?: unknown) {
  const res = await handleTerminalRoutes(req(path, body), path.split("?")[0]!, deps);
  return { status: res!.status, json: await res!.json() };
}

describe("who can reach the terminal", () => {
  test("only the UI header token opens the routes; other paths pass through", async () => {
    const { deps } = harness();
    for (const p of TERMINAL_ROUTES) {
      expect((await handleTerminalRoutes(req(p, undefined, { "x-lucid-token": AGENT }), p, deps))!.status).toBe(403);
      expect((await handleTerminalRoutes(req(p, undefined, {}), p, deps))!.status).toBe(403);
      expect((await handleTerminalRoutes(new Request(`http://127.0.0.1:1${p}?t=${UI}`), p, deps))!.status).toBe(403);
    }
    expect(await handleTerminalRoutes(req("/api/fleet/spawn"), "/api/fleet/spawn", deps)).toBeNull();
  });

  test("no agent route, controller route, held-lane channel route or agent tool names a terminal path", () => {
    const dev = readFileSync(join(import.meta.dir, "dev.ts"), "utf8");
    const queryBlock = dev.slice(dev.indexOf("const QUERY_TOKEN_ROUTES"), dev.indexOf("]);", dev.indexOf("const QUERY_TOKEN_ROUTES")));
    expect(queryBlock.length).toBeGreaterThan(100);
    expect(queryBlock).not.toContain("/api/terminal");
    for (const p of TERMINAL_ROUTES) {
      expect(CONTROLLER_ROUTES.has(p)).toBe(false);
      expect(p in CHANNEL_ROUTES).toBe(false);
    }
    // The agent side (omp extensions, tools, the launcher) never calls the terminal.
    const walk = (dir: string): string[] => readdirSync(dir).flatMap((n) => {
      const p = join(dir, n);
      if (n === "node_modules" || n.startsWith(".")) return [];
      return statSync(p).isDirectory() ? walk(p) : /\.(ts|js|mjs)$/.test(n) ? [p] : [];
    });
    const hits = walk(join(import.meta.dir, "..", "harness")).filter((f) => readFileSync(f, "utf8").includes("/api/terminal"));
    expect(hits).toEqual([]);
  });
});

describe("opening a terminal", () => {
  test("the user's shell opens in the workspace with LUCID's tokens and provider keys scrubbed", async () => {
    const { deps, spawned } = harness();
    const r = await call(deps, "/api/terminal/open", { cols: 120, rows: 32 });
    expect(r.status).toBe(200);
    expect(r.json.data.terminal).toMatchObject({ cwd: WS, label: "repo", status: "running", origin: "user", cols: 120, rows: 32 });
    const s = spawned[0]!;
    expect(s.argv.slice(1, 4)).toEqual(["run", "--cwd", WS]);
    for (const k of ["LUCID_TOKEN", "OMP_X", "ANTHROPIC_API_KEY", "MY_SAVED_KEY", "ELECTRON_RUN_AS_NODE"]) expect(k in s.env).toBe(false);
    expect(Object.values(s.env).some((v) => v.includes("secret"))).toBe(false);
    expect(s.env.TERM).toBe("xterm-256color");
    deps.host!.killAll();
  });

  test("an agent's folder by laneId; a folder outside the workspace and agent folders is refused", async () => {
    const { deps, spawned } = harness();
    const lane = await call(deps, "/api/terminal/open", { laneId: "lane-1" });
    expect(lane.json.data.terminal).toMatchObject({ cwd: WT, label: "Fix login", laneId: "lane-1" });
    expect((await call(deps, "/api/terminal/open", { cwd: OUTSIDE })).status).toBe(403);
    expect((await call(deps, "/api/terminal/open", { laneId: "gone" })).status).toBe(404);
    expect(spawned).toHaveLength(1);
    deps.host!.killAll();
  });

  test("with no sidecar the panel is told the terminal is unavailable, and open refuses", async () => {
    const { deps } = harness({ binary: null });
    const get = await call(deps, "/api/terminal");
    expect(get.json.data).toMatchObject({ available: false, unavailable: UNAVAILABLE });
    const open = await call(deps, "/api/terminal/open", {});
    expect(open.status).toBe(503);
    expect(open.json.error).toBe(UNAVAILABLE);
  });

  test("managed policy off: the panel shows why, open refuses, and running terminals end", async () => {
    const on = harness();
    const opened = openTerminal(on.deps, {});
    expect(opened.ok).toBe(true);
    const off: TerminalRouteDeps = { ...on.deps, managed: () => ({ orgName: "Acme", terminal: { allow: false } }) };
    const get = await call(off, "/api/terminal");
    expect(get.json.data.policy).toMatchObject({ allowed: false, managed: true });
    expect(get.json.data.terminals).toHaveLength(0);
    expect(on.spawned[0]!.writes.some((w) => w[0] === FRAME.KILL)).toBe(true);
    const open = await call(off, "/api/terminal/open", {});
    expect(open.status).toBe(403);
    expect(open.json.error).toContain("Acme");
  });

  test("a regulated posture without TerminalAllow=1 refuses open, offers no shell and audits the refusal; allow true opens", async () => {
    const fips: ManagedConfig = { orgName: "Acme", security: { crypto: { requireFips: true } } };
    const reg = harness({ managed: fips });
    const get = await call(reg.deps, "/api/terminal");
    expect(get.json.data.policy).toMatchObject({ allowed: false, managed: true });
    expect(get.json.data.shell).toBe("");
    expect(get.json.data.terminals).toHaveLength(0);
    const open = await call(reg.deps, "/api/terminal/open", {});
    expect(open.status).toBe(403);
    expect(open.json.error).toBe(get.json.data.policy.reason);
    expect(openTerminal(reg.deps, { laneId: "lane-1" })).toEqual({ ok: false, status: 403, error: get.json.data.policy.reason });
    expect(reg.spawned).toHaveLength(0);
    expect(reg.events).toHaveLength(2);
    for (const e of reg.events) expect(e).toMatchObject({ category: "exec", type: "exec_decision", decision: "block", tool: "terminal" });
    expect(terminalBlocked(reg.deps)).toMatchObject({ managed: true });

    const allowed = harness({ managed: { ...fips, terminal: { allow: true } } });
    const r = openTerminal(allowed.deps, {});
    expect(r.ok).toBe(true);
    expect(allowed.spawned).toHaveLength(1);
    expect((await call(allowed.deps, "/api/terminal")).json.data.policy.allowed).toBe(true);
    allowed.deps.host!.killAll();
  });

  test("an open and its exit each emit one audit event, metadata only", async () => {
    const { deps, spawned, events } = harness();
    const r = openTerminal(deps, { laneId: "lane-1" });
    if (!r.ok) throw new Error(r.error);
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ category: "exec", type: "exec_decision", decision: "allow", tool: "terminal", sessionId: r.terminal.id });
    const { promise: exited, resolve } = Promise.withResolvers<void>();
    deps.host!.attach(r.terminal.id, 0, (e) => { if (e.t === "exit") resolve(); });
    spawned[0]!.send(FRAME.EXIT, new Uint8Array([3, 0, 0, 0]));
    spawned[0]!.finish(0);
    await exited;
    expect(events).toHaveLength(2);
    expect(events[1]).toMatchObject({ category: "exec", type: "exec_decision", decision: "allow", tool: "terminal", sessionId: r.terminal.id });
    for (const e of events) {
      expect(e.reason!.length).toBeLessThan(200);
      for (const p of [WS, WT, root]) expect(e.reason).not.toContain(p);
    }
    expect((await call(deps, "/api/terminal/open", { cwd: OUTSIDE })).status).toBe(403);
    expect(events).toHaveLength(3);
    expect(events[2]).toMatchObject({ decision: "block", tool: "terminal" });
    expect(events[2]!.reason).not.toContain(OUTSIDE);
  });

  test("the engine API runs a named program in an agent's folder for P-TERM.2, under the same policy", () => {
    const { deps, spawned } = harness();
    const node = process.execPath;
    const r = openTerminal(deps, { laneId: "lane-1", command: node, args: ["--version"], origin: "handoff", label: "Hand-off" });
    expect(r.ok && r.terminal).toMatchObject({ origin: "handoff", label: "Hand-off", cwd: WT });
    expect(spawned[0]!.argv.slice(-2)).toEqual([node, "--version"]);
    expect(openTerminal(deps, { cwd: OUTSIDE, command: node })).toMatchObject({ ok: false, status: 403 });
    deps.host!.killAll();
  });
});

describe("the stream and the controls", () => {
  test("output replays and follows as NDJSON until the exit; input, resize and kill reach the sidecar", async () => {
    const { deps, spawned } = harness();
    const id: string = (await call(deps, "/api/terminal/open", {})).json.data.terminal.id;
    const s = spawned[0]!;
    s.send(FRAME.OUTPUT, new TextEncoder().encode("first "));
    const res = (await handleTerminalRoutes(req(`/api/terminal/stream?id=${id}&from=0`), "/api/terminal/stream", deps))!;
    expect(res.headers.get("content-type")).toContain("ndjson");
    expect((await call(deps, "/api/terminal/input", { id, data: "echo hi\r" })).status).toBe(200);
    expect((await call(deps, "/api/terminal/resize", { id, cols: 90, rows: 20 })).status).toBe(200);
    expect(s.writes.map((w) => w[0])).toEqual([FRAME.INPUT, FRAME.RESIZE]);
    s.send(FRAME.OUTPUT, new TextEncoder().encode("second"));
    s.send(FRAME.EXIT, new Uint8Array([0, 0, 0, 0]));
    s.finish(0);
    const lines = (await res.text()).trim().split("\n").map((l) => JSON.parse(l) as { t: string; at?: number; d?: string; code?: number });
    const text = lines.filter((l) => l.t === "out").map((l) => Buffer.from(l.d!, "base64").toString("utf8")).join("");
    expect(text).toBe("first second");
    expect(lines.at(-1)).toMatchObject({ t: "exit", code: 0 });
    expect((await call(deps, "/api/terminal/input", { id, data: "late" })).status).toBe(409);
    expect((await call(deps, "/api/terminal/kill", { id })).json.data.killed).toBe(true);
    expect((await call(deps, "/api/terminal")).json.data.terminals).toHaveLength(0);
    expect((await call(deps, "/api/terminal/stream?id=t-000000000000")).status).toBe(404);
  });
});

// ── P-TERM.2 (ADR-0801) ────────────────────────────────────────────────────────────────────────────────

/** A program on disk named `name` in its own folder (a .cmd on Windows, an executable script elsewhere). */
function fakeProgram(name: string): { dir: string; path: string } {
  const dir = join(root, `bin-${name}`);
  mkdirSync(dir, { recursive: true });
  const path = join(dir, process.platform === "win32" ? `${name}.cmd` : name);
  writeFileSync(path, process.platform === "win32" ? "@echo off\r\n" : "#!/bin/sh\n");
  chmodSync(path, 0o755);
  return { dir, path };
}

describe("the engine API for P-TERM.2", () => {
  test("why no terminal can open: managed policy (named) or no helper", () => {
    expect(terminalBlocked(harness().deps)).toBeNull();
    expect(terminalBlocked(harness({ binary: null }).deps)).toEqual({ reason: UNAVAILABLE, managed: false });
    expect(terminalBlocked(harness({ managed: { orgName: "Acme", terminal: { allow: false } } }).deps)).toEqual({ reason: "Acme turned the built-in terminal off.", managed: true });
  });

  test("an outside agent's environment replaces the engine's, is scrubbed again, and resolves the command on its own PATH", async () => {
    const { deps, spawned } = harness();
    const cli = fakeProgram("codex");
    const env = { PATH: cli.dir, ...(process.platform === "win32" ? { ComSpec: process.env.ComSpec, SystemRoot: process.env.SystemRoot } : {}), ONLY_MINE: "1", LUCID_SNEAKY: "t", OPENAI_API_KEY: "sk-x" };
    const r = openTerminal(deps, { laneId: "lane-1", command: "codex", args: ["--sandbox", "workspace-write"], env, origin: "handoff", outsideGate: true, label: "Codex" });
    expect(r.ok && r.terminal).toMatchObject({ label: "Codex", cwd: WT, origin: "handoff", outsideGate: true });
    const s = spawned[0]!;
    expect(s.argv).toContain(cli.path);
    expect(s.argv.slice(-2)).toEqual(["--sandbox", "workspace-write"]);
    expect(s.env.ONLY_MINE).toBe("1");
    for (const k of ["LUCID_SNEAKY", "OPENAI_API_KEY", "LUCID_TOKEN", "ANTHROPIC_API_KEY", "MY_SAVED_KEY"]) expect(k in s.env).toBe(false);
    // The panel lists it with the label its tab shows.
    expect((await call(deps, "/api/terminal")).json.data.terminals[0]).toMatchObject({ outsideGate: true });
    // An ordinary terminal carries no label.
    const plain = openTerminal(deps, {});
    if (!plain.ok) throw new Error(plain.error);
    expect("outsideGate" in plain.terminal).toBe(false);
    deps.host!.killAll();
  });

  test("`enforce` runs before every request", async () => {
    let enforced = 0;
    const { deps } = harness();
    await call({ ...deps, enforce: () => { enforced++; } }, "/api/terminal");
    expect(enforced).toBe(1);
    deps.host!.killAll();
  });

  test("endTerminal ends the program and resolves once it is gone, or false when it is not confirmed in time", async () => {
    const { deps, spawned } = harness();
    const a = openTerminal(deps, {});
    const b = openTerminal(deps, {});
    if (!a.ok || !b.ok) throw new Error("not opened");
    const ending = endTerminal(a.terminal.id, 2000, deps.host);
    expect(spawned[0]!.writes.some((w) => w[0] === FRAME.KILL)).toBe(true);
    spawned[0]!.send(FRAME.EXIT, new Uint8Array([0, 0, 0, 0]));
    spawned[0]!.finish(0);
    expect(await ending).toBe(true);
    expect(await endTerminal(b.terminal.id, 30, deps.host)).toBe(false);
    expect(await endTerminal("t-000000000000", 30, deps.host)).toBe(true);
    spawned[1]!.finish(1);
  });
});

