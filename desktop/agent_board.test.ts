// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_board.test.ts - P-RAIL.BOARD1 (ADR-0876): the agents' message board and the team board beside it.

import { afterEach, describe, expect, test } from "bun:test";
import { appendFileSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentBoard, BOARD_MAX, boardText, parseTeam, TeamBoard, type BoardPost } from "./agent_board.ts";

const dirs: string[] = [];
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

function make(clean: (t: string) => Promise<{ ok: boolean; reason: string }> = async () => ({ ok: true, reason: "" })) {
  const dir = mkdtempSync(join(tmpdir(), "lucid-board-")); dirs.push(dir);
  const file = join(dir, "sub", "board.jsonl"), sent: { to: string; post: BoardPost }[] = [];
  let now = 1_000_000, n = 0;
  const open = () => new AgentBoard({
    file, now: () => now, newId: () => `p${++n}`, clean, deliver: (to, post) => { sent.push({ to, post }); return true; },
    sessions: () => [{ id: "master", name: "Main" }, { id: "L1", name: "Maps" }, { id: "L2", name: "Docs" }],
  });
  return { file, sent, open, board: open(), pass: (ms: number) => { now += ms; } };
}
const maps = { id: "L1", name: "Maps" };

describe("the board of this PC", () => {
  test("a post for all reaches every other session, one for an agent only that one, and both are kept", async () => {
    const t = make();
    expect(await t.board.post(maps, "all", "I take the harbor.")).toMatchObject({ ok: true, reached: 2 });
    expect(await t.board.post(maps, "L2", "Are the docs yours?")).toMatchObject({ ok: true, reached: 1, post: { to: { name: "Docs" } } });
    expect(t.sent.map((s) => s.to)).toEqual(["master", "L2", "L2"]);
    expect(t.open().posts().map((p) => p.text)).toEqual(["I take the harbor.", "Are the docs yours?"]);
  });

  test("the user's post is marked as a person's", async () => {
    const t = make();
    await t.board.post({ id: "you", name: "You" }, "all", "Stop at five.", true);
    expect(t.sent.map((s) => s.to)).toEqual(["master", "L1", "L2"]);
    expect(t.open().posts()[0]!.human).toBe(true);
  });

  test("a scan that refuses, or cannot run, keeps the post out and delivers nothing", async () => {
    const t = make(async () => ({ ok: false, reason: "scanner unavailable" }));
    expect(await t.board.post(maps, "all", "hello")).toEqual({ ok: false, error: "the security scan refused the text: scanner unavailable" });
    expect([t.sent.length, t.board.posts().length]).toEqual([0, 0]);
  });

  test("an unknown or own address, an empty and an oversized post are refused with the reason", async () => {
    const t = make(), err = async (to: string, text: unknown) => { const r = await t.board.post(maps, to, text); return r.ok ? "" : r.error; };
    expect(await err("L9", "x")).toContain("no agent \"L9\"");
    expect(await err("L1", "x")).toContain("your own session");
    expect(await err("all", "  \u0000 ")).toBe("an empty post");
    expect(await err("all", null)).toBe("an empty post");
    expect(await err("all", "x ".repeat(2001))).toContain("the limit is 4000");
    expect(t.sent).toEqual([]);
  });

  test("an agent that loops is stopped at ten posts a minute; the user and the next minute are not", async () => {
    const t = make();
    for (let i = 0; i < 10; i++) expect((await t.board.post(maps, "L2", `n ${i}`)).ok).toBe(true);
    expect(await t.board.post(maps, "L2", "one more")).toMatchObject({ ok: false });
    expect((await t.board.post({ id: "L2", name: "Docs" }, "L1", "mine")).ok).toBe(true);
    t.pass(61_000);
    expect((await t.board.post(maps, "L2", "later")).ok).toBe(true);
  });

  test("a key never reaches the disk or another agent", async () => {
    const t = make();
    await t.board.post(maps, "L2", "the key is sk-ant-api03-AbCdEf1234567890AbCdEf1234567890 thanks");
    t.board.note(maps, { id: "L2", name: "Docs" }, "password: hunter2-long");
    expect(readFileSync(t.file, "utf8")).not.toMatch(/AbCdEf1234|hunter2/);
    expect(t.sent[0]!.post.text).not.toContain("AbCdEf1234");
  });

  test("damaged lines are skipped, and a long file is cut to the newest posts at the next start", async () => {
    const t = make();
    await t.board.post(maps, "all", "first");
    const good = (i: number): string => JSON.stringify({ id: `x${i}`, at: i, from: maps, to: null, text: `t${i}` });
    appendFileSync(t.file, `{torn\n{"id":1}\n${Array.from({ length: BOARD_MAX + 20 }, (_, i) => good(i)).join("\n")}\n`);
    const again = t.open().posts();
    expect([again.length, again.at(-1)!.text]).toEqual([BOARD_MAX, `t${BOARD_MAX + 19}`]);
    expect(readFileSync(t.file, "utf8").trim().split("\n").length).toBe(BOARD_MAX);
  });
});

describe("what an agent reads", () => {
  test("who wrote to whom, what was withheld, and the addresses it can use", () => {
    const post = (o: Partial<BoardPost>): BoardPost => ({ id: "1", at: 0, from: maps, to: null, text: "hi", ...o });
    const text = boardText("L2", [post({}), post({ to: { id: "L2", name: "Docs" }, text: "yours?" }), post({ from: { id: "you", name: "You" }, human: true, text: "stop" })], 1,
      [{ id: "L2", name: "Docs" }, maps], [{ key: "a@b/pc", name: "Selene", machine: "pc", status: "working", task: "tiles", away: false, subagents: [] }]);
    expect(text).toContain("Maps to everybody: hi");
    expect(text).toContain("Maps to you: yours?");
    expect(text).toContain("You (a person) to everybody: stop");
    expect(text).toContain("1 post was withheld");
    expect(text).toContain("Agents on this PC: Maps (L1)");
    expect(text).toContain("Selene (team:a@b/pc): tiles");
  });
});

describe("the team board", () => {
  const state = {
    board: {
      messages: [{ id: 7, at: 50, from: "a/1", to: "all", name: "Selene\n\u0007", text: "Harbor is done" }, { id: "x", at: 1, from: "a", text: "bad id" }, null, { id: 8, at: 60, from: "b", to: "a/1", toName: "Selene", name: "Ann", human: true, text: "Thanks" }],
      agents: [{ key: "a/1", name: "Selene", machine: "PC-2", status: "working", task: "tiles", conn: "c1", subagents: [{ name: "Coast", status: "working", task: 5 }] }, { key: "own", name: "Mine", conn: null }, 3],
    },
  };
  test("posts and agents of other machines are read; this PC's own agents and damaged rows are left out", () => {
    const v = parseTeam(state);
    expect(v.posts.map((p) => [p.id, p.from.name, p.to?.name ?? null, p.human ?? false, p.team])).toEqual([["team-7", "Selene", null, false, true], ["team-8", "Ann", "Selene", true, true]]);
    expect(v.agents).toEqual([{ key: "a/1", name: "Selene", machine: "PC-2", status: "working", task: "tiles", away: false, subagents: [{ name: "Coast", status: "working", task: "" }] }]);
  });
  test("anything else that answers on that port is not a team board", () => {
    for (const x of [null, [], "hi", {}, { board: [] }, { board: { messages: {} } }]) expect(parseTeam(x)).toEqual({ state: "down", posts: [], agents: [] });
  });
  const team = (fetch: unknown, available = true) => new TeamBoard({ origin: "http://127.0.0.1:1", available: () => available, fetch: fetch as typeof globalThis.fetch, now: () => 0 });
  test("without World Watch, or under CUI lockdown, nothing is asked and nothing is sent; two readers at once ask once; a dead one reads as down", async () => {
    let n = 0;
    const ok = async () => { n++; return Response.json(state); };
    expect((await team(ok, false).view()).state).toBe("none");
    expect((await team(ok, false).say(null, "all", "hello")).ok).toBe(false);
    expect(n).toBe(0);
    const t = team(ok);
    expect((await Promise.all([t.view(), t.view()])).map((v) => v.state)).toEqual(["ok", "ok"]);
    expect(n).toBe(1);
    expect((await team(async () => { throw new Error("refused"); }).view()).state).toBe("down");
  });
  test("a refusal is passed on in its own words", async () => {
    const t = team(async (_u: string, init: RequestInit) => {
      expect(JSON.parse(String(init.body))).toEqual({ human: true, to: "all", text: "hi" });
      return Response.json({ error: "You are not on this team." }, { status: 403 });
    });
    expect(await t.say(null, "all", "hi")).toEqual({ ok: false, error: "You are not on this team." });
  });
});
