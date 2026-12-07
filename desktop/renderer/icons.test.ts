// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/icons.test.ts - #798: an unknown icon name silently renders the info glyph, so
// "Browse Role KG Packs" (icon "package") looked like "Help: open the documentation". Every literal
// icon("name") call in the renderer must name a real glyph.
import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { icon, iconBody } from "./icons";

describe("icons", () => {
  test("every literal icon(\"name\") in the renderer names a real glyph", () => {
    const info = iconBody("info");
    const missing: string[] = [];
    for (const f of readdirSync(import.meta.dir)) {
      if (!f.endsWith(".ts") || f.endsWith(".test.ts") || f === "icons.ts") continue;
      for (const m of readFileSync(join(import.meta.dir, f), "utf8").matchAll(/(?:\bicon\(|\bicon:\s*|data-tip-icon=)"([A-Za-z]+)"/g)) {
        if (m[1] !== "info" && iconBody(m[1]!) === info) missing.push(`${f}: ${m[1]}`);
      }
    }
    expect(missing).toEqual([]);
  });

  test("Role KG Packs, Memory and Connect a provider do not share the info glyph", () => {
    for (const n of ["package", "layers", "plug"]) expect(icon(n)).not.toBe(icon("info"));
  });
});
