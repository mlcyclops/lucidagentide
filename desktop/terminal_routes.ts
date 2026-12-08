// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/terminal_routes.ts - P-TERM.1 (ADR-0800): the built-in Terminal panel's routes, and the small engine API
// P-TERM.2 builds on. dev.ts chains it after the other module routes:
//   const tr = await handleTerminalRoutes(req, p, { uiToken: TOKEN, lanes: () => fleet.sessionsView(), holdOpen }); if (tr) return tr;
//
//   GET  /api/terminal                              -> { policy, available, unavailable, shell, folders, terminals }
//   POST /api/terminal/open    { cwd? | laneId?, cols?, rows? }  -> { terminal }   (the user's shell, policy applied)
//   GET  /api/terminal/stream?id=<id>&from=<offset> -> NDJSON: {"t":"out","at":N,"d":"<base64>"} ... {"t":"exit",...}
//   POST /api/terminal/input   { id, data } | { id, b64 }        -> {}
//   POST /api/terminal/resize  { id, cols, rows }                -> {}
//   POST /api/terminal/kill    { id }                            -> { killed }
//
// UI token only, header only: none of these paths is in dev.ts AGENT_ROUTES, QUERY_TOKEN_ROUTES, CONTROLLER_ROUTES or
// the held-lane channel routes, and this module re-checks the header token itself. An agent never types into the
// user's terminal and never reads it; there is no agent tool for it. Shape: `{ ok: true, data }` or
// `{ ok: false, error }` (the stream answers NDJSON once it is open).
//
// Engine API (P-TERM.2, chat-to-terminal handoff and the outside-agent terminal fallback; engine-internal, no route
// exposes `command`):
//   openTerminal(ctx, { cwd? | laneId?, command?, args?, cols?, rows?, label?, origin?, env?, outsideGate? })
//     -> { ok, terminal } | { ok: false, status, error }
//   terminalBlocked(ctx) -> { reason, managed } | null      (managed off, or no lucid-pty helper)
//   attachTerminal(id, from, onEvent) -> detach | null      (replay from a byte offset, then live; then an exit event)
//   killTerminal(id) -> boolean;  endTerminal(id, ms?) -> Promise<boolean>   (kill and wait for the program to go)
// openTerminal applies exactly the panel's policy: the managed switch, the allowed folders, the scrubbed environment;
// `command` resolves to an absolute path or a PATH entry (terminal_policy.resolveCommand), never through a shell.
// A refused open (policy or folder) is audited as a block; the host audits every open and exit.
// P-TERM.2 (ADR-0801) uses it for an outside agent's CLI (external_lanes.ts, `env` = its allowlist, tab labeled
// "Outside the Lucid gate").

import { basename } from "node:path";
import { liveProviderNames } from "./child_env.ts";
import { managedConfig, type ManagedConfig } from "./managed_config.ts";
import { tokenValid } from "./origin_guard.ts";
import { auditTerminal, MAX_INPUT, TerminalHost, UNAVAILABLE, type TerminalAudit, type TerminalEvent, type TerminalInfo } from "./terminal_host.ts";
import { defaultShell, folderKind, resolveCommand, terminalEnv, terminalFolders, terminalPolicy, type TerminalFolder, type TerminalPolicyView } from "./terminal_policy.ts";
import { currentWorkspace } from "./workspace.ts";

export const TERMINAL_ROUTES: readonly string[] = ["/api/terminal", "/api/terminal/open", "/api/terminal/stream", "/api/terminal/input", "/api/terminal/resize", "/api/terminal/kill"];
const MAX_BODY = 4 * MAX_INPUT;
const ID_RE = /^t-[0-9a-f]{12}$/;

/** What openTerminal needs from the engine. The optional fields are test seams; dev.ts passes only `lanes`. */
export interface TerminalCtx {
  /** The live agents (dev.ts: fleet.sessionsView()); each one's folder is a place a terminal may open. */
  lanes: () => readonly { id: string; name: string; cwd: string }[];
  workspace?: () => string;
  managed?: () => ManagedConfig | null;
  env?: () => Record<string, string | undefined>;
  /** Env names that hold provider keys: what Settings > Providers configures plus every key the user saved. */
  providerNames?: () => Iterable<string>;
  host?: TerminalHost;
  /** Where a refused open's block event goes (the host audits each open and exit itself). */
  audit?: TerminalAudit;
}

export interface TerminalRouteDeps extends TerminalCtx {
  /** The engine's UI token (dev.ts TOKEN). */
  uiToken: string;
  /** Lift the server's idle timeout for the stream (dev.ts: srv.timeout(req, 0)). */
  holdOpen?: (req: Request) => void;
  /** Runs before every terminal request (dev.ts: end the outside agents' terminals that outside-agent policy no longer
   *  allows, P-TERM.2, ADR-0801), so typing into one is refused like a prompt to an ACP agent would be. */
  enforce?: () => void;
}

let shared: TerminalHost | null = null;
/** The engine's one host, made on first use; its terminals end with the engine. */
export function terminalHost(): TerminalHost {
  if (shared) return shared;
  const h = new TerminalHost();
  process.on("exit", () => { try { h.killAll(); } catch { /* dying anyway */ } });
  shared = h;
  return h;
}

const hostOf = (c: TerminalCtx): TerminalHost => c.host ?? terminalHost();

function livePolicy(c: TerminalCtx): TerminalPolicyView {
  return terminalPolicy((c.managed ?? (() => managedConfig().config))());
}

function liveFolders(c: TerminalCtx): TerminalFolder[] {
  return terminalFolders((c.workspace ?? currentWorkspace)(), c.lanes());
}

/** A refused open, audited as a block (metadata only: the reason the panel shows, never the folder asked for). */
function refuse(c: TerminalCtx, status: number, error: string, origin: string): OpenTerminalResult {
  (c.audit ?? auditTerminal)({ category: "exec", type: "exec_decision", decision: "block", severity: "low", tool: "terminal", reason: `refused (origin ${origin}): ${error}`.slice(0, 200) });
  return { ok: false, status, error };
}

export interface OpenTerminalRequest {
  /** A folder at or inside the workspace or an agent's folder. Default: the agent's folder (`laneId`), else the workspace. */
  cwd?: string;
  laneId?: string;
  /** A program instead of the user's shell (P-TERM.2). Absolute, or a name on PATH. */
  command?: string;
  args?: readonly string[];
  cols?: number;
  rows?: number;
  /** The tab's name; default the agent's or the folder's name. */
  label?: string;
  origin?: "user" | "handoff";
  /** P-TERM.2 (ADR-0801), engine-internal only: the base environment instead of the engine's (an outside agent's
   *  allowlist, external_agents.externalAgentEnv). It is still scrubbed, and `command` is resolved on its PATH. */
  env?: Record<string, string | undefined>;
  /** Its tab says "Outside the Lucid gate" (an outside agent's CLI). */
  outsideGate?: boolean;
}

export type OpenTerminalResult = { ok: true; terminal: TerminalInfo } | { ok: false; status: number; error: string };

/** Why no terminal can open right now: managed policy turned it off (`managed`), or this build has no lucid-pty
 *  helper. Null when one can. P-TERM.2 asks before it stops a chat or picks the hub's window (ADR-0801). */
export function terminalBlocked(c: TerminalCtx): { reason: string; managed: boolean } | null {
  const policy = livePolicy(c);
  if (!policy.allowed) return { reason: policy.reason, managed: true };
  return hostOf(c).binary() ? null : { reason: UNAVAILABLE, managed: false };
}

/** Open a terminal under the panel's policy (see the header). */
export function openTerminal(c: TerminalCtx, r: OpenTerminalRequest): OpenTerminalResult {
  const origin = r.outsideGate ? "outside agent" : r.origin ?? "user";
  const policy = livePolicy(c);
  if (!policy.allowed) {
    hostOf(c).killAll();
    return refuse(c, 403, policy.reason, origin);
  }
  const folders = liveFolders(c);
  let cwd = typeof r.cwd === "string" ? r.cwd.trim() : "";
  let label = "";
  if (r.laneId !== undefined) {
    const lane = c.lanes().find((l) => l.id === r.laneId);
    if (!lane) return { ok: false, status: 404, error: "That agent is not running any more." };
    if (!cwd) cwd = lane.cwd;
    label = lane.name;
  }
  if (!cwd) cwd = folders.find((f) => f.kind === "workspace")?.path ?? "";
  if (!cwd) return { ok: false, status: 409, error: "Choose a workspace folder first: a terminal opens in your workspace or in an agent's folder." };
  const kind = folderKind(cwd, folders);
  if (!kind) {
    return refuse(c, 403, "A terminal opens only in your workspace or in an agent's folder (its own copy of the project), and that folder is neither.", origin);
  }
  label ||= folders.find((f) => f.path === cwd)?.label ?? (basename(cwd) || cwd);
  const env = r.env ?? (c.env ?? (() => process.env))();
  const plan = r.command ? resolveCommand(r.command, r.args ?? [], env) : defaultShell(env);
  if (!plan) {
    return { ok: false, status: 422, error: r.command ? `${r.command} was not found, or its arguments cannot be passed safely.` : "No shell was found on this computer to run in the terminal." };
  }
  const opened = hostOf(c).open({
    cwd, program: plan.program, args: plan.args, env: terminalEnv(env, (c.providerNames ?? liveProviderNames)()),
    cols: r.cols ?? 80, rows: r.rows ?? 24, label: (r.label ?? label).slice(0, 80), programLabel: plan.label, folderKind: kind,
    ...(r.laneId ? { laneId: r.laneId } : {}), origin: r.origin ?? "user", ...(r.outsideGate ? { outsideGate: true } : {}),
  });
  return opened.ok ? opened : { ok: false, status: 503, error: opened.error };
}

/** Replay a terminal's kept output from `from`, then follow it live. Null for an unknown id. */
export function attachTerminal(id: string, from: number, onEvent: (e: TerminalEvent) => void, host: TerminalHost = terminalHost()): (() => void) | null {
  return host.attach(id, from, onEvent);
}

/** End a terminal and forget it. */
export function killTerminal(id: string, host: TerminalHost = terminalHost()): boolean {
  return host.kill(id);
}

/** End a terminal and wait until its program is gone (true), or `ms` passed (false). P-TERM.2 waits before it
 *  commits and removes the worktree the program worked in (ADR-0801). An unknown id is already gone. */
export function endTerminal(id: string, ms = 6000, host: TerminalHost = terminalHost()): Promise<boolean> {
  const info = host.info(id);
  if (!info || info.status !== "running") { host.kill(id); return Promise.resolve(true); }
  const { promise, resolve } = Promise.withResolvers<boolean>();
  const timer = setTimeout(() => { detach?.(); resolve(false); }, ms);
  const detach = host.attach(id, info.end, (e) => { if (e.t === "exit") { clearTimeout(timer); resolve(true); } });
  host.kill(id);
  return promise;
}

// ── routes ─────────────────────────────────────────────────────────────────────────────────────────────

const reply = (status: number, body: unknown): Response =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
const ok = (data: unknown): Response => reply(200, { ok: true, data });
const fail = (status: number, error: string): Response => reply(status, { ok: false, error });

async function jsonBody(req: Request): Promise<Record<string, unknown> | null> {
  const text = await req.text().catch(() => "");
  if (!text || text.length > MAX_BODY) return null;
  try {
    const raw: unknown = JSON.parse(text);
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

const NDJSON = { "content-type": "application/x-ndjson; charset=utf-8", "cache-control": "no-store", "x-content-type-options": "nosniff" };

function streamResponse(req: Request, host: TerminalHost, id: string, from: number): Response | null {
  const enc = new TextEncoder();
  let detach: (() => void) | null = null;
  let closed = false;
  const stop = (): void => { closed = true; detach?.(); detach = null; };
  if (!host.info(id)) return null;
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      const line = (v: unknown): void => {
        if (closed) return;
        try { controller.enqueue(enc.encode(`${JSON.stringify(v)}\n`)); } catch { stop(); }
      };
      detach = host.attach(id, from, (e) => {
        if (e.t === "out") line({ t: "out", at: e.at, d: Buffer.from(e.bytes).toString("base64") });
        else {
          line({ t: "exit", code: e.code, error: e.error });
          stop();
          try { controller.close(); } catch { /* the reader went away */ }
        }
      });
      req.signal.addEventListener("abort", stop, { once: true });
    },
    cancel() { stop(); },
  });
  return new Response(body, { headers: NDJSON });
}

/** Dispatch the Terminal panel routes. Null for any other path. */
export async function handleTerminalRoutes(req: Request, p: string, d: TerminalRouteDeps): Promise<Response | null> {
  if (!TERMINAL_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), d.uiToken)) return fail(403, "forbidden");
  const host = hostOf(d);
  const policy = livePolicy(d);
  if (!policy.allowed) host.killAll();
  d.enforce?.();

  if (p === "/api/terminal") {
    if (req.method !== "GET") return fail(405, "method not allowed");
    const bin = host.binary();
    // Turned off: no shell is offered (the panel shows the policy's reason instead).
    const shell = policy.allowed ? defaultShell((d.env ?? (() => process.env))()) : null;
    return ok({
      policy, available: !!bin, unavailable: bin ? "" : UNAVAILABLE,
      shell: shell?.label ?? "", folders: liveFolders(d), terminals: host.list(),
    });
  }
  if (p === "/api/terminal/stream") {
    if (req.method !== "GET") return fail(405, "method not allowed");
    const q = new URL(req.url).searchParams;
    const id = q.get("id") ?? "";
    if (!ID_RE.test(id)) return fail(400, "not a terminal id");
    d.holdOpen?.(req);
    return streamResponse(req, host, id, Number(q.get("from") ?? 0)) ?? fail(404, "That terminal is closed.");
  }
  if (req.method !== "POST") return fail(405, "method not allowed");
  if (!policy.allowed) {
    if (p === "/api/terminal/open") refuse(d, 403, policy.reason, "user");
    return fail(403, policy.reason);
  }
  const b = await jsonBody(req);
  if (!b) return fail(400, "a JSON body is required");

  if (p === "/api/terminal/open") {
    const r = openTerminal(d, {
      ...(typeof b.cwd === "string" && b.cwd ? { cwd: b.cwd } : {}),
      ...(typeof b.laneId === "string" ? { laneId: b.laneId } : {}),
      ...(typeof b.cols === "number" ? { cols: b.cols } : {}),
      ...(typeof b.rows === "number" ? { rows: b.rows } : {}),
    });
    return r.ok ? ok({ terminal: r.terminal }) : fail(r.status, r.error);
  }
  const id = typeof b.id === "string" ? b.id : "";
  if (!ID_RE.test(id)) return fail(400, "not a terminal id");
  if (p === "/api/terminal/input") {
    const bytes = typeof b.data === "string" ? new TextEncoder().encode(b.data)
      : typeof b.b64 === "string" ? new Uint8Array(Buffer.from(b.b64, "base64")) : null;
    if (!bytes || bytes.length === 0 || bytes.length > MAX_INPUT) return fail(400, `input is 1 to ${MAX_INPUT} bytes`);
    return host.write(id, bytes) ? ok({}) : fail(409, "That terminal has ended.");
  }
  if (p === "/api/terminal/resize") {
    if (typeof b.cols !== "number" || typeof b.rows !== "number") return fail(400, "cols and rows are numbers");
    return host.resize(id, b.cols, b.rows) ? ok({}) : fail(409, "That terminal has ended.");
  }
  // /api/terminal/kill
  return ok({ killed: host.kill(id) });
}
