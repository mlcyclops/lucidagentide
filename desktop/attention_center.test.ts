// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_center.test.ts - P-ATTN.1 (ADR-0781): the engine's "Needs you" inbox and its routes. Pinned: one open
// item per lane (the newest replaces the older), the bound, a dismissed lane taking its item along, acks, the listener
// hook the remote push attaches to, and the routes refusing anything but the UI token.

import { describe, expect, it } from "bun:test";
import { attentionText, onAttention, type AttentionEvent, type AttentionLane } from "./attention.ts";
import { AttentionCenter } from "./attention_center.ts";
import { handleAttentionRoutes } from "./attention_routes.ts";

const T0 = 5_000_000;
const lane = (id: string, status: string, extra: Partial<AttentionLane> = {}): AttentionLane => ({ id, name: `Agent ${id.slice(-1)}`, status, turns: 0, createdAt: T0 + 1, ...extra });

function center(max?: number): { c: AttentionCenter; tick: () => number } {
  let now = T0;
  const c = new AttentionCenter({ now: () => now, ...(max ? { max } : {}) });
  return { c, tick: () => (now += 1000) };
}

describe("AttentionCenter", () => {
  it("keeps one open item per lane, newest first, the newer event replacing the older", () => {
    const { c, tick } = center();
    tick(); c.observe([lane("lane-0000000a", "needs-approval"), lane("lane-0000000b", "working")]);
    tick(); c.observe([lane("lane-0000000a", "working"), lane("lane-0000000b", "done", { turns: 1 })]);
    tick(); c.observe([lane("lane-0000000a", "done", { turns: 1 }), lane("lane-0000000b", "done", { turns: 1 })]);
    const v = c.view();
    expect(v.items.map((i) => `${i.lane_id}:${i.kind}`)).toEqual(["lane-0000000a:done", "lane-0000000b:done"]);
    expect(v.unread).toBe(2);
    expect(v.items[0]!.seq).toBeGreaterThan(v.items[1]!.seq);
  });

  it("is bounded, dropping the oldest", () => {
    const { c, tick } = center(3);
    const ids = ["lane-00000001", "lane-00000002", "lane-00000003", "lane-00000004", "lane-00000005"];
    const live: AttentionLane[] = [];
    for (const id of ids) { live.push(lane(id, "needs-approval")); tick(); c.observe(live.map((l) => ({ ...l }))); }
    expect(c.view().items.map((i) => i.lane_id)).toEqual(["lane-00000005", "lane-00000004", "lane-00000003"]);
  });

  it("drops the item of a lane that left the fleet", () => {
    const { c, tick } = center();
    tick(); c.observe([lane("lane-0000000a", "needs-approval"), lane("lane-0000000b", "needs-approval")]);
    tick(); c.observe([lane("lane-0000000b", "needs-approval")]);
    expect(c.view().items.map((i) => i.lane_id)).toEqual(["lane-0000000b"]);
  });

  it("acks one lane or everything", () => {
    const { c, tick } = center();
    tick(); c.observe([lane("lane-0000000a", "awaiting-input"), lane("lane-0000000b", "needs-approval")]);
    expect(c.ack("lane-0000000a")).toBe(1);
    expect(c.ack("lane-0000000a")).toBe(0);
    expect(c.view().unread).toBe(1);
    expect(c.ack()).toBe(1);
    expect(c.view()).toMatchObject({ items: [], unread: 0 });
  });

  it("treats lanes that predate it (an engine restart's reattach) as a baseline", () => {
    const { c, tick } = center();
    tick(); c.observe([lane("lane-0000000a", "awaiting-input", { createdAt: T0 - 60_000 })]);
    expect(c.view().unread).toBe(0);
    tick(); c.observe([lane("lane-0000000a", "needs-approval", { createdAt: T0 - 60_000 })]);
    expect(c.view().items.map((i) => i.kind)).toEqual(["needs-approval"]);
  });

  it("hands every event to the onAttention listeners; a throwing one stops nothing", () => {
    const { c, tick } = center();
    const heard: AttentionEvent[] = [];
    const offBad = onAttention(() => { throw new Error("broken listener"); });
    const off = onAttention((e) => heard.push(e));
    tick(); c.observe([lane("lane-0000000a", "needs-approval")]);
    expect(heard.map((e) => e.kind)).toEqual(["needs-approval"]);
    expect(c.view().unread).toBe(1);
    off(); offBad();
    tick(); c.observe([lane("lane-0000000a", "done", { turns: 1 })]);
    expect(heard).toHaveLength(1);
  });
});

describe("attention routes", () => {
  const TOKEN = "ui-token-123";
  const req = (path: string, { token = TOKEN, ...init }: RequestInit & { token?: string } = {}) =>
    new Request(`http://127.0.0.1${path}`, { ...init, headers: { "content-type": "application/json", ...(token ? { "x-lucid-token": token } : {}) } });

  function setup() {
    const { c, tick } = center();
    tick(); c.observe([lane("lane-0000000a", "needs-approval"), lane("lane-0000000b", "awaiting-input")]);
    const ctx = { uiToken: TOKEN, center: c, viewing: () => "lane-0000000b", prefs: () => JSON.stringify({ sound: true }), agentName: (n: string) => n };
    return { c, ctx };
  }

  it("ignores other paths and refuses a missing or wrong token", async () => {
    const { ctx } = setup();
    expect(await handleAttentionRoutes(req("/api/other"), "/api/other", ctx)).toBeNull();
    expect((await handleAttentionRoutes(req("/api/attention", { token: "" }), "/api/attention", ctx))!.status).toBe(403);
    expect((await handleAttentionRoutes(req("/api/attention", { token: "agent-token" }), "/api/attention", ctx))!.status).toBe(403);
  });

  it("GET lists the open items with the viewed lane and the parsed settings", async () => {
    const { ctx } = setup();
    const r = await handleAttentionRoutes(req("/api/attention"), "/api/attention", ctx);
    const body = await r!.json() as { ok: boolean; data: { items: { lane_id: string; kind: string }[]; unread: number; viewing: string; prefs: { sound: boolean; enabled: boolean } } };
    expect(body.ok).toBe(true);
    expect(body.data.items.map((i) => i.kind).sort()).toEqual(["needs-approval", "needs-input"]);
    expect(body.data.unread).toBe(2);
    expect(body.data.viewing).toBe("lane-0000000b");
    expect(body.data.prefs).toMatchObject({ enabled: true, sound: true });
  });

  it("GET hides agent names when policy says so (ADR-0804), and the notification text names no one", async () => {
    const { ctx } = setup();
    const r = await handleAttentionRoutes(req("/api/attention"), "/api/attention", { ...ctx, agentName: () => "An agent" });
    const body = await r!.json() as { data: { items: AttentionEvent[] } };
    expect(body.data.items.map((i) => i.lane_name)).toEqual(["An agent", "An agent"]);
    expect(JSON.stringify(body)).not.toContain("Agent a");
    expect(attentionText(body.data.items[0]!).title).not.toContain("Agent a");
  });

  it("POST ack ends one lane's item or all of them, and refuses a malformed body", async () => {
    const { c, ctx } = setup();
    const post = (b: unknown) => handleAttentionRoutes(req("/api/attention/ack", { method: "POST", body: JSON.stringify(b) }), "/api/attention/ack", ctx);
    expect((await post({ laneId: "../etc" }))!.status).toBe(400);
    expect((await post({}))!.status).toBe(400);
    const one = await (await post({ laneId: "lane-0000000a" }))!.json() as { data: { acked: number; unread: number } };
    expect(one.data).toEqual({ acked: 1, unread: 1 });
    const all = await (await post({ all: true }))!.json() as { data: { acked: number; unread: number } };
    expect(all.data).toEqual({ acked: 1, unread: 0 });
    expect(c.view().unread).toBe(0);
    expect((await handleAttentionRoutes(req("/api/attention/ack"), "/api/attention/ack", ctx))!.status).toBe(405);
  });
});
