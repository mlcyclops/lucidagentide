// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Muted text tokens (--txt-3, --txt-4) must reach WCAG AA 4.5:1 against every
// surface token text sits on, in every theme, and keep the txt > txt-2 > txt-3 > txt-4
// hierarchy (#775).
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const css = readFileSync(join(import.meta.dir, "styles.css"), "utf8");
const SURFACES = ["--bg-0", "--bg-1", "--bg-2", "--bg-3", "--bg-4", "--bg-elev"];

function lum(hex: string): number {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const [r, g, b] = c.map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function ratio(a: string, b: string): number {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

const themes: [string, Record<string, string>][] = [];
for (const m of css.matchAll(/:root(?:, :root)?\[data-theme="([\w-]+)"\]\s*\{([^}]*)\}/g)) {
  const vars: Record<string, string> = {};
  for (const v of m[2].matchAll(/(--[\w-]+)\s*:\s*(#[0-9a-fA-F]{6})\b/g)) vars[v[1]] = v[2];
  themes.push([m[1], vars]);
}

describe("muted text token contrast", () => {
  test("parses every theme", () => expect(themes.length).toBeGreaterThanOrEqual(23));
  for (const [name, v] of themes) {
    test(name, () => {
      for (const s of SURFACES) {
        for (const t of ["--txt-3", "--txt-4"]) {
          expect({ name, t, s, r: +ratio(v[t], v[s]).toFixed(2) >= 4.5 }).toEqual({ name, t, s, r: true });
        }
      }
      const worst = (t: string) => Math.min(...SURFACES.map((s) => ratio(v[t], v[s])));
      expect(worst("--txt")).toBeGreaterThan(worst("--txt-2"));
      expect(worst("--txt-2")).toBeGreaterThan(worst("--txt-3"));
      expect(worst("--txt-3")).toBeGreaterThan(worst("--txt-4"));
    });
  }
});
