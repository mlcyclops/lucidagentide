// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/write_claims.ts and normalizeCheckoutPath (desktop/checkout_owners.ts):
//   bun native/crates/lucid-workspace/diff/cases_write_claims.ts

import { desktop, emit, rec } from "./lib.ts";

const wc = await import(desktop("write_claims"));
const { normalizeCheckoutPath } = await import(desktop("checkout_owners"));

let seed = 1135;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;

const pieces = ["", "/", "//", "\\", "\\\\", "C:", "c:/", "a", "Ab", "..", ".", " ", "é", "Σ", "ß", "İ"];
const paths = ["", "/", "//", "///", "\\\\srv\\share\\", "C:\\", "C:/", "c://x//", "/a/b/", "A//B\\\\C"];
for (let i = 0; i < 200; i++) paths.push(Array.from({ length: next(7) }, () => pick(pieces)).join(""));
const normalize = ["linux", "win32"].flatMap((platform) => paths.map((p) => rec({ p, platform }, normalizeCheckoutPath(p, platform))));

// Zero-wait acquires and turn ends: every verdict is decided at once, so scripts replay exactly.
const sessions = [{ id: "master", name: "Main" }, { id: "lane-a", name: "alpha" }, { id: "lane-b", name: "beta" }];
const files = ["a.ts", "./a.ts", "src/b.ts", "src//b.ts", "src/../a.ts", "/w/repo/a.ts", "/w/repo/", "..", "src\\c.ts", "A.ts", "/"];
const cwds = ["/w/repo", "/w/repo/", "/w", "/"];
const scripts = [];
for (let i = 0; i < 60; i++) {
  const claims = new wc.WriteClaims({ platform: "linux" });
  const ops = [];
  const out = [];
  for (let k = 0; k < 20; k++) {
    if (next(5) === 0) {
      const id = pick(sessions).id;
      claims.endTurn(id);
      ops.push({ end: id });
      out.push(null);
    } else {
      const me = pick(sessions);
      const p = Array.from({ length: 1 + next(3) }, () => pick(files));
      const cwd = pick(cwds);
      ops.push({ me, paths: p, cwd });
      out.push(await claims.acquire(me, p, cwd, { waitMs: 0 }));
    }
  }
  scripts.push(rec(ops, out));
}

const refusals = [];
for (const why of ["busy", "deadlock", "ended"]) {
  for (const waited of [0, 1, 499, 500, 1499, 1500, 20_000, 25_000]) {
    const held = { held: true, on: { id: "lane-a", name: "al\"pha" }, file: "x y.rs", why };
    refusals.push(rec({ on: held.on, file: held.file, why, waited }, wc.writeRefusal(held, waited)));
  }
}

emit("write_claims", { normalize, scripts, refusals });
