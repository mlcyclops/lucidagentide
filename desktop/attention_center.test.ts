// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_center.test.ts - P-ATTN.1 (ADR-0781): the engine's "Needs you" inbox and its routes. Pinned: one open
// item per lane (the newest replaces the older), the bound, a dismissed lane taking its item along, acks, and the routes
// refusing anything but the UI token.

import { afterEach, describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { attentionText, type AttentionEvent, type AttentionLane } from "./attention.ts";
import { AttentionCenter, loadAttentionInbox } from "./attention_center.ts";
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

  it("S9 (review of #868): the in-app bell's view (?names=app) names the agents under the same policy", async () => {
    const { ctx } = setup();
    const masked = { ...ctx, agentName: () => "An agent" };
    const r = await handleAttentionRoutes(req("/api/attention?names=app"), "/api/attention", masked);
    const body = await r!.json() as { data: { items: AttentionEvent[] } };
    expect(body.data.items.map((i) => i.lane_name).sort()).toEqual(["Agent a", "Agent b"]);
    for (const q of ["?names=os", "?names=APP", "?x=app"]) {
      const other = await (await handleAttentionRoutes(req(`/api/attention${q}`), "/api/attention", masked))!.json() as { data: { items: AttentionEvent[] } };
      expect(other.data.items.map((i) => i.lane_name)).toEqual(["An agent", "An agent"]);
    }
    expect((await handleAttentionRoutes(req("/api/attention?names=app", { token: "" }), "/api/attention", masked))!.status).toBe(403);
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

// P-PERSIST.1 (ADR-0796): the inbox saved under the data root and read back after a restart.
describe("saved inbox", () => {
  const dirs: string[] = [];
  afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });
  const tempFile = (): string => { const d = mkdtempSync(join(tmpdir(), "lucid-attn-")); dirs.push(d); return join(d, "data", "attention-inbox.json"); };
  const at = (file: string, now: number, max?: number) => new AttentionCenter({ file, now: () => now, ...(max ? { max } : {}) });

  it("round trips open items, the epoch and the sequence across a restart; acks are saved too", () => {
    const file = tempFile();
    const first = at(file, T0);
    first.observe([lane("lane-0000000a", "needs-approval"), lane("lane-0000000b", "awaiting-input"), lane("lane-0000000c", "awaiting-input")]);
    expect(first.ack("lane-0000000c")).toBe(1);
    const before = first.view();

    const second = at(file, T0 + 60_000);
    expect(second.view()).toEqual(before);
    expect(second.view().items.map((i) => i.lane_id).sort()).toEqual(["lane-0000000a", "lane-0000000b"]);
    // The sequence continues, so a notifier that outlived the engine sees only the new item as new.
    const restored = Math.max(...before.items.map((i) => i.seq));
    second.fleetLoaded([{ id: "lane-0000000a" }, { id: "lane-0000000b" }, { id: "lane-0000000d" }]);
    second.observe([lane("lane-0000000a", "needs-approval", { createdAt: T0 }), lane("lane-0000000b", "awaiting-input", { createdAt: T0 }), lane("lane-0000000d", "needs-approval", { createdAt: T0 + 60_001 })]);
    const d = second.view().items.find((i) => i.lane_id === "lane-0000000d");
    expect(d?.seq).toBeGreaterThan(restored);
    expect(second.view().epoch).toBe(before.epoch);
    second.ack();
    expect(at(file, T0 + 120_000).view().items).toEqual([]);
  });

  it("keeps restored items until the fleet is back, then drops those of lanes that did not come back", () => {
    const file = tempFile();
    at(file, T0).observe([lane("lane-0000000a", "needs-approval"), lane("lane-0000000b", "needs-approval")]);
    const after = at(file, T0 + 60_000);
    after.observe([]); // the engine's first look, before any lane came back
    expect(after.view().unread).toBe(2);
    after.fleetLoaded([{ id: "lane-0000000b" }]);
    expect(after.view().items.map((i) => i.lane_id)).toEqual(["lane-0000000b"]);
    expect(at(file, T0 + 120_000).view().items.map((i) => i.lane_id)).toEqual(["lane-0000000b"]);
  });

  it("starts empty from a missing, corrupted, oversized or other-version file, and never throws", () => {
    const file = tempFile();
    expect(at(file, T0).view().items).toEqual([]);
    mkdirSync(join(file, ".."), { recursive: true });
    for (const bad of ["{not json", "null", "[]", JSON.stringify({ v: 2, epoch: "x", seq: 1, items: [] }), JSON.stringify({ v: 1, epoch: "BAD EPOCH!", seq: 1, items: [] }), "x".repeat(300 * 1024)]) {
      writeFileSync(file, bad);
      expect(loadAttentionInbox(file)).toBeNull();
      expect(at(file, T0).view()).toMatchObject({ items: [], unread: 0 });
    }
    expect(loadAttentionInbox(join(file, "..", "missing.json"))).toBeNull();
  });

  it("skips malformed items and bounds what it reads to the newest, one per lane", () => {
    const file = tempFile();
    mkdirSync(join(file, ".."), { recursive: true });
    const good = (n: number, laneN = n) => ({ lane_id: `lane-${String(laneN).padStart(8, "0")}`, lane_name: "Agent", kind: "needs-approval", at: T0 + n, notify: true, seq: n });
    const items: unknown[] = Array.from({ length: 12 }, (_, i) => good(i + 1));
    items.push({ ...good(13), kind: "exploded" }, { ...good(14), seq: -1 }, { ...good(15), lane_id: 7 }, "junk", null, good(16, 12));
    writeFileSync(file, JSON.stringify({ v: 1, epoch: "abc-123", seq: 99, items }));
    const v = at(file, T0, 5).view();
    expect(v.items.map((i) => i.seq)).toEqual([16, 11, 10, 9, 8]); // lane 12 appears once, its newest item
    expect(v.epoch).toBe("abc-123");
    const saved = loadAttentionInbox(file, 5);
    expect(saved?.seq).toBe(99);
  });

  it("writes nothing but lane ids, names, kinds and times", () => {
    const file = tempFile();
    at(file, T0).observe([lane("lane-0000000a", "needs-approval")]);
    const raw = JSON.parse(readFileSync(file, "utf8")) as { items: Record<string, unknown>[] };
    expect(Object.keys(raw.items[0]!).sort()).toEqual(["at", "kind", "lane_id", "lane_name", "notify", "seq"]);
  });
});
