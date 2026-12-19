// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/knowledge/spec_pin.test.ts - P-KSYNC.L6 (#360): the spec drift pin, mirroring the Hub's
// vendored-digest test (LUCIDMeetingHub tests/test_spec_pin.py). This repo hosts the Knowledge Envelope
// spec and the Hub vendors these exact bytes. Editing either file without deliberately bumping the pin
// below (and re-vendoring on the Hub side) must fail here, never drift silently: a drifted envelope does
// not crash, it makes the other device skip our items.

import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const SPECS = join(import.meta.dir, "..", "..", "docs", "specs");
const PINS: Record<string, string> = {
  // Revision 1.1 (additive: the per-device journal hash chain and reader bounds, spec section 9),
  // the bytes LUCIDMeetingHub pins in tests/test_spec_pin.py.
  "knowledge-envelope-v1.md": "074cd5a6ae05031f2662666bb0c8e964a28ed6e3629b570ef9a8b56ece46b2d5",
  "knowledge-envelope-v1.vectors.json": "1c5625073104ad58d30d0ad77e360159f72643a8f06b99db1bbbc161e2350faa",
};

for (const [file, pin] of Object.entries(PINS)) {
  test(`${file} matches its pinned sha256`, () => {
    const actual = createHash("sha256").update(readFileSync(join(SPECS, file))).digest("hex");
    if (actual !== pin) {
      throw new Error(
        `docs/specs/${file} drifted: pinned ${pin}, actual ${actual}. A spec edit is a coordinated change: ` +
          `bump this pin deliberately, re-run envelope.test.ts, and re-vendor the bytes in LUCIDMeetingHub.`,
      );
    }
  });
}

test("the spec names the vectors digest it ships with", () => {
  expect(readFileSync(join(SPECS, "knowledge-envelope-v1.md"), "utf8")).toContain(PINS["knowledge-envelope-v1.vectors.json"]!);
});
