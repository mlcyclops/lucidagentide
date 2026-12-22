// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// native/fixtures/lucid-ui/jobs/attention/export.ts - golden fixtures for the Rust port of
// desktop/renderer/attention_bell.ts and the wording it takes from desktop/attention.ts. Run from the repo root:
//   node --experimental-strip-types native/fixtures/lucid-ui/jobs/attention/export.ts
// Output: golden.json next to this file. Runs under bun or node --experimental-strip-types (it imports attention.ts
// only; attention_bell.ts pulls in modules node cannot strip). The card texts are pinned against the TS source.

import { writeFileSync } from "node:fs";
import { ATTENTION_KIND_LABEL, attentionAge, parseAttentionPrefs, serializeAttentionPrefs } from "../../../../../desktop/attention.ts";

const OUT = new URL("./golden.json", import.meta.url).pathname;
const now = 1_791_468_000_000;
const ages = [0, 1_000, 44_000, 45_000, 89_000, 90_000, 3_569_000, 3_570_000, 5_400_000, 84_599_000, 84_600_000, 86_400_000 * 3, -5_000]
  .map((d) => ({ at: now - d, now, out: attentionAge(now - d, now) }));
const prefInputs: unknown[] = [
  null, "", "not json", "[]", 42, [], {}, { enabled: false }, { sound: true, enabled: "yes" },
  { kinds: { stuck: false, done: 0, "needs-input": false, bogus: true } }, '{"enabled":false,"sound":true,"kinds":{"needs-approval":false}}',
  { kinds: [] },
];
const prefs = prefInputs.map((input) => ({ input, out: serializeAttentionPrefs(parseAttentionPrefs(input)) }));
const golden = {
  kind_label: ATTENTION_KIND_LABEL,
  age: ages,
  prefs,
};
writeFileSync(OUT, `${JSON.stringify(golden, null, 2)}\n`);
console.log(`wrote ${OUT}`);
