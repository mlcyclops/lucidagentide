// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// native/crates/lucid-mindshare/tests/fixtures/ts_stores.ts - creates and reopens LUCID knowledge-graph stores with
// the REAL TypeScript store code (harness/personal/store.ts + protectors.ts), for tests/ts_e2e.rs.
//
//   bun ts_stores.ts create <home> <A|B> <passphrase>   two-store fixture: a password protector (as LUCID writes
//                                                       since ADR-0454), a few facts, one fact shared by A and B,
//                                                       one forgotten on A (active on B), a link on A, and a
//                                                       separate CUI store with one CUI fact
//   bun ts_stores.ts check <home> <passphrase>          reopens the store both ways (password protector + VMK,
//                                                       and the envelope's own passphrase custody), rewrites it
//                                                       with store.ts, reopens again, and prints a JSON summary
//
// Run with the repo root as the working directory; the worktree needs its node_modules (store.ts imports
// @oh-my-pi/pi-utils for Snowflake ids).

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { randomKey } from "../../../../../harness/personal/crypto.ts";
import { createProtectors, readProtectors, unlockWithPassword, writeProtectors } from "../../../../../harness/personal/protectors.ts";
import { CUI_STORE_VERSION, PersonalStore, type PersonalGraph } from "../../../../../harness/personal/store.ts";

const storePath = (home: string): string => join(home, "lucid-personal.kg.enc");
const protectorsPath = (home: string): string => join(home, "lucid-personal.kg.protectors.json");
const cuiPath = (home: string): string => join(home, "lucid-cui.kg.enc");
const cuiPassphrase = (passphrase: string): string => `${passphrase}-cui`;

function create(home: string, label: string, passphrase: string): void {
  if (label !== "A" && label !== "B") throw new Error(`label must be A or B, got ${label}`);
  mkdirSync(home, { recursive: true });
  const vmk = randomKey();
  const store = PersonalStore.createWithPassphrase(storePath(home), passphrase, { dek: vmk });
  writeProtectors(protectorsPath(home), createProtectors(vmk, passphrase));

  const lucid = store.upsertEntity("LUCID", "user:goal", "trusted");
  store.addFact({ entityId: lucid, statement: "Ship Lucid Mind Share v0", trustLabel: "trusted", scope: "work" });
  const coffee = store.upsertEntity("Coffee", "user:preference", "trusted");
  if (label === "A") {
    const editor = store.upsertEntity("Editor", "user:preference", "trusted");
    store.addFact({ entityId: editor, statement: "Prefers dark themes in every editor", trustLabel: "trusted" });
    const rust = store.upsertEntity("Rust", "user:skill", "trusted", 0.9);
    store.addFact({ entityId: rust, statement: "Writes Rust daily", trustLabel: "trusted", scope: "work", confidence: 0.9, sourceSessionId: "session-a" });
    store.addLink(rust, lucid, "used_for");
    // Different whitespace than B's copy: the same fact by content.
    const black = store.addFact({ entityId: coffee, statement: "Drinks coffee   black", trustLabel: "trusted" });
    store.forgetFact(black);
  } else {
    const keyboard = store.upsertEntity("Keyboard", "user:preference", "trusted");
    store.addFact({ entityId: keyboard, statement: "Uses a split keyboard", trustLabel: "trusted" });
    const windows = store.upsertEntity("Windows", "user:skill", "trusted");
    store.addFact({ entityId: windows, statement: "Builds on FastPC with Windows", trustLabel: "trusted", scope: "work" });
    store.addFact({ entityId: coffee, statement: "Drinks coffee black", trustLabel: "trusted" });
  }
  store.save();

  // The CUI compartment: its own file, DEK and passphrase. Mind Share must never read, write or sync it.
  const cui = PersonalStore.createWithPassphrase(cuiPath(home), cuiPassphrase(passphrase), { version: CUI_STORE_VERSION });
  const program = cui.upsertEntity("Program", "user:goal", "trusted");
  cui.addFact({ entityId: program, statement: `CUI detail of ${label}`, trustLabel: "trusted", scope: "cui" });
  cui.save();
}

function summarize(graph: PersonalGraph) {
  const byId = new Map(graph.entities.map((e) => [e.id, e]));
  return {
    entityIds: graph.entities.map((e) => e.id),
    facts: graph.facts.map((f) => ({
      id: f.id,
      entity: byId.get(f.entity_id)?.name ?? null,
      kind: byId.get(f.entity_id)?.kind ?? null,
      statement: f.statement,
      scope: f.scope,
      status: f.status,
      confidence: f.confidence,
      trust_label: f.trust_label,
      source_session_id: f.source_session_id ?? null,
    })),
    links: graph.links.map((l) => ({
      id: l.id,
      from: byId.get(l.from_entity_id)?.name ?? null,
      to: byId.get(l.to_entity_id)?.name ?? null,
      relation: l.relation,
    })),
  };
}

function check(home: string, passphrase: string): void {
  const doc = readProtectors(protectorsPath(home));
  if (!doc) throw new Error(`no protector file in ${home}`);
  const byKey = PersonalStore.openWithKey(storePath(home), unlockWithPassword(doc, passphrase));
  const byPassphrase = PersonalStore.openWithPassphrase(storePath(home), passphrase);
  const graph = byKey.graph({ includeForgotten: true });
  const samePassphraseView = JSON.stringify(byPassphrase.graph({ includeForgotten: true })) === JSON.stringify(graph);
  // store.ts must be able to rewrite what the Rust tool wrote, and read it back unchanged.
  byKey.save();
  const reopened = PersonalStore.openWithKey(storePath(home), unlockWithPassword(doc, passphrase));
  const roundTrip = JSON.stringify(reopened.graph({ includeForgotten: true })) === JSON.stringify(graph);
  const cui = PersonalStore.openWithPassphrase(cuiPath(home), cuiPassphrase(passphrase), { version: CUI_STORE_VERSION });
  console.log(JSON.stringify({
    ...summarize(graph),
    samePassphraseView,
    roundTrip,
    scopeCounts: byKey.scopeCounts(),
    cui: cui.graph({ includeForgotten: true }).facts.map((f) => ({ statement: f.statement, scope: f.scope })),
  }));
}

const [mode, ...args] = process.argv.slice(2);
if (mode === "create" && args.length === 3) create(args[0]!, args[1]!, args[2]!);
else if (mode === "check" && args.length === 2) check(args[0]!, args[1]!);
else {
  console.error("usage: bun ts_stores.ts create <home> <A|B> <passphrase> | check <home> <passphrase>");
  process.exit(2);
}
