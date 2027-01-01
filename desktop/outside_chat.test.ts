// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { chatStateOf, OutsideChat } from "./outside_chat.ts";

const idle = { sessionId: "s1", startedAt: null, task: "", model: "m", fullAuto: false, guestGoal: null };

test("a want is given until it was carried out, and says how it went", async () => {
  const chat = new OutsideChat();
  expect(await chat.want({ kind: "hold" })).toBe(true); // nobody there
  const open = chat.next(idle, []);
  const held = chat.want({ kind: "hold" });
  const got = await open;
  expect(got.wants).toEqual([{ n: 1, kind: "hold" }]);
  expect((await chat.next(idle, [])).wants).toEqual(got.wants); // the answer was lost
  const after = chat.next(idle, [{ n: 1, ok: false }], 20);
  expect(await held).toBe(false);
  expect(await after).toEqual({ from: got.from, wants: [] });
});

test("the state is that of the last question, and each is told with the one before it", async () => {
  const told: unknown[] = [];
  const chat = new OutsideChat((now, before) => { told.push([before.sessionId, before.startedAt, now.sessionId, now.startedAt]); });
  expect(chat.state.sessionId).toBeNull();
  const first = chat.next(idle, []);
  const second = chat.next({ ...idle, startedAt: 5 }, [], 20); // ends the first
  expect((await first).wants).toEqual([]);
  expect(chat.state.startedAt).toBe(5);
  await second;
  expect(told).toEqual([[null, null, "s1", null], ["s1", null, "s1", 5]]);
});

test("an engine that asks no more holds nothing up, but a note waits for the next one", async () => {
  const chat = new OutsideChat(undefined, 50);
  await chat.next(idle, [], 1);
  expect(await chat.want({ kind: "restart" })).toBe(false);
  void chat.want({ kind: "note", text: "t", guest: true });
  expect((await chat.next(idle, [])).wants).toMatchObject([{ kind: "note", text: "t", guest: true }]);
});

test("a new agent asked for before the first question is for a session that is open already", async () => {
  const open = new OutsideChat();
  expect(await open.want({ kind: "restart" })).toBe(true);
  void open.want({ kind: "keep" });
  expect((await open.next(idle, [])).wants).toMatchObject([{ kind: "restart" }]);
  const over = open.settled();
  expect(await Promise.race([over.then(() => "over"), Bun.sleep(100).then(() => "waits")])).toBe("waits");
  const last = open.next(idle, [{ n: 1, ok: true }], 20);
  await over;
  await last;
  const fresh = new OutsideChat();
  void fresh.want({ kind: "restart" });
  expect((await fresh.next({ ...idle, sessionId: null }, [], 1)).wants).toEqual([]);
  expect((await fresh.next(idle, [], 1)).wants).toEqual([]);
});

test("what is no state is refused", () => {
  expect(chatStateOf(idle)).toEqual(idle);
  for (const bad of [null, 5, {}, { ...idle, sessionId: 5 }, { ...idle, startedAt: "1" }, { ...idle, task: null }, { ...idle, fullAuto: 1 }, { ...idle, guestGoal: 1 }]) expect(chatStateOf(bad)).toBeNull();
});

test("whether full auto is on is asked, and not known is no", async () => {
  let answer = (): Response => Response.json({ ok: true, data: { ui: "auto" } });
  using door = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: (r) => (new URL(r.url).pathname === "/api/modes" ? answer() : new Response(null, { status: 404 })) });
  const chat = new OutsideChat(undefined, undefined, () => ({ url: door.url.origin, token: "t" }));
  await chat.askFullAuto();
  expect(chat.state.fullAuto).toBe(true);
  answer = () => Response.json({ ok: true, data: { ui: "agent" } });
  await chat.askFullAuto();
  expect(chat.state.fullAuto).toBe(false);
  await chat.next({ ...idle, fullAuto: true }, [], 1);
  answer = () => new Response("busy", { status: 503 });
  await chat.askFullAuto().catch(() => undefined);
  expect(chat.state.fullAuto).toBe(false);
});

test("the models there are asked of the front door", async () => {
  const offered = [{ id: "model", currentValue: "p/one" }];
  let answer: unknown = { ok: true, data: offered };
  using door = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: (r) => Response.json(new URL(r.url).pathname === "/api/config" ? answer : null) });
  const chat = new OutsideChat(undefined, undefined, () => ({ url: door.url.origin, token: "t" }));
  expect(await chat.options()).toEqual(offered);
  answer = { ok: false, error: "no" };
  expect(await chat.options()).toEqual([]);
});

test("a turn is asked of the front door and its events come one by one", async () => {
  const asked: unknown[] = [];
  const line = JSON.stringify({ type: "token", text: "grün" });
  const bytes = new TextEncoder().encode(`{"type":"ping"}\n${line}\n{"type":"done"}\n`);
  const cut = bytes.indexOf(0xc3) + 1; // in the middle of a letter
  using door = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async (r) => {
    const path = new URL(r.url).pathname;
    asked.push([path, r.headers.get("x-lucid-token"), r.method === "POST" ? await r.json() : null]);
    if (path === "/api/chat/status") return Response.json({ ok: true, data: { running: true } });
    if (path === "/api/chat/cancel") return Response.json({ ok: true });
    if (asked.length > 3) return new Response("no", { status: 503 });
    return new Response(new ReadableStream({ async start(c) { c.enqueue(bytes.slice(0, cut)); await Bun.sleep(20); c.enqueue(bytes.slice(cut)); c.close(); } }));
  } });
  const chat = new OutsideChat(undefined, undefined, () => ({ url: door.url.origin, token: "t" }));
  const events: unknown[] = [];
  expect(await chat.running()).toBe(true);
  await chat.prompt("go", "r1", (e) => events.push(e));
  await chat.cancel("r1");
  expect(events).toEqual([JSON.parse(line), { type: "done" }]);
  await expect(chat.prompt("go", "r2", () => {})).rejects.toThrow("503");
  expect(asked).toEqual([["/api/chat/status", "t", null], ["/api/chat", "t", { text: "go", requestId: "r1" }], ["/api/chat/cancel", "t", { requestId: "r1" }], ["/api/chat", "t", { text: "go", requestId: "r2" }]]);
});
