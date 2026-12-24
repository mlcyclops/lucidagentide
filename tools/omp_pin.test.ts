// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { lockedPackage, OMP, pinRefusal, sameBytes } from "./omp_pin.ts";

const read = (...p: string[]) => readFileSync(join(import.meta.dir, "..", ...p), "utf8");
const A = { version: "19.6.0", integrity: "sha512-AAAA==" };

test("the lock file gives one version with its hash, and an alias of another package is not it", () => {
  const lock = `    "@oh-my-pi/pi-tui-classic": ["@oh-my-pi/pi-tui@18.21.0", "", {}, "sha512-old=="],\n    "@oh-my-pi/pi-tui": ["@oh-my-pi/pi-tui@19.6.0", "", { "dependencies": {} }, "sha512-new=="],\n`;
  expect(lockedPackage(lock, "@oh-my-pi/pi-tui")).toEqual({ version: "19.6.0", integrity: "sha512-new==" });
  expect(() => lockedPackage(lock, OMP)).toThrow("no version with a hash");
});

test("only the pinned version that the probe passed goes into a package", () => {
  const passed = JSON.stringify(A);
  expect(pinRefusal(A, "19.6.0", passed)).toBeNull();
  expect(pinRefusal(A, "^19.6.0", passed)).toContain("one exact version");
  expect(pinRefusal(A, undefined, passed)).toContain("one exact version");
  for (const other of ["", "{", "null", "{}", JSON.stringify({ ...A, version: "19.5.0" }), JSON.stringify({ ...A, integrity: "sha512-BBBB==" })]) {
    expect(pinRefusal(A, "19.6.0", other)).toContain("has not passed");
  }
});

test("a changed byte is not the locked package", () => {
  const bytes = new TextEncoder().encode("omp");
  const integrity = `sha512-${new Bun.CryptoHasher("sha512").update(bytes).digest("base64")}`;
  expect(sameBytes(bytes, integrity)).toBe(true);
  expect(sameBytes(new TextEncoder().encode("omP"), integrity)).toBe(false);
});

test("the omp this repository pins has passed the gate probe", () => {
  const wanted = JSON.parse(read("package.json")).dependencies[OMP];
  expect(pinRefusal(lockedPackage(read("bun.lock"), OMP), wanted, read("harness", "omp", "gate_probe", "passed.json"))).toBeNull();
});
