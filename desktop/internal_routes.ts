// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/internal_routes.ts - what the Rust engine asks this one to do while they run side by side
// (docs/parity/internal-calls.md; the client is native/crates/lucid-engine/src/internal.rs). The calls exist only on the
// socket file and only with the token of their own that came in the start line. The tokens of the page and of the agents
// do not open them, and the program on the public port passes no /internal/ path on.

import { isAbsolute } from "node:path";
import { COMMAND_MODES, COMMAND_NAME_RE, type CommandMode } from "../harness/commands/spec.ts";
import { ATTACH_LIMITS } from "./attach_kinds.ts";
import type { PdfTextReply } from "./attachments.ts";
import type { SecurityEventInput } from "./audit_export.ts";
import { tokenValid } from "./origin_guard.ts";

export const INTERNAL_HEADER = "x-lucid-internal";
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
export const HISTORY_LIVE = "/internal/history/live";
export const HISTORY_STEPS = "/internal/history/steps";
export const PDF_TEXT = "/internal/attachments/pdf";
export const MODEL_COMPLETE = "/internal/complete";
const BODY_MAX = 64 * 1024;
/** A message of a chat, or of an imported export, with the extractor's instructions: far more than BODY_MAX
 *  (docs/parity/personal-door-cases.json, internalComplete). */
const COMPLETE_BODY_MAX = 8 * 1024 * 1024;
/** One attached file in base64 (attach_kinds.ts ATTACH_LIMITS.bytes), and the JSON around it. */
const PDF_BODY_MAX = Math.ceil(ATTACH_LIMITS.bytes / 3) * 4 + 1024;
const REASON_MAX = 300;

export interface InternalBlock { tool: string; severity: string; findings: string; reason: string; sessionId?: string }
export interface InternalSkill { name: string; description: string; source: string; filePath: string; baseDir: string; nativeInvocation?: string }
export interface InternalCalls {
  token: string;
  restartAgent(): void;
  /** The Rust engine switched the workspace: restart the agent in it and tell the guests of a shared session. */
  workspaceChanged(): void;
  /** Read the stored keys again: new ones are set, ones that are gone are removed. */
  reloadCredentials(): void;
  recordBlock(b: InternalBlock): { id: string };
  currentSession(): string | null;
  /** What would be cut off if this engine ended now, for the log, or null. */
  busy(): string | null;
  cloneRepo(url: string): Promise<{ ok: boolean; path?: string; error?: string }>;
  securityEvent(e: SecurityEventInput): void;
  commandEvent(event: "command_created" | "command_rejected", fields: Record<string, unknown>): void;
  /** The skills omp would load for the workspace, or none when that cannot be found out. */
  discoverSkills(workspace: string): Promise<InternalSkill[]>;
  /** Every name a skill of the workspace has, hidden ones included. Throws when that cannot be found out. */
  skillNames(workspace: string): Promise<string[]>;
  /** Which sessions the main chat and the lanes hold. */
  liveSessions(): InternalLive;
  /** The activity recorded beside a session, once the recorder counts on from the transcript's user messages. */
  sessionSteps(sessionId: string, userTotal: number): unknown[];
  /** The text of an attached PDF: there is no PDF reader outside this engine. */
  pdfText(data: Uint8Array): Promise<PdfTextReply>;
  /** One completion of the model, under the same pin, lockdown and fallbacks as this engine's own. "" on any failure.
   *  `signal` aborts it: the caller closed the connection. */
  complete(system: string, user: string, signal: AbortSignal): Promise<string>;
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

const isReason = (v: unknown): v is string => typeof v === "string" && v !== "" && v.length <= REASON_MAX;

/** What a report's reach-out to the network is audited as, or null. Nothing else can be put into the audit this way. */
function reachoutOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, reason } = b;
  if (type !== "report_fetch" && type !== "report_pr_list") return null;
  const tool = type === "report_fetch" ? "git" : "gh";
  if (b.tool !== tool || !isReason(reason)) return null;
  return { category: "egress", decision: "allow", severity: "info", type, tool, reason };
}

/** The preview panel of the Rust engine started an app at the user's click. */
function launchOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, reason } = b;
  if (type !== "preview_electron_launch" || tool !== "preview" || !isReason(reason)) return null;
  return { category: "exec", decision: "allow", severity: "info", type, tool, reason };
}

/** The Rust engine's scan refused an attached file: the event dev.ts records for one that it refused itself. */
function attachBlockOf(b: Record<string, unknown>, sessionId: string | null): SecurityEventInput | null {
  const { type, tool, reason } = b;
  if (type !== "scanner_block" || tool !== "attachment" || !isReason(reason)) return null;
  return { category: "scanner", type, decision: "block", severity: "high", tool, reason, sessionId: sessionId ?? undefined };
}

/** Only the fields that are metadata of a command, never its text. A rejected draft may have no name. */
/** ADR-0783: the commit panel of the Rust engine decided whether a commit may run the repository's hooks. */
function commitOf(b: Record<string, unknown>): SecurityEventInput | null {
  const { type, tool, decision, reason } = b;
  if (type !== "exec_decision" || tool !== "git_ai.commit" || (decision !== "allow" && decision !== "block") || !isReason(reason)) return null;
  return { category: "exec", type, decision, severity: "medium", tool, reason };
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

/** The answer to an internal call, or null when `path` is none. `calls` is null in an engine that takes none. */
export async function handleInternal(req: Request, path: string, calls: InternalCalls | null): Promise<Response | null> {
  if (!calls) return null;
  let run: (body: Record<string, unknown>) => Response | Promise<Response>;
  switch (path) {
    case AGENT_RESTART: run = () => { calls.restartAgent(); return done(); }; break;
    case WORKSPACE_CHANGED: run = () => { calls.workspaceChanged(); return done(); }; break;
    case CREDENTIALS_RELOAD: run = () => { calls.reloadCredentials(); return done(); }; break;
    case BLOCK_RECORD: run = (body) => { const b = blockOf(body); return b ? done({ id: calls.recordBlock(b).id }) : bad("not a block"); }; break;
    case CURRENT_SESSION: run = () => done({ sessionId: calls.currentSession() }); break;
    case BUSY: run = () => done({ busy: calls.busy() }); break;
    case REPO_CLONE: run = async (body) => (typeof body.url === "string" && body.url ? Response.json(await calls.cloneRepo(body.url)) : bad("no url")); break;
    case SECURITY_EVENT: run = (body) => { const e = reachoutOf(body) ?? commitOf(body) ?? launchOf(body) ?? attachBlockOf(body, calls.currentSession()); if (!e) return bad("not a security event"); calls.securityEvent(e); return done(); }; break;
    case PDF_TEXT: run = async ({ data }) => (typeof data === "string" ? done(await calls.pdfText(Buffer.from(data, "base64"))) : bad("no data")); break;
    case MODEL_COMPLETE: run = async ({ system, user }) => (typeof system === "string" && typeof user === "string" ? done({ text: await calls.complete(system, user, req.signal) }) : bad("no prompt")); break;
    case COMMAND_EVENT: run = (body) => commandEvent(calls, body); break;
    case SKILLS_DISCOVER: run = (body) => discover(calls, body); break;
    case HISTORY_LIVE: run = () => done(calls.liveSessions()); break;
    case HISTORY_STEPS: run = ({ sessionId, userTotal }) => (typeof sessionId === "string" && typeof userTotal === "number" ? done({ steps: calls.sessionSteps(sessionId, userTotal) }) : bad("no session")); break;
    default: return null;
  }
  if (!tokenValid(req.headers.get(INTERNAL_HEADER), calls.token)) return new Response("forbidden", { status: 403 });
  if (req.method !== "POST") return new Response("method not allowed", { status: 405 });
  let body: unknown;
  try {
    const text = await req.text();
    if (text.length > (path === PDF_TEXT ? PDF_BODY_MAX : path === MODEL_COMPLETE ? COMPLETE_BODY_MAX : BODY_MAX)) return bad("too long");
    body = JSON.parse(text);
  } catch { return bad("not JSON"); }
  if (typeof body !== "object" || body === null || Array.isArray(body)) return bad("not an object");
  try { return await run(body as Record<string, unknown>); } catch (e) {
    console.error(`[internal] ${path}:`, e);
    return Response.json({ ok: false, error: "internal error" }, { status: 500 });
  }
}
