// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes intake_view.json, the golden outputs of desktop/secret_intake_view.ts and the pure text
// helpers of desktop/renderer/secret_intake.ts, checked by
// native/crates/lucid-ui/tests/vault_intake_golden.rs.
//
// Run from anywhere: bun native/fixtures/lucid-ui/vault/intake_export.ts
//
// Format: a JSON array, one case per line; every case is a flat array of strings or nulls. All
// values are obvious fakes.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { isSecretStoredView, SECRET_MANAGER_LABELS } from "../../../../desktop/secret_intake_view.ts";
import { editorLabel, secretHelpText, secretReplaceText, secretWhereText } from "../../../../desktop/renderer/secret_intake.ts";

type Cell = string | null;
const cases: Cell[][] = [];

for (const envName of [null, "", "FAKE_API_KEY"])
  for (const workspace of [null, "", "fake-shop"])
    cases.push(["where", envName, workspace, secretWhereText({ envName, workspace })]);
for (const [label, ref] of [[null, "key:fake"], ["Fake key (ends in WXYZ)", "key:fake"], ["", "ws:a1:X"]] as const)
  cases.push(["replace", label, ref, secretReplaceText({ replacesLabel: label, ref })]);
for (const [ua, mac] of [["Mozilla/5.0 (Windows NT 10.0; Win64; x64)", false], ["Mozilla/5.0 (X11; Linux x86_64)", false], ["WINDOWS", false], ["Windows", true]] as const)
  cases.push(["editor", ua, mac ? "1" : "0", editorLabel(ua, mac)]);
for (const [k, label] of Object.entries(SECRET_MANAGER_LABELS)) cases.push(["label", k, label]);
const views: unknown[] = [
  { stored: true, ref: "key:fake", kind: "apikey", label: "Fake", envName: null, last4: null },
  { stored: true, ref: "key:fake", kind: "apikey", label: "Fake", envName: "FAKE", last4: "WXYZ" },
  { stored: true, ref: "key:fake", kind: "apikey", label: "Fake" },
  { stored: true, ref: "key:fake", kind: "apikey", label: "Fake", envName: 3, last4: null },
  { stored: "true", ref: "key:fake", kind: "apikey", label: "Fake", envName: null, last4: null },
  { stored: true, ref: 1, kind: "apikey", label: "Fake", envName: null, last4: null },
  { stored: true, ref: "key:fake", label: "Fake", envName: null, last4: null },
  [],
  null,
];
for (const v of views) cases.push(["stored", JSON.stringify(v), String(isSecretStoredView(v))]);
// secretHelpText reads the platform: Linux here, then macOS.
cases.push(["help", "0", secretHelpText()]);
Object.defineProperty(globalThis, "navigator", { value: { platform: "MacIntel", userAgent: "Macintosh" }, configurable: true });
cases.push(["help", "1", secretHelpText()]);

const out = join(import.meta.dir, "intake_view.json");
writeFileSync(out, `[\n${cases.map((c) => JSON.stringify(c)).join(",\n")}\n]\n`);
console.log(`wrote ${cases.length} cases to ${out}`);
