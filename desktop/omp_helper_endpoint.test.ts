// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The Rust app asks omp's helper to stop what its agents leave (native/crates/lucid-base/src/omp_helper.rs), so it has
// to find the helper where omp puts it. Its test and this one read the same examples; a new omp that names its endpoint
// another way fails here.

import { ipcEndpoint } from "@oh-my-pi/pi-natives";
import { expect, test } from "bun:test";
import cases from "../native/crates/lucid-base/tests/fixtures/omp_endpoint.json";

test("omp's helper listens where the Rust app looks for it", () => {
  const mine = process.platform === "win32" ? cases.win32 : cases.unix;
  for (const c of mine) expect(ipcEndpoint(c.folder, "daemon")).toBe(c.endpoint.replace("<user>", String(process.geteuid?.())));
});
