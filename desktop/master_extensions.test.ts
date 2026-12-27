// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1: the engine env list an attached `lucid tui` gets matches the variables dev.ts sets for the master child.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { MASTER_ENGINE_ENV } from "./master_extensions.ts";

test("MASTER_ENGINE_ENV is exactly the LUCID_* variables dev.ts sets for the master child", () => {
  const dev = readFileSync(join(import.meta.dir, "dev.ts"), "utf8");
  const set = new Set([...dev.matchAll(/process\.env\.(LUCID_[A-Z0-9_]+) = /g)].map((m) => m[1]!));
  set.delete("LUCID_ENGINE_NONCE"); // the engine's own handshake nonce, not a child's
  expect([...MASTER_ENGINE_ENV].sort()).toEqual([...set].sort());
});
