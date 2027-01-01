// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group left-out with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): the Rust program finds the files, the note is kept, and what every caller gets is then tried again
// with the engine alone and compared. Every file is made up. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_left_out.ts BINARY'

import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { data, home, ws, port, reply } = L;
const UI = "ui".padEnd(64, "0");
const memory = join(data, "lucid-left-out.json");

const CALLERS: [string, Record<string, string>, string][] = [
  ["the app", { "x-lucid-token": UI }, ""],
  ["the app's own page", { "x-lucid-token": UI, origin: `http://127.0.0.1:${port}` }, ""],
  ["nobody", {}, ""],
  ["a wrong token", { "x-lucid-token": "x".repeat(64) }, ""],
  ["the token in the address", {}, `?t=${UI}`],
  ["another page", { "x-lucid-token": UI, origin: "https://evil.example" }, ""],
  ["another host name", { "x-lucid-token": UI, host: "evil.example" }, ""],
  ["the agent", { "x-lucid-agent-token": "y".repeat(64) }, ""],
  ["a guest", { authorization: `Bearer ${"z".repeat(64)}` }, ""],
];

/** What every caller gets, and what is kept after it. */
async function told(): Promise<string[]> {
  const out: string[] = [];
  for (const [who, headers, query] of CALLERS) {
    for (const method of ["GET", "POST"]) {
      rmSync(memory, { force: true });
      const r = await fetch(`http://127.0.0.1:${port}/api/left-out${query}`, { method, headers, body: method === "POST" ? "{}" : undefined, signal: AbortSignal.timeout(60_000) });
      out.push(`${who}: ${method} ${r.status} ${await r.text()} ${existsSync(memory) ? readFileSync(memory, "utf8") : "none kept"}`);
    }
  }
  return out;
}

interface View { items: { kind: string; path: string }[]; note: string | null }

await L.run(async () => {
  for (const file of [join(home, ".omp", "agent", "extensions", "made-up.ts"), join(ws, ".omp", "tools", "other.js")]) {
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "");
  }
  const door = await L.start();

  const first = await reply<View>("/api/left-out");
  check("Rust finds what LUCID leaves out", first.by === "rust" && first.data.items.length === 2 && first.data.note?.includes("made-up.ts (extension)") === true, first);
  const posted = await reply("/api/left-out", "POST", {});
  check("and keeps that it was read", posted.by === "rust" && existsSync(memory), posted);
  check("so the note does not come again", (await reply<View>("/api/left-out")).data.note === null);

  const ours = await told();
  const strangers = ours.filter((l) => /^(nobody|a wrong token|the token in the address|another host name|the agent|a guest):/.test(l));
  check("no stranger is answered", strangers.length === 12 && strangers.every((l) => / 403 /.test(l) && l.endsWith("none kept")), strangers);
  await reply("/api/left-out", "POST", {});
  const kept = readFileSync(memory, "utf8");

  await L.give(door, { "left-out": "typescript" });
  await until("the engine's group", async () => (await reply("/api/left-out")).by === "typescript");
  check("the engine reads what Rust kept", (await reply<View>("/api/left-out")).data.note === null && readFileSync(memory, "utf8") === kept);
  const theirs = await told();
  const different = ours.flatMap((l, i) => (l === theirs[i] ? [] : [`rust: ${l} | typescript: ${theirs[i]}`]));
  check("every caller is told the same", different.length === 0, different);
  await L.stop(door);
});
