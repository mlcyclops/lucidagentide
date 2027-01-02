// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/board_extension.test.ts - P-RAIL.BOARD1 (ADR-0876): board_read and board_post against a stub engine.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import boardExtension from "./board_extension.ts";

const KEYS = ["LUCID_BOARD_URL", "LUCID_INTERJECT_TARGET", "LUCID_LANE_CHANNEL", "LUCID_ENGINE_ENDPOINT"];
const inherited = Object.fromEntries(KEYS.map((k) => [k, process.env[k]])), realFetch = globalThis.fetch;
beforeEach(() => { for (const k of KEYS) delete process.env[k]; });
afterEach(() => { globalThis.fetch = realFetch; for (const k of KEYS) { const v = inherited[k]; if (v === undefined) delete process.env[k]; else process.env[k] = v; } });

interface Tool { name: string; execute: (id: string, p: unknown) => Promise<{ content: { text: string }[]; isError?: boolean }> }
function load(): Map<string, Tool> {
  const tools = new Map<string, Tool>();
  boardExtension({ registerTool: (t: Tool) => { tools.set(t.name, t); } });
  return tools;
}

describe("the board tools", () => {
  test("outside LUCID there are none", () => { expect(load().size).toBe(0); });

  test("each call names this session and keeps the token behind the operation", async () => {
    process.env.LUCID_BOARD_URL = "http://127.0.0.1:9/api/agent/board?t=tok"; process.env.LUCID_INTERJECT_TARGET = "L1";
    const calls: [string, unknown][] = [];
    globalThis.fetch = (async (u: string, init: RequestInit) => { calls.push([String(u), JSON.parse(String(init.body))]); return Response.json({ ok: true, data: { text: "fine" } }); }) as unknown as typeof fetch;
    const tools = load();
    expect((await tools.get("board_read")!.execute("1", {})).content[0]!.text).toBe("fine");
    await tools.get("board_post")!.execute("2", { text: "I take the harbor.", to: "master" });
    expect(calls).toEqual([
      ["http://127.0.0.1:9/api/agent/board-read?t=tok", { target: "L1", all: false }],
      ["http://127.0.0.1:9/api/agent/board-post?t=tok", { target: "L1", to: "master", text: "I take the harbor." }],
    ]);
  });

  test("a refusal and a dead engine are told to the agent, never thrown", async () => {
    process.env.LUCID_BOARD_URL = "http://127.0.0.1:9/api/agent/board?t=tok"; process.env.LUCID_INTERJECT_TARGET = "L1";
    const post = load().get("board_post")!;
    globalThis.fetch = (async () => Response.json({ ok: false, error: "an empty post" })) as unknown as typeof fetch;
    expect(await post.execute("1", { text: "" })).toMatchObject({ isError: true, content: [{ text: "The board did not take it: an empty post" }] });
    globalThis.fetch = (async () => { throw new Error("refused"); }) as unknown as typeof fetch;
    expect((await post.execute("1", { text: "x" })).content[0]!.text).toContain("Go on with your work");
  });
});
