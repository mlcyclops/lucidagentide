// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/internal_routes.ts - what the Rust engine asks this one to do while they run side by side
// (docs/parity/internal-calls.md; the client is native/crates/lucid-engine/src/internal.rs). The calls exist only on the
// socket file and only with the token of their own that came in the start line. The tokens of the page and of the agents
// do not open them, and the program on the public port passes no /internal/ path on.

import { isAbsolute } from "node:path";
import { type CollabOptions, type CollabTranscriptTurn, MAX_PROMPT_AUDIO_BYTES, validPromptAudio } from "./collab/frames.ts";
import { type ShareAct, shareActOf, type ShareState, shareStateOf } from "./outside_share.ts";
import { COMMAND_MODES, COMMAND_NAME_RE, type CommandMode } from "../harness/commands/spec.ts";
import { agentBuilderOpenSpec } from "../harness/agent/handoff.ts";
import { slashCommandCreateDraft } from "../harness/commands/handoff.ts";
import { ATTACH_LIMITS } from "./attach_kinds.ts";
import type { PluginMcpServer } from "./plugins/mcp.ts";
import type { PdfTextReply } from "./attachments.ts";
import type { SecurityEventInput } from "./audit_export.ts";
import { tokenValid } from "./origin_guard.ts";
import { chatStateOf, type ChatState, type GoalBlock, type GoalThere, type Wanted } from "./outside_chat.ts";
import type { WebAnswer } from "./web_read_policy.ts";

export const INTERNAL_HEADER = "x-lucid-internal";
/** Beside the internal token: the request came from the agent of the chat that the Rust engine runs. That engine takes
 *  the header off every request of its public port. */
export const AGENT_HEADER = "x-lucid-agent";
export const AGENT_RESTART = "/internal/agent/restart";
export const WORKSPACE_CHANGED = "/internal/workspace/changed";
export const CREDENTIALS_RELOAD = "/internal/credentials/reload";
export const BLOCK_RECORD = "/internal/security/block";
export const CURRENT_SESSION = "/internal/session";
export const BUSY = "/internal/busy";
export const REPO_CLONE = "/internal/workspace/clone";
export const SECURITY_EVENT = "/internal/security/event";
export const COMMAND_EVENT = "/internal/command/event";
export const SKILLS_DISCOVER = "/internal/skills/discover";
export const AGENT_PREPARE = "/internal/agent/prepare";
export const CHAT_PREAMBLE = "/internal/chat/preamble";
export const CHAT_ASK = "/internal/chat/ask";
export const CHAT_MODEL = "/internal/chat/startup-model";
export const CHAT_ENDED = "/internal/chat/ended";
export const CHAT_WROTE = "/internal/chat/wrote";
export const CHAT_LIMIT = "/internal/chat/usage-limit";
export const CHAT_EVENTS = "/internal/chat/events";
export const CHAT_ANSWER = "/internal/chat/answer";
export const CHAT_SYNC = "/internal/chat/sync";
export const CHAT_HELD = "/internal/chat/held";
export const CHAT_NEEDED = "/internal/chat/needed";
export const CHAT_NOTE = "/internal/chat/note";
export const CHAT_FOLDERS = "/internal/chat/folders";
export const CHAT_FOLDER_GRANTED = "/internal/chat/folder-granted";
export const CHAT_HANDOFF = "/internal/chat/handoff";
export const HISTORY_LIVE = "/internal/history/live";
export const HISTORY_STEPS = "/internal/history/steps";
export const HISTORY_HELD = "/internal/history/held";
export const PLUGIN_STATE = "/internal/plugins/state";
export const PDF_TEXT = "/internal/attachments/pdf";
export const MODEL_COMPLETE = "/internal/complete";
export const LANE_CHANNEL = "/internal/lanes/channel";
export const SIDE_VIEW = "/internal/side/view";
/** The sender of a browser or preview request of the Rust engine, and the state it leaves here. */
export const BROWSER_SAID = "/internal/browser";
/** What the routes of the Rust engine that ask a model beside the chat read from this one. */
export const SIDE_VIEWS = ["session", "models", "status", "goal", "knowledge", "sessions", "tail", "buddy-tail", "transcript", "work", "attached"] as const;
export type SideView = (typeof SIDE_VIEWS)[number];
export const AUTH_BROKER = "/internal/auth/broker";
export const AUTH_SEEN = "/internal/auth/seen";
export const RELAY_HOST = "/internal/browser-relay/host";
/** The share of the Rust engine (outside_share.ts). */
export const SHARE_STATE = "/internal/share/state";
export const SHARE_TAPS = "/internal/share/taps";
export const SHARE_CONTEXT = "/internal/share/context";
export const SHARE_LANE = "/internal/share/lane";
export const SHARE_ACT = "/internal/share/act";
export const SHARE_TRANSCRIBE = "/internal/share/transcribe";
export const SHARE_AUDIT = "/internal/share/audit";
const BODY_MAX = 64 * 1024;
/** The largest voice clip a guest may send, in base64, and the JSON around it. */
const CLIP_BODY_MAX = Math.ceil(MAX_PROMPT_AUDIO_BYTES / 3) * 4 + 1024;
/** A question and its whole answer. */
const TURN_MAX = 16 * 1024 * 1024;
/** A message of a chat, or of an imported export, with the extractor's instructions: far more than BODY_MAX
 *  (docs/parity/personal-door-cases.json, internalComplete). */
const COMPLETE_BODY_MAX = 8 * 1024 * 1024;
/** One attached file in base64 (attach_kinds.ts ATTACH_LIMITS.bytes), and the JSON around it. */
const PDF_BODY_MAX = Math.ceil(ATTACH_LIMITS.bytes / 3) * 4 + 1024;
/** One request of an agent's tool in base64 (TOOL_BODY_MAX of the Rust engine), and the JSON around it. */
const BROWSER_BODY_MAX = 3 * 1024 * 1024;
const REASON_MAX = 300;

/** Folders of a contained start on Windows: to read, and to read and write. */
export interface Folders { rx: string[]; rw: string[] }

export interface InternalBlock { tool: string; severity: string; findings: string; reason: string; sessionId?: string }
export interface InternalSkill { name: string; description: string; source: string; filePath: string; baseDir: string; nativeInvocation?: string }
/** A chat turn of the Rust engine that is over. `ran` is missing when omp never got the prompt. */
export interface EndedTurn {
  session: string; asked: string; answer: string; model: string;
  ran?: { startedAt: number; tookMs: number; firstMs?: number; ok: boolean; tokensIn?: number; costUsd?: number };
}
/** A message of the window, ready for the agent: its text for the model, for the windows, and as a note to a turn that
 *  runs already. Or why it goes nowhere. */
export type ChatAsk = { refused: string } | { text: string; shown: string; note: string; goal?: GoalThere };
/** What the Rust engine cannot know of a share it hosts. */
export interface ShareContext {
  session: { sessionId: string; title: string; model: string; hostName: string };
  posture: { cui: boolean; lockdown: boolean };
  options: CollabOptions;
  /** The folder behind each workspace id of `options`. */
  workspacePaths: Record<string, string>;
}
export interface InternalCalls {
  token: string;
  /** `keep` restarts without ending the open chat, as after a change of the account in use. */
  restartAgent(keep: boolean): void;
  /** A lane of the Rust engine: accept `key` for the calls it signs, or with `drop` refuse it again. False: the key
   *  is not taken. */
  laneChannel(laneId: string, key: string, drop: boolean): boolean;
  /** The Rust engine switched the workspace: restart the agent in it and tell the guests of a shared session. */
  workspaceChanged(): void;
  /** Read the stored keys again: new ones are set, ones that are gone are removed. */
  reloadCredentials(): void;
  recordBlock(b: InternalBlock): { id: string };
  /** The session of the chat, whether omp wrote it down (only then another omp can open it), and the mode of the
   *  composer. `notes` wait for the next turn. */
  currentSession(): { sessionId: string | null; stored: boolean; ui: string; notes: { text: string; guest: boolean }[] };
  /** A note that waited in the Rust chat when this engine took the chat over. */
  chatNote(note: { text: string; guest: boolean }): void;
  /** LUCID's gated launcher and, when `omp`, the omp this engine resolved, for the browser relay host the Rust engine
   *  writes. `failed`: why this engine cannot start an omp. */
  relayHost(omp: boolean): { hostCommand: string[] | null; ompBin: string | null; failed?: string };
  /** What would be cut off if this engine ended now, for the log, or null. */
  busy(): string | null;
  cloneRepo(url: string): Promise<{ ok: boolean; path?: string; error?: string }>;
  securityEvent(e: SecurityEventInput): void;
  /** The rules of a goal kept a call from running. */
  goalBlocked(b: GoalBlock): void;
  commandEvent(event: "command_created" | "command_rejected", fields: Record<string, unknown>): void;
  /** The skills omp would load for the workspace, or none when that cannot be found out. */
  discoverSkills(workspace: string): Promise<InternalSkill[]>;
  /** Every name a skill of the workspace has, hidden ones included. Throws when that cannot be found out. */
  skillNames(workspace: string): Promise<string[]>;
  /** What a main agent that the Rust engine starts for the workspace needs of this one. Throws when it cannot have it. */
  prepareAgent(workspace: string): Promise<{ skills: string; env: Record<string, string>; mcpServers: Record<string, unknown>[] }>;
  /** What stands before the text of the next turn in `session`. */
  chatPreamble(session: string, creator: boolean): Promise<string>;
  chatAsk(asked: Record<string, unknown>, model: string): Promise<ChatAsk>;
  /** The model a fresh session opens on, of those in its `configOptions`; "" leaves omp's. */
  chatStartupModel(configOptions: unknown[], remembered: string): string;
  chatEnded(turn: EndedTurn): void;
  /** The chat's agent wrote this file, which is its own in the checkout registry now. */
  chatWrote(path: string): void;
  /** What the agent's tools told this engine since the last call, for the turn of `session`; waits for the first. */
  chatEvents(session: string, got: number): Promise<{ n: number; events: unknown[] }>;
  /** Whether a call that was among those events may run. False when it does not wait (any more). */
  chatAnswer(id: string, answer: WebAnswer): boolean;
  /** How the chat of the Rust engine stands, and which wants it carried out. Gives what is wanted of it, or waits. */
  chatSync(state: ChatState, done: readonly { n: number; ok: boolean }[]): Promise<Wanted>;
  /** The lane that has this session open. */
  sessionHeld(sessionId: string): { laneId: string; name: string; status: string } | null;
  /** Why the chat's agent must stay though the chat does not use it. */
  chatNeeded(): string | null;
  /** The folders the user gave the chat's agent for good that a start with these folders may add. */
  chatFolders(given: Folders): Folders;
  /** The user gave the chat's agent a folder for good: its tool may claim it once. */
  chatFolderGranted(path: string, mode: "rx" | "rw", reason: string): void;
  /** Whether a provider's error says that the account's limit is used up. */
  isUsageLimit(error: string): boolean;
  /** Which sessions the main chat and the lanes hold. */
  liveSessions(): InternalLive;
  /** Which sessions are held and by which agent `id` is. With `release`, the main chat, if it holds `id` and no
   *  agent does, opens a new session first. */
  heldSessions(id: string, release: boolean): Promise<InternalHeld>;
  /** The MCP servers of the plugins the Rust engine runs. */
  pluginState(state: PluginState): Promise<unknown>;
  /** The activity recorded beside a session, once the recorder counts on from the transcript's user messages. */
  sessionSteps(sessionId: string, userTotal: number): unknown[];
  /** The text of an attached PDF: there is no PDF reader outside this engine. */
  pdfText(data: Uint8Array): Promise<PdfTextReply>;
  /** One completion of the model, under the same pin, lockdown and fallbacks as this engine's own. "" on any failure.
   *  `signal` aborts it: the caller closed the connection. */
  complete(system: string, user: string, signal: AbortSignal): Promise<string>;
  /** One of the views, as the route of this engine reads it for its own model call. `arg` is the query, the session,
   *  the lane or the window it is about. */
  sideView(view: SideView, arg: string): Promise<unknown>;
  /** One thing the Rust engine's browser and preview groups say or ask (`browserAndPreview` of dev.ts). */
  browserAndPreview(said: Record<string, unknown>): Promise<unknown>;
  /** Whether a sign-in or sign-out at a provider may start, and how its program is started. */
  authBroker(verb: "login" | "logout", body: Record<string, unknown>): Promise<BrokerPlan>;
  /** The Rust engine ended a sign-in it ran: why, for the provider's card here. */
  signInEnded(oauthId: string, why: string): void;
  /** What `GET /api/auth` of the Rust engine cannot know: the models the user is on (chosen, then last used) and the
   *  version that ran before this one. */
  authSeen(): { current: string[]; upgradedFrom?: string };
  /** How the share of the Rust engine stands. */
  shareState(state: ShareState): void;
  /** The JSON of each tap for its guests; waits for the first. `gone` aborts: the caller closed the connection. */
  shareTaps(gone: AbortSignal): Promise<string[]>;
  shareContext(favModels: string[]): ShareContext;
  /** What was said in the lane so far. Its events are tapped from then on. */
  shareLane(laneId: string): CollabTranscriptTurn[];
  /** What a guest asked for, or why it was refused. */
  shareAct(act: ShareAct): string | null;
  /** The words of a voice clip, "" when it cannot be transcribed. */
  transcribe(clip: Uint8Array, mime: string): Promise<string>;
  /** Audits what happened to the share or a guest of it (collab/collab_audit.ts). False: no such action. */
  shareAudit(action: string, meta: object): boolean;
}
export interface InternalHeld { holder: string | null; own: string[]; elsewhere: string[]; spokes: string[] }
export interface PluginState { mcp: PluginMcpServer[] }
/** A refusal, why the program could not be made ready, or the program: its argv, folder and environment. */
export type BrokerPlan = { oauthId: string } & (
  | { refused: string }
  | { failed: string }
  | { argv: string[]; cwd: string; env: Record<string, string | undefined>; answer: string | null; riskGated: boolean; urlHost: string | null; developerMode: boolean }
);
function authBroker(calls: InternalCalls, { verb, body }: Record<string, unknown>): Promise<Response> | Response {
  if ((verb !== "login" && verb !== "logout" && verb !== "ended") || typeof body !== "object" || body === null) return bad("not a sign-in");
  if (verb !== "ended") return calls.authBroker(verb, body as Record<string, unknown>).then(done);
  const { oauthId, why } = body as Record<string, unknown>;
  if (typeof oauthId !== "string" || !oauthId || typeof why !== "string" || !why || why.length > 300) return bad("not the end of a sign-in");
  calls.signInEnded(oauthId, why);
  return done();
}

export interface InternalLive { appVersion: string; sessionId: string | null; busy: boolean; driven: string | null; lanes: { id: string; name: string; sessionId: string | null; status: string }[] }

const bad = (error: string): Response => Response.json({ ok: false, error }, { status: 400 });
const done = (data: unknown = null): Response => Response.json({ ok: true, data });

function blockOf(b: Record<string, unknown>): InternalBlock | null {
  const { tool, severity, findings, reason, sessionId } = b;
  if (typeof tool !== "string" || !tool || typeof reason !== "string" || !reason || typeof severity !== "string" || typeof findings !== "string") return null;
  if (sessionId !== undefined && typeof sessionId !== "string") return null;
  return { tool, severity, findings, reason, ...(sessionId === undefined ? {} : { sessionId }) };
}

const isTexts = (v: unknown): v is string[] => Array.isArray(v) && v.every((x) => typeof x === "string");
const isReason = (v: unknown): v is string => typeof v === "string" && v !== "" && v.length <= REASON_MAX;

const DECISIONS = { exec_decision: "exec", egress_decision: "egress", sandbox_grant: "approval" } as const;

/** A decision about a call of the Rust engine's agent, or null. */
function decisionOf({ decision, severity, tool, tier, reason, sessionId }: Record<string, unknown>, type: keyof typeof DECISIONS): SecurityEventInput | null {
  if ((decision !== "allow" && decision !== "block") || (severity !== "critical" && severity !== "high" && severity !== "medium")) return null;
  if (!isReason(tool) || !isReason(reason) || (sessionId !== undefined && typeof sessionId !== "string")) return null;
  if (tier !== undefined && (typeof tier !== "string" || !/^T[0-4]$/.test(tier))) return null;
  return { category: DECISIONS[type], type, decision, severity, tool, reason, tier, sessionId };
}

const GOAL_RULES: readonly unknown[] = ["managed-deny", "catastrophic", "risk-dial", "call-budget"] satisfies GoalBlock["why"][];

/** A call that the rules of a goal kept from running, or null. */
function goalBlockOf({ why, ...b }: Record<string, unknown>): GoalBlock | null {
  const event = b.decision === "block" && typeof b.tier === "string" && GOAL_RULES.includes(why) ? decisionOf(b, "exec_decision") : null;
  return event && { why: why as GoalBlock["why"], tool: event.tool ?? "", tier: event.tier as GoalBlock["tier"], severity: event.severity, reason: event.reason ?? "", sessionId: event.sessionId };
}

/** What a report's reach-out to the network or a decision about a call is audited as, or null. Nothing else can be put
 *  into the audit this way. */
function reachoutOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, reason } = b;
  if (type === "exec_decision" || type === "egress_decision" || type === "sandbox_grant") return decisionOf(b, type);
  if (type !== "report_fetch" && type !== "report_pr_list") return null;
  const tool = type === "report_fetch" ? "git" : "gh";
  if (b.tool !== tool || !isReason(reason)) return null;
  return { category: "egress", decision: "allow", severity: "info", type, tool, reason };
}

/** What the Rust engine's scheduler did with a job: the event dev.ts records for its own. */
function jobOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, reason, decision, severity } = b;
  if (type !== "scheduled_job" || tool !== "scheduled_job" || !isReason(reason)) return null;
  if ((decision !== "allow" && decision !== "block") || (severity !== "info" && severity !== "medium")) return null;
  return { category: "exec", type, decision, severity, tool, reason };
}

/** What became of a wish of the Rust engine's chat for a secret: the event secret_intake.ts records for one of this
 *  engine. Names only. */
function secretOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, decision, reason } = b;
  if (type !== "secret_intake" || tool !== "request_secret" || !isReason(reason)) return null;
  if (decision !== "allow" && decision !== "block" && decision !== "prompt") return null;
  return { category: "approval", type, decision, severity: decision === "block" ? "low" : "info", tool, reason };
}

/** The preview panel of the Rust engine started an app at the user's click. */
function launchOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, reason } = b;
  if (type !== "preview_electron_launch" || tool !== "preview" || !isReason(reason)) return null;
  return { category: "exec", decision: "allow", severity: "info", type, tool, reason };
}

/** The Rust engine's scan refused an attached file or a change to a picture: the event dev.ts records for one that it
 *  refused itself. No quarantine record, for there is nothing to approve. */
function scanRefusalOf(b: Record<string, unknown>, sessionId: string | null): SecurityEventInput | null {
  const { type, tool, reason } = b;
  if (type !== "scanner_block" || (tool !== "attachment" && tool !== "ask-lucid-image-edit") || !isReason(reason)) return null;
  return { category: "scanner", type, decision: "block", severity: "high", tool, reason, sessionId: sessionId ?? undefined };
}

/** What the user did with a row of the Security panel in the Rust engine. What was decided and by whom follows from the
 *  kind, so nothing else can be claimed. */
function reviewOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, severity, sessionId } = b;
  if (type !== "block_approved" && type !== "block_dismissed" && type !== "artifact_reviewed") return null;
  if (severity !== "critical" && severity !== "high" && severity !== "medium" && severity !== "low" && severity !== "info") return null;
  if ((tool !== undefined && typeof tool !== "string") || (sessionId !== undefined && typeof sessionId !== "string")) return null;
  const release = type === "block_approved";
  const reason = release ? "override by user" : "acknowledged by user";
  return { category: "approval", type, decision: release ? "allow" : "block", severity, tool, reason, sessionId, ...(type === "artifact_reviewed" ? {} : { identity: "user" }) };
}

/** The acts of one request of the Rust engine's Security panel, or null when one of them is none. */
function reviewsOf({ type, acts }: Record<string, unknown>): SecurityEventInput[] | null {
  if (type !== "reviews" || !Array.isArray(acts)) return null;
  const events = acts.map((a) => (typeof a === "object" && a !== null ? reviewOf(a as Record<string, unknown>) : null));
  return events.every((e) => e !== null) ? events : null;
}

/** Only the fields that are metadata of a command, never its text. A rejected draft may have no name. */
/** ADR-0783: the commit panel of the Rust engine decided whether a commit may run the repository's hooks. */
function commitOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, decision, reason } = b;
  if (type !== "exec_decision" || tool !== "git_ai.commit" || (decision !== "allow" && decision !== "block") || !isReason(reason)) return null;
  return { category: "exec", type, decision, severity: "medium", tool, reason };
}

function folderGranted(calls: InternalCalls, { path, mode, reason }: Record<string, unknown>): Response {
  if (typeof path !== "string" || !path || (mode !== "rx" && mode !== "rw") || typeof reason !== "string") return bad("no folder");
  calls.chatFolderGranted(path, mode, reason);
  return done();
}

function commandEvent(calls: InternalCalls, b: Record<string, unknown>): Response {
  const { event, name, mode, reason } = b;
  if (typeof name !== "string" || (name !== "" && !COMMAND_NAME_RE.test(name))) return bad("not a command event");
  if (event === "command_created" && name && COMMAND_MODES.includes(mode as CommandMode)) calls.commandEvent(event, { name, mode });
  else if (event === "command_rejected" && isReason(reason)) calls.commandEvent(event, { name, reason });
  else return bad("not a command event");
  return done();
}

async function discover(calls: InternalCalls, { workspace, names }: Record<string, unknown>): Promise<Response> {
  if (typeof workspace !== "string" || !isAbsolute(workspace)) return bad("no full path");
  if (names === true) return done({ names: await calls.skillNames(workspace) });
  const skills = (await calls.discoverSkills(workspace)).map(({ name, description, source, filePath, baseDir, nativeInvocation }) =>
    ({ name: String(name), description: String(description ?? ""), source: String(source ?? ""), filePath, baseDir, nativeInvocation }));
  return done({ skills });
}

async function prepare(calls: InternalCalls, { workspace }: Record<string, unknown>): Promise<Response> {
  if (typeof workspace !== "string" || !isAbsolute(workspace)) return bad("no full path");
  const { skills, env, mcpServers } = await calls.prepareAgent(workspace);
  return done({ skills, env, mcpServers });
}

async function preamble(calls: InternalCalls, { session, creator }: Record<string, unknown>): Promise<Response> {
  if (typeof session !== "string" || !session || typeof creator !== "boolean") return bad("not a turn");
  return done({ preamble: await calls.chatPreamble(session, creator) });
}

async function ask(calls: InternalCalls, { model, asked }: Record<string, unknown>): Promise<Response> {
  if (typeof model !== "string" || typeof asked !== "object" || asked === null || Array.isArray(asked)) return bad("not a message");
  return done(await calls.chatAsk({ ...asked }, model));
}

async function sync(calls: InternalCalls, { state, done: over }: Record<string, unknown>): Promise<Response> {
  const now = chatStateOf(state);
  const result = (d: unknown): d is { n: number; ok: boolean } => typeof d === "object" && d !== null && "n" in d && typeof d.n === "number" && "ok" in d && typeof d.ok === "boolean";
  return now && Array.isArray(over) && over.every(result) ? done(await calls.chatSync(now, over)) : bad("not a state");
}

/** The drafts a call hands to the user: an agent for the Agent Builder, a slash command. Only a valid one without a
 *  secret in it. */
function handoff({ title, args }: Record<string, unknown>): Response {
  if (typeof title !== "string") return bad("not a call");
  const spec = agentBuilderOpenSpec(title, args);
  const command = slashCommandCreateDraft(title, args);
  return done({ events: [...(spec ? [{ type: "agent-builder-open", spec }] : []), ...(command ? [{ type: "slash-command-created", command }] : [])] });
}

function endedOf({ session, asked, answer, model, ran }: Record<string, unknown>): EndedTurn | null {
  if (typeof session !== "string" || typeof asked !== "string" || typeof answer !== "string" || typeof model !== "string") return null;
  if (ran === undefined) return { session, asked, answer, model };
  if (typeof ran !== "object" || ran === null) return null;
  const { startedAt, tookMs, firstMs, ok, tokensIn, costUsd } = ran as Record<string, unknown>;
  const count = (n: unknown): n is number | undefined => n === undefined || typeof n === "number";
  if (typeof startedAt !== "number" || typeof tookMs !== "number" || typeof ok !== "boolean" || !count(firstMs) || !count(tokensIn) || !count(costUsd)) return null;
  return { session, asked, answer, model, ran: { startedAt, tookMs, firstMs, ok, tokensIn, costUsd } };
}

/** The answer to an internal call, or null when `path` is none. `calls` is null in an engine that takes none. */
export async function handleInternal(req: Request, path: string, calls: InternalCalls | null): Promise<Response | null> {
  if (!calls) return null;
  let run: (body: Record<string, unknown>) => Response | Promise<Response>;
  switch (path) {
    case AGENT_RESTART: run = ({ keep }) => { calls.restartAgent(keep === true); return done(); }; break;
    case WORKSPACE_CHANGED: run = () => { calls.workspaceChanged(); return done(); }; break;
    case CREDENTIALS_RELOAD: run = () => { calls.reloadCredentials(); return done(); }; break;
    case BLOCK_RECORD: run = (body) => { const b = blockOf(body); return b ? done({ id: calls.recordBlock(b).id }) : bad("not a block"); }; break;
    case CURRENT_SESSION: run = () => done(calls.currentSession()); break;
    case BUSY: run = () => done({ busy: calls.busy() }); break;
    case LANE_CHANNEL: run = ({ laneId, key, drop }) => typeof laneId === "string" && typeof key === "string" && typeof drop === "boolean"
      ? calls.laneChannel(laneId, key, drop) ? done({}) : bad("not a lane key") : bad("not a lane key"); break;
    case REPO_CLONE: run = async (body) => (typeof body.url === "string" && body.url ? Response.json(await calls.cloneRepo(body.url)) : bad("no url")); break;
    case SECURITY_EVENT: run = (body) => {
      const stopped = body.type === "loop_block" ? goalBlockOf(body) : null;
      if (stopped) { calls.goalBlocked(stopped); return done(); }
      const one = reachoutOf(body) ?? commitOf(body) ?? launchOf(body) ?? jobOf(body) ?? secretOf(body) ?? scanRefusalOf(body, calls.currentSession().sessionId);
      const events = one ? [one] : reviewsOf(body);
      if (!events) return bad("not a security event");
      for (const e of events) calls.securityEvent(e);
      return done();
    }; break;
    case PDF_TEXT: run = async ({ data }) => (typeof data === "string" ? done(await calls.pdfText(Buffer.from(data, "base64"))) : bad("no data")); break;
    case MODEL_COMPLETE: run = async ({ system, user }) => (typeof system === "string" && typeof user === "string" ? done({ text: await calls.complete(system, user, req.signal) }) : bad("no prompt")); break;
    case SIDE_VIEW: run = async ({ view, arg }) => (SIDE_VIEWS.includes(view as SideView) && typeof arg === "string" ? done({ view: await calls.sideView(view as SideView, arg) }) : bad("not a view")); break;
    case BROWSER_SAID: run = async (body) => done(await calls.browserAndPreview(body)); break;
    case COMMAND_EVENT: run = (body) => commandEvent(calls, body); break;
    case SKILLS_DISCOVER: run = (body) => discover(calls, body); break;
    case AGENT_PREPARE: run = (body) => prepare(calls, body); break;
    case CHAT_PREAMBLE: run = (body) => preamble(calls, body); break;
    case CHAT_ASK: run = (body) => ask(calls, body); break;
    case CHAT_MODEL: run = ({ configOptions, remembered }) => Array.isArray(configOptions) && typeof remembered === "string"
      ? done({ model: calls.chatStartupModel(configOptions, remembered) }) : bad("no models"); break;
    case CHAT_ENDED: run = (body) => { const t = endedOf(body); if (!t) return bad("not a turn"); calls.chatEnded(t); return done(); }; break;
    case CHAT_WROTE: run = ({ path: file }) => { if (typeof file !== "string" || !file) return bad("no file"); calls.chatWrote(file); return done(); }; break;
    case CHAT_LIMIT: run = ({ error }) => typeof error === "string" ? done({ limited: calls.isUsageLimit(error) }) : bad("no error"); break;
    case CHAT_EVENTS: run = async ({ session, got }) => typeof session === "string" && session && typeof got === "number" ? done(await calls.chatEvents(session, got)) : bad("not a turn"); break;
    case CHAT_ANSWER: run = ({ id, allow, reason, anySite }) => typeof id === "string" && typeof allow === "boolean" && typeof reason === "string"
      ? done({ taken: calls.chatAnswer(id, { allow, reason, ...(allow && anySite === true ? { anySite } : {}) }) }) : bad("not an answer"); break;
    case CHAT_SYNC: run = (body) => sync(calls, body); break;
    case CHAT_HELD: run = ({ sessionId }) => typeof sessionId === "string" ? done({ held: calls.sessionHeld(sessionId) }) : bad("no session"); break;
    case CHAT_NEEDED: run = () => done({ why: calls.chatNeeded() }); break;
    case CHAT_NOTE: run = ({ text, guest }) => { if (typeof text !== "string" || typeof guest !== "boolean") return bad("not a note"); calls.chatNote({ text, guest }); return done(); }; break;
    case CHAT_FOLDERS: run = ({ rx, rw }) => isTexts(rx) && isTexts(rw) ? done(calls.chatFolders({ rx, rw })) : bad("no folders"); break;
    case CHAT_FOLDER_GRANTED: run = (body) => folderGranted(calls, body); break;
    case CHAT_HANDOFF: run = handoff; break;
    case AUTH_BROKER: run = (body) => authBroker(calls, body); break;
    case AUTH_SEEN: run = () => done(calls.authSeen()); break;
    case RELAY_HOST: run = ({ omp }) => (typeof omp === "boolean" ? done(calls.relayHost(omp)) : bad("no question")); break;
    case HISTORY_LIVE: run = () => done(calls.liveSessions()); break;
    case HISTORY_HELD: run = async ({ id, release }) => (typeof id === "string" ? done(await calls.heldSessions(id, release === true)) : bad("no session")); break;
    case PLUGIN_STATE: run = async ({ mcp }) => (Array.isArray(mcp) ? done(await calls.pluginState({ mcp: mcp as PluginMcpServer[] })) : bad("no servers")); break;
    case HISTORY_STEPS: run = ({ sessionId, userTotal }) => (typeof sessionId === "string" && typeof userTotal === "number" ? done({ steps: calls.sessionSteps(sessionId, userTotal) }) : bad("no session")); break;
    case SHARE_STATE: run = (body) => { const s = shareStateOf(body); if (!s) return bad("not a state"); calls.shareState(s); return done(); }; break;
    // The taps are JSON already: the answer of `done` around them, without reading them again.
    case SHARE_TAPS: run = async () => new Response(`{"ok":true,"data":{"taps":[${(await calls.shareTaps(req.signal)).join(",")}]}}`, { headers: { "content-type": "application/json;charset=utf-8" } }); break;
    case SHARE_CONTEXT: run = ({ favModels }) => isTexts(favModels) ? done(calls.shareContext(favModels)) : bad("no models"); break;
    case SHARE_LANE: run = ({ laneId }) => typeof laneId === "string" && laneId ? done({ turns: calls.shareLane(laneId) }) : bad("no lane"); break;
    case SHARE_ACT: run = (body) => { const a = shareActOf(body); return a ? done({ refused: calls.shareAct(a) }) : bad("not an act"); }; break;
    case SHARE_TRANSCRIBE: run = async ({ data, mime }) => {
      const clip = { b64: data, mime };
      return validPromptAudio(clip) ? done({ text: await calls.transcribe(Buffer.from(clip.b64, "base64"), clip.mime) }) : bad("not a clip");
    }; break;
    case SHARE_AUDIT: run = ({ action, meta }) => typeof action === "string" && typeof meta === "object" && meta !== null && !Array.isArray(meta)
      ? done({ recorded: calls.shareAudit(action, meta) }) : bad("not an audit entry"); break;
    default: return null;
  }
  if (!tokenValid(req.headers.get(INTERNAL_HEADER), calls.token)) return new Response("forbidden", { status: 403 });
  if (req.method !== "POST") return new Response("method not allowed", { status: 405 });
  let body: unknown;
  try {
    const text = await req.text();
    // A guest's words are cut to their length by this engine, not refused for it: as much as a whole turn.
    if (text.length > (path === PDF_TEXT ? PDF_BODY_MAX : path === MODEL_COMPLETE ? COMPLETE_BODY_MAX : path === BROWSER_SAID ? BROWSER_BODY_MAX : path === SHARE_TRANSCRIBE ? CLIP_BODY_MAX : path === CHAT_ENDED || path === CHAT_ASK || path === CHAT_MODEL || path === CHAT_HANDOFF || path === PLUGIN_STATE || path === SECURITY_EVENT || path === SHARE_ACT ? TURN_MAX : BODY_MAX)) return bad("too long");
    body = JSON.parse(text);
  } catch { return bad("not JSON"); }
  if (typeof body !== "object" || body === null || Array.isArray(body)) return bad("not an object");
  try { return await run(body as Record<string, unknown>); } catch (e) {
    console.error(`[internal] ${path}:`, e);
    return Response.json({ ok: false, error: "internal error" }, { status: 500 });
  }
}
