// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group subagents with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): the runs of Main's session and of an agent's, and then what every caller gets with the engine alone,
// compared. The transcripts of the subtasks are made up. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_subagents.ts BINARY'

import { mkdirSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { home, ws, port, reply } = L;
const UI = "ui".padEnd(64, "0");

const CALLERS: [string, Record<string, string>, string][] = [
  ["the app", { "x-lucid-token": UI }, ""],
  ["the app's own page", { "x-lucid-token": UI, origin: `http://127.0.0.1:${port}` }, ""],
  ["nobody", {}, ""],
  ["a wrong token", { "x-lucid-token": "x".repeat(64) }, ""],
  ["the token in the address", {}, `t=${UI}`],
  ["another page", { "x-lucid-token": UI, origin: "https://evil.example" }, ""],
  ["another host name", { "x-lucid-token": UI, host: "evil.example" }, ""],
  ["the agent", { "x-lucid-agent-token": "y".repeat(64) }, ""],
  ["a guest", { authorization: `Bearer ${"z".repeat(64)}` }, ""],
];

const SESSIONS = join(home, ".omp", "agent", "sessions", "made-up");
/** The transcript of the session `id` without its `.jsonl`, which is also the folder of its subtasks. */
const parent = (id: string): string => join(SESSIONS, `2026-01-01T00-00-00-000Z_${id}`);

/** One subtask, finished, under the session `id`. */
function subtask(id: string, name: string): void {
  const own = parent(id);
  mkdirSync(own, { recursive: true });
  writeFileSync(`${own}.jsonl`, `${JSON.stringify({ type: "session", id })}\n`);
  const lines = [
    { type: "session", timestamp: "2026-01-01T00:00:01.500Z" },
    { type: "message", message: { role: "user", content: [{ type: "text", text: "Complete the assignment below, thoroughly:\n  Read  the   files é 😀" }] } },
    { type: "message", message: { role: "assistant", model: "made-up", content: [{ type: "thinking", thinking: "!".repeat(5000) }, { type: "toolCall", name: "read", arguments: { i: "Reading it", path: "a.ts" } }, { type: "text", text: `${"long ".repeat(60)}end` }] } },
  ];
  writeFileSync(join(own, `${name}.jsonl`), lines.map((l) => JSON.stringify(l)).join("\n"));
  writeFileSync(join(own, `${name}.md`), "done");
  writeFileSync(join(own, "Running.jsonl"), "{torn");
  // The same time, with a fraction of a millisecond, for every writing of it.
  for (const file of [`${name}.jsonl`, `${name}.md`, "Running.jsonl"]) utimesSync(join(own, file), 1_767_225_700.123_456, 1_767_225_700.123_456);
}

interface Run { name: string; done: boolean; tools: number }

/** Main's session and that of a newly started agent, once the engine has both. */
async function sessions(name: string): Promise<{ main: string; lane: { id: string; sessionId: string } }> {
  await (await L.ask("POST", "/api/chat", { text: "hello" })).text();
  const main = await until("Main's session", async () => (await reply<{ sessionId: string | null }>("/api/session/busy")).data.sessionId);
  const spawned = await (await L.ask("POST", "/api/fleet/spawn", { cwd: ws, name })).json() as { ok: boolean };
  check("an agent starts", spawned.ok, spawned);
  const lane = await until("the agent's session", async () => (await reply<{ lanes: { id: string; sessionId: string | null }[] }>("/api/fleet/status")).data.lanes.find((l) => l.sessionId));
  return { main, lane: { id: lane.id, sessionId: lane.sessionId as string } };
}

/** What every caller gets for every query. The agent's id differs from one engine to the next. */
async function told(lane: string): Promise<string[]> {
  const out: string[] = [];
  for (const [who, headers, query] of CALLERS) {
    for (const q of ["", "laneId=", "laneId=LANE", "laneId=gone", "laneId=__proto__"]) {
      for (const method of ["GET", "POST"]) {
        const all = [q.replace("LANE", encodeURIComponent(lane)), query].filter(Boolean).join("&");
        const r = await fetch(`http://127.0.0.1:${port}/api/subagents${all ? `?${all}` : ""}`, { method, headers, body: method === "POST" ? "{}" : undefined, signal: AbortSignal.timeout(60_000) });
        out.push(`${who}: ${method} ${q} ${r.status} ${await r.text()}`);
      }
    }
  }
  return out;
}

await L.run(async () => {
  // Before the engine starts: it watches the folder for new transcripts.
  mkdirSync(SESSIONS, { recursive: true });
  const door = await L.start();

  const none = await reply<{ runs: Run[] }>("/api/subagents");
  check("Rust answers before there is a session", none.by === "rust" && none.data.runs.length === 0, none);

  const first = await sessions("helper");
  subtask(first.main, "OfMain");
  subtask(first.lane.sessionId, "OfAgent");

  const ours = await reply<{ runs: Run[] }>("/api/subagents");
  check("Rust reads Main's subtasks", ours.by === "rust" && ours.data.runs.map((r) => `${r.name} ${r.done} ${r.tools}`).join() === "OfMain true 1,Running false 0", ours);
  const agents = await reply<{ runs: Run[] }>(`/api/subagents?laneId=${encodeURIComponent(first.lane.id)}`);
  check("and the agent's", agents.by === "rust" && agents.data.runs[0]?.name === "OfAgent", agents);

  const rust = await told(first.lane.id);
  const strangers = rust.filter((l) => /^(nobody|a wrong token|the token in the address|another host name|the agent|a guest):/.test(l));
  check("no stranger is answered", strangers.length === 60 && strangers.every((l) => / 403 /.test(l)), strangers);

  // The engine starts again for a change of owner, with a new chat and new agents.
  await L.give(door, { subagents: "typescript" });
  await until("the engine's group", async () => (await reply("/api/subagents")).by === "typescript");
  const second = await sessions("helper");
  subtask(second.main, "OfMain");
  subtask(second.lane.sessionId, "OfAgent");
  await until("the engine to hear of the agent's transcript", async () => (await reply<{ runs: Run[] }>(`/api/subagents?laneId=${encodeURIComponent(second.lane.id)}`)).data.runs.length);
  const typescript = await told(second.lane.id);
  const different = rust.flatMap((l, i) => (l === typescript[i] ? [] : [`rust: ${l} | typescript: ${typescript[i]}`]));
  check("every caller is told the same", different.length === 0, different);
  await L.stop(door);
});
