// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/external_lane_routes.ts - P-XCLI.1 (ADR-0791): the renderer's door to outside-agent lanes
// (external_lanes.ts). dev.ts chains this after the market routes:
//   const xa = await handleExternalLaneRoutes(req, p, { uiToken: TOKEN }); if (xa) return xa;
//
//   GET  /api/xagents                                  -> { policy, terminal, agents, lanes }  (terminal: why none can open, or "")
//   POST /api/xagents/enabled  { enabled }             -> { policy }      (refused while managed policy decides)
//   POST /api/xagents/spawn    { agentId }             -> { lane }
//   POST /api/xagents/terminal { agentId }             -> { lane }        (P-TERM.2: its CLI in a terminal tab, own worktree)
//   POST /api/xagents/handoff  { laneId }              -> { lane }        (P-TERM.2: stop the chat, continue in a terminal)
//   POST /api/xagents/prompt   { laneId, text }        -> {}              (the turn streams into GET's lanes)
//   POST /api/xagents/answer   { laneId, askId, optionId } -> {}
//   POST /api/xagents/cancel   { laneId }              -> {}
//   POST /api/xagents/stop     { laneId }              -> { lane }
//   POST /api/xagents/remove   { laneId }              -> {}
//
// UI token only, header only: none of these paths is in dev.ts AGENT_ROUTES or QUERY_TOKEN_ROUTES, and this module
// re-checks the header token itself, so neither an omp agent nor an outside agent can start, steer or approve one.
// Shape: `{ ok: true, data }` or `{ ok: false, error }`, like market_auth_routes.ts.

import { currentWorkspace } from "./workspace.ts";
import { detectAgents, externalAgentPolicy, pathEnvFrom, type AgentDetection, type PolicyView } from "./external_agents.ts";
import { ExternalLaneManager, MAX_PROMPT, type XTerminal } from "./external_lanes.ts";
import { managedConfig, managedRequireFipsBy } from "./managed_config.ts";
import { tokenValid } from "./origin_guard.ts";
import { load as loadSettings, setExternalAgentsEnabled } from "./settings_store.ts";
import { endTerminal, openTerminal, terminalBlocked, terminalHost } from "./terminal_routes.ts";

export const EXTERNAL_LANE_ROUTES: readonly string[] = ["/api/xagents", "/api/xagents/enabled", "/api/xagents/spawn", "/api/xagents/terminal", "/api/xagents/handoff", "/api/xagents/prompt", "/api/xagents/answer", "/api/xagents/cancel", "/api/xagents/stop", "/api/xagents/remove"];
const MAX_BODY = MAX_PROMPT * 2 + 4096;

export interface ExternalLaneRouteCtx {
  uiToken: string;
  /** Lift the server's idle timeout for this request: spawn and stop run git (worktree add, snapshot commit). */
  holdOpen?: (req: Request) => void;
}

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

/** The live policy: the user's switch and lockdown, the managed config and every FIPS source. */
export function livePolicy(): PolicyView {
  const s = loadSettings();
  return externalAgentPolicy({ userEnabled: s.externalAgentsEnabled === true, userLockdown: !!s.asksageOnly, managed: managedConfig().config, fipsBy: managedRequireFipsBy() });
}

/** The panel polls every second; PATH can hold slow (network) folders and the probe is synchronous, so a poll reuses
 *  a probe this recent. Spawn always probes afresh. */
const DETECT_TTL_MS = 10_000;
let detected: { at: number; agents: AgentDetection[] } | null = null;
function detectNow(): AgentDetection[] {
  const agents = detectAgents(pathEnvFrom(process.env));
  detected = { at: Date.now(), agents };
  return agents;
}

/** The Terminal panel as an outside agent uses it (P-TERM.2, ADR-0801): the panel's own policy, host and scrub; the
 *  one folder it may open in is that agent's worktree, and its tab says "Outside the Lucid gate". */
const XLANE_TERMINAL: XTerminal = {
  blocked: () => terminalBlocked({ lanes: () => [] })?.reason ?? null,
  open: (r) => {
    const res = openTerminal({ lanes: () => [{ id: r.laneId, name: r.label, cwd: r.cwd }] }, {
      cwd: r.cwd, laneId: r.laneId, label: r.label, command: r.command, args: r.args, env: r.env, origin: "handoff", outsideGate: true,
    });
    return res.ok ? { ok: true, id: res.terminal.id } : { ok: false, error: res.error };
  },
  alive: (id) => terminalHost().info(id)?.status === "running",
  end: (id) => endTerminal(id),
};

let manager: ExternalLaneManager | null = null;
/** The engine's one manager, made on first use; its agents end with the engine. */
export function externalLanes(): ExternalLaneManager {
  if (manager) return manager;
  const m = new ExternalLaneManager({
    detect: detectNow,
    policy: livePolicy,
    workspace: currentWorkspace,
    env: () => process.env,
    terminal: XLANE_TERMINAL,
  });
  process.on("exit", () => { try { m.stopAll(); } catch { /* dying anyway */ } });
  manager = m;
  return m;
}

/** Dispatch the outside-agent routes. Null for any other path. */
export async function handleExternalLaneRoutes(req: Request, p: string, ctx: ExternalLaneRouteCtx): Promise<Response | null> {
  if (!EXTERNAL_LANE_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), ctx.uiToken)) return fail(403, "forbidden");
  if (p === "/api/xagents") {
    if (req.method !== "GET") return fail(405, "method not allowed");
    const agents = detected && Date.now() - detected.at < DETECT_TTL_MS ? detected.agents : detectNow();
    const m = externalLanes();
    m.enforcePolicy();
    return ok({ policy: livePolicy(), terminal: XLANE_TERMINAL.blocked() ?? "", agents, lanes: m.list() });
  }
  if (req.method !== "POST") return fail(405, "method not allowed");
  const b = await jsonBody(req);
  if (!b) return fail(400, "a JSON body is required");

  if (p === "/api/xagents/enabled") {
    const now = livePolicy();
    if (now.managed) return fail(403, now.reason);
    setExternalAgentsEnabled(b.enabled === true);
    externalLanes().enforcePolicy();
    return ok({ policy: livePolicy() });
  }
  const m = externalLanes();
  if (p === "/api/xagents/spawn" || p === "/api/xagents/terminal" || p === "/api/xagents/handoff" || p === "/api/xagents/stop") ctx.holdOpen?.(req);
  if (p === "/api/xagents/spawn" || p === "/api/xagents/terminal") {
    const agentId = typeof b.agentId === "string" ? b.agentId : "";
    const r = p === "/api/xagents/spawn" ? await m.spawn(agentId) : await m.startInTerminal(agentId);
    return r.ok ? ok({ lane: r.lane }) : fail(409, r.reason);
  }
  const laneId = b.laneId;
  if (!ExternalLaneManager.validId(laneId)) return fail(400, "laneId is required");
  if (p === "/api/xagents/handoff") {
    const r = await m.toTerminal(laneId);
    return r.ok ? ok({ lane: r.lane }) : fail(409, r.reason);
  }
  if (p === "/api/xagents/prompt") {
    const r = m.prompt(laneId, typeof b.text === "string" ? b.text : "");
    return r.ok ? ok({}) : fail(409, r.reason);
  }
  if (p === "/api/xagents/answer") {
    const r = m.answer(laneId, typeof b.askId === "number" ? b.askId : -1, typeof b.optionId === "string" ? b.optionId : "");
    return r.ok ? ok({}) : fail(409, r.reason);
  }
  if (p === "/api/xagents/cancel") {
    const r = m.cancel(laneId);
    return r.ok ? ok({}) : fail(409, r.reason);
  }
  if (p === "/api/xagents/stop") {
    // One line each way in engine.out.log, so a Stop that never finishes shows where it stopped (ADR-0801).
    console.log(`[xagents] ${laneId} stop requested`);
    const r = await m.stop(laneId);
    console.log(`[xagents] ${laneId} stop: ${r.ok ? `${r.lane.status}${r.lane.error ? `, ${r.lane.error}` : ""}${r.lane.note ? `, ${r.lane.note}` : ""}` : r.reason}`);
    return r.ok ? ok({ lane: r.lane }) : fail(409, r.reason);
  }
  const r = m.remove(laneId);
  return r.ok ? ok({}) : fail(409, r.reason);
}
