// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden values for the Trivia card's model label (native/crates/lucid-ui/src/areas/settings/cards/trivia.rs).
// prettyModel and cleanModelName are module-private one-liners in desktop/renderer/app.ts (lines 425 and 429),
// a file that cannot load outside the DOM, so they are copied here verbatim; keep them in step with app.ts.
//   bun native/fixtures/lucid-ui/settings/appear2/gen.ts

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const prettyModel = (v: string) => v.replace(/^anthropic\//, "");
const cleanModelName = (name: string) => name.replace(/\s*·\s*(?:AskSage(?:\s+Gov)?|Gov)\s*$/i, "").trim() || name;

const names = [
  "Claude Opus 5.5",
  "GPT-6 · AskSage Gov",
  "GPT-6 · AskSage",
  "GPT-6 · Gov",
  "GPT-6 · asksage gov",
  "GPT-6·GOV  ",
  "GPT-6  ·  AskSage   Gov  ",
  "GPT-6 · AskSageGov",
  "GPT-6 AskSage",
  "GPT-6 · Mini",
  " · Gov",
  "· AskSage",
  "  Padded name  ",
  "",
];
const values = ["anthropic/claude-opus-5-5", "openai/gpt-6", "asksage-openai/gpt-6", "claude-anthropic/x", "anthropic/anthropic/x", ""];

const here = dirname(new URL(import.meta.url).pathname);
writeFileSync(
  join(here, "model-label.json"),
  JSON.stringify({ clean: names.map((n) => [n, cleanModelName(n)]), pretty: values.map((v) => [v, prettyModel(v)]) }, null, 1) + "\n",
);
