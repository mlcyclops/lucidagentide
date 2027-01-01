// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden cases of probeFrom for native/crates/lucid-api/tests/fleet.rs.
// Run from the repo root: bun native/fixtures/lucid-api/fleet/export.ts

import { probeFrom } from "../../../../desktop/renderer/recovery_supervisor.ts";

const healths = [
  { reached: false, data: null },
  { reached: true, data: null },
  { reached: true, data: { master: { dead: true, exhausted: false } } },
  { reached: true, data: { master: { dead: "yes", exhausted: true } } },
  { reached: true, data: { master: null } },
];
const statuses = [
  { reached: false, ok: false, data: null },
  { reached: true, ok: false, data: null },
  { reached: true, ok: true, data: null },
  { reached: true, ok: true, data: { running: true } },
  { reached: true, ok: true, data: { running: false } },
  { reached: true, ok: true, data: { running: "true" } },
  { reached: true, ok: true, data: {} },
  { reached: true, ok: false, data: { running: true } },
];
const cases = healths.flatMap((health) => statuses.map((status) => ({ health, status, expected: probeFrom(health, status) })));
await Bun.write(new URL("probe_from.json", import.meta.url), `${JSON.stringify(cases, null, 1)}\n`);
