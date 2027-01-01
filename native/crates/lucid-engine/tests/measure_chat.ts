// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// How long a person waits for the chat and how much memory it takes, with the real omp and a scripted model: this
// program's chat beside the TypeScript engine's. A measurement, not a test; build the program with --release:
//
//   bun native/crates/lucid-engine/tests/measure_chat.ts <lucid-engine-rs> [rounds]

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { lucid, until, WINDOWS, type Door } from "./real_common.ts";
import { HANGS, LONG, model, useModel } from "./real_model.ts";

type Owner = "rust" | "typescript";
const rounds = Number(process.argv[3] ?? 1);
const TURNS = 2000;
const L = await lucid("real omp");
useModel(L.home);
writeFileSync(join(L.data, "lucid-gui.json"), JSON.stringify({ workspace: L.ws, lastModel: "fake/fake-1" }));
const numbers: Record<string, Record<Owner, number[]>> = {};
const note = (what: string, owner: Owner, value: number): void => { ((numbers[what] ??= { rust: [], typescript: [] })[owner]).push(value); };
const middle = (all: number[]): number => all.toSorted((a, b) => a - b)[Math.floor(all.length / 2)] ?? Number.NaN;

/** One message: the time to its first word and to its end, and how long its answer was. */
async function turn(text: string, stopAt?: string): Promise<{ first: number; end: number; size: number; stop: number }> {
  const began = performance.now();
  const r = await L.ask("POST", "/api/chat", { text });
  let first = 0, all = "", stopped = 0;
  const decoder = new TextDecoder();
  for await (const piece of r.body!) {
    all += decoder.decode(piece, { stream: true });
    if (!first && all.includes('"type":"token"')) first = performance.now() - began;
    if (stopAt && !stopped && all.includes(stopAt)) { stopped = performance.now(); void L.ask("POST", "/api/chat/cancel", {}); }
  }
  const now = performance.now();
  const size = all.split("\n").filter((l) => l.includes('"type":"token"')).reduce((n, l) => n + String(JSON.parse(l).text).length, 0);
  return { first, end: now - began, size, stop: now - stopped };
}

/** A session as omp keeps it, with that many questions and answers. */
function longSession(id: string): void {
  const folder = join(L.home, ".omp", "agent", "sessions", "long");
  mkdirSync(folder, { recursive: true });
  const at = Date.now() - 3_600_000, when = (n: number): string => new Date(at + n).toISOString();
  const lines: object[] = [{ type: "session", version: 3, id, timestamp: when(0), cwd: L.ws }];
  let parentId: string | null = null;
  for (let i = 0; i < TURNS * 2; i++) {
    const entry = (i + 1).toString(16).padStart(8, "0"), text = `line ${i} `.repeat(30);
    const message = i % 2
      ? { role: "assistant", content: [{ type: "text", text }], api: "openai-completions", provider: "fake", model: "fake-1", stopReason: "stop", timestamp: at + i, usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } }
      : { role: "user", content: [{ type: "text", text }], timestamp: at + i };
    lines.push({ type: "message", id: entry, parentId, timestamp: when(i), message });
    parentId = entry;
  }
  writeFileSync(join(folder, `${when(0).replace(/[:.]/g, "-")}_${id}.jsonl`), `${lines.map((l) => JSON.stringify(l)).join("\n")}\n`);
}

/** The memory of the front door, of the TypeScript engine and of everything of the agent, in MB. Shared pages count by
 *  their part on Linux, whole on Windows. */
async function memory(door: Door): Promise<[string, number][]> {
  const rows = WINDOWS
    ? (await Bun.$`powershell -NoProfile -Command ${'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $($_.WorkingSetSize) $($_.Name)" }'}`.text()).split("\n")
    : (await Bun.$`ps -eo pid,ppid,rss,args`.text()).split("\n");
  const all = rows.map((l) => l.trim().split(/\s+/)).map(([pid, parent, size, ...name]) => ({ pid: Number(pid), parent: Number(parent), size: Number(size), name: name.join(" ") }));
  const under = (pid: number): typeof all => all.filter((p) => p.parent === pid && p.pid !== pid).flatMap((p) => [p, ...under(p.pid)]);
  const mb = (p: { pid: number; size: number }): number => WINDOWS ? p.size / 2 ** 20 : Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${p.pid}/smaps_rollup`, "utf8"))?.[1]) / 1024;
  const own = all.find((p) => p.pid === door.pid)!;
  const engine = all.find((p) => p.parent === door.pid && /bun|dev\.ts/.test(p.name) && !/acp/.test(p.name) && under(p.pid).length >= 0 && (WINDOWS || p.name.includes("dev.ts")))!;
  const rest = under(door.pid).filter((p) => p !== engine);
  const sum = (list: typeof all): number => list.reduce((n, p) => { try { return n + mb(p); } catch { return n; } }, 0);
  return [["front door", mb(own)], ["TypeScript engine", mb(engine)], ["agent and its helpers", sum(rest)]];
}

await L.run(async () => {
  for (let round = 0; round < rounds; round++) for (const owner of (round % 2 ? ["typescript", "rust"] : ["rust", "typescript"]) satisfies Owner[]) {
    const door = await L.start({ chat: owner });
    note("start: to the end of the first answer, ms", owner, (await turn("please say hello")).end);
    for (let i = 0; i < 49; i++) {
      const t = await turn(`hello ${i}`);
      note("a message: to the first word, ms", owner, t.first);
      note("a message: to the end, ms", owner, t.end);
    }
    for (const [what, mb] of await memory(door)) note(`after 50 turns: ${what}, MB`, owner, mb);
    for (let i = 0; i < 5; i++) note("Stop: to the end of the turn, ms", owner, (await turn(HANGS, "it begins")).stop);
    for (let i = 0; i < 3; i++) {
      const t = await turn(LONG);
      if (t.size !== 2 ** 20) throw new Error(`FAIL: ${t.size} characters of ${2 ** 20}`);
      note("an answer of 1 MB: to the end, ms", owner, t.end);
    }
    for (const [what, mb] of await memory(door)) note(`after the long answers: ${what}, MB`, owner, mb);
    for (let i = 0; i < 5; i++) {
      const id = `long-${owner}-${round}-${i}`;
      longSession(id);
      const began = performance.now();
      const opened = await L.ask("POST", "/api/session/load", { id }).then((r) => r.text());
      note(`a session of ${TURNS} turns: to open, ms`, owner, performance.now() - began);
      if (!/"ok":true/.test(opened)) throw new Error(`FAIL: ${opened}`);
      note(`a session of ${TURNS} turns: its first answer, ms`, owner, (await turn("and now")).end);
      await until("its session", async () => JSON.stringify(await L.ask("GET", "/api/session/busy").then((r) => r.json())).includes(id));
    }
    await L.stop(door);
  }
  console.log("\n| | TypeScript | Rust | Rust / TypeScript |\n| --- | ---: | ---: | ---: |");
  const show = (n: number): string => n.toFixed(n < 100 ? 1 : 0);
  for (const [what, by] of Object.entries(numbers)) {
    const [ts, rust] = [middle(by.typescript), middle(by.rust)];
    console.log(`| ${what} | ${show(ts)} | ${show(rust)} | ${(rust / ts).toFixed(2)} |`);
  }
});
await model.stop(true);
process.exit(0);
