// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/start_gate.test.ts - P-GATE.2 (ADR-0853): what of a client's lines reaches omp before its session has
// reported its extensions, and what the client reads. With the real omp: desktop/extension_start.test.ts.

import { describe, expect, test } from "bun:test";
import { PassThrough } from "node:stream";
import { NOT_OPEN } from "../../desktop/acp.ts";
import { SessionStart } from "../../desktop/session_start.ts";
import { START_ENV, STARTED } from "../omp/loaded_marks.ts";
import { protectionRefusal } from "../omp/protection_refusal.ts";
import { gateStart } from "./start_gate.ts";

const ARGS = ["acp", "--trusted-extension", "/l/harness/omp/security_extension.ts", "--trusted-extension=/l/harness/omp/mcp_result_gate.ts"];
const PARTS = ["security_extension", "mcp_result_gate"];
const line = (o: object): string => `${STARTED}${JSON.stringify(o)}\n`;
const GUARD_REFUSAL = protectionRefusal(["session_guard_extension"], "silent");

describe("the launcher's start gate", () => {
  /** What reached omp and the client. `report` is omp's stderr, once the client's lines are in; omp answers a request for
   *  a session with `opened`: one answer for all, or one for each in turn, and with null it does not answer. A line of
   *  the client's that is a string goes in as it is. */
  async function gate(lines: (object | string)[], report: (value: string) => string, opened: object | null | (object | null)[] = { result: { sessionId: "s1" } }): Promise<{ omp: string[]; client: { error?: unknown; id?: unknown }[]; killed: boolean; err: string }> {
    const answers = Array.isArray(opened) ? [...opened] : null;
    const starts = SessionStart.of(ARGS)!;
    const omp = { stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), killed: false, kill() { this.killed = true; } };
    const io = { stdin: new PassThrough(), stdout: new PassThrough(), text: "", err(s: string) { this.text += s; } };
    const read = (s: PassThrough): (() => string[]) => { let t = ""; s.on("data", (d) => { t += String(d); }); return () => t.split("\n").filter(Boolean); };
    const toOmp = read(omp.stdin), toClient = read(io.stdout);
    omp.stdin.on("data", (d) => {
      for (const l of String(d).split("\n")) {
        const answer = /session\/(new|load)/.test(l) ? (answers ? answers.shift() : opened) : null;
        if (answer) omp.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: (JSON.parse(l) as { id: number }).id, ...answer })}\n`);
      }
    });
    const ended = gateStart(omp, io, starts, 300);
    for (const l of lines) { io.stdin.write(`${typeof l === "string" ? l : JSON.stringify(l)}\n`); await Bun.sleep(5); }
    await Bun.sleep(30);
    omp.stderr.write(report(starts.env[START_ENV]!));
    await Bun.sleep(500);
    omp.stdout.end();
    await ended();
    return { omp: toOmp().map((l) => { const m = JSON.parse(l) as { method?: string; type?: string }; return m.method ?? m.type!; }), client: toClient().map((l) => JSON.parse(l) as object), killed: omp.killed, err: io.text };
  }
  const NEW = { jsonrpc: "2.0", id: 2, result: { sessionId: "s1" } };
  const acp = [{ id: 1, method: "initialize" }, { id: 2, method: "session/new", params: {} }, { id: 3, method: "session/prompt", params: { sessionId: "s1" } }, { method: "session/cancel", params: { sessionId: "s1" } }];
  const rpc = [{ type: "extension_ui_response", id: "q" }, { id: "1", type: "get_state" }, { id: "2", type: "prompt", message: "hi" }];

  test("acp: the prompt goes on in its turn once its session has reported", async () => {
    expect(await gate(acp, (start) => `note\n${line({ start, session: "s1", parts: PARTS })}`)).toEqual({ omp: acp.map((m) => m.method), client: [NEW] as object[], killed: false, err: "note\n" });
  });
  test("acp: without the report, or with another session's, the client gets the reason and omp is ended", async () => {
    for (const report of [() => "", (start: string) => line({ start, session: "s2", parts: PARTS })]) {
      expect(await gate(acp, report)).toEqual({ omp: ["initialize", "session/new"], client: [NEW, { jsonrpc: "2.0", id: 3, error: { code: -32000, message: GUARD_REFUSAL } }] as object[], killed: true, err: `${GUARD_REFUSAL}\n` });
    }
  });
  test("acp: the limit starts with the request for a session: one that omp does not answer gets the reason, and omp is ended", async () => {
    const load = { id: 2, method: "session/load", params: { sessionId: "old" } };
    for (const open of [acp[1]!, load]) {
      expect(await gate([acp[0]!, open], () => "", null)).toEqual({ omp: ["initialize", open.method], client: [{ jsonrpc: "2.0", id: 2, error: { code: -32000, message: GUARD_REFUSAL } }] as object[], killed: true, err: `${GUARD_REFUSAL}\n` });
    }
    // a loaded session that has reported may take longer over its answer
    expect(await gate([load], (start) => line({ start, session: "old", parts: PARTS }), null)).toEqual({ omp: ["session/load"], client: [], killed: false, err: "" });
    // and one whose report lacks a part is refused without a prompt
    const why = protectionRefusal(["security_extension"]);
    expect(await gate([load], (start) => line({ start, session: "old", parts: ["mcp_result_gate"] }), null)).toEqual({ omp: ["session/load"], client: [{ jsonrpc: "2.0", id: 2, error: { code: -32000, message: why } }] as object[], killed: true, err: `${why}\n` });
  });
  test("acp: a load that fails takes its wait with it: the same load again gets its own report, and its prompt goes on", async () => {
    const gone = { error: { code: -32002, message: "Session not found" } }, there = { result: { sessionId: "old" } };
    const lines = [{ id: 2, method: "session/load", params: { sessionId: "old" } }, { id: 3, method: "session/prompt", params: { sessionId: "old" } }, { id: 4, method: "session/load", params: { sessionId: "old" } }, { id: 5, method: "session/prompt", params: { sessionId: "old" } }];
    expect(await gate(lines, (start) => line({ start, session: "old", parts: PARTS }), [gone, there])).toEqual({
      omp: ["session/load", "session/load", "session/prompt"],
      client: [{ jsonrpc: "2.0", id: 2, ...gone }, { jsonrpc: "2.0", id: 3, error: { code: -32000, message: NOT_OPEN } }, { jsonrpc: "2.0", id: 4, ...there }] as object[],
      killed: false, err: "",
    });
  });
  test("rpc: every command waits for the one session", async () => {
    expect((await gate(rpc, (start) => line({ start, session: "any", parts: PARTS }))).omp).toEqual(rpc.map((m) => m.type));
    const o = await gate(rpc, (start) => line({ start, session: "any", parts: ["mcp_result_gate"] }));
    expect(o).toEqual({ omp: ["extension_ui_response"], client: [{ id: "1", type: "response", command: "get_state", success: false, error: protectionRefusal(["security_extension"]) }] as object[], killed: true, err: `${protectionRefusal(["security_extension"])}\n` });
  });
  test("acp: a prompt for a session the client never opened, or closed, is answered at once, and omp goes on", async () => {
    const o = await gate([acp[1]!, { id: 7, method: "session/prompt", params: { sessionId: "other" } }, acp[2]!, { method: "session/close", params: { sessionId: "s1" } }, { id: 8, method: "session/prompt", params: { sessionId: "s1" } }], (start) => line({ start, session: "s1", parts: PARTS }));
    const notOpen = (id: number): object => ({ jsonrpc: "2.0", id, error: { code: -32000, message: NOT_OPEN } });
    expect(o).toEqual({ omp: ["session/new", "session/prompt", "session/close"], client: [NEW, notOpen(7), notOpen(8)] as object[], killed: false, err: "" });
  });
  test("acp: a session that omp does not open: LUCID's words when a part did not load, omp's own for any other reason", async () => {
    const why = protectionRefusal(["mcp_result_gate"]);
    const failed = (details: string): object => ({ error: { code: -32603, message: "Internal error", data: { details } } });
    for (const details of [`Trusted extension failed to load: Failed to load extension: ${why} at /x/y`, "Trusted extension failed to load: boom at /x/y"]) {
      const o = await gate(acp.slice(0, 2), () => "", failed(details));
      expect(o.killed).toBe(true);
      expect(JSON.stringify(o.client)).toContain("LUCID did not start this session");
      expect(JSON.stringify(o.client)).not.toContain("/x/y");
      if (details.includes(why)) expect(o.client).toEqual([{ jsonrpc: "2.0", id: 2, error: { code: -32000, message: why } }] as object[]);
    }
    const other = failed("Session not found");
    expect(await gate([{ id: 2, method: "session/load", params: { sessionId: "gone" } }], () => "", other)).toEqual({ omp: ["session/load"], client: [{ jsonrpc: "2.0", id: 2, ...other }] as object[], killed: false, err: "" });
  });
  test("a line is read as omp reads it: with white space around it, or with fields of both protocols", async () => {
    const prompt = JSON.stringify(acp[2]);
    for (const [before, after] of [["\ufeff", ""], ["", "\u00a0"], ["\u2028", "\u3000"], ["", "\r"]] as const) expect((await gate([acp[1]!, `${before}${prompt}${after}`], () => "")).omp).toEqual(["session/new"]);
    for (const extra of [{ method: "x" }, { method: null }, { jsonrpc: "2.0", method: "session/new", id: 9 }]) expect((await gate([{ type: "prompt", message: "hi", ...extra }], () => "")).omp).toEqual([]);
    expect(await gate(["{not json", ""], () => "")).toEqual({ omp: [], client: [], killed: false, err: "[lucid] a line that is not JSON was left out\n" });
  });
});
