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

import { randomBytes } from "node:crypto";
import { ACPClient, type RequestOpts } from "./acp.ts";
import { emitSecurityEvent, type SecurityDecision, type SecurityEventInput, type SecuritySeverity } from "./audit_export.ts";
import { agentSpec, externalAgentEnv, insideWorktree, launchPlan, systemShell, toolCallPaths, type AgentDetection, type LaunchPlan, type PolicyView } from "./external_agents.ts";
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
  /** Where a session's start, end and policy refusals are recorded (metadata only). Default emitSecurityEvent. */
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
  /** The session's end was audited (once per lane, whichever path ended it first). */
  ended: boolean;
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

function titleOf(tc: unknown): string {
  const t = tc && typeof tc === "object" && "title" in tc && typeof tc.title === "string" ? tc.title.trim() : "";
  return (t || "An action").slice(0, 200);
}

export class ExternalLaneManager {
  readonly #lanes = new Map<string, XLane>();
  readonly #deps: XLaneDeps;
  #askSeq = 0;

  constructor(deps: XLaneDeps) { this.#deps = deps; }

  list(): XLaneView[] { return [...this.#lanes.values()].map((l) => structuredClone(l.view)); }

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
    if (!made.ok) {
      return { ok: false, reason: made.code === "no-repo" ? "Outside agents run only in their own git worktree. Open a folder inside a git repository that has at least one commit, then start one." : made.reason };
    }
    const id = `xlane-${randomBytes(4).toString("hex")}`;
    const lane: XLane = {
      view: { id, agentId: spec.id, label: spec.label, outsideGate: true, status: "starting", cwd: made.laneCwd, worktree: made.path, branch: made.branch, caps: spec.caps, turns: [], ask: null, error: "", closed: false, note: "" },
      conn: null, sessionId: "", wt: made, asks: [], stopping: false, ended: false,
    };
    this.#lanes.set(id, lane);
    const env = externalAgentEnv(this.#deps.env(), spec);
    const connect: NonNullable<XLaneDeps["connect"]> = this.#deps.connect ?? ((p, cwd, e) => new ACPClient(p.cmd, p.args, cwd, e, { inheritEnv: false, verbatimArgs: p.verbatim }));
    const conn: AcpConn = connect(plan, made.laneCwd, env);
    lane.conn = conn;
    conn.onNotify = (method: string, params: unknown) => this.#onNotify(lane, method, params);
    conn.onRequest = (method: string, params: unknown) => this.#onRequest(lane, method, params);
    conn.onExit = (code: number | null) => this.#onExit(lane, code);
    this.#auditLane(lane, "allow", "medium", `${id} started outside the LUCID gate in its own worktree`);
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

  /** Send one prompt. Refused unless policy still allows outside agents and the lane is idle. The turn runs in
   *  the background; the view shows it as it streams. */
  prompt(laneId: string, text: string): { ok: true } | { ok: false; reason: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: "That agent is gone." };
    const policy = this.#deps.policy();
    if (!policy.allowed) {
      // Policy no longer allows an agent outside the gate: refuse the prompt and end the session that is still
      // running (fail-closed), keeping its work on its branch the way Stop does.
      this.#auditLane(lane, "block", "medium", `${laneId} prompt refused by policy: ${policy.reason}`);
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

  #auditLane(lane: XLane, decision: SecurityDecision, severity: SecuritySeverity, reason: string): void {
    this.#audit(lane.view.agentId, decision, severity, reason);
  }

  /** The session's end, audited once whichever path (Stop, policy, a failed start, the process exiting) came first. */
  #ended(lane: XLane, why: string): void {
    if (lane.ended) return;
    lane.ended = true;
    this.#auditLane(lane, "allow", "info", `${lane.view.id} ended: ${why}`);
  }
}
