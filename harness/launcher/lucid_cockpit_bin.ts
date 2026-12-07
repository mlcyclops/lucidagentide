#!/usr/bin/env bun
// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/lucid_cockpit_bin.ts - the `lucid-cockpit` bin entry (package.json "bin"), a thin
// forwarder equivalent to running `lucid cockpit <argv...>`: the `sub === "cockpit"` branch in
// lucid_acp.ts (which lazy-imports runCockpitCli so pi-tui and the discovery client stay out of
// the OTHER subcommands' startup paths; this bin runs nothing but Cockpit, so a static import
// has no path to keep it out of). runCockpitCli takes env only today, so bare-launch parity is
// the contract: argv is not interpreted here, exactly as `lucid cockpit` ignores its rest in
// lucid_acp.ts.

import { runCockpitCli } from "./cockpit_tui.ts";

if (import.meta.main) {
  runCockpitCli(process.env)
    .then((code) => process.exit(code))
    .catch((e) => { process.stderr.write(`[lucid cockpit] fatal: ${String(e)}\n`); process.exit(1); });
}
