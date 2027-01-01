// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { withWriteLock } from "./write_lock.ts";

test("the lock of a place is the one the Rust engine takes, however the place is written", () => {
  const base = realpathSync.native(mkdtempSync(join(tmpdir(), "lucid-write-lock-")));
  try {
    mkdirSync(join(base, "real"));
    symlinkSync(join(base, "real"), join(base, "link"), "junction");
    const file = (place: string): string => join(base, ".omp", "locks", `skills-write-${createHash("sha256").update(place).digest("hex").slice(0, 16)}.lock`);
    expect(withWriteLock(join(base, "link", "not", "yet"), () => 7, base)).toBe(7);
    expect(existsSync(file(join(base, "real", "not", "yet")))).toBe(true);
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
});
