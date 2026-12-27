// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden values for the workspace, profile and personalization cards. Runs the TypeScript spec and
// writes golden.json, read by native/crates/lucid-ui/tests/settings_workspace.rs.
//   bun native/fixtures/lucid-ui/settings/workspace/gen.ts

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { personalStatTiles } from "../../../../../desktop/renderer/personal_stats.ts";

const here = dirname(new URL(import.meta.url).pathname);
const read = (f: string) => JSON.parse(readFileSync(join(here, f), "utf8")).data;

// desktop/renderer/app.ts:5328 (app.ts is a DOM module, so the one-line regex is copied here).
const isValidEmail = (s: string): boolean => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(s.trim());
const emails = ["ada@acme.com", " ada@acme.com ", "ada@acme", "ada@@acme.com", "a b@acme.com", "@acme.com", "ada@.com", "ada@acme.", "ada@a.b.c", "ada@a..b", "x@y.z"];

// hydratePersonal: kgs carry `active` from activeId.
function tiles(statusFile: string) {
  const p = read(statusFile);
  const kgv = read("kb_list.json");
  const kgs = kgv.kgs.map((k: { kg_id: string; name: string; read_only: boolean }) => ({ ...k, active: k.kg_id === kgv.activeId }));
  return personalStatTiles({ counts: p.counts, cuiConfigured: p.cuiConfigured, cuiUnlocked: p.cuiUnlocked, kgs, kgPages: read("kb_counts.json").pages })
    .map((t) => [t.label, t.value, t.note ?? null]);
}

writeFileSync(join(here, "golden.json"), JSON.stringify({
  emails: emails.map((e) => [e, isValidEmail(e)]),
  tiles_unlocked: tiles("personal_unlocked.json"),
  tiles_cui: tiles("personal_cui.json"),
}, null, 1) + "\n");
