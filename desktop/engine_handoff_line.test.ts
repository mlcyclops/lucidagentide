// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/engine_handoff_line.test.ts - the start line itself (ADR-0861): the shared cases, and how a process takes the
// line from a real pipe. engine_public_port.test.ts starts the real engine with it.

import { describe, expect, test } from "bun:test";
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { engineProof, HANDOFF_MAX_BYTES, HandoffError, handoffLine, parseHandoff, type EngineHandoff } from "./engine_handoff.ts";

const MAIN = "a1".repeat(32);
const { cases } = JSON.parse(readFileSync(join(import.meta.dir, "engine_handoff_cases.json"), "utf8")) as { cases: { name: string; line: string; accept?: EngineHandoff; refuse?: string }[] };

describe("the shared cases", () => {
  for (const c of cases) {
    test(c.name, () => {
      let got: { accept?: EngineHandoff; refuse?: string };
      try { got = { accept: parseHandoff(c.line) }; } catch (e) { got = { refuse: (e as HandoffError).refusal }; }
      expect(got).toEqual(c.accept ? { accept: c.accept } : { refuse: c.refuse! });
    });
  }
});

test("the engine reads back what its starter writes, on one line", () => {
  const h = { mainToken: MAIN, vaultToken: "b2".repeat(32), credentials: { LUCID_GIT_PAT: "line one\nline two \u2028" } };
  const line = handoffLine(h);
  expect(line.indexOf("\n")).toBe(line.length - 1);
  expect(parseHandoff(line)).toEqual(h);
});

test("the engine's proof is the one the Rust side expects", () => {
  const [secret, challenge] = ["d4".repeat(32), "0f".repeat(32)];
  expect(engineProof(secret, challenge)).toBe("436d48635d21de2f74ddf8a697c677f52fa77b569204c19774085c56b4ea9963"); // src/proof.rs
  for (const bad of [null, "", "0f", challenge.toUpperCase(), `${challenge}\n`]) expect(engineProof(secret, bad)).toBeNull();
  expect(engineProof(undefined, challenge)).toBeNull();
});

test("a refusal says why without any part of the line", () => {
  for (const line of [`{"v":1,"mainToken":"${MAIN}`, `{"v":1,"mainToken":"${MAIN} "}`, `{"v":9,"mainToken":"${MAIN}"}`]) {
    let text = "";
    try { parseHandoff(line); } catch (e) { text = `${(e as Error).message}${(e as Error).stack}`; }
    expect(text).toContain("line on standard input");
    expect(text).not.toContain(MAIN);
  }
});

/** A process that takes the hand-over the way the engine does, started with node's spawn. */
async function taker(announce: string | undefined, feed: (stdin: NodeJS.WritableStream) => void, timeoutMs = 20_000): Promise<Record<string, unknown>> {
  const code = `const { takeHandoff } = await import(${JSON.stringify(join(import.meta.dir, "engine_handoff.ts"))});
const out = await takeHandoff(process.env, process.stdin, ${timeoutMs}).then((h) => ({ h }), (e) => ({ refusal: e.refusal }));
console.log(JSON.stringify({ ...out, announced: process.env.LUCID_ENGINE_HANDOFF ?? null }));
process.exit(0);`;
  const p = spawn(process.execPath, ["-e", code], { env: { ...process.env, LUCID_ENGINE_HANDOFF: announce }, stdio: ["pipe", "pipe", "inherit"], windowsHide: true });
  p.stdin.on("error", () => {});
  feed(p.stdin);
  const out: Buffer[] = []; // decoded as a whole: a piece may end inside a character
  for await (const c of p.stdout) out.push(c as Buffer);
  return JSON.parse(Buffer.concat(out).toString("utf8")) as Record<string, unknown>;
}

describe("taking the line from a pipe", () => {
  const line = handoffLine({ mainToken: MAIN });
  const taken = { h: { mainToken: MAIN, credentials: {} }, announced: null };

  test("written and closed", async () => expect(await taker("stdin", (s) => s.end(line))).toEqual(taken));
  test("written and left open", async () => expect(await taker("stdin", (s) => s.write(line))).toEqual(taken));
  test("in pieces, one of them inside a character, with more after the line", async () => {
    const h = { mainToken: MAIN, credentials: { LUCID_GIT_PAT: "é".repeat(50_000) } };
    const bytes = Buffer.from(`${handoffLine(h)}more\n`);
    const cut = bytes.indexOf("é") + 1;
    expect(await taker("stdin", (s) => { s.write(bytes.subarray(0, cut)); setTimeout(() => s.write(bytes.subarray(cut)), 100); })).toEqual({ h, announced: null });
  });
  test("closed without a line", async () => expect(await taker("stdin", (s) => s.end())).toEqual({ refusal: "none", announced: null }));
  test("closed before the end of the line", async () => expect(await taker("stdin", (s) => s.end(line.trimEnd()))).toEqual({ refusal: "none", announced: null }));
  test("nothing in time", async () => expect(await taker("stdin", () => {}, 200)).toEqual({ refusal: "none", announced: null }));
  test("longer than the limit", async () => expect(await taker("stdin", (s) => s.write("x".repeat(HANDOFF_MAX_BYTES + 1)))).toEqual({ refusal: "size", announced: null }));
  test("announced in a way the engine does not know", async () => expect(await taker("fd3", (s) => s.end(line))).toEqual({ refusal: "announcement", announced: null }));
  test("not announced: standard input is not read", async () => expect(await taker(undefined, (s) => s.end(line))).toEqual({ h: null, announced: null }));
});
