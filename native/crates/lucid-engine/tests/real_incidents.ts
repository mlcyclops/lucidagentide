// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "incidents" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts). An agent that dies is recorded by the TypeScript engine, which may always record. The Rust engine
// deletes the old incidents at its start and answers the list, the report, seen and update on the same files. Then the
// way to the TypeScript engine and back. Home, data root and workspace are temporary folders and the agent is the house
// fake one. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_incidents.ts BINARY'

import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { takeOwners, TABLE } from "../../../../desktop/engine_owners.ts";
import type { IncidentInput } from "../../../../desktop/incident_report.ts";
import { INCIDENT_KEEP, recordIncident } from "../../../../desktop/incident_store.ts";
import { check, lucid, REPO, until } from "./real_common.ts";

/** While this file is there, an agent that starts dies in its first turn. */
const crash = (root: string): string => join(root, "crash");
const L = await lucid((root) => `if (require("node:fs").existsSync(${JSON.stringify(crash(root))})) process.env.FAKE_ACP_MODE = "crash";`);
const dir = join(L.data, "incidents");

interface View { id: string; kind: string; outcome: string; seen: boolean }
interface Stored { seen: boolean; input: { outcome: string; events: { what: string }[] } }
const record = (id: string): Stored => JSON.parse(readFileSync(join(dir, `${id}.json`), "utf8"));
/** The ids on disk. */
const records = (): string[] => readdirSync(dir).filter((f) => f.endsWith(".json")).map((f) => f.slice(0, -5));
/** Whether the two files of an incident are there; half of the pair fails the run. */
const there = (id: string): boolean => {
  const [json, md] = ["json", "md"].map((ext) => existsSync(join(dir, `${id}.${ext}`)));
  if (json !== md) throw new Error(`FAIL: half of ${id} is left`);
  return json!;
};

// Old incidents, written as by an engine that does not own the group and so deletes none.
const table = readFileSync(join(REPO, TABLE), "utf8");
const { groups }: { groups: { name: string }[] } = JSON.parse(table);
takeOwners(Object.fromEntries(groups.map((g) => [g.name, g.name === "incidents" ? "rust" : "typescript"])), table);
const old: IncidentInput = { kind: "unclean-shutdown", outcome: "pending", product: "LucidAgent", version: "0", platform: "test", arch: "test", summary: "The previous run exited without a clean shutdown.", events: [] };
const seeded = Array.from({ length: INCIDENT_KEEP + 5 }, (_, n) => recordIncident(old, dir, Date.UTC(2026, 0, 1) + n * 1000)!.id);

await L.run(async () => {
  console.log("the old incidents go at the start");
  check(`${seeded.length} are on disk`, records().length === seeded.length);
  writeFileSync(crash(L.root), "");
  let door = await L.start({ chat: "typescript" });
  await until("the old ones to go", async () => records().length === INCIDENT_KEEP);
  check("only the newest are left, unasked", !seeded.slice(0, 5).some(there) && seeded.slice(5).every(there), records());

  console.log("\nan agent that dies is recorded by the TypeScript engine");
  await (await L.ask("POST", "/api/chat", { text: "this turn loses its agent" })).text();
  rmSync(crash(L.root));
  const next = await (await L.ask("POST", "/api/chat", { text: "are you back?" })).text();
  check("the next turn has a new agent", next.includes('"done"'), next);
  const fresh = await until("the record", async () => { const f = records().filter((id) => !seeded.includes(id)); return f.length ? f : null; });
  const id = fresh[0]!;
  check("one new record, and the engine without the group deleted none", fresh.length === 1 && records().length === INCIDENT_KEEP + 1, records());

  console.log("\nthe Rust engine answers the group");
  const listed = await L.reply<View[]>("/api/incidents");
  check("the list is the front door's own, the new one first", listed.by === "rust" && listed.data.length === INCIDENT_KEEP && listed.data[0]?.id === id && listed.data[0].kind === "agent-child-failed" && !listed.data[0].seen, listed);
  check("and what it left out is deleted", records().length === INCIDENT_KEEP && !there(seeded[5]!), records());
  const report = await L.reply<{ markdown: string }>(`/api/incidents/report?id=${id}`);
  check("the report is the front door's own", report.by === "rust" && report.data.markdown.includes("The agent process behind the chat had exited."), report);
  const seen = await L.reply<{ ok: boolean }>("/api/incidents/seen", "POST", { id });
  check("seen is answered by the front door and in the file", seen.by === "rust" && seen.data.ok && record(id).seen, seen);
  const updated = await L.reply<View>("/api/incidents/update", "POST", { id, outcome: "not-recovered", note: "noted in Rust" });
  const stored = record(id);
  check("update is answered by the front door and in the file", updated.by === "rust" && updated.data.outcome === "not-recovered" && stored.input.outcome === "not-recovered" && stored.input.events.at(-1)?.what === "noted in Rust", [updated, stored.input]);
  const direct = await L.direct("/api/incidents");
  check("the engine itself refuses the group", direct.status === 409 && (await direct.text()).includes('"not_owner"'));

  console.log("\nthe way to the TypeScript engine");
  await L.give(door, { incidents: "typescript" });
  const back = await until("the engine to answer", async () => { const r = await L.reply<View[]>("/api/incidents"); return r.by === "typescript" ? r : null; });
  check("it reads what the front door wrote", back.data[0]?.id === id && back.data[0].seen && back.data[0].outcome === "not-recovered", back.data[0]);
  const theirs = await L.reply<View>("/api/incidents/update", "POST", { id, outcome: "recovered", note: "noted in TypeScript" });
  check("and writes it", theirs.by === "typescript" && record(id).input.outcome === "recovered", theirs);

  console.log("\nand back");
  await L.stop(door);
  door = await L.start({ chat: "typescript" });
  const again = await L.reply<View[]>("/api/incidents");
  check("the front door reads what the engine wrote", again.by === "rust" && again.data[0]?.id === id && again.data[0].outcome === "recovered", again.data[0]);
  await L.stop(door);
});
