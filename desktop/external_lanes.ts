// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/external_lanes.ts - P-XCLI.1 (ADR-0791): lanes that run a third-party ACP agent (external_agents.ts) in
// their own git worktree, OUTSIDE the LUCID gate. The same ACPClient that drives `omp acp` drives them; what differs
// is everything the gate would otherwise have covered, and each difference is enforced here:
//   - policy is checked at spawn AND before every prompt (a switch turned off, or a managed policy that arrived,
//     stops new work at once, and a prompt it refuses also stops the running session, keeping its branch);
//   - the audit trail (ADR-0804) gets one exec_decision SecurityEvent when a session starts, one when it ends
//     (stopped, policy, process exited, failed start or engine exit) and one per refusal by policy: metadata only,
//     tool `outside-agent:<agent id>` and the lane id, never a prompt, a reply or a file;
//   - the agent's cwd and ACP session cwd are the lane's worktree (lane_worktree.ts), and an approval ask that
//     names a path outside that worktree is refused without being shown;
//   - the client advertises NO file system and NO terminal, and every agent->client request other than an
//     approval ask is refused, so the agent can never borrow LUCID's tools;
//   - the child's environment is external_agents.externalAgentEnv (an allowlist; inheritEnv: false), and its
//     session gets no MCP servers;
//   - "Allow always" is never offered: LUCID cannot audit a standing allow the agent keeps for itself, so each
//     action is asked once, and an unanswered ask is denied after APPROVAL_MS (fail-closed).
// The agent's text is shown to the user as plain text and never enters an omp prompt, memory or the fleet_status
// tool, so it never needs the untrusted-content fences (invariant 5): it reaches no model through LUCID.
//
// P-TERM.2 (ADR-0801): a lane can also run the agent's plain CLI interactively in a Terminal panel tab, under the same
// policy gate, worktree and environment allowlist: `startInTerminal` for a CLI whose ACP adapter is missing, and
// `toTerminal` to stop the ACP session and continue (or, when the CLI cannot resume it, start afresh) in a terminal in
// the same worktree. LUCID sees nothing of what happens in that terminal; the tab says "Outside the Lucid gate", and
// outside-agent policy turning off ends the terminal (`enforcePolicy`). Stop ends it, then commits and closes as usual.
// Each terminal session is audited like an ACP one (tool `outside-agent:<agent id>`, exec_decision): one start event,
// one end event naming why, and a block event for a refused start or hand-off. A hand-off ends the chat session (its
// end event) before the terminal session starts (its start event). Metadata only.

import { randomBytes } from "node:crypto";
import { ACPClient, type RequestOpts } from "./acp.ts";
import { emitSecurityEvent, type SecurityDecision, type SecurityEventInput, type SecuritySeverity } from "./audit_export.ts";
import { agentSpec, cliTerminalLaunch, externalAgentEnv, insideWorktree, launchPlan, systemShell, toolCallPaths, type AgentDetection, type IsExec, type LaunchPlan, type PolicyView } from "./external_agents.ts";
import type { XAsk, XAskOption, XLaneView, XStep, XStepStatus, XTurn } from "./external_lane_view.ts";
import { closeLaneWorktree, createLaneWorktree, removeLaneWorktree, type WorktreeResult } from "./lane_worktree.ts";

/** What a lane needs from its agent connection: ACPClient's surface, a seam for tests. */
export interface AcpConn {
  onNotify: (method: string, params: unknown) => void;
  onRequest: (method: string, params: unknown) => Promise<unknown>;
  onExit: (code: number | null) => void;
  start(): void;
  request<T>(method: string, params?: unknown, opts?: RequestOpts): Promise<T>;
  notify(method: string, params?: unknown): void;
  stop(): Promise<boolean>;
  readonly isDead: boolean;
}

type Worktree = Extract<WorktreeResult, { ok: true }>;

/** What a lane needs from the Terminal panel (terminal_routes.ts; external_lane_routes.ts wires it). A test seam. */
export interface XTerminal {
  /** Why no terminal can open now (managed policy turned it off, or no lucid-pty helper); null when one can. */
  blocked: () => string | null;
  /** Open a tab in the lane's worktree running `command` with exactly `env` (scrubbed again by the terminal), labeled
   *  "Outside the Lucid gate". */
  open: (r: { cwd: string; laneId: string; label: string; command: string; args: string[]; env: Record<string, string> }) => { ok: true; id: string } | { ok: false; error: string };
  /** Its program still runs. */
  alive: (id: string) => boolean;
  /** End it and wait for its program to go (false: not confirmed in time). */
  end: (id: string) => Promise<boolean>;
}

export interface XLaneDeps {
  detect: () => AgentDetection[];
  policy: () => PolicyView;
  /** The folder a new lane's worktree is made from (the master workspace). */
  workspace: () => string;
  /** The engine's own environment, filtered by externalAgentEnv before any of it reaches an agent. */
  env: () => Record<string, string | undefined>;
  connect?: (plan: LaunchPlan, cwd: string, env: Record<string, string>) => AcpConn;
  createWorktree?: (cwd: string, name: string) => Promise<WorktreeResult>;
  closeWorktree?: typeof closeLaneWorktree;
  removeWorktree?: typeof removeLaneWorktree;
  platform?: string;
  comspec?: string;
  approvalMs?: number;
  /** P-TERM.2: the Terminal panel. Without it nothing runs in a terminal. */
  terminal?: XTerminal;
  isExec?: IsExec;
  /** Where a session's start, end and policy refusals are recorded, for ACP and terminal sessions alike (metadata
   *  only). Default emitSecurityEvent. A test seam. */
  audit?: (e: SecurityEventInput) => void;
}

/** An unanswered approval ask is denied after this long (the fleet lane's APPROVAL_TIMEOUT_MS). */
const APPROVAL_MS = 600_000;
const HANDSHAKE_MS = 30_000;
const SESSION_MS = 60_000;
const MAX_TURNS = 40;
const MAX_TEXT = 200_000;
const MAX_THINKING = 16_000;
const MAX_STEPS = 200;
export const MAX_PROMPT = 100_000;
const LANE_ID_RE = /^xlane-[0-9a-f]{8}$/;

interface PendingAsk { ask: XAsk; resolve: (outcome: unknown) => void; timer: ReturnType<typeof setTimeout> }

interface XLane {
  view: XLaneView;
  conn: AcpConn | null;
  sessionId: string;
  wt: Worktree | null;
  asks: PendingAsk[];
  stopping: boolean;
  /** Its current session's (ACP or terminal) start event went out and its end event has not: each session ends once,
   *  whichever path (Stop, policy, a failed start, the process exiting, engine exit) ended it first. */
  sessionOpen: boolean;
}

const tail = (s: string, max: number): string => (s.length > max ? s.slice(s.length - max) : s);

/** A JSON object from the agent's wire (a plain object, never an array), else null. Every field read off it is
 *  then checked with typeof before use. */
function wireObject(v: unknown): Record<string, unknown> | null {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function stepStatus(s: unknown): XStepStatus {
  return s === "completed" ? "done" : s === "failed" ? "failed" : "open";
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A JSON-RPC error that means "sign in first" (ACP auth_required is -32000). */
function needsSignIn(e: unknown): boolean {
  const code = e && typeof e === "object" && "code" in e ? e.code : undefined;
  return code === -32000 || /auth/i.test(errText(e));
}

/** The ask's options a user may pick: never "allow always" (ADR-0791), and only well-formed ones. */
function shownOptions(raw: unknown): XAskOption[] {
  if (!Array.isArray(raw)) return [];
  const out: XAskOption[] = [];
  for (const o of raw) {
    if (!o || typeof o !== "object" || !("optionId" in o) || typeof o.optionId !== "string") continue;
    const kind = "kind" in o && typeof o.kind === "string" ? o.kind : "";
    if (kind === "allow_always") continue;
    const name = "name" in o && typeof o.name === "string" && o.name.trim() ? o.name.trim().slice(0, 80) : o.optionId;
    out.push({ optionId: o.optionId, name, kind });
  }
  return out;
}

/** The answer that refuses an ask: its first reject option, else "cancelled". */
function refusal(options: XAskOption[]): unknown {
  const reject = options.find((o) => o.kind.startsWith("reject"));
  return reject ? { outcome: { outcome: "selected", optionId: reject.optionId } } : { outcome: { outcome: "cancelled" } };
}

const NO_REPO = "Outside agents run only in their own git worktree. Open a folder inside a git repository that has at least one commit, then start one.";

function titleOf(tc: unknown): string {
  const t = tc && typeof tc === "object" && "title" in tc && typeof tc.title === "string" ? tc.title.trim() : "";
  return (t || "An action").slice(0, 200);
}

export class ExternalLaneManager {
  readonly #lanes = new Map<string, XLane>();
  readonly #deps: XLaneDeps;
  #askSeq = 0;

  constructor(deps: XLaneDeps) { this.#deps = deps; }

  list(): XLaneView[] {
    // A terminal lane whose program ended (the CLI quit, its tab was closed, the terminal was turned off) waits for
    // Stop, which commits its work and closes the worktree.
    for (const lane of this.#lanes.values()) {
      if (lane.view.status !== "terminal" || this.#deps.terminal?.alive(lane.view.terminalId)) continue;
      lane.view.status = "ended";
      lane.view.note = `${lane.view.label} ended in its terminal. Stop keeps its work on branch ${lane.view.branch}.`;
      this.#ended(lane, "its program ended");
    }
    return [...this.#lanes.values()].map((l) => structuredClone(l.view));
  }

  /** Start an agent in a new worktree of the workspace. Refusals (policy, not installed, no repo) create no lane;
   *  past them the lane exists at once as "starting" and the handshake runs in the background. */
  async spawn(agentId: string): Promise<{ ok: true; lane: XLaneView } | { ok: false; reason: string }> {
    const policy = this.#deps.policy();
    if (!policy.allowed) {
      this.#audit(agentSpec(agentId)?.id ?? "unknown", "block", "medium", `start refused by policy: ${policy.reason}`);
      return { ok: false, reason: policy.reason };
    }
    const spec = agentSpec(agentId);
    if (!spec) return { ok: false, reason: "Unknown agent." };
    const found = this.#deps.detect().find((d) => d.id === spec.id);
    if (!found || found.status !== "ready" || !found.launch) return { ok: false, reason: found?.detail ?? `${spec.label} was not found.` };
    const platform = this.#deps.platform ?? process.platform;
    const shell = platform === "win32" ? systemShell(this.#deps.comspec ?? process.env.ComSpec, process.env.SystemRoot) : null;
    const plan = launchPlan(found.launch.path, found.launch.args, platform, shell);
    if (!plan) {
      return { ok: false, reason: platform === "win32" && /\.(cmd|bat)$/i.test(found.launch.path) && !shell
        ? `LUCID will not start ${found.launch.path}: it needs cmd.exe, and neither ComSpec nor SystemRoot names it by full path.`
        : `LUCID will not start ${found.launch.path}: its path is not a full path, or has characters cmd.exe would read as commands.` };
    }
    const made = await (this.#deps.createWorktree ?? createLaneWorktree)(this.#deps.workspace(), `${spec.id}-agent`);
    if (!made.ok) return { ok: false, reason: made.code === "no-repo" ? NO_REPO : made.reason };
    const id = `xlane-${randomBytes(4).toString("hex")}`;
    const lane: XLane = {
      view: { id, agentId: spec.id, label: spec.label, outsideGate: true, status: "starting", mode: "acp", terminalId: "", cwd: made.laneCwd, worktree: made.path, branch: made.branch, caps: spec.caps, turns: [], ask: null, error: "", closed: false, note: "" },
      conn: null, sessionId: "", wt: made, asks: [], stopping: false, sessionOpen: false,
    };
    this.#lanes.set(id, lane);
    const env = externalAgentEnv(this.#deps.env(), spec);
    const connect: NonNullable<XLaneDeps["connect"]> = this.#deps.connect ?? ((p, cwd, e) => new ACPClient(p.cmd, p.args, cwd, e, { inheritEnv: false, verbatimArgs: p.verbatim }));
    const conn: AcpConn = connect(plan, made.laneCwd, env);
    lane.conn = conn;
    conn.onNotify = (method: string, params: unknown) => this.#onNotify(lane, method, params);
    conn.onRequest = (method: string, params: unknown) => this.#onRequest(lane, method, params);
    conn.onExit = (code: number | null) => this.#onExit(lane, code);
    this.#started(lane, "started outside the LUCID gate in its own worktree");
    void this.#handshake(lane, conn, spec.signIn);
    return { ok: true, lane: structuredClone(lane.view) };
  }

  async #handshake(lane: XLane, conn: AcpConn, signIn: string): Promise<void> {
    try {
      conn.start();
      // No client file system and no terminal: the agent uses its own tools, never LUCID's.
      await conn.request("initialize", { protocolVersion: 1, clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false } }, { timeoutMs: HANDSHAKE_MS });
      const s = await conn.request<{ sessionId?: unknown }>("session/new", { cwd: lane.view.cwd, mcpServers: [] }, { timeoutMs: SESSION_MS });
      if (typeof s?.sessionId !== "string" || !s.sessionId) throw new Error("the agent did not return a session id");
      lane.sessionId = s.sessionId;
      if (lane.view.status === "starting") lane.view.status = "ready";
    } catch (e) {
      if (lane.stopping) return;
      const msg = errText(e);
      lane.view.error = needsSignIn(e) ? `${lane.view.label} needs you to sign in. ${signIn}` : `${lane.view.label} did not start: ${msg}`;
      lane.stopping = true;
      await conn.stop();
      this.#ended(lane, needsSignIn(e) ? "it did not start (sign-in needed)" : "it did not start");
      // Nothing ran in the worktree yet, so it goes without a snapshot.
      if (lane.wt) await (this.#deps.removeWorktree ?? removeLaneWorktree)(lane.wt);
      lane.wt = null;
      lane.view.status = "error";
      lane.view.closed = true;
    }
  }

  /** The Terminal panel, or why nothing can run in it now. */
  #terminal(): { ok: true; term: XTerminal } | { ok: false; reason: string } {
    const term = this.#deps.terminal;
    if (!term) return { ok: false, reason: "The built-in terminal is not available in this engine." };
    const blocked = term.blocked();
    return blocked ? { ok: false, reason: blocked } : { ok: true, term };
  }

  /** P-TERM.2 (ADR-0801): run an agent's plain CLI interactively in a Terminal panel tab, in a new worktree of the
   *  workspace: the fallback for a CLI whose ACP adapter is missing. The same refusals as spawn (outside-agent policy,
   *  not installed, no repository) plus the terminal's own (managed off, no helper); a refusal makes no worktree. */
  async startInTerminal(agentId: string): Promise<{ ok: true; lane: XLaneView } | { ok: false; reason: string }> {
    const spec = agentSpec(agentId);
    const policy = this.#deps.policy();
    if (!policy.allowed) return this.#refuseStart(spec?.id ?? "unknown", policy.reason);
    if (!spec) return { ok: false, reason: "Unknown agent." };
    const t = this.#terminal();
    if (!t.ok) return this.#refuseStart(spec.id, t.reason);
    const env = externalAgentEnv(this.#deps.env(), spec);
    const launch = cliTerminalLaunch(spec, env, this.#deps.platform ?? process.platform, this.#deps.isExec);
    if (!launch.ok) return launch;
    const made = await (this.#deps.createWorktree ?? createLaneWorktree)(this.#deps.workspace(), `${spec.id}-agent`);
    if (!made.ok) return { ok: false, reason: made.code === "no-repo" ? NO_REPO : made.reason };
    const id = `xlane-${randomBytes(4).toString("hex")}`;
    // Policy again: making the worktree took a while, and a switch turned off meanwhile must win (fail-closed).
    const now = this.#deps.policy();
    const opened = now.allowed
      ? t.term.open({ cwd: made.laneCwd, laneId: id, label: spec.label, command: launch.command, args: launch.args, env })
      : { ok: false as const, error: now.reason };
    if (!opened.ok) {
      // Nothing ran in the worktree, so it goes without a snapshot.
      await (this.#deps.removeWorktree ?? removeLaneWorktree)(made);
      return now.allowed ? { ok: false, reason: `The terminal did not open: ${opened.error}` } : this.#refuseStart(spec.id, opened.error);
    }
    const lane: XLane = {
      view: { id, agentId: spec.id, label: spec.label, outsideGate: true, status: "terminal", mode: "terminal", terminalId: opened.id, cwd: made.laneCwd, worktree: made.path, branch: made.branch, caps: spec.caps, turns: [], ask: null, error: "", closed: false, note: "" },
      conn: null, sessionId: "", wt: made, asks: [], stopping: false, sessionOpen: false,
    };
    this.#lanes.set(id, lane);
    this.#started(lane, "started in a terminal outside the LUCID gate");
    return { ok: true, lane: structuredClone(lane.view) };
  }

  /** A start refused before any lane exists (policy, or the terminal is off): one block event, metadata only. */
  #refuseStart(agentId: string, reason: string): { ok: false; reason: string } {
    this.#audit(agentId, "block", "low", `refused in a terminal: ${reason}`);
    return { ok: false, reason };
  }

  /** A hand-off to the terminal refused before the chat stopped: one block event; the chat stays as it was. */
  #refuseHandoff(lane: XLane, reason: string): { ok: false; reason: string } {
    this.#audit(lane.view.agentId, "block", "low", `${lane.view.id} refused in a terminal: ${reason}`);
    return { ok: false, reason };
  }

  /** P-TERM.2 (ADR-0801): the chat to terminal hand-off. Stops the lane's ACP session (its process tree ends first)
   *  and opens a Terminal panel tab in the same worktree running the CLI's own resume of that conversation, when the
   *  CLI resumes by the adapter's session id and there is a conversation to resume; otherwise a fresh CLI session.
   *  Every check runs before the chat is stopped, so a refusal leaves the chat as it was. */
  async toTerminal(laneId: string): Promise<{ ok: true; lane: XLaneView } | { ok: false; reason: string }> {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: "That agent is gone." };
    if (lane.view.mode !== "acp" || !lane.wt || lane.view.closed || lane.stopping) return { ok: false, reason: "That agent is not in a chat any more." };
    if (lane.view.status === "starting") return { ok: false, reason: "The agent is still starting." };
    if (lane.view.status === "working" || lane.view.status === "needs-approval") return { ok: false, reason: "Wait for its turn to end, or Cancel it, then move it to the terminal." };
    const policy = this.#deps.policy();
    if (!policy.allowed) return this.#refuseHandoff(lane, policy.reason);
    const spec = agentSpec(lane.view.agentId);
    if (!spec) return { ok: false, reason: "Unknown agent." };
    const t = this.#terminal();
    if (!t.ok) return this.#refuseHandoff(lane, t.reason);
    const env = externalAgentEnv(this.#deps.env(), spec);
    const resumeId = spec.cliResume && lane.sessionId && lane.view.turns.length > 0 ? lane.sessionId : undefined;
    const launch = cliTerminalLaunch(spec, env, this.#deps.platform ?? process.platform, this.#deps.isExec, resumeId);
    if (!launch.ok) return launch;
    lane.stopping = true;
    this.#dropAsks(lane, { outcome: { outcome: "cancelled" } });
    const conn = lane.conn;
    if (conn) {
      conn.onExit = () => {};
      if (!(await conn.stop())) {
        conn.onExit = (code: number | null) => this.#onExit(lane, code);
        lane.stopping = false;
        return { ok: false, reason: "The agent's processes could not be confirmed stopped, so it was not moved to the terminal. Try again." };
      }
    }
    lane.conn = null;
    lane.stopping = false;
    this.#ended(lane, "moved to a terminal");
    lane.view.mode = "terminal";
    const now = this.#deps.policy();
    const opened = now.allowed
      ? t.term.open({ cwd: lane.view.cwd, laneId: lane.view.id, label: spec.label, command: launch.command, args: launch.args, env })
      : { ok: false as const, error: now.reason };
    if (!opened.ok) {
      if (!now.allowed) this.#audit(lane.view.agentId, "block", "low", `${lane.view.id} refused in a terminal: ${now.reason}`);
      lane.view.status = "ended";
      lane.view.error = `The chat was stopped, but the terminal did not open: ${opened.error} Stop keeps its work on branch ${lane.view.branch}.`;
      return { ok: false, reason: lane.view.error };
    }
    lane.view.status = "terminal";
    lane.view.terminalId = opened.id;
    lane.view.error = "";
    this.#started(lane, "started in a terminal outside the LUCID gate");
    lane.view.note = launch.resumed
      ? `Continued in the terminal: ${spec.cli} resumed this conversation there.`
      : lane.view.turns.length > 0
        ? `Opened in the terminal: ${spec.label} cannot pick up this conversation from its own CLI, so a new session started in the same copy of your project.`
        : `Opened in the terminal: a new ${spec.cli} session in the same copy of your project.`;
    return { ok: true, lane: structuredClone(lane.view) };
  }

  /** Outside-agent policy for agents running in a terminal: a switch turned off, or a managed policy that arrived,
   *  ends their terminals at once (an ACP agent's next prompt is refused the same way). Called before every terminal
   *  request and every poll of the panel; cheap when no agent runs in a terminal. */
  enforcePolicy(): void {
    const running = [...this.#lanes.values()].filter((l) => l.view.status === "terminal");
    if (running.length === 0) return;
    const policy = this.#deps.policy();
    if (policy.allowed) return;
    for (const lane of running) {
      void this.#deps.terminal?.end(lane.view.terminalId);
      lane.view.status = "ended";
      lane.view.error = `${policy.reason} Its terminal was ended. Stop keeps its work on branch ${lane.view.branch}.`;
      this.#ended(lane, "outside-agent policy turned it off");
    }
  }

  /** Send one prompt. Refused unless policy still allows outside agents and the lane is idle. The turn runs in
   *  the background; the view shows it as it streams. */
  prompt(laneId: string, text: string): { ok: true } | { ok: false; reason: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: "That agent is gone." };
    if (lane.view.mode === "terminal") return { ok: false, reason: "This agent runs in the Terminal panel now: type to it there." };
    const policy = this.#deps.policy();
    if (!policy.allowed) {
      // Policy no longer allows an agent outside the gate: refuse the prompt and end the session that is still
      // running (fail-closed), keeping its work on its branch the way Stop does.
      this.#audit(lane.view.agentId, "block", "medium", `${laneId} prompt refused by policy: ${policy.reason}`);
      if (lane.stopping) return { ok: false, reason: policy.reason };
      lane.view.error = policy.reason;
      void this.#stop(lane, "policy turned it off").catch((e) => { lane.view.error = `The agent could not be stopped: ${errText(e)}. Try Stop again.`; });
      return { ok: false, reason: `${policy.reason} LUCID is stopping this agent and keeps its work on branch ${lane.view.branch}.` };
    }
    const body = text.trim();
    if (!body) return { ok: false, reason: "Type a message first." };
    if (body.length > MAX_PROMPT) return { ok: false, reason: `That message is over ${MAX_PROMPT.toLocaleString("en-US")} characters.` };
    if (lane.view.status !== "ready" || !lane.conn) return { ok: false, reason: lane.view.status === "starting" ? "The agent is still starting." : "The agent is busy or stopped." };
    const turn: XTurn = { prompt: body, text: "", thinking: "", steps: [], plan: [] };
    lane.view.turns.push(turn);
    if (lane.view.turns.length > MAX_TURNS) lane.view.turns.splice(0, lane.view.turns.length - MAX_TURNS);
    lane.view.status = "working";
    const conn = lane.conn;
    void conn.request<{ stopReason?: unknown }>("session/prompt", { sessionId: lane.sessionId, prompt: [{ type: "text", text: body }] })
      .then((r) => { turn.stopReason = typeof r?.stopReason === "string" ? r.stopReason : "end_turn"; })
      .catch((e) => { turn.error = needsSignIn(e) ? `${lane.view.label} needs you to sign in. ${agentSpec(lane.view.agentId)?.signIn ?? ""}`.trim() : errText(e); })
      .finally(() => {
        this.#dropAsks(lane, { outcome: { outcome: "cancelled" } });
        if (lane.view.status === "working" || lane.view.status === "needs-approval") lane.view.status = conn.isDead ? "error" : "ready";
      });
    return { ok: true };
  }

  /** Answer the oldest approval ask with one of its shown options. */
  answer(laneId: string, askId: number, optionId: string): { ok: true } | { ok: false; reason: string } {
    const lane = this.#lanes.get(laneId);
    const p = lane?.asks[0];
    if (!lane || !p || p.ask.id !== askId) return { ok: false, reason: "That question was already answered." };
    if (!p.ask.options.some((o) => o.optionId === optionId)) return { ok: false, reason: "Not one of the offered answers." };
    this.#settleAsk(lane, { outcome: { outcome: "selected", optionId } });
    return { ok: true };
  }

  /** Ask the agent to stop its turn (ACP session/cancel); open asks are answered "cancelled", as ACP requires. */
  cancel(laneId: string): { ok: true } | { ok: false; reason: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane?.conn || (lane.view.status !== "working" && lane.view.status !== "needs-approval")) return { ok: false, reason: "No turn is running." };
    this.#dropAsks(lane, { outcome: { outcome: "cancelled" } });
    lane.conn.notify("session/cancel", { sessionId: lane.sessionId });
    return { ok: true };
  }

  /** End the agent's process tree and close its worktree, keeping the branch (uncommitted work is committed to it
   *  first, lane_worktree.closeLaneWorktree). */
  async stop(laneId: string): Promise<{ ok: true; lane: XLaneView } | { ok: false; reason: string }> {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: "That agent is gone." };
    return { ok: true, lane: await this.#stop(lane, "stopped") };
  }

  /** Stop's body; `why` names the end in the audit trail. */
  async #stop(lane: XLane, why: string): Promise<XLaneView> {
    lane.stopping = true;
    this.#dropAsks(lane, { outcome: { outcome: "cancelled" } });
    const ended = lane.conn ? await lane.conn.stop() : true;
    if (!ended) {
      lane.view.error = "The agent's processes could not be confirmed stopped, so its worktree stays open. Try Stop again.";
      return structuredClone(lane.view);
    }
    // P-TERM.2: its CLI in a terminal tab ends (and is gone) before its worktree is committed and removed.
    if (lane.view.terminalId) {
      if ((await this.#deps.terminal?.end(lane.view.terminalId)) === false) {
        lane.view.error = "Its terminal did not end in time, so nothing was committed and its worktree stays open. Try Stop again.";
        return structuredClone(lane.view);
      }
      lane.view.terminalId = "";
    }
    this.#ended(lane, why);
    if (lane.wt) {
      const closed = await (this.#deps.closeWorktree ?? closeLaneWorktree)(lane.wt, `${lane.view.label} lane ${lane.view.id}: work at stop (outside the LUCID gate)`);
      if (closed.ok) {
        lane.view.note = closed.commit ? `Its work is committed on branch ${lane.wt.branch}.` : `Nothing was changed. Branch ${lane.wt.branch} is kept.`;
        lane.wt = null;
      } else {
        lane.view.note = closed.reason;
      }
    }
    lane.view.status = "stopped";
    lane.view.closed = lane.wt === null;
    return structuredClone(lane.view);
  }

  /** Forget a closed lane (its card leaves the panel). */
  remove(laneId: string): { ok: true } | { ok: false; reason: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: "That agent is gone." };
    if (!lane.view.closed) return { ok: false, reason: "Stop the agent first." };
    this.#lanes.delete(laneId);
    return { ok: true };
  }

  /** Engine exit: end every agent process. Worktrees stay on disk with their branches. */
  stopAll(): void {
    for (const lane of this.#lanes.values()) { lane.stopping = true; void lane.conn?.stop(); this.#ended(lane, "the engine exited"); }
  }

  static validId(id: unknown): id is string { return typeof id === "string" && LANE_ID_RE.test(id); }

  #current(lane: XLane): XTurn | null {
    return lane.view.status === "working" || lane.view.status === "needs-approval" ? lane.view.turns.at(-1) ?? null : null;
  }

  #onNotify(lane: XLane, method: string, params: unknown): void {
    const p = wireObject(params);
    if (method !== "session/update" || !p || p.sessionId !== lane.sessionId) return;
    const turn = this.#current(lane);
    const u = wireObject(p.update);
    if (!turn || !u) return;
    const content = wireObject(u.content);
    const text = content?.type === "text" && typeof content.text === "string" ? content.text : "";
    switch (u.sessionUpdate) {
      case "agent_message_chunk": turn.text = tail(turn.text + text, MAX_TEXT); break;
      case "agent_thought_chunk": if (lane.view.caps.thinking) turn.thinking = tail(turn.thinking + text, MAX_THINKING); break;
      case "tool_call": {
        if (!lane.view.caps.toolSteps || typeof u.toolCallId !== "string") break;
        const step: XStep = { id: u.toolCallId, title: titleOf(u), status: stepStatus(u.status) };
        const i = turn.steps.findIndex((s) => s.id === step.id);
        if (i >= 0) turn.steps[i] = step;
        else if (turn.steps.length < MAX_STEPS) turn.steps.push(step);
        break;
      }
      case "tool_call_update": {
        const step = turn.steps.find((s) => s.id === u.toolCallId);
        if (!step) break;
        if (typeof u.title === "string" && u.title.trim()) step.title = titleOf(u);
        if (u.status !== undefined && step.status !== "refused") step.status = stepStatus(u.status);
        break;
      }
      case "plan":
        if (lane.view.caps.plan && Array.isArray(u.entries)) {
          turn.plan = u.entries.slice(0, 50).flatMap((e: unknown) => (e && typeof e === "object" && "content" in e && typeof e.content === "string"
            ? [{ content: e.content.slice(0, 300), status: "status" in e && typeof e.status === "string" ? e.status : "pending" }] : []));
        }
        break;
    }
  }

  async #onRequest(lane: XLane, method: string, params: unknown): Promise<unknown> {
    if (method === "session/request_permission") return this.#ask(lane, wireObject(params) ?? {});
    // fs/*, terminal/* and anything else: not offered (initialize said so), refused if asked anyway.
    this.#current(lane)?.steps.push({ id: `refused-${++this.#askSeq}`, title: `Refused ${method.slice(0, 60)}: LUCID gives no tools to agents outside its gate`, status: "refused" });
    throw new Error(`${method} is not available: LUCID offers no file system, terminal or tools to agents outside its gate`);
  }

  #ask(lane: XLane, params: Record<string, unknown>): Promise<unknown> {
    const cancelled = { outcome: { outcome: "cancelled" } };
    const options = shownOptions(params.options);
    if (params.sessionId !== lane.sessionId || lane.stopping) return Promise.resolve(cancelled);
    const title = titleOf(params.toolCall);
    const root = lane.wt?.path ?? "";
    const outside = toolCallPaths(params.toolCall).filter((p) => !root || !insideWorktree(root, p, lane.view.cwd, this.#deps.platform));
    if (outside.length > 0 || !root) {
      this.#current(lane)?.steps.push({ id: `refused-${++this.#askSeq}`, title: `Refused: ${title} reaches outside its worktree (${outside[0] ?? "no worktree"})`.slice(0, 300), status: "refused" });
      return Promise.resolve(refusal(options));
    }
    if (!options.length) return Promise.resolve(cancelled);
    const { promise, resolve } = Promise.withResolvers<unknown>();
    const ask: XAsk = { id: ++this.#askSeq, title, options };
    const timer = setTimeout(() => {
      const i = lane.asks.findIndex((p) => p.ask.id === ask.id);
      if (i < 0) return;
      lane.asks.splice(i, 1);
      resolve(refusal(options));
      this.#syncAsk(lane);
    }, this.#deps.approvalMs ?? APPROVAL_MS);
    timer.unref?.();
    lane.asks.push({ ask, resolve, timer });
    this.#syncAsk(lane);
    return promise;
  }

  #settleAsk(lane: XLane, outcome: unknown): void {
    const p = lane.asks.shift();
    if (!p) return;
    clearTimeout(p.timer);
    p.resolve(outcome);
    this.#syncAsk(lane);
  }

  #dropAsks(lane: XLane, outcome: unknown): void {
    while (lane.asks.length) this.#settleAsk(lane, outcome);
  }

  #syncAsk(lane: XLane): void {
    lane.view.ask = lane.asks[0] ? structuredClone(lane.asks[0].ask) : null;
    if (lane.view.ask && lane.view.status === "working") lane.view.status = "needs-approval";
    else if (!lane.view.ask && lane.view.status === "needs-approval") lane.view.status = "working";
  }

  #onExit(lane: XLane, code: number | null): void {
    this.#dropAsks(lane, { outcome: { outcome: "cancelled" } });
    if (lane.stopping) return;
    this.#ended(lane, `its process exited${code === null ? "" : ` (code ${code})`}`);
    lane.view.status = "error";
    lane.view.error = `${lane.view.label} exited${code === null ? "" : ` (code ${code})`}. Stop the lane to keep its work on branch ${lane.view.branch}.`;
  }

  /** One SecurityEvent (ADR-0791, ADR-0804): metadata only, the agent id and lane id, never a prompt, reply or path. */
  #audit(agentId: string, decision: SecurityDecision, severity: SecuritySeverity, reason: string): void {
    (this.#deps.audit ?? emitSecurityEvent)({ category: "exec", type: "exec_decision", decision, severity, tool: `outside-agent:${agentId}`, reason: reason.slice(0, 200) });
  }

  /** A session (ACP, or the CLI in a terminal tab where LUCID sees nothing) started on `lane`: its one start event. */
  #started(lane: XLane, how: string): void {
    lane.sessionOpen = true;
    this.#audit(lane.view.agentId, "allow", "medium", `${lane.view.id} ${how}`);
  }

  /** The session's end, audited once whichever path (Stop, policy, a failed start, the process or terminal program
   *  ending, the hand-off to a terminal, engine exit) came first. */
  #ended(lane: XLane, why: string): void {
    if (!lane.sessionOpen) return;
    lane.sessionOpen = false;
    this.#audit(lane.view.agentId, "allow", "info", `${lane.view.id} ended${lane.view.mode === "terminal" ? " in its terminal" : ""}: ${why}`);
  }
}
