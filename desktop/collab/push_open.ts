// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/push_open.ts - P-PUSHOPEN.1 (ADR-0797): a tap on a phone push opens THAT agent in LUCID Remote, PURE.
//
// The engine's push payload (phone_push.ts) carries the lane's opaque id beside its name. The service worker
// (tools/remote-pwa/sw.js) opens the app's start page with `?lane=<id>` in the QUERY (never the room key, which stays
// fragment-only and is never known to the worker), or, when a LUCID Remote window is already open, focuses it and
// posts the id to it. The app then holds a PENDING lane: in localStorage, so it survives the start page, a Drive
// reconnect and the user opening the invite again from the desktop; it expires with the push (an hour). Once a guest
// is connected and the host's fleet snapshot lists that lane, the app switches its view to it, exactly as a tap on the
// lane's card would. Any focus change (the one this makes, or the user's own) settles the pending lane.
//
// No DOM, no storage access: the app owns those calls; this module is the policy, tested headless.

/** The query parameter the service worker adds to the start URL. */
export const PUSH_LANE_PARAM = "lane";
/** The localStorage key for the pending lane (an opaque id and a time; never a secret). */
export const PENDING_LANE_KEY = "lucid-remote:open-lane:v1";
/** A pending lane is stale after the push itself would be (phone_push.ts PUSH_TTL_S). */
export const PENDING_LANE_TTL_MS = 3_600_000;
/** The `type` of the message the service worker posts to an open window. */
export const OPEN_LANE_MESSAGE = "lucid-open-lane";

/** An opaque lane id: a letter or digit, then letters, digits and `_.:-`, at most 64 characters (fleet ids are
 *  `lane-<8 hex>`). Anything else is not a lane id this app will act on. sw.js carries the same pattern (it is plain
 *  JS, not bundled). */
const LANE_ID = /^[A-Za-z0-9][\w.:-]{0,63}$/;

/** The value as a lane id, or null. */
export function pushLaneId(v: unknown): string | null {
  return typeof v === "string" && LANE_ID.test(v) ? v : null;
}

/** The lane id in a `location.search` string, or null. */
export function laneFromSearch(search: string): string | null {
  return pushLaneId(new URLSearchParams(search).get(PUSH_LANE_PARAM));
}

/** `location.search` without the lane parameter ("" when nothing else is left), so a reload does not re-open it. */
export function searchWithoutLane(search: string): string {
  const q = new URLSearchParams(search);
  q.delete(PUSH_LANE_PARAM);
  const s = q.toString();
  return s ? `?${s}` : "";
}

/** The lane id in a message the service worker posted, or null. */
export function laneFromMessage(data: unknown): string | null {
  if (!data || typeof data !== "object" || !("type" in data) || data.type !== OPEN_LANE_MESSAGE || !("lane" in data)) return null;
  return pushLaneId(data.lane);
}

/** The lane a tap asked for and when. */
export interface PendingLane { lane: string; at: number }
export interface OpenLaneState { pending: PendingLane | null }

/** requested: a tap asked for a lane (URL query or a worker message). lanes: a connected guest saw the host's fleet
 *  snapshot (its lane ids). focused: the view switched (by this module's select, or by the user). */
export type OpenLaneAction =
  | { type: "requested"; lane: string; at: number }
  | { type: "lanes"; ids: readonly string[]; now: number }
  | { type: "focused" };

/** One step. `select` is the lane to switch the view to now, or null. A request with no valid id changes nothing; a
 *  stale pending lane is dropped; a lane missing from the snapshot stays pending (it may not be listed yet). */
export function openLaneStep(state: OpenLaneState, action: OpenLaneAction): { state: OpenLaneState; select: string | null } {
  switch (action.type) {
    case "requested": {
      const lane = pushLaneId(action.lane);
      return lane ? { state: { pending: { lane, at: action.at } }, select: null } : { state, select: null };
    }
    case "lanes": {
      const p = state.pending;
      if (!p) return { state, select: null };
      if (!(action.now - p.at < PENDING_LANE_TTL_MS)) return { state: { pending: null }, select: null };
      return { state, select: action.ids.includes(p.lane) ? p.lane : null };
    }
    case "focused":
      return state.pending ? { state: { pending: null }, select: null } : { state, select: null };
  }
}

/** The stored pending lane, or null when absent, malformed or stale. */
export function parsePendingLane(raw: string | null | undefined, now: number): PendingLane | null {
  if (!raw) return null;
  let o: unknown;
  try { o = JSON.parse(raw); } catch { return null; }
  if (!o || typeof o !== "object" || !("lane" in o) || !("at" in o)) return null;
  const lane = pushLaneId(o.lane);
  const at = o.at;
  if (!lane || typeof at !== "number" || !Number.isFinite(at) || at > now || !(now - at < PENDING_LANE_TTL_MS)) return null;
  return { lane, at };
}

export function serializePendingLane(p: PendingLane): string {
  return JSON.stringify({ lane: p.lane, at: p.at });
}
