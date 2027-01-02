// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/agents_panel.test.ts - P-RAIL.AGENTS2 (ADR-0876): the words and markup of the Agents panel. Its
// behavior in the window is checked by desktop/scripts/demo_p_rail_agents2.mjs.

import { describe, expect, test } from "bun:test";
import { agentCard, headline, initials, postRow, shortModel, type CardLook } from "./agents_panel.ts";
import type { LiveAgent, LiveSubagent } from "../agents_live.ts";

const NONE = { read: 0, edit: 0, run: 0, other: 0 }, EVIL = `"><img src=x onerror=alert(1)>`;
const sub = (o: Partial<LiveSubagent>): LiveSubagent => ({ name: "Reader", agent: "scout", status: "working", model: null, tools: 0, counts: NONE, startedAt: 0, endedAt: 0, lastAt: 0, last: null, ...o });
const agent = (o: Partial<LiveAgent>): LiveAgent => ({ id: "L1", name: "Maps", cwd: "C:/w", model: "", status: "idle", task: "", turnAt: 0, lastAt: 0, tools: 0, counts: NONE, last: null, said: "", subagents: [], finished: 0, ...o });
const look: CardLook = { name: "Maps", folder: "w", style: "", art: "" };
const card = (a: LiveAgent, open: string[] = [], past: string[] = []): string => agentCard(a, look, new Set(open), new Set(past), 10_000);

describe("names", () => {
  test("initials and short model names", () => {
    expect(["LucidGIS", "StoryLabelRepro", "Main", "map tiles", "", "日本"].map(initials)).toEqual(["LG", "SL", "MA", "MT", "?", "日本"]);
    expect(shortModel("anthropic/claude-opus-5-6")).toBe("opus-5-6");
    expect(shortModel(null)).toBe("");
  });
  test("the headline counts agents, those at work and their subagents", () => {
    expect(headline([agent({ status: "working", subagents: [sub({}), sub({ status: "finished" })] }), agent({})])).toBe("2 agents, 1 working, 1 subagent");
    expect(headline([])).toBe("0 agents, 0 working");
  });
});

describe("an agent's card", () => {
  test("finished subagents are folded until asked for; live ones always show", () => {
    const a = agent({ status: "waiting", finished: 1, subagents: [sub({}), sub({ name: "Writer", status: "finished" })] });
    expect(card(a)).toContain("Waiting on subagents");
    expect(card(a)).toContain("Reader");
    expect(card(a)).not.toContain("Writer");
    expect(card(a)).toContain("1 finished subagent in the last day");
    expect(card(a, [], ["L1"])).toContain("Writer");
  });
  test("an open subagent shows its assignment and steps; before they arrive it says so", () => {
    const steps = [{ kind: "tool" as const, tool: "read", label: "a.ts" }];
    expect(card(agent({ subagents: [sub({ assignment: "Read the store", steps })] }), ["L1/Reader"])).toMatch(/Read the store[\s\S]*a\.ts/);
    expect(card(agent({ subagents: [sub({})] }), ["L1/Reader"])).toContain("Reading its steps");
  });
  test("nothing an agent wrote becomes markup", () => {
    const html = card(agent({ status: "working", task: EVIL, said: EVIL, last: { kind: "tool", tool: EVIL, label: EVIL }, steps: [{ kind: "tool", tool: EVIL, label: EVIL }], subagents: [sub({ name: EVIL, agent: EVIL, model: EVIL, assignment: EVIL, steps: [{ kind: "text", label: EVIL }] })] }), ["L1", `L1/${EVIL}`]);
    expect(html).not.toContain("<img");
    expect(postRow({ id: EVIL, at: 1, from: { id: "x", name: EVIL }, to: { id: "y", name: EVIL }, text: EVIL, team: true }, false, false, 2)).not.toContain("<img");
  });
  test("a long post is cut until it is opened", () => {
    const p = { id: "1", at: 1, from: { id: "x", name: "Maps" }, to: null, text: "w".repeat(700) };
    expect(postRow(p, false, false, 2)).toContain("Show all of it");
    expect(postRow(p, false, true, 2)).toContain("w".repeat(700));
  });
});
