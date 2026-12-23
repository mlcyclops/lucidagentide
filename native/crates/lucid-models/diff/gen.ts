// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator: runs the ORIGINAL TS modules on fixed inputs and records outputs.
// Regenerate from the repo root: bun native/crates/lucid-models/diff/gen.ts
// Each diff/cases_<module>.ts exports `cases(): Record<string, { in: unknown; out: unknown }[]>` (deterministic: no clock, no randomness).
import { writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";

import { cases as acp } from "./cases_acp.ts";
import { cases as acp_client_caps } from "./cases_acp_client_caps.ts";
import { cases as claude_releases } from "./cases_claude_releases.ts";
import { cases as engine_discovery } from "./cases_engine_discovery.ts";
import { cases as engine_launch } from "./cases_engine_launch.ts";
import { cases as lane_review_model } from "./cases_lane_review_model.ts";
import { cases as local_providers } from "./cases_local_providers.ts";
import { cases as local_providers_runtime } from "./cases_local_providers_runtime.ts";
import { cases as market_config } from "./cases_market_config.ts";
import { cases as model_pricing } from "./cases_model_pricing.ts";
import { cases as model_roles } from "./cases_model_roles.ts";
import { cases as omp_bin } from "./cases_omp_bin.ts";
import { cases as result_window } from "./cases_result_window.ts";
import { cases as usage_meter } from "./cases_usage_meter.ts";

const fixture = {
  acp: acp(),
  acp_client_caps: acp_client_caps(),
  claude_releases: claude_releases(),
  engine_discovery: engine_discovery(),
  engine_launch: engine_launch(),
  lane_review_model: lane_review_model(),
  local_providers: local_providers(),
  local_providers_runtime: local_providers_runtime(),
  market_config: market_config(),
  model_pricing: model_pricing(),
  model_roles: model_roles(),
  omp_bin: omp_bin(),
  result_window: result_window(),
  usage_meter: usage_meter(),
};
const out = join(dirname(import.meta.dir), "tests", "fixtures", "differential.json");
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(fixture, null, 1) + "\n");

