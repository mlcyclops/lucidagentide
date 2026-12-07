// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/push_open.test.ts - P-PUSHOPEN.1 (ADR-0797): the PWA's "open the agent a push named" routing, pure.
//   - the lane id is read from the query or a worker message only when it is a plain opaque id;
//   - stripping it keeps every other query parameter;
//   - the reducer holds a requested lane until a connected guest's fleet snapshot lists it, selects it then, settles
//     on any focus change, and drops it when stale;
//   - the stored pending lane round-trips and refuses malformed, future and stale entries.

import { describe, expect, it } from "bun:test";
import {
  laneFromMessage, laneFromSearch, OPEN_LANE_MESSAGE, openLaneStep, parsePendingLane, PENDING_LANE_TTL_MS, pushLaneId,
  searchWithoutLane, serializePendingLane, type OpenLaneState,
} from "./push_open.ts";

const LANE = "lane-0a1b2c3d";

describe("lane id intake", () => {
  it("accepts plain opaque ids and nothing else", () => {
    expect(pushLaneId(LANE)).toBe(LANE);
    expect(pushLaneId("coord:worker_1.2")).toBe("coord:worker_1.2");
    for (const bad of ["", " lane", "lane 1", "lane#k", "lane?x", "../x", "-lane", "x".repeat(65), 1, null, undefined, {}]) expect(pushLaneId(bad)).toBeNull();
  });

  it("reads the lane from the query", () => {
    expect(laneFromSearch(`?lane=${LANE}`)).toBe(LANE);
    expect(laneFromSearch(`?checkout=cancel&lane=${LANE}`)).toBe(LANE);
    expect(laneFromSearch("")).toBeNull();
    expect(laneFromSearch("?lane=a%23b")).toBeNull();
  });

  it("strips only the lane from the query", () => {
    expect(searchWithoutLane(`?lane=${LANE}`)).toBe("");
    expect(searchWithoutLane(`?lane=${LANE}&checkout=cancel`)).toBe("?checkout=cancel");
    expect(searchWithoutLane("")).toBe("");
  });

  it("reads the lane from the worker's message", () => {
    expect(laneFromMessage({ type: OPEN_LANE_MESSAGE, lane: LANE })).toBe(LANE);
    expect(laneFromMessage({ type: "other", lane: LANE })).toBeNull();
    expect(laneFromMessage({ type: OPEN_LANE_MESSAGE, lane: "a#b" })).toBeNull();
    expect(laneFromMessage("lucid-open-lane")).toBeNull();
    expect(laneFromMessage(null)).toBeNull();
  });
});

describe("openLaneStep", () => {
  const none: OpenLaneState = { pending: null };

  it("selects the requested lane once the connected guest's fleet lists it, then settles on the focus", () => {
    let s = openLaneStep(none, { type: "requested", lane: LANE, at: 1000 });
    expect(s.select).toBeNull();
    s = openLaneStep(s.state, { type: "lanes", ids: [], now: 2000 });
    expect(s.select).toBeNull();
    expect(s.state.pending?.lane).toBe(LANE); // not listed yet: still pending
    s = openLaneStep(s.state, { type: "lanes", ids: ["lane-other", LANE], now: 3000 });
    expect(s.select).toBe(LANE);
    s = openLaneStep(s.state, { type: "focused" });
    expect(s.state.pending).toBeNull();
    expect(openLaneStep(s.state, { type: "lanes", ids: [LANE], now: 4000 }).select).toBeNull();
  });

  it("lets the user's own focus change win over a pending lane", () => {
    const s = openLaneStep(openLaneStep(none, { type: "requested", lane: LANE, at: 0 }).state, { type: "focused" });
    expect(openLaneStep(s.state, { type: "lanes", ids: [LANE], now: 1 }).select).toBeNull();
  });

  it("replaces a pending lane with a newer tap", () => {
    let s = openLaneStep(none, { type: "requested", lane: "lane-old", at: 0 });
    s = openLaneStep(s.state, { type: "requested", lane: LANE, at: 5 });
    expect(openLaneStep(s.state, { type: "lanes", ids: ["lane-old", LANE], now: 10 }).select).toBe(LANE);
  });

  it("ignores a request without a usable id", () => {
    const held = openLaneStep(none, { type: "requested", lane: LANE, at: 0 }).state;
    expect(openLaneStep(held, { type: "requested", lane: "a#b", at: 1 }).state).toBe(held);
  });

  it("drops a stale pending lane instead of selecting it", () => {
    const held = openLaneStep(none, { type: "requested", lane: LANE, at: 0 }).state;
    const s = openLaneStep(held, { type: "lanes", ids: [LANE], now: PENDING_LANE_TTL_MS });
    expect(s.select).toBeNull();
    expect(s.state.pending).toBeNull();
  });
});

describe("stored pending lane", () => {
  it("round-trips and refuses malformed, future and stale entries", () => {
    const p = { lane: LANE, at: 1000 };
    expect(parsePendingLane(serializePendingLane(p), 2000)).toEqual(p);
    expect(parsePendingLane(null, 2000)).toBeNull();
    expect(parsePendingLane("{", 2000)).toBeNull();
    expect(parsePendingLane(JSON.stringify({ lane: "a#b", at: 1000 }), 2000)).toBeNull();
    expect(parsePendingLane(JSON.stringify({ lane: LANE, at: "1000" }), 2000)).toBeNull();
    expect(parsePendingLane(serializePendingLane(p), 500)).toBeNull();
    expect(parsePendingLane(serializePendingLane(p), 1000 + PENDING_LANE_TTL_MS)).toBeNull();
  });
});
