// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/acp_backend_recovery.test.ts - P-RECOVER.1 (ADR-0385): the REAL Backend singleton driving a REAL
// fake ACP agent subprocess (harness/mcp/testing/fake_acp_agent.ts), through the same ompBin() resolution,
// spawn, handshake and session calls production uses.
//
// The fake is reached through an executable wrapper, because spawn() cannot run a script directly on
// Windows: the repo's own Bun shim (node_modules/.bin/omp.exe + omp.bunx) is copied into a temp
// node_modules/.bin, and the file it launches (@oh-my-pi/pi-coding-agent/dist/cli.js, relative to the shim)
// is our wrapper. On POSIX the wrapper is a `#!/usr/bin/env bun` script. The wrapper:
//   - answers `--version` (ompBin() probes it),
//   - appends every ACP method it receives to a trace file (pid, method, sessionId), so a test can see what
//     the backend actually asked the agent to do,
//   - writes its pid to a file (the Windows tree-kill check), and
//   - either runs the harness fake agent, or a minimal agent whose session/load errors (FAKE_LOAD_FAIL=1) or whose
//     sessions begin on a model of its own, take that many ms to switch, and answer with the name of the model they
//     are on (FAKE_MODEL_SWITCH_MS).
//
// Isolation: HOME/USERPROFILE and LUCID_GUI_SETTINGS_FILE point at a temp dir before the backend module is
// imported, and the incident directory / acp log are injected through configureRecovery.

import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { pathToFileURL } from "node:url";
import { resetSandboxStatus } from "./sandbox_status.ts";
import { listIncidents } from "./incident_store.ts"; // no HOME-derived state at module load, so static is safe
import { createAutomation } from "./automations.ts"; // pure store: workspace paths are per-call arguments
import { saveSpecFile } from "../harness/agent/file_store.ts"; // same: no HOME-derived state at module load
import { newSpecId, SPEC_VERSION, type AgentSpec } from "../harness/agent/spec.ts";

const REPO = join(import.meta.dir, "..");
const FAKE_AGENT = join(REPO, "harness", "mcp", "testing", "fake_acp_agent.ts");
const ROOT = mkdtempSync(join(tmpdir(), "lucid-recover-"));
const HOME = join(ROOT, "home");
const WS = join(ROOT, "ws");
const INCIDENTS = join(ROOT, "incidents");
const TRACE = join(ROOT, "trace.log");
const PIDS = join(ROOT, "pids.log");
mkdirSync(join(HOME, ".omp"), { recursive: true });
mkdirSync(WS, { recursive: true });
// bun test runs every file in ONE process, so the overrides below must be undone in afterAll or later
// files would read a deleted temp HOME.
const ENV_KEYS = ["HOME", "USERPROFILE", "LUCID_GUI_SETTINGS_FILE", "FAKE_TRACE_FILE", "FAKE_PID_FILE", "LUCID_OMP_BIN", "FAKE_ACP_MODE", "FAKE_ACP_MODEL", "FAKE_LOAD_FAIL", "FAKE_TOOL_CHILD", "FAKE_MODEL_SWITCH_MS"] as const;
const ENV_BEFORE = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
process.env.HOME = HOME;
process.env.USERPROFILE = HOME;
process.env.LUCID_GUI_SETTINGS_FILE = join(HOME, ".omp", "lucid-gui.json");
writeFileSync(process.env.LUCID_GUI_SETTINGS_FILE, JSON.stringify({ workspace: WS }));
process.env.FAKE_TRACE_FILE = TRACE;
process.env.FAKE_PID_FILE = PIDS;

const WRAPPER = `
import { appendFileSync } from "node:fs";
import { reportStarted } from ${JSON.stringify(pathToFileURL(join(REPO, "harness", "mcp", "testing", "fake_started.ts")).href)};
import { spawn } from "node:child_process";
if (process.argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }
if (process.env.FAKE_PID_FILE) appendFileSync(process.env.FAKE_PID_FILE, process.pid + "\\n");
if (process.env.FAKE_TOOL_CHILD === "1") {
  // Stands in for a tool the agent is running (a build, a dev server): it ignores stdin, so the agent's
  // own exit on stdin EOF does not end it.
  const tool = spawn(process.execPath, ["-e", "await Bun.sleep(60000)"], { stdio: "ignore", windowsHide: true });
  appendFileSync(process.env.FAKE_PID_FILE, "tool " + tool.pid + "\\n");
}
if (process.env.FAKE_LOAD_FAIL === "1") {
  let buf = "";
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (c) => {
    buf += c;
    let nl;
    while ((nl = buf.indexOf("\\n")) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1);
      let m; try { m = JSON.parse(line); } catch { continue; }
      if (m.id === undefined || !m.method) continue;
      const reply = m.method === "session/load" ? { error: { code: -32002, message: "Session not found" } }
        : { result: m.method === "initialize" ? { protocolVersion: 1, agentCapabilities: {} } : m.method === "session/new" ? { sessionId: "fresh-session-2" } : {} };
      if (reply.result?.sessionId) reportStarted(reply.result.sessionId);
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: m.id, ...reply }) + "\\n");
    }
  });
} else if (process.env.FAKE_MODEL_SWITCH_MS) {
  let buf = "", model = "acme/own";
  const say = (o) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...o }) + "\\n");
  const options = () => ({ configOptions: [{ id: "model", currentValue: model, options: ["acme/own", "acme/chosen"].map((value) => ({ value, name: value })) }] });
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (c) => {
    buf += c;
    let nl;
    while ((nl = buf.indexOf("\\n")) >= 0) {
      const m = JSON.parse(buf.slice(0, nl)); buf = buf.slice(nl + 1);
      if (m.id === undefined) continue;
      if (m.method === "session/set_config_option" && process.env.FAKE_MODEL_SWITCH_MS === "refuse") { say({ id: m.id, error: { code: -32000, message: "no" } }); continue; }
      if (m.method === "session/set_config_option") {
        setTimeout(() => { model = m.params.value; say({ method: "session/update", params: { sessionId: m.params.sessionId, update: { sessionUpdate: "config_option_update", ...options() } } }); say({ id: m.id, result: options() }); }, Number(process.env.FAKE_MODEL_SWITCH_MS));
        continue;
      }
      if (m.method === "session/new") { model = "acme/own"; say({ id: m.id, result: { sessionId: "models-1", ...options() } }); reportStarted("models-1"); continue; }
      // A loaded session's extensions report too, or the engine waits for them (session_start.ts).
      if (m.method === "session/load") { model = "acme/own"; reportStarted(m.params.sessionId); say({ id: m.id, result: options() }); continue; }
      if (m.method === "session/prompt") {
        say({ method: "session/update", params: { sessionId: "models-1", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "by " + model } } } });
        say({ id: m.id, result: { stopReason: "end_turn" } });
        continue;
      }
      say({ id: m.id, result: m.method === "initialize" ? { protocolVersion: 1, agentCapabilities: {} } : {} });
    }
  });
} else {
  await import(${JSON.stringify(pathToFileURL(FAKE_AGENT).href)});
}
// Registered AFTER the agent's own stdin listener: attaching first would start the stream flowing before
// the agent listens, and it could miss the first request. It still runs first, so a request is
// in the trace before its answer is out.
let traceBuf = "";
process.stdin.prependListener("data", (c) => {
  traceBuf += String(c);
  let nl;
  while ((nl = traceBuf.indexOf("\\n")) >= 0) {
    const line = traceBuf.slice(0, nl); traceBuf = traceBuf.slice(nl + 1);
    try { const m = JSON.parse(line); if (m.method && process.env.FAKE_TRACE_FILE) appendFileSync(process.env.FAKE_TRACE_FILE, process.pid + " " + m.method + " " + (m.params?.sessionId ?? "-") + "\\n"); } catch {}
  }
});
`;

/** Build the executable fake omp. Returns the path LUCID_OMP_BIN should name. */
function buildFakeOmp(): string {
  if (process.platform === "win32") {
    const bin = join(ROOT, "node_modules", ".bin");
    const dist = join(ROOT, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist");
    mkdirSync(bin, { recursive: true });
    mkdirSync(dist, { recursive: true });
    copyFileSync(join(REPO, "node_modules", ".bin", "omp.exe"), join(bin, "omp.exe"));
    copyFileSync(join(REPO, "node_modules", ".bin", "omp.bunx"), join(bin, "omp.bunx"));
    writeFileSync(join(dist, "cli.js"), WRAPPER);
    return join(bin, "omp.exe");
  }
  const bin = join(ROOT, "bin", "omp");
  mkdirSync(join(ROOT, "bin"), { recursive: true });
  writeFileSync(bin, `#!/usr/bin/env bun\n${WRAPPER}`);
  chmodSync(bin, 0o755);
  return bin;
}

const OMP = buildFakeOmp();
process.env.LUCID_OMP_BIN = OMP;
process.env.FAKE_ACP_MODE = "hang";

// Real time is unavoidable here: the conditions live in a separate agent PROCESS (its trace file, its pid),
// which fake timers cannot advance. `until` polls the real signal instead of guessing a duration.
async function until(pred: () => boolean, ms = 10_000): Promise<void> {
  const end = Date.now() + ms;
  while (!pred()) {
    if (Date.now() > end) throw new Error("condition not reached in time");
    await Bun.sleep(25);
  }
}
type Trace = { pid: string; method: string; sessionId: string };
function trace(): Trace[] {
  if (!existsSync(TRACE)) return [];
  return readFileSync(TRACE, "utf8").trim().split("\n").filter(Boolean).map((l) => { const [pid, method, sessionId] = l.split(" "); return { pid: pid!, method: method!, sessionId: sessionId! }; });
}
// Dynamic on purpose: static imports are hoisted above the environment setup, and acp.ts / acp_backend.ts
// read HOME-derived paths at module load, which must never resolve to this machine's real ones.
const { backend } = await import("./acp_backend.ts");
const { ACPClient } = await import("./acp.ts");
const { resolveBackend } = await import("../harness/runs/sandbox_exec.ts");
const { flushPendingSettings, lastModel, setChosenModel } = await import("./settings_store.ts");

function incidents(): { kind: string; outcome: string }[] {
  return listIncidents(INCIDENTS).map((m) => ({ kind: m.kind, outcome: m.outcome }));
}
const persisted: string[] = [];

beforeAll(() => {
  // Safety: if the fake cannot be proven, ompBin() would fall through to a REAL omp on PATH. Refuse.
  const probe = Bun.spawnSync([OMP, "--version"], { stdout: "pipe", stderr: "ignore" });
  if (!String(probe.stdout).includes("fake-omp")) throw new Error(`the fake omp at ${OMP} did not answer --version; refusing to run against a real omp`);
  // Guarded so the wedge tests can also be run against the pre-P-RECOVER.1 Backend (which lacks this
  // method) to show they fail there for the right reason.
  if ("configureRecovery" in backend) backend.configureRecovery({ persistSession: (id) => { persisted.push(id); }, incidentDir: INCIDENTS, acpLog: join(ROOT, "acp.log") });
});

afterEach(() => {
  backend.restart();
  delete process.env.FAKE_LOAD_FAIL;
  delete process.env.FAKE_MODEL_SWITCH_MS;
  process.env.FAKE_ACP_MODE = "hang";
  rmSync(TRACE, { force: true });
  rmSync(INCIDENTS, { recursive: true, force: true });
});

afterAll(() => {
  backend.restart();
  resetSandboxStatus(); // spawning the real Backend publishes a sandbox posture into this shared store
  // A reported model (FAKE_ACP_MODEL) schedules a debounced lastModel write. Land it in THIS temp settings file
  // now: after the env is restored it would fire later against the machine's real ~/.omp.
  flushPendingSettings();
  for (const k of ENV_KEYS) { if (ENV_BEFORE[k] === undefined) delete process.env[k]; else process.env[k] = ENV_BEFORE[k]; }
  try { rmSync(ROOT, { recursive: true, force: true }); } catch { /* a child may still hold a file on Windows */ }
});

test("Main recognizes omp compaction and releases it on cancel even without an end notification", async () => {
  process.env.FAKE_ACP_MODE = "compact";
  const first = backend.prompt("summarize history", () => {});
  await until(() => backend.progressView().liveness.label.includes("compacting"));
  expect(backend.progressView(Date.now() + 490_000).liveness.state).toBe("working");
  backend.cancel();
  await first;
  const next = backend.prompt("next question", () => {});
  await until(() => trace().filter((t) => t.method === "session/prompt").length === 2);
  expect(backend.progressView(Date.now() + 490_000).liveness.state).toBe("quiet");
  backend.cancel();
  await next;
}, 30_000);

describe("session-switch wedge: a cleared turn releases the session", () => {
  for (const [label, switchSession] of [
    ["loadSession", () => backend.loadSession("fake-session-1")],
    ["newSession", () => backend.newSession()],
  ] as const) {
    test(`${label} during a hanging turn, then prompt() runs instead of throwing "already running"`, async () => {
      process.env.FAKE_ACP_MODE = "hang";
      const first = backend.prompt("first question", () => {});
      await until(() => trace().some((t) => t.method === "session/prompt"));
      await switchSession();
      // The cleared turn's session was told to stop, so omp is not left generating into it.
      expect(trace().some((t) => t.method === "session/cancel" && t.sessionId === "fake-session-1")).toBe(true);
      const second = backend.prompt("second question", () => {});
      // Pre-fix the refusal is immediate (a rejected promise); a live turn is one still pending once the
      // fake has actually received its session/prompt, which is the real signal awaited here.
      const state = await Promise.race([
        second.then(() => "resolved", (e: Error) => `rejected: ${e.message}`),
        until(() => trace().filter((t) => t.method === "session/prompt").length >= 2).then(() => "running", () => "never sent"),
      ]);
      expect(state).toBe("running");
      expect(backend.turnStatus()?.running).toBe(true);
      backend.cancel(); // the fake answers the hanging prompt as canceled
      await second;
      await first; // the first turn unwound on its own cancel, without touching the second
      expect(backend.midTurn().busy).toBe(false);
    }, 30_000);
  }
});

describe("the model of a prompt sent while a fresh session still switches to it", () => {
  const ask = async () => {
    const seen: string[] = [];
    await backend.prompt("which model are you?", (e) => { if (e.type === "token") seen.push(e.text); else if (e.type === "no-response") seen.push(String(e.reason)); });
    return seen.join("");
  };
  const named = async () => (await backend.getConfig()).find((c) => c.id === "model")?.currentValue;

  for (const [label, before] of [
    ["at the start", async () => {}],
    ["after a folder change", async () => { await backend.getConfig(); await backend.holdForFolderChange(async () => {}); }],
    ["in a new session", async () => { await backend.newSession(); }],
  ] as const) {
    test(`${label}: the one the window names answers`, async () => {
      setChosenModel("acme/chosen");
      process.env.FAKE_MODEL_SWITCH_MS = "1500";
      await before();
      expect(await ask()).toBe("by acme/chosen");
      expect(await named()).toBe("acme/chosen");
      setChosenModel("");
    }, 30_000);
  }

  // The window stops waiting for the model list after a while, so a slow start is still under way when these come.
  for (const at of ["initialize", "session/new"]) {
    for (const [label, change] of [
      ["a folder change", async () => {
        const pid = Number(trace()[0]!.pid);
        await backend.holdForFolderChange(async () => { expect(() => process.kill(pid, 0)).toThrow(); }); // it has ended
      }],
      ["a restart", async () => { backend.restart(); }],
    ] as const) {
      test(`${label} while omp starts (${at}): the next prompt goes to the new omp and is answered`, async () => {
        setChosenModel("acme/chosen");
        process.env.FAKE_MODEL_SWITCH_MS = "50";
        void backend.getConfig().catch(() => {});
        await until(() => trace().some((t) => t.method === at));
        await change();
        expect(await ask()).toBe("by acme/chosen");
        const prompts = trace().filter((t) => t.method === "session/prompt");
        expect(prompts.length).toBe(1);
        expect(prompts[0]!.pid).not.toBe(trace()[0]!.pid);
        setChosenModel("");
      }, 30_000);
    }
  }

  test("the model list and a new agent name the user's model from the first answer on, and it stays the last used", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "1500";
    const seen = new Set<string>(), used = new Set<string>();
    for (const end = Date.now() + 2500; Date.now() < end; await Bun.sleep(20)) {
      const m = await named();
      if (!m) continue;
      seen.add(m); seen.add(backend.activeModelName()); used.add(lastModel());
    }
    expect([...seen]).toEqual(["acme/chosen"]);
    expect([...used]).not.toContain("acme/own");
    setChosenModel("");
  }, 30_000);

  test("a switch omp refuses names the model the session is really on", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "refuse";
    expect(await ask()).toBe("by acme/own");
    expect(await named()).toBe("acme/own");
    expect(backend.activeModelName()).toBe("acme/own");
    setChosenModel("");
  }, 30_000);

  test("a switch that does not end stops the prompt with a reason, and the next one goes through once it has", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "3000";
    const limit = backend.modelWaitMs;
    backend.modelWaitMs = 200;
    try { expect(await ask()).toContain("has not switched to your model yet"); } finally { backend.modelWaitMs = limit; }
    expect(trace().some((t) => t.method === "session/prompt")).toBe(false);
    expect(backend.midTurn().busy).toBe(false);
    expect(await ask()).toBe("by acme/chosen");
    setChosenModel("");
  }, 30_000);

  test("a prompt sent while the init of its session still runs waits for that session's switch", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "1500";
    void backend.getConfig().catch(() => {}); // as the window asks for the model list at its start
    // The session is there, and its init has not started the switch yet.
    await until(() => (backend as unknown as { sessionId: string | null }).sessionId !== null);
    expect(await ask()).toBe("by acme/chosen");
    setChosenModel("");
  }, 30_000);

  test("the model that a switch leads to is shown in its own session only", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "20000";
    const shown = async () => (await backend.getConfig()).find((c) => c?.id === "model")?.currentValue;
    expect(await shown()).toBe("acme/chosen"); // the first session is open, and its switch runs
    expect(backend.activeModelName()).toBe("acme/chosen");
    await backend.loadSession("fake-session-1");
    expect(await shown()).not.toBe("acme/chosen");
    expect(backend.activeModelName()).not.toBe("acme/chosen");
    setChosenModel("");
  }, 30_000);

  test("a switch that ends after another session was opened leaves that session's model alone", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "1500";
    const shown = async () => (await backend.getConfig()).find((c) => c?.id === "model")?.currentValue;
    expect(await shown()).toBe("acme/chosen"); // the first session is open, and its switch runs
    await backend.loadSession("fake-session-1");
    const other = await shown();
    expect(other).not.toBe("acme/chosen");
    await Bun.sleep(2500); // the switch of the first session answers now
    expect(await shown()).toBe(other);
    setChosenModel("");
  }, 30_000);

  test("a switch that does not end holds no prompt of another session", async () => {
    setChosenModel("acme/chosen");
    process.env.FAKE_MODEL_SWITCH_MS = "20000";
    await backend.getConfig(); // the first session is open, and its switch runs
    await backend.loadSession("fake-session-1");
    const limit = backend.modelWaitMs;
    backend.modelWaitMs = 300;
    try { expect(await ask()).not.toContain("has not switched to your model yet"); } finally { backend.modelWaitMs = limit; }
    expect(trace().some((t) => t.method === "session/prompt")).toBe(true);
    setChosenModel("");
  }, 30_000);
});

// P-SWITCH.1 (ADR-0403): /api/session/load and /api/newSession refuse on this predicate. A blocker that
// missed a live turn lets a click cancel work again; one that outlived the turn locks switching for good.
describe("switch guard", () => {
  test("switchBlocker names a live turn and clears once the turn ends", async () => {
    process.env.FAKE_ACP_MODE = "hang";
    expect(backend.switchBlocker()).toBeNull();
    const turn = backend.prompt("still working", () => {});
    await until(() => trace().some((t) => t.method === "session/prompt"));
    expect(backend.switchBlocker()).toBe("a turn is running");
    backend.cancel();
    await turn;
    expect(backend.switchBlocker()).toBeNull();
  }, 30_000);
});

// #460 case 1 (P-SWITCH.1 follow-up): the sheet's "Stop it and switch" (force: true) goes straight to
// loadSession/newSession. Before the fix nothing set goalCancelled, so the maker TURN was canceled
// (clearTurnRecovery) but the LOOP lived on: its checker or next maker iteration then ran inside the
// newly loaded session. The switch must stop the loop and wait for it to unwind BEFORE touching the
// session. Agent-kind automations (startAgentRun, not Main's session) are #460 case 2, not covered here.
describe("forced switch during a goal loop (#460 case 1)", () => {
  for (const [label, switchSession] of [
    ["loadSession", () => backend.loadSession("fake-session-1")],
    ["newSession", () => backend.newSession()],
  ] as const) {
    test(`${label} during a goal loop stops the loop before the session changes`, async () => {
      process.env.FAKE_ACP_MODE = "hang";
      const events: string[] = [];
      const loop = backend.runGoal({ goal: "keep improving the tests", condition: "never met", maxIters: 3 }, (e) => { events.push(e.type); });
      await until(() => trace().some((t) => t.method === "session/prompt"));
      expect(backend.switchBlocker()).toBe("a goal loop is running");
      await switchSession();
      // The loop has FULLY unwound by the time the switch resolves: canceled, reported, done.
      expect(backend.isGoalRunning()).toBe(false);
      await loop;
      expect(events).toContain("goal-stop");
      expect(events).toContain("done");
      // And the agent only ever saw the maker's single (canceled) prompt: no checker completion and no
      // second iteration reached the newly loaded session.
      expect(trace().filter((t) => t.method === "session/prompt")).toHaveLength(1);
      expect(backend.switchBlocker()).toBeNull();
    }, 30_000);
  }
});

// #460 case 2: the blocker must scope to automations that OWN Main's ACP session. A goal-kind automation
// runs through runGoal on Main, so switching would stop it: it blocks. An agent-kind automation runs
// through startAgentRun() in its own child pipeline, so a switch would not stop it: it must never block.
describe("switch blocker scope: automations (#460 case 2)", () => {
  test("an agent-kind automation (startAgentRun, not Main's session) never blocks a switch", async () => {
    const spec: AgentSpec = {
      spec_id: newSpecId(), spec_version: SPEC_VERSION, name: "crm-logger", mode: "built-agent",
      tools: [], egress: [], selfEdit: "individual",
      nodes: [{ id: "a", kind: "prompt", label: "Log", prompt: "Log it" }], edges: [],
      created_at: 1, updated_at: 1,
    };
    saveSpecFile(WS, spec); // no trust sidecar: a locally saved spec reads back trusted, so the gate runs it
    expect(createAutomation(WS, {
      goal: "Run agent: crm-logger", cadence: { kind: "interval", everyMin: 30 },
      kind: "agent", agentSpecId: spec.spec_id, agentPrompt: "log new opportunities", agentModel: "haiku",
    }, "autoAgentSwitch", Date.now())).not.toBeNull();
    const run = backend.runAutomation("autoAgentSwitch");
    // No await before this probe: runAutomation is suspended at its `await startAgentRun(...)` and the
    // finally that clears autoRunning is a queued continuation, so the flag is still true right here.
    expect(backend.switchBlocker()).toBeNull();
    const r = await run;
    expect(r.ran).toBe(true);
    // The run must have ENTERED startAgentRun: the gate's refusals ("suspended: ...", "refused: ...") end
    // runAutomation before its first await, which would make the probe above vacuously green.
    expect(r.result ?? "").not.toMatch(/^(suspended|refused)/);
    expect(backend.switchBlocker()).toBeNull();
  }, 30_000);

  test("a goal-kind automation owns Main and still blocks the switch", async () => {
    process.env.FAKE_ACP_MODE = "hang";
    expect(createAutomation(WS, { goal: "sweep the queue", cadence: { kind: "interval", everyMin: 30 } }, "autoGoalSwitch", Date.now())).not.toBeNull();
    const run = backend.runAutomation("autoGoalSwitch");
    await until(() => trace().some((t) => t.method === "session/prompt")); // the maker turn reached the agent
    expect(backend.switchBlocker()).toBe("a goal loop is running"); // runGoal drives Main: still blocked
    backend.cancelGoal();
    const r = await run;
    expect(r.ran).toBe(true);
    expect(backend.switchBlocker()).toBeNull();
  }, 30_000);
});

describe("master child revival", () => {
  test("a dead master child is revived by the next prompt, resuming the same session", async () => {
    process.env.FAKE_ACP_MODE = "crash";
    await backend.prompt("this turn loses its agent", () => {});
    expect(backend.healthStatus().dead).toBe(true);
    await until(() => trace().some((t) => t.method === "session/new")); // the trace can lag the agent's reply
    const deadPid = trace().find((t) => t.method === "session/new")!.pid; // the crash exits before tracing its prompt

    process.env.FAKE_ACP_MODE = "clean";
    const tokens: string[] = [];
    await backend.prompt("are you back?", (e) => { if (e.type === "token") tokens.push(e.text); });
    expect(tokens.join("")).toContain("Hello from the fake hermes agent");
    const revived = trace().filter((t) => t.pid !== deadPid);
    expect(revived.some((t) => t.method === "session/load" && t.sessionId === "fake-session-1")).toBe(true);
    expect(revived.some((t) => t.method === "session/new")).toBe(false);
    expect(revived.find((t) => t.method === "session/prompt")?.sessionId).toBe("fake-session-1");
    expect(backend.healthStatus().dead).toBe(false);
    expect(incidents().map((i) => [i.kind, i.outcome])).toContainEqual(["agent-child-failed", "recovered"]);
  }, 30_000);
});

describe("verified resume (POST /api/recovery/resume)", () => {
  test("a session/load the agent accepts resumes and persists the id", async () => {
    process.env.FAKE_ACP_MODE = "clean";
    const r = await backend.resumeSession("prev-session-9");
    expect(r).toEqual({ ok: true, sessionId: "prev-session-9" });
    expect(backend.currentSessionId()).toBe("prev-session-9");
    expect(persisted.at(-1)).toBe("prev-session-9");
    expect(incidents()).toEqual([]);
  }, 30_000);

  // P-ASYNCJOBS.1: omp gives its background-job manager only to the FIRST live top-level session in a
  // process. A chat loaded beside the boot session had none, so long bash ran in the foreground and the
  // turn went silent for the whole command. The other session must be closed before the load, on the
  // same child, so the loaded chat is the owner.
  for (const [label, resume] of [
    ["resumeSession", () => backend.resumeSession("prev-session-9")],
    ["loadSession", () => backend.loadSession("prev-session-9")],
  ] as const) {
    test(`${label} beside a live session closes that session before the load`, async () => {
      process.env.FAKE_ACP_MODE = "clean";
      await backend.prompt("hello", () => {}); // the boot/current session on this child
      const booted = backend.currentSessionId();
      expect(booted).toBeTruthy();
      await resume();
      expect(backend.currentSessionId()).toBe("prev-session-9");
      await until(() => trace().some((t) => t.method === "session/load" && t.sessionId === "prev-session-9"));
      const t = trace();
      const close = t.findIndex((x) => x.method === "session/close" && x.sessionId === booted);
      const load = t.findIndex((x) => x.method === "session/load" && x.sessionId === "prev-session-9");
      expect(close).toBeGreaterThanOrEqual(0);
      expect(close).toBeLessThan(load);
      expect(t[close]!.pid).toBe(t[load]!.pid);
    }, 30_000);
  }

  test("a session/load the agent rejects is a failure with an incident, and leaves no session", async () => {
    process.env.FAKE_LOAD_FAIL = "1";
    const r = await backend.resumeSession("prev-session-9");
    expect(r.ok).toBe(false);
    expect(typeof r.incidentId).toBe("string");
    expect(backend.currentSessionId()).toBeNull();
    expect(incidents().map((i) => [i.kind, i.outcome])).toEqual([["session-unrecoverable", "not-recovered"]]);
    // The next prompt starts a fresh session instead of talking to the one that failed to load.
    await backend.prompt("hello", () => {});
    expect(backend.currentSessionId()).toBe("fresh-session-2");
  }, 30_000);
});

describe("in-place recovery (POST /api/recovery/recover)", () => {
  test("respawns the child and resumes the same session; a concurrent request is refused, not doubled", async () => {
    process.env.FAKE_ACP_MODE = "clean";
    expect((await backend.resumeSession("live-session-3")).ok).toBe(true);
    // The trace is appended by a second stdin listener in the agent, so it can land after the agent's
    // reply: wait for the line, never read it in the same tick (a CI run on Windows lost that race).
    const loadsOf = () => trace().filter((t) => t.method === "session/load" && t.sessionId === "live-session-3");
    await until(() => loadsOf().length >= 1);
    const before = loadsOf()[0]!.pid;
    const [a, b] = await Promise.all([backend.recoverMaster(), backend.recoverMaster()]);
    const won = a.ok ? a : b;
    const lost = a.ok ? b : a;
    expect(won).toMatchObject({ ok: true, sessionId: "live-session-3" });
    expect(lost.ok).toBe(false);
    expect(lost.reason).toContain("already in progress");
    // Both calls have settled, so every load that will ever be sent has been sent; only the trace can lag.
    await until(() => new Set(loadsOf().map((t) => t.pid)).size >= 2);
    const loads = loadsOf();
    expect(new Set(loads.map((t) => t.pid)).size).toBe(2); // exactly one respawn loaded the session
    expect(loads.at(-1)!.pid).not.toBe(before);
    expect(incidents().map((i) => [i.kind, i.outcome])).toEqual([["agent-child-failed", "recovered"]]);
  }, 30_000);
});

describe("a recovery never starts a replacement beside an agent it could not stop", () => {
  test("an unconfirmed stop fails the recovery, and every later start refuses until the stop is confirmed", async () => {
    process.env.FAKE_ACP_MODE = "clean";
    expect((await backend.resumeSession("live-session-5")).ok).toBe(true);
    // The old tree really is stopped, but the client reports that it could not confirm it (as when
    // taskkill fails on a tool process), which is the case where a replacement must not be spawned.
    const realStop = ACPClient.prototype.stop;
    ACPClient.prototype.stop = function (this: InstanceType<typeof ACPClient>) { void realStop.call(this); return Promise.resolve(false); };
    try {
      const first = await backend.recoverMaster();
      expect(first.ok).toBe(false);
      expect(first.reason).toContain("could not be confirmed stopped");
      expect(backend.currentSessionId()).toBeNull();
      // The window's supervisor asking again must not get a replacement either: the old client is still
      // the one that has to be confirmed first.
      const second = await backend.recoverMaster();
      expect(second.ok).toBe(false);
      expect(second.reason).toContain("could not be confirmed stopped");
    } finally {
      ACPClient.prototype.stop = realStop;
    }
    // Once the old tree's end is confirmed, the next start proceeds.
    expect((await backend.recoverMaster()).ok).toBe(true);
    expect(incidents().map((i) => i.outcome).sort()).toEqual(["not-recovered", "not-recovered", "recovered"]);
  }, 30_000);
});

// P-ACCT.2 (ADR-0831): the engine classifies a usage limit on the FULL error with omp's own matcher and flags the
// events, so the renderer never classifies a 200-character cut. Driven by the fake agent's Anthropic 429 body: if
// omp renames or changes `matchesUsageLimitText`, this fails instead of the offer silently never appearing.
describe("usage limit flag (P-ACCT.2)", () => {
  const MODEL = "anthropic/claude-sonnet-4-5";
  type Ev = { type: string; usageLimit?: boolean; model?: string };
  async function turn(text: string): Promise<Ev[]> {
    const events: Ev[] = [];
    await backend.prompt(text, (e) => { events.push(e as Ev); });
    return events;
  }
  afterEach(() => { delete process.env.FAKE_ACP_MODEL; });

  test("a limit before any output flags no-response; a limit mid-run flags done and names the model", async () => {
    process.env.FAKE_ACP_MODE = "clean";
    process.env.FAKE_ACP_MODEL = MODEL; // the next spawn reports this as its active model
    backend.restart();
    const before = await turn("[usage-limit] continue the refactor");
    expect(before.find((e) => e.type === "no-response")).toMatchObject({ usageLimit: true, model: MODEL });
    const mid = await turn("[usage-limit-after] continue the refactor");
    expect(mid.some((e) => e.type === "no-response")).toBe(false);
    expect(mid.find((e) => e.type === "done")).toMatchObject({ usageLimit: true, model: MODEL });
  }, 30_000);

  test("an ordinary answer is never flagged", async () => {
    process.env.FAKE_ACP_MODE = "clean";
    const events = await turn("hello");
    expect(events.some((e) => e.usageLimit)).toBe(false);
    expect(events.find((e) => e.type === "done")).toBeDefined();
  }, 30_000);
});

// A refused sandbox plan starts no agent. A process of its own: the home folder is read from the HOME a process
// started with. A Windows container is refused by its folders, not by what has the engine folder's name, and only
// bubblewrap and Seatbelt refuse for omp's daemon folder. On Linux a stand-in bwrap that exits 0 makes the backend
// count as working: a refusal comes before anything runs in it.
const found = process.platform === "win32" ? undefined : resolveBackend();
describe.skipIf(process.platform !== "linux" && !(found?.ok && found.backend.isolates))("a refused sandbox plan", () => {
  /** What a new session says in a process with the home folder `home` and the variables `vars`; no agent may start. */
  async function refused(home: string, vars: Record<string, string> = {}): Promise<string> {
    const pids = join(home, "pids.log"), settings = join(home, ".omp", "lucid-gui.json");
    mkdirSync(join(home, ".omp"), { recursive: true });
    writeFileSync(settings, JSON.stringify({ workspace: WS }));
    const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)/i.test(k)));
    if (process.platform === "linux") {
      const bin = join(home, "bin");
      mkdirSync(bin);
      writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
      env.PATH = `${bin}${delimiter}${env.PATH}`;
    }
    const code = `const { backend } = await import(${JSON.stringify(join(import.meta.dir, "acp_backend.ts"))});
console.log(await backend.newSession().then(() => "started", (e) => e.message));
process.exit(0);`;
    const child = Bun.spawn([process.execPath, "-e", code], { cwd: WS, stdin: "ignore", stdout: "pipe", stderr: "ignore", timeout: 40_000, killSignal: "SIGKILL",
      env: { ...env, ...vars, HOME: home, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: OMP, FAKE_PID_FILE: pids } });
    const said = (await new Response(child.stdout).text()).trim();
    await child.exited;
    expect(existsSync(pids)).toBe(false);
    return said;
  }

  test("a file in place of ~/.lucid-engine: no agent process is spawned and the error names it", async () => {
    const home = join(ROOT, "refused-engine");
    mkdirSync(home, { recursive: true });
    writeFileSync(join(home, ".lucid-engine"), "");
    expect(await refused(home)).toStartWith(`The agent was not started: ${join(home, ".lucid-engine")} is not a folder`);
  }, 60_000);

  test("a daemon placed elsewhere: no agent process is spawned and the error names it", async () => {
    const home = join(ROOT, "refused-daemon"), elsewhere = join(home, "elsewhere");
    expect(await refused(home, { OMP_DAEMON_DIR: elsewhere })).toStartWith(`The agent was not started: OMP_DAEMON_DIR sets omp's daemon folder to ${elsewhere}`);
  }, 60_000);
});

describe("ACPClient.stop() ends the whole child tree", () => {
  // The agent itself exits on stdin EOF once the shim is gone, so the case that needs the tree kill is a
  // process the AGENT started (a tool run) that does not read stdin: without it, that process outlives stop().
  test.skipIf(process.platform !== "win32")("a tool process the agent started does not outlive stop()", async () => {
    process.env.FAKE_ACP_MODE = "hang";
    process.env.FAKE_TOOL_CHILD = "1";
    rmSync(PIDS, { force: true });
    const c = new ACPClient(OMP, ["acp"], WS);
    try {
      c.start();
      await c.request("initialize", { protocolVersion: 1 }, { timeoutMs: 20_000 });
      await until(() => existsSync(PIDS) && readFileSync(PIDS, "utf8").includes("tool "));
      const toolPid = Number(/tool (\d+)/.exec(readFileSync(PIDS, "utf8"))![1]);
      const alive = () => { try { process.kill(toolPid, 0); return true; } catch { return false; } };
      expect(alive()).toBe(true);
      // Awaitable: true means taskkill ended the whole tree and the child's exit was observed.
      expect(await c.stop()).toBe(true);
      try { await until(() => !alive(), 5_000); } finally { if (alive()) process.kill(toolPid); }
    } finally {
      delete process.env.FAKE_TOOL_CHILD;
    }
  }, 30_000);
});
