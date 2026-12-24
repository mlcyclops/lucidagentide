// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/omp_pin.ts - the one omp a package of the Rust app holds.
//
//   bun tools/omp_pin.ts <os-arch> <folder>
//
// The version is the one bun.lock names, and only one the gate probe has passed (harness/omp/gate_probe/passed.json,
// written by `bun run harness/omp/gate_probe/run.ts --record`). The bytes come from the registry, are checked against
// the lock file's hash and are unpacked into <folder>/<package name>. Anything else ends with exit code 1.

import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const OMP = "@oh-my-pi/pi-coding-agent";
const REPO = join(import.meta.dir, "..");
const PASSED = join(REPO, "harness", "omp", "gate_probe", "passed.json");

export interface Locked { version: string; integrity: string }

/** What the lock file says about `name`: one exact version and its hash. */
export function lockedPackage(lock: string, name: string): Locked {
  const line = lock.split("\n").find((l) => l.trimStart().startsWith(`"${name}": ["${name}@`));
  const version = line?.match(/": \["[^"]*@(\d+\.\d+\.\d+[^"]*)"/)?.[1];
  const integrity = line?.match(/"(sha512-[A-Za-z0-9+/]+=*)"\],?\s*$/)?.[1];
  if (!version || !integrity) throw new Error(`bun.lock has no version with a hash for ${name}`);
  return { version, integrity };
}

/** Why this omp may not be packaged, or null. */
export function pinRefusal(locked: Locked, wanted: string | undefined, passed: string): string | null {
  if (wanted !== locked.version) return `package.json asks for omp ${wanted}, bun.lock holds ${locked.version}: name one exact version and run bun install`;
  let record: Partial<Locked> | null;
  try { record = JSON.parse(passed); } catch { record = null; }
  if (record?.version === locked.version && record.integrity === locked.integrity) return null;
  return `the gate probe has not passed with omp ${locked.version} (its last pass: ${record?.version ?? "none"}). Run: bun run harness/omp/gate_probe/run.ts --record`;
}

/** Whether `bytes` are the ones `integrity` (`sha512-<base64>`) names. */
export function sameBytes(bytes: Uint8Array, integrity: string): boolean {
  return `sha512-${createHash("sha512").update(bytes).digest("base64")}` === integrity;
}

const lockText = (): string => readFileSync(join(REPO, "bun.lock"), "utf8");

/** Called by the gate probe after every case of its own list passed with the pinned omp. */
export function recordPass(version: string): void {
  const locked = lockedPackage(lockText(), OMP);
  if (version !== locked.version) throw new Error(`the probe ran omp ${version}, bun.lock holds ${locked.version}: only the pinned version is recorded`);
  writeFileSync(PASSED, `${JSON.stringify(locked, null, 2)}\n`);
}

async function unpack(name: string, into: string): Promise<void> {
  const { version, integrity } = lockedPackage(lockText(), name);
  const url = `https://registry.npmjs.org/${name}/-/${name.split("/").pop()}-${version}.tgz`;
  const reply = await fetch(url);
  if (!reply.ok) throw new Error(`${url}: HTTP ${reply.status}`);
  const bytes = new Uint8Array(await reply.arrayBuffer());
  if (!sameBytes(bytes, integrity)) throw new Error(`${name}@${version}: the download is not what bun.lock names`);
  for (const [path, file] of await new Bun.Archive(bytes).files()) await Bun.write(join(into, name, path.replace(/^[^/]+\//, "")), file);
  console.log(`${name}@${version}: hash as in bun.lock`);
}

if (import.meta.main) {
  const [platform, into] = process.argv.slice(2);
  if (!platform || !into) { console.error("usage: bun tools/omp_pin.ts <os-arch> <folder>"); process.exit(2); }
  try {
    const pkg: { dependencies: Record<string, string> } = JSON.parse(readFileSync(join(REPO, "package.json"), "utf8"));
    let passed = "";
    try { passed = readFileSync(PASSED, "utf8"); } catch { /* no pass recorded */ }
    const refusal = pinRefusal(lockedPackage(lockText(), OMP), pkg.dependencies[OMP], passed);
    if (refusal) throw new Error(refusal);
    mkdirSync(into, { recursive: true });
    await Promise.all([OMP, `@oh-my-pi/pi-natives-${platform}`].map((name) => unpack(name, into)));
  } catch (e) {
    console.error(`omp_pin: ${e instanceof Error ? e.message : String(e)}`);
    process.exit(1);
  }
}
