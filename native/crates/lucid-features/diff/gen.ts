// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator: runs the ORIGINAL TS modules on fixed inputs and records outputs.
// Regenerate from the repo root: bun native/crates/lucid-features/diff/gen.ts
// Each diff/cases_<module>.ts exports `cases(): Record<string, { in: unknown; out: unknown }[]>` (deterministic: no clock, no randomness).
import { writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";

import { cases as aos } from "./cases_aos.ts";
import { cases as ask_lucid_actions } from "./cases_ask_lucid_actions.ts";
import { cases as ask_lucid_features } from "./cases_ask_lucid_features.ts";
import { cases as browser_snapshot } from "./cases_browser_snapshot.ts";
import { cases as ask_lucid_followups } from "./cases_ask_lucid_followups.ts";
import { cases as attention } from "./cases_attention.ts";
import { cases as turn_progress } from "./cases_turn_progress.ts";
import { cases as eta_backtest } from "./cases_eta_backtest.ts";
import { cases as lanes } from "./cases_lanes.ts";

const fixture = {
  aos: aos(),
  ask_lucid_actions: ask_lucid_actions(),
  ask_lucid_features: ask_lucid_features(),
  browser_snapshot: browser_snapshot(),
  ask_lucid_followups: ask_lucid_followups(),
  attention: attention(),
  turn_progress: turn_progress(),
  eta_backtest: eta_backtest(),
  lanes: await lanes(),
};
const out = join(dirname(import.meta.dir), "tests", "fixtures", "differential.json");
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(fixture) + "\n");
