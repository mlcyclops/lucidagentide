// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { chatStateOf, OutsideChat } from "./outside_chat.ts";

const idle = { sessionId: "s1", startedAt: null, task: "", model: "m" };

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

test("the state is that of the last question, and another session is said once", async () => {
  let opened = 0;
  const chat = new OutsideChat(() => { opened++; });
  expect(chat.state.sessionId).toBeNull();
  const first = chat.next(idle, []);
  const second = chat.next({ ...idle, startedAt: 5 }, [], 20); // ends the first
  expect((await first).wants).toEqual([]);
  expect(chat.state.startedAt).toBe(5);
  await second;
  expect(opened).toBe(1);
});

test("an engine that asks no more holds nothing up, but a note waits for the next one", async () => {
  const chat = new OutsideChat(undefined, 50);
  await chat.next(idle, [], 1);
  expect(await chat.want({ kind: "restart" })).toBe(false);
  void chat.want({ kind: "note", text: "t", guest: true });
  expect((await chat.next(idle, [])).wants).toMatchObject([{ kind: "note", text: "t", guest: true }]);
});

test("what is no state is refused", () => {
  expect(chatStateOf(idle)).toEqual(idle);
  for (const bad of [null, 5, {}, { ...idle, sessionId: 5 }, { ...idle, startedAt: "1" }, { ...idle, task: null }]) expect(chatStateOf(bad)).toBeNull();
});
