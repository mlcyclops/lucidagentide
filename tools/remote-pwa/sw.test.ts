// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/remote-pwa/sw.test.ts - P-PUSHOPEN.1 (ADR-0797): the REAL sw.js push and notificationclick handlers, run in a
// fake worker scope (sw_harness.ts; sw.js is plain JS copied verbatim into the site, so the file itself is exercised).
//   - a push keeps the lane's opaque id on the notification (and drops one that is not a plain id, exactly as the app's
//     push_open.ts would);
//   - a tap with no LUCID Remote window opens the start page with `?lane=<id>` and nothing else: no fragment, so no
//     room key, whatever the payload carried;
//   - a tap with an open window (its URL holds the invite fragment) focuses it and posts it the lane id, and never
//     navigates it or opens a second window.

import { describe, expect, it } from "bun:test";
import { pushLaneId } from "../../desktop/collab/push_open.ts";
import { fakeWindow, loadServiceWorker } from "./sw_harness.ts";

const SW_URL = "https://lucid-agent.web.app/remote/sw.js";
const START = "https://lucid-agent.web.app/remote/";
const SECRET = "room1.k3y-S3CRET";
const LANE = "lane-0a1b2c3d";

describe("sw.js push", () => {
  it("keeps the lane's opaque id on the notification", async () => {
    const w = await loadServiceWorker(SW_URL);
    await w.push({ kind: "needs-input", lane: "Refactor auth", laneId: LANE });
    expect(w.shown).toHaveLength(1);
    expect(w.shown[0]!.options.data).toEqual({ laneId: LANE });
  });

  it("#885: names the agent, or says just An agent when policy hides names", async () => {
    const w = await loadServiceWorker(SW_URL);
    await w.push({ kind: "needs-approval", lane: "Refactor auth", laneId: LANE });
    await w.push({ kind: "needs-approval", lane: "An agent", laneId: LANE });
    await w.push({ kind: "done", lane: "An agent", laneId: LANE });
    expect(w.shown.map((n) => n.title)).toEqual(["Agent \"Refactor auth\" needs your approval", "An agent needs your approval", "An agent finished its turn"]);
  });

  it("accepts exactly the ids the app will act on (push_open.ts)", async () => {
    const ids: unknown[] = [LANE, "coord:worker_1.2", "A", "_x", "x".repeat(64), "x".repeat(65), "lane/1", "lane#key", "a b", "lane%201", "\u00e9", 7, null];
    const w = await loadServiceWorker(SW_URL);
    for (const laneId of ids) await w.push({ kind: "stuck", lane: "Refactor auth", laneId });
    expect(w.shown.map((n) => n.options.data?.laneId)).toEqual(ids.map((id) => pushLaneId(id)));
  });
});

describe("sw.js notificationclick", () => {
  it("opens the start page with the lane id in the query and no fragment", async () => {
    const w = await loadServiceWorker(SW_URL);
    await w.push({ kind: "needs-approval", lane: "Refactor auth", laneId: LANE, room: SECRET });
    await w.tap(w.shown[0]!);
    expect(w.opened).toHaveLength(1);
    const url = new URL(w.opened[0]!);
    expect(url.origin + url.pathname).toBe(START);
    expect([...url.searchParams.entries()]).toEqual([["lane", LANE]]);
    expect(url.hash).toBe("");
    expect(w.opened[0]!.includes("#")).toBe(false);
    expect(w.opened[0]!.includes(SECRET)).toBe(false);
  });

  it("opens the bare start page when the push had no usable id", async () => {
    const w = await loadServiceWorker(SW_URL);
    await w.push({ kind: "done", lane: "Refactor auth", laneId: "lane#x" });
    await w.tap(w.shown[0]!);
    expect(w.opened).toEqual([START]);
  });

  it("focuses an open window and posts it the lane id, never navigating it or opening another", async () => {
    const open = fakeWindow(`${START}#${SECRET}`);
    const other = fakeWindow("https://lucid-agent.web.app/other/");
    const w = await loadServiceWorker(SW_URL, [other, open]);
    await w.push({ kind: "needs-input", lane: "Refactor auth", laneId: LANE });
    await w.tap(w.shown[0]!);
    expect(w.opened).toEqual([]);
    expect(open.focused).toBe(1);
    expect(open.messages).toEqual([{ type: "lucid-open-lane", lane: LANE }]);
    expect(open.url).toBe(`${START}#${SECRET}`);
    expect(other.focused).toBe(0);
    expect(other.messages).toEqual([]);
  });
});
