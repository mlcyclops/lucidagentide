// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The groups build-info and release-notice with the front door owning them, as the built-in table says, before the REAL
// engine (desktop/dev.ts). The Rust program answers, and what every caller gets is then tried again with the engine
// alone and compared. The report is made up. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_app_facts.ts BINARY'

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { data, port, reply } = L;
const UI = "ui".padEnd(64, "0");
const report = join(data, "release-cleanup.json");
const REPORT = JSON.stringify({ from: "1.0.0-dev.1", to: "1.0.0", at: "2027-01-01T00:00:00.000Z", removed: [{ id: "made-up", name: "Made up", version: "0.1.0" }], envIgnored: [] });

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
const ROUTES: [string, string][] = [["GET", "/api/build-info"], ["GET", "/api/release-cleanup"], ["POST", "/api/release-cleanup/ack"]];

/** What every caller gets, as status and body. The time of a mark is left out. */
async function told(): Promise<string[]> {
  const out: string[] = [];
  for (const [who, headers, query] of CALLERS) {
    for (const [method, path] of ROUTES) {
      writeFileSync(report, REPORT);
      const r = await fetch(`http://127.0.0.1:${port}${path}${query}`, { method, headers, signal: AbortSignal.timeout(60_000) });
      out.push(`${who}: ${method} ${path} ${r.status} ${await r.text()} ${readFileSync(report, "utf8").replace(/"ackedAt": "[^"]+"/, '"ackedAt": "T"')}`);
    }
  }
  return out;
}

await L.run(async () => {
  const door = await L.start();
  writeFileSync(report, REPORT);

  const info = await reply<{ port: number; version: string }>("/api/build-info");
  check("Rust says what build this is", info.by === "rust" && info.data.port === port && info.data.version !== "", info);
  writeFileSync(report, REPORT);
  const pending = await reply<{ removed: { id: string }[] } | null>("/api/release-cleanup");
  check("Rust gives the report", pending.by === "rust" && pending.data?.removed[0]?.id === "made-up", pending);
  const acked = await reply<boolean>("/api/release-cleanup/ack", "POST");
  check("and marks it", acked.by === "rust" && acked.data === true, acked);
  check("once seen it is not given again", (await reply("/api/release-cleanup")).data === null);

  const ours = await told();
  const strangers = ours.filter((l) => /^(nobody|a wrong token|the token in the address|another host name|the agent|a guest):/.test(l));
  // A read by another page that holds the UI token is left to the comparison below.
  check("no stranger is answered", strangers.length === 18 && strangers.every((l) => / 403 /.test(l)), strangers);

  await L.give(door, { "build-info": "typescript", "release-notice": "typescript" });
  await until("the engine's groups", async () => (await reply("/api/build-info")).by === "typescript");
  const theirs = await told();
  const different = ours.flatMap((l, i) => (l === theirs[i] ? [] : [`rust: ${l} | typescript: ${theirs[i]}`]));
  check("every caller is told the same", different.length === 0, different);
  await L.stop(door);
});
