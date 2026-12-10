// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-XCLI.1 (ADR-0791): outside-agent lanes end to end against the fake ACP agent fixture, put on PATH under Claude
// Code's adapter name the way npm installs it (a .cmd shim on Windows), in a real git repository: real detection,
// real launch, a real worktree, the scrubbed environment, approval asks, confinement and policy at every prompt.
// P-TERM.2 (ADR-0801): the plain CLI in a scripted Terminal panel (Start in terminal, Continue in terminal), same rules.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import type { SecurityEventInput } from "./audit_export.ts";
import { detectAgents, type PolicyView } from "./external_agents.ts";
import { ExternalLaneManager, type XLaneDeps, type XTerminal } from "./external_lanes.ts";
import type { XLaneView } from "./external_lane_view.ts";
import { writeAgentShim, writeCliShim } from "./scripts/fixtures/xagent/shim.mjs"; // plain .mjs: the demo (run by node) shares it

const T = 60_000;
const ALLOWED: PolicyView = { allowed: true, reason: "", managed: false, enabled: true };
const OFF: PolicyView = { allowed: false, reason: "Outside agents are off. Turn them on to start one.", managed: false, enabled: false };

let root = "";
let repo = "";
let bin = "";
let authBin = "";
let cliBin = "";
let badIdBin = "";
let policy: PolicyView = ALLOWED;
/** The SecurityEvents the manager under test emitted (its `audit` seam), newest last. */
let events: SecurityEventInput[] = [];

function git(cwd: string, ...args: string[]): string {
  const r = Bun.spawnSync(["git", "-c", "user.name=xcli test", "-c", "user.email=xcli@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
  return r.stdout.toString().trim();
}

const real = (p: string) => realpathSync.native(p).toLowerCase();

function manager(over: Partial<XLaneDeps> = {}, pathDir = bin): ExternalLaneManager {
  return new ExternalLaneManager({
    detect: () => detectAgents({ platform: process.platform, path: pathDir, pathExt: ".EXE;.CMD" }),
    policy: () => policy,
    workspace: () => repo,
    env: () => process.env,
    audit: (e) => { events.push(e); },
    ...over,
  });
}

/** Poll the lane view until `ok`: the agent is a real child process and the manager exposes views, not events (the
 *  panel polls the same way), so there is no promise to await. The 25 ms step only bounds latency, never a guess. */
async function until(m: ExternalLaneManager, id: string, ok: (l: XLaneView) => boolean, what: string, ms = 30_000): Promise<XLaneView> {
  const end = Date.now() + ms;
  for (;;) {
    const l = m.list().find((x) => x.id === id);
    if (l && ok(l)) return l;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${JSON.stringify(l)}`);
    await Bun.sleep(25);
  }
}

async function started(m: ExternalLaneManager): Promise<XLaneView> {
  const r = await m.spawn("claude");
  if (!r.ok) throw new Error(r.reason);
  return until(m, r.lane.id, (l) => l.status === "ready", "the handshake");
}

async function turn(m: ExternalLaneManager, id: string, text: string) {
  expect(m.prompt(id, text)).toEqual({ ok: true });
  const l = await until(m, id, (x) => x.status === "ready" && x.turns.at(-1)?.prompt === text && x.turns.at(-1)?.stopReason !== undefined, `the turn "${text}"`);
  return l.turns.at(-1)!;
}

// The engine's process env as LUCID leaves it: provider keys pushed in by settings_store.applyEnv, LUCID's and omp's
// tokens, a proxy with credentials. Set on the REAL process.env, so an agent that inherited it would report them.
const CANARIES: Record<string, string> = { ANTHROPIC_API_KEY: "sk-ant-canary", OPENAI_API_KEY: "sk-canary", LUCID_UI_TOKEN: "canary", OMP_SECRET_TOKEN: "canary", HTTPS_PROXY: "http://user:pw@proxy.invalid" };
const ENV_BEFORE = Object.fromEntries(Object.keys(CANARIES).map((k) => [k, process.env[k]]));

beforeAll(() => {
  Object.assign(process.env, CANARIES);
  root = mkdtempSync(join(tmpdir(), "lucid-xcli-lanes-"));
  repo = join(root, "repo");
  mkdirSync(repo, { recursive: true });
  writeFileSync(join(repo, "README.md"), "# sample\n");
  git(repo, "init", "-q", "-b", "main");
  git(repo, "add", "-A");
  git(repo, "commit", "-q", "-m", "init");
  bin = join(root, "bin");
  authBin = join(root, "bin-auth");
  writeAgentShim(bin, "claude-agent-acp", process.execPath);
  writeAgentShim(authBin, "claude-agent-acp", process.execPath, ["--need-auth"]);
  // P-TERM.2: the plain CLIs (Claude Code's with its adapter beside it in `bin`; Codex's without one), and an adapter
  // that reports a session id no command line may carry.
  cliBin = join(root, "bin-cli");
  badIdBin = join(root, "bin-bad-id");
  writeCliShim(cliBin, "claude", process.execPath);
  writeCliShim(cliBin, "codex", process.execPath);
  writeAgentShim(badIdBin, "claude-agent-acp", process.execPath, ["--session-id=--dangerously-skip-permissions"]);
});
afterAll(() => {
  for (const [k, v] of Object.entries(ENV_BEFORE)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
});

describe("outside-agent lanes", () => {
  test("policy off: spawn is refused and no lane or worktree is made", async () => {
    policy = OFF;
    events = [];
    try {
      const m = manager();
      expect(await m.spawn("claude")).toEqual({ ok: false, reason: OFF.reason });
      expect(m.list()).toEqual([]);
      expect(git(repo, "worktree", "list").split("\n")).toHaveLength(1);
      // The refusal is in the audit trail: one block, naming the agent.
      expect(events.map((e) => [e.category, e.type, e.decision, e.tool])).toEqual([["exec", "exec_decision", "block", "outside-agent:claude"]]);
    } finally { policy = ALLOWED; }
  }, T);

  test("a workspace that is not a git repository is refused: outside agents run only in their own worktree", async () => {
    const plain = join(root, "plain");
    mkdirSync(plain, { recursive: true });
    const r = await manager({ workspace: () => plain }).spawn("claude");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toContain("own git worktree");
  }, T);

  test("messages flow, in the lane's own worktree, with none of LUCID's secrets in the agent's environment", async () => {
    const m = manager();
    const lane = await started(m);
    expect(lane.outsideGate).toBe(true);
    expect(lane.branch).toMatch(/^lucid\/claude-agent-[0-9a-f]{6}$/);
    expect(real(lane.cwd).startsWith(real(join(root, "repo.lucid-worktrees")))).toBe(true);
    const t = await turn(m, lane.id, "hello there");
    expect(t.stopReason).toBe("end_turn");
    expect(t.text).toContain("Echo: hello there");
    expect(t.text).toContain("env=clean");
    const cwd = /cwd=([^|]+?) \|/.exec(t.text)?.[1] ?? "";
    expect(real(cwd)).toBe(real(lane.cwd));
    expect(t.thinking).toBe("Reading the task.");
    expect(t.steps).toEqual([{ id: "read-1", title: "Read README.md", status: "done" }]);
    expect(t.plan).toEqual([{ content: "Answer the prompt", status: "completed" }]);
    await m.stop(lane.id);
  }, T);

  test("an approval ask inside the worktree waits for the user, and Allow always is never offered", async () => {
    const m = manager();
    const lane = await started(m);
    expect(m.prompt(lane.id, "edit it [ask]")).toEqual({ ok: true });
    const asking = await until(m, lane.id, (l) => l.status === "needs-approval", "the ask");
    expect(asking.ask?.title).toBe("Edit notes.txt");
    expect(asking.ask?.options.map((o) => o.kind)).toEqual(["allow_once", "reject_once"]);
    expect(m.answer(lane.id, asking.ask!.id, "always")).toEqual({ ok: false, reason: "Not one of the offered answers." });
    expect(m.answer(lane.id, asking.ask!.id, "allow")).toEqual({ ok: true });
    const done = await until(m, lane.id, (l) => l.status === "ready" && !!l.turns.at(-1)?.stopReason, "the answered turn");
    expect(done.turns.at(-1)!.text).toContain("permission=selected:allow");
    await m.stop(lane.id);
  }, T);

  test("an unanswered ask is denied when it times out (fail-closed)", async () => {
    const m = manager({ approvalMs: 300 });
    const lane = await started(m);
    const t = await turn(m, lane.id, "edit it [ask]");
    expect(t.text).toContain("permission=selected:reject");
    await m.stop(lane.id);
  }, T);

  test("an ask that reaches outside the worktree is refused without being shown; client fs is never offered", async () => {
    const m = manager();
    const lane = await started(m);
    const t = await turn(m, lane.id, "escape [outside] [fs]");
    expect(t.text).toContain("permission=selected:reject");
    expect(t.text).toContain("fs=refused");
    expect(t.steps.filter((s) => s.status === "refused").map((s) => s.title)).toEqual([
      expect.stringContaining("Refused: Edit a file outside reaches outside its worktree"),
      expect.stringContaining("Refused fs/read_text_file"),
    ]);
    expect(m.list()[0]!.ask).toBeNull();
    await m.stop(lane.id);
  }, T);

  test("policy is checked again at every prompt: a refused prompt is audited and ends the session, keeping its branch", async () => {
    const m = manager();
    const lane = await started(m);
    events = [];
    policy = OFF;
    try {
      const r = m.prompt(lane.id, "still there?");
      expect(r.ok).toBe(false);
      if (!r.ok) expect(r.reason).toContain(OFF.reason);
    } finally { policy = ALLOWED; }
    const ended = await until(m, lane.id, (l) => l.status === "stopped" && l.closed, "the policy stop");
    expect(ended.error).toContain(OFF.reason); // the card says why it stopped
    expect(ended.turns).toEqual([]); // the refused prompt never reached the agent
    expect(git(repo, "branch", "--list", lane.branch)).toContain(lane.branch);
    const mine = events.filter((e) => e.reason?.includes(lane.id));
    expect(mine.map((e) => [e.decision, e.severity, e.tool])).toEqual([["block", "medium", "outside-agent:claude"], ["allow", "info", "outside-agent:claude"]]);
    expect(JSON.stringify(mine)).not.toContain("still there?");
    expect(m.prompt(lane.id, "after the stop")).toMatchObject({ ok: false });
  }, T);

  test("a session leaves an audit trail: exactly one start and one end event, naming the agent, with no content", async () => {
    events = [];
    const m = manager();
    const lane = await started(m);
    const t = await turn(m, lane.id, "the canary words xq7");
    expect(t.text).toContain("Echo: the canary words xq7");
    const r = await m.stop(lane.id);
    expect(r.ok).toBe(true);
    await m.stop(lane.id); // a second Stop is not a second end
    const mine = events.filter((e) => e.reason?.includes(lane.id));
    expect(mine.map((e) => [e.category, e.type, e.decision, e.severity, e.tool])).toEqual([
      ["exec", "exec_decision", "allow", "medium", "outside-agent:claude"],
      ["exec", "exec_decision", "allow", "info", "outside-agent:claude"],
    ]);
    const text = JSON.stringify(mine);
    for (const content of ["canary words", "Echo:", lane.worktree, lane.cwd, "README"]) expect(text).not.toContain(content);
    for (const e of mine) expect((e.reason ?? "").length).toBeLessThanOrEqual(200);
  }, T);

  test("Cancel stops a running turn", async () => {
    const m = manager();
    const lane = await started(m);
    expect(m.prompt(lane.id, "wait [hang]")).toEqual({ ok: true });
    await until(m, lane.id, (l) => l.status === "working", "the hanging turn");
    expect(m.cancel(lane.id)).toEqual({ ok: true });
    const done = await until(m, lane.id, (l) => l.status === "ready" && l.turns.at(-1)?.stopReason === "cancelled", "the cancel");
    expect(done.turns).toHaveLength(1);
    await m.stop(lane.id);
  }, T);

  test("Stop ends the agent, closes the worktree and keeps the branch; Dismiss forgets the lane", async () => {
    const m = manager();
    const lane = await started(m);
    expect(m.remove(lane.id)).toEqual({ ok: false, reason: "Stop the agent first." });
    const r = await m.stop(lane.id);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.lane).toMatchObject({ status: "stopped", closed: true });
    expect(r.lane.note).toContain(lane.branch);
    expect(existsSync(lane.worktree)).toBe(false);
    expect(git(repo, "branch", "--list", lane.branch)).toContain(lane.branch);
    expect(m.remove(lane.id)).toEqual({ ok: true });
    expect(m.list()).toEqual([]);
  }, T);

  test("an agent that needs sign-in ends as a closed error naming how to sign in, with its worktree removed", async () => {
    const m = manager({}, authBin);
    const r = await m.spawn("claude");
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const l = await until(m, r.lane.id, (x) => x.status === "error", "the auth failure");
    expect(l.closed).toBe(true);
    expect(l.error).toContain("needs you to sign in");
    expect(l.error).toContain("/login");
    expect(existsSync(r.lane.worktree)).toBe(false);
  }, T);
});

// ── P-TERM.2 (ADR-0801): the plain CLI in a Terminal panel tab ──────────────────────────────────────────

type OpenReq = Parameters<XTerminal["open"]>[0];

/** A scripted Terminal panel: records what it was asked to run; `live` is what still runs. */
function fakeTerminal(over: Partial<XTerminal> = {}) {
  const opened: OpenReq[] = [];
  const live = new Set<string>();
  const ended: string[] = [];
  const term: XTerminal = {
    blocked: () => null,
    open: (r) => { opened.push(r); const id = `t-${opened.length.toString(16).padStart(12, "0")}`; live.add(id); return { ok: true, id }; },
    alive: (id) => live.has(id),
    end: async (id) => { ended.push(id); live.delete(id); return true; },
    ...over,
  };
  return { term, opened, live, ended };
}

/** The engine's env (canaries included) with PATH holding exactly `dirs`. */
function envWithPath(...dirs: string[]): Record<string, string | undefined> {
  const out: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(process.env)) if (k.toLowerCase() !== "path") out[k] = v;
  out.PATH = dirs.join(delimiter);
  return out;
}

const worktrees = () => git(repo, "worktree", "list").split("\n").length;
const cliName = (p: string) => p.split(/[\\/]/).pop()!.replace(/\.cmd$/i, "");

describe("outside agents in a terminal (P-TERM.2)", () => {
  test("Start in terminal: a CLI without its adapter runs in its own worktree, with the allowlisted environment", async () => {
    const t = fakeTerminal();
    const m = manager({ terminal: t.term, env: () => envWithPath(cliBin) }, cliBin);
    expect(detectAgents({ platform: process.platform, path: cliBin, pathExt: ".EXE;.CMD" }).find((a) => a.id === "codex")!.status).toBe("no-adapter");
    const r = await m.startInTerminal("codex");
    if (!r.ok) throw new Error(r.reason);
    expect(r.lane).toMatchObject({ mode: "terminal", status: "terminal", outsideGate: true, label: "Codex" });
    expect(r.lane.terminalId).toBe("t-000000000001");
    const o = t.opened[0]!;
    expect(real(o.cwd)).toBe(real(r.lane.cwd));
    expect(real(o.cwd).startsWith(real(join(root, "repo.lucid-worktrees")))).toBe(true);
    expect(cliName(o.command)).toBe("codex");
    expect(o.command.startsWith(cliBin)).toBe(true);
    expect(o.args).toEqual(["--sandbox", "workspace-write"]);
    expect(o.laneId).toBe(r.lane.id);
    for (const k of Object.keys(CANARIES)) expect(k in o.env).toBe(false);
    expect(Object.values(o.env).some((v) => v.includes("canary"))).toBe(false);
    expect(o.env.PATH ?? o.env.Path).toBe(cliBin);
    expect(o.env.INITIAL_AGENT_MODE).toBe("workspace-write");
    // LUCID talks to it only through the terminal: no prompt, no cancel.
    expect(m.prompt(r.lane.id, "hi")).toEqual({ ok: false, reason: "This agent runs in the Terminal panel now: type to it there." });
    expect(m.cancel(r.lane.id).ok).toBe(false);
    // The CLI quit in its tab: the card waits for Stop, which ends the terminal and keeps the branch.
    t.live.delete(r.lane.terminalId);
    expect(m.list()[0]).toMatchObject({ status: "ended", note: expect.stringContaining(r.lane.branch) });
    const s = await m.stop(r.lane.id);
    expect(s.ok && s.lane).toMatchObject({ status: "stopped", closed: true, terminalId: "" });
    expect(t.ended).toEqual([r.lane.terminalId]);
    expect(existsSync(r.lane.worktree)).toBe(false);
    expect(git(repo, "branch", "--list", r.lane.branch)).toContain(r.lane.branch);
  }, T);

  test("refused before any worktree: outside agents off, the terminal off by policy or missing, the CLI not on PATH", async () => {
    const before = worktrees();
    policy = OFF;
    try {
      expect(await manager({ terminal: fakeTerminal().term, env: () => envWithPath(cliBin) }, cliBin).startInTerminal("codex")).toEqual({ ok: false, reason: OFF.reason });
    } finally { policy = ALLOWED; }
    const managedOff = fakeTerminal({ blocked: () => "Acme turned the built-in terminal off." });
    expect(await manager({ terminal: managedOff.term, env: () => envWithPath(cliBin) }, cliBin).startInTerminal("codex")).toEqual({ ok: false, reason: "Acme turned the built-in terminal off." });
    expect(managedOff.opened).toEqual([]);
    expect(await manager({ env: () => envWithPath(cliBin) }, cliBin).startInTerminal("codex")).toMatchObject({ ok: false, reason: expect.stringContaining("not available") });
    expect(await manager({ terminal: fakeTerminal().term, env: () => envWithPath(bin) }, bin).startInTerminal("codex")).toMatchObject({ ok: false, reason: expect.stringContaining("codex was not found on PATH") });
    expect(worktrees()).toBe(before);
  }, T);

  test("a terminal session is audited: one start and one end event with the agent id, a block for a refused start, no content", async () => {
    const events: SecurityEventInput[] = [];
    const audit = (e: SecurityEventInput): void => { events.push(e); };
    const t = fakeTerminal();
    const m = manager({ terminal: t.term, env: () => envWithPath(cliBin), audit }, cliBin);
    const r = await m.startInTerminal("codex");
    if (!r.ok) throw new Error(r.reason);
    expect(events).toEqual([expect.objectContaining({ category: "exec", type: "exec_decision", decision: "allow", tool: "outside-agent:codex" })]);
    t.live.delete(r.lane.terminalId);
    m.list();
    m.list();
    await m.stop(r.lane.id);
    expect(events).toHaveLength(2);
    expect(events[1]).toMatchObject({ category: "exec", type: "exec_decision", decision: "allow", tool: "outside-agent:codex" });
    for (const e of events) for (const leak of [r.lane.worktree, r.lane.cwd, cliBin]) expect(e.reason).not.toContain(leak);

    events.length = 0;
    const off = fakeTerminal({ blocked: () => "Acme turned the built-in terminal off." });
    const refused = await manager({ terminal: off.term, env: () => envWithPath(cliBin), audit }, cliBin).startInTerminal("codex");
    expect(refused).toEqual({ ok: false, reason: "Acme turned the built-in terminal off." });
    expect(events).toEqual([expect.objectContaining({ decision: "block", tool: "outside-agent:codex" })]);
  }, T);

  test("the hand-off to a terminal is audited as a terminal session start, and its end when Stop ends it", async () => {
    const events: SecurityEventInput[] = [];
    const t = fakeTerminal();
    const m = manager({ terminal: t.term, env: () => envWithPath(cliBin), audit: (e) => { events.push(e); } });
    const lane = await started(m);
    await turn(m, lane.id, "secret prompt text");
    const allows = () => events.filter((e) => e.decision === "allow" && e.tool === "outside-agent:claude").length;
    const before = allows();
    const r = await m.toTerminal(lane.id);
    if (!r.ok) throw new Error(r.reason);
    const afterStart = allows();
    expect(afterStart).toBeGreaterThan(before);
    await m.stop(lane.id);
    expect(allows()).toBeGreaterThan(afterStart);
    for (const e of events) expect(e.reason ?? "").not.toContain("secret prompt text");
  }, T);

  test("outside agents turned off ends their terminals at once; the worktree waits for Stop", async () => {
    const t = fakeTerminal();
    const m = manager({ terminal: t.term, env: () => envWithPath(cliBin) }, cliBin);
    const r = await m.startInTerminal("codex");
    if (!r.ok) throw new Error(r.reason);
    m.enforcePolicy();
    expect(t.ended).toEqual([]);
    policy = OFF;
    try { m.enforcePolicy(); } finally { policy = ALLOWED; }
    expect(t.ended).toEqual([r.lane.terminalId]);
    expect(m.list()[0]).toMatchObject({ status: "ended", error: expect.stringContaining(OFF.reason) });
    expect(existsSync(r.lane.worktree)).toBe(true);
    await m.stop(r.lane.id);
    expect(existsSync(r.lane.worktree)).toBe(false);
  }, T);

  test("Continue in terminal: the chat stops and the CLI resumes the same conversation, by its id, in the same worktree", async () => {
    const t = fakeTerminal();
    const m = manager({ terminal: t.term, env: () => envWithPath(cliBin) });
    const lane = await started(m);
    // Not while a turn runs: the user waits or cancels first, and the chat is untouched.
    expect(m.prompt(lane.id, "wait [hang]")).toEqual({ ok: true });
    await until(m, lane.id, (l) => l.status === "working", "the hanging turn");
    expect(await m.toTerminal(lane.id)).toMatchObject({ ok: false, reason: expect.stringContaining("Wait for its turn") });
    expect(m.cancel(lane.id)).toEqual({ ok: true });
    await until(m, lane.id, (l) => l.status === "ready", "the cancel");
    await turn(m, lane.id, "hello there");
    const r = await m.toTerminal(lane.id);
    if (!r.ok) throw new Error(r.reason);
    expect(r.lane).toMatchObject({ mode: "terminal", status: "terminal", worktree: lane.worktree, branch: lane.branch, note: expect.stringContaining("resumed this conversation") });
    expect(r.lane.turns.map((x) => x.prompt)).toEqual(["wait [hang]", "hello there"]);
    const o = t.opened[0]!;
    expect(cliName(o.command)).toBe("claude");
    expect(o.args).toEqual(["--resume", "xagent-session-1"]);
    expect(real(o.cwd)).toBe(real(lane.cwd));
    for (const k of Object.keys(CANARIES)) expect(k in o.env).toBe(false);
    expect(m.prompt(lane.id, "still there?").ok).toBe(false);
    expect((await m.toTerminal(lane.id)).ok).toBe(false);
    const s = await m.stop(lane.id);
    expect(s.ok && s.lane).toMatchObject({ status: "stopped", closed: true });
    expect(t.ended).toEqual([r.lane.terminalId]);
    expect(existsSync(lane.worktree)).toBe(false);
  }, T);

  test("with no conversation yet it opens a fresh CLI session, and says so", async () => {
    const t = fakeTerminal();
    const m = manager({ terminal: t.term, env: () => envWithPath(cliBin) });
    const lane = await started(m);
    const r = await m.toTerminal(lane.id);
    if (!r.ok) throw new Error(r.reason);
    expect(t.opened[0]!.args).toEqual([]);
    expect(r.lane.note).toContain("a new claude session");
    await m.stop(lane.id);
  }, T);

  test("a refusal leaves the chat as it was: the terminal off, or a session id no command line may carry", async () => {
    const off = fakeTerminal({ blocked: () => "Acme turned the built-in terminal off." });
    const m = manager({ terminal: off.term, env: () => envWithPath(cliBin) });
    const lane = await started(m);
    await turn(m, lane.id, "first");
    expect(await m.toTerminal(lane.id)).toEqual({ ok: false, reason: "Acme turned the built-in terminal off." });
    policy = OFF;
    try { expect(await m.toTerminal(lane.id)).toEqual({ ok: false, reason: OFF.reason }); } finally { policy = ALLOWED; }
    expect((await turn(m, lane.id, "still here")).text).toContain("Echo: still here");
    await m.stop(lane.id);

    const t = fakeTerminal();
    const bad = manager({ terminal: t.term, env: () => envWithPath(cliBin) }, badIdBin);
    const l2 = await started(bad);
    await turn(bad, l2.id, "hello");
    expect(await bad.toTerminal(l2.id)).toMatchObject({ ok: false, reason: expect.stringContaining("will not pass") });
    expect(t.opened).toEqual([]);
    expect((await turn(bad, l2.id, "chat goes on")).text).toContain("Echo: chat goes on");
    await bad.stop(l2.id);
  }, T);
});
