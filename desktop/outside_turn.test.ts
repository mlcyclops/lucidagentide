// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { OutsideTurn } from "./outside_turn.ts";

test("what went to a question nobody waited for any more comes again", async () => {
  const turn = new OutsideTurn<string>();
  const lost = turn.next("s", 0); // its connection is gone
  turn.push("card");
  await lost;
  const again = await turn.next("s", 0);
  expect(again.events).toEqual(["card"]);
  turn.push("more");
  const more = await turn.next("s", again.n);
  expect(more.events).toEqual(["more"]);
  expect(await turn.next("s", more.n, 1)).toEqual({ n: more.n, events: [] });
});

test("nothing comes again for ever, or in another session", async () => {
  const turn = new OutsideTurn<string>();
  const lost = turn.next("s", 0);
  turn.push("too much");
  await lost;
  const answers: string[][] = [];
  for (let i = 0; i < 4; i++) answers.push((await turn.next("s", 0, 1)).events as string[]);
  expect(answers).toEqual([["too much"], ["too much"], [], []]);
  const ofS = turn.next("s", 0);
  turn.push("of s");
  await ofS;
  expect((await turn.next("t", 0, 1)).events).toEqual([]);
});

test("a question that another one overtook gets nothing", async () => {
  const turn = new OutsideTurn<string>();
  const first = turn.next("s", 0), second = turn.next("s", 0);
  turn.push("card");
  expect((await first).events).toEqual([]);
  expect((await second).events).toEqual(["card"]);
});
