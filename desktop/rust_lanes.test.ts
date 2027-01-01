// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { RustLanes } from "./rust_lanes.ts";

const lane = { id: "l1", name: "one", cwd: "/w", sessionId: "s1", status: "working", promoted: true };
const row = { id: "l1", name: "one", cwd: "/w", task: "go", running: true };

describe("the lanes of the Rust engine", () => {
  test("its state is what the reads answer, its events reach who watches, and the first state is said once", () => {
    let loaded = 0;
    const lanes = new RustLanes(async () => null, () => { loaded += 1; });
    const heard: string[] = [];
    const stop = lanes.observe((id, e) => heard.push(`${id}:${e.type}`));
    expect(lanes.take({ lanes: [lane], sessions: [row], events: [["l1", { type: "done" }]] })).toBe(true);
    stop();
    lanes.take({ lanes: [lane], sessions: [row], events: [["l1", { type: "done" }]] });
    expect([loaded, heard]).toEqual([1, ["l1:done"]]);
    expect(lanes.owners()).toEqual([{ id: "l1", name: "one", sessionId: "s1", status: "working" }]);
    expect([lanes.laneRunning("l1"), lanes.laneRunning("gone"), lanes.laneSessionId("l1"), lanes.promotedLane()?.id]).toEqual([true, null, "s1", "l1"]);
    expect(lanes.take({ lanes: "no" })).toBe(false);
    expect(lanes.laneViews()).toHaveLength(1);
  });

  test("a call the lanes do not answer is not allowed", async () => {
    const lanes = new RustLanes(async () => { throw new Error("gone"); });
    for (const answer of [lanes.webRead("l1", "read", [{ url: "https://a.example", direct: false, reader: false }]), lanes.approveCall("l1", "bash", {}), lanes.precheckCall("l1", "bash", {})]) {
      expect((await answer).allow).toBe(false);
    }
    expect(await lanes.noteStreaming("s1")).toBe(false);
  });

  test("a running turn is replayed as the live one", async () => {
    const lanes = new RustLanes(async () => ({ turns: [{ role: "user", text: "go" }], live: { text: "on it", thinking: null, tools: [] } }));
    expect(await lanes.transcript("l1")).toEqual({ turns: [{ role: "user", text: "go" }], live: { role: "assistant", text: "on it", live: true } });
  });
});
