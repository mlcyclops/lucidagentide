// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Regenerates tests/fixtures/differential.json from the TS modules.
// Shape: { "<module>": { "<fn>": [ { "input": ..., "output": ... } ] } }
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import files from "./files.ts";
import account_policy from "./cases_account_policy.ts";
import creator_registry from "./cases_creator_registry.ts";
import egress_policy from "./cases_egress_policy.ts";
import exec_policy from "./cases_exec_policy.ts";
import gate_audit from "./cases_gate_audit.ts";
import incident_report from "./cases_incident_report.ts";
import judgment_policy from "./cases_judgment_policy.ts";
import lockdown_route from "./cases_lockdown_route.ts";
import managed_config from "./cases_managed_config.ts";
import network_whitelist from "./cases_network_whitelist.ts";
import sandbox_control from "./cases_sandbox_control.ts";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "..", "tests", "fixtures", "differential.json");
const all = {
  account_policy: account_policy(),
  egress_policy: egress_policy(),
  exec_policy: exec_policy(),
  gate_audit: gate_audit(),
  incident_report: incident_report(),
  judgment_policy: judgment_policy(),
  lockdown_route: lockdown_route(),
  managed_config: managed_config(),
  network_whitelist: network_whitelist(),
  sandbox_control: sandbox_control(),
};
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(all, null, 1) + "\n");
writeFileSync(join(here, "..", "tests", "fixtures", "files.json"), JSON.stringify(files(), null, 1) + "\n");
writeFileSync(join(here, "..", "tests", "fixtures", "creator_registry.json"), JSON.stringify(creator_registry(), null, 1) + "\n");
