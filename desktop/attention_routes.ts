// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_routes.ts - P-ATTN.1 (ADR-0781): the "Needs you" inbox over HTTP. dev.ts chains it with the other
// route modules:
//   const at = await handleAttentionRoutes(req, p, { uiToken: TOKEN, center: attention, ... }); if (at) return at;
//
//   GET  /api/attention[?names=app]              -> { items, unread, epoch, viewing, prefs }
//        (agent names masked by policy for OS notifications; `names=app` is the in-app bell's unmasked view)
//   POST /api/attention/ack  { laneId } | { all: true } -> { acked, unread }
//
// UI token only, header only (the renderer's bell and the Electron main's notifier, which minted that token): neither
// path is in dev.ts AGENT_ROUTES or QUERY_TOKEN_ROUTES, and this module re-checks the header itself, so an agent can
// neither read what needs the user nor clear it. `viewing` is the lane attached to the main composer (null: Main) and
// `prefs` the user's notification settings, so the notifier needs no second call. Shape: `{ ok: true, data }` or
// `{ ok: false, error }`, like market_auth_routes.ts.

import { parseAttentionPrefs, type AttentionPrefs } from "./attention.ts";
import type { AttentionCenter, AttentionView } from "./attention_center.ts";
import { tokenValid } from "./origin_guard.ts";
import { livePolicyContext, notificationAgentName } from "./regulated_policy.ts";

export const ATTENTION_ROUTES: readonly string[] = ["/api/attention", "/api/attention/ack"];
const MAX_BODY = 4 * 1024;
/** A lane id as the fleet mints it (fleet_lanes.ts LANE_ID_RE), loosely: anything longer or odder is refused. */
const LANE_ID = /^[A-Za-z0-9_-]{1,64}$/;

export interface AttentionFeed extends AttentionView {
  viewing: string | null;
  prefs: AttentionPrefs;
}

export interface AttentionRouteCtx {
  /** The engine's UI token (dev.ts TOKEN). */
  uiToken: string;
  center: AttentionCenter;
  /** The lane attached to the main composer, or null. */
  viewing: () => string | null;
  /** The stored notification settings (the ATTENTION_PREFS_KEY ui preference), or undefined. */
  prefs: () => string | undefined;
  /** An agent's name as notifications may show it. Default regulated_policy.ts notificationAgentName ("An agent" when
   *  policy hides names). */
  agentName?: (name: string) => string;
}

const reply = (status: number, body: unknown): Response =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
const fail = (status: number, error: string): Response => reply(status, { ok: false, error });

/** Dispatch the attention routes. Null for any other path. */
export async function handleAttentionRoutes(req: Request, p: string, ctx: AttentionRouteCtx): Promise<Response | null> {
  if (!ATTENTION_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), ctx.uiToken)) return fail(403, "forbidden");
  if (p === "/api/attention") {
    if (req.method !== "GET") return fail(405, "method not allowed");
    // ADR-0804: names are masked here, on the engine, so the Electron notifier needs no policy of its own. The policy
    // governs what LUCID shows OUTSIDE itself (OS notifications, lock screens), so the masked feed is the default and
    // the in-app bell, which sits beside the fleet cards that name every agent anyway, asks for names with
    // `?names=app` (S9, review of #868: under a regulated posture every bell row read "An agent").
    const view = ctx.center.view();
    let named: (n: string) => string;
    if (new URL(req.url).searchParams.get("names") === "app") named = (n) => n;
    else if (ctx.agentName) named = ctx.agentName;
    else { const pc = livePolicyContext(); named = (n) => notificationAgentName(n, pc); }
    const items = view.items.map((i) => ({ ...i, lane_name: named(i.lane_name) }));
    const feed: AttentionFeed = { ...view, items, viewing: ctx.viewing(), prefs: parseAttentionPrefs(ctx.prefs()) };
    return reply(200, { ok: true, data: feed });
  }
  if (req.method !== "POST") return fail(405, "method not allowed");
  // A declared body past the cap is refused before it is read (review of #868, N3).
  if (Number(req.headers.get("content-length") ?? "0") > MAX_BODY) return fail(413, "the request body is too large");
  const text = await req.text().catch(() => "");
  let b: unknown = null;
  if (text.length <= MAX_BODY) { try { b = JSON.parse(text); } catch { b = null; } }
  if (!b || typeof b !== "object" || Array.isArray(b)) return fail(400, "a JSON body is required");
  const { laneId, all } = b as { laneId?: unknown; all?: unknown };
  if (all === true) {
    const acked = ctx.center.ack();
    return reply(200, { ok: true, data: { acked, unread: ctx.center.view().unread } });
  }
  if (typeof laneId !== "string" || !LANE_ID.test(laneId)) return fail(400, "name a laneId, or send all: true");
  const acked = ctx.center.ack(laneId);
  return reply(200, { ok: true, data: { acked, unread: ctx.center.view().unread } });
}
