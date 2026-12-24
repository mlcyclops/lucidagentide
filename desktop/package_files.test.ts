// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// A package that ships the engine as source (macOS) has every file the engine imports. The imports are followed from
// dev.ts, also those that load only when they are needed, and each file is held against the list in package.json.
// packaged_boot.test.ts starts the engine from such a tree, which does not reach every import.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { dirname, extname, join, relative } from "node:path";

const REPO = join(import.meta.dir, "..");
const pkg = JSON.parse(readFileSync(join(import.meta.dir, "package.json"), "utf8")) as { build: { extraResources: { to: string; filter: string[] }[] } };
const FILTER = pkg.build.extraResources.find((r) => r.to === "repo")!.filter;

/** The last pattern that fits decides, as in electron-builder. */
function shipped(file: string, filter: readonly string[]): boolean {
  let yes = false;
  for (const pattern of filter) {
    const not = pattern.startsWith("!");
    if (new Bun.Glob(not ? pattern.slice(1) : pattern).match(file)) yes = !not;
  }
  return yes;
}

/** Every file of the repository that `entry` imports, itself included. */
function imported(entry: string): string[] {
  const seen = new Set([entry]);
  for (const file of seen) {
    const loader = ({ ".ts": "ts", ".tsx": "tsx", ".js": "js", ".mjs": "js" } as const)[extname(file)];
    if (!loader) continue;
    for (const { path } of new Bun.Transpiler({ loader }).scanImports(readFileSync(file, "utf8"))) if (path.startsWith(".")) seen.add(Bun.resolveSync(path, dirname(file)));
  }
  return [...seen].map((f) => relative(REPO, f).replaceAll("\\", "/"));
}

test("a package has every file that the engine imports", () => {
  const files = imported(join(import.meta.dir, "dev.ts"));
  expect(files).toContain("desktop/common_lock.ts"); // imported only when it is needed
  expect(files.length).toBeGreaterThan(300);
  expect(files.filter((f) => !shipped(f, FILTER))).toEqual([]);
  // The table is read and not imported.
  expect(shipped("docs/parity/engine-owners.json", FILTER)).toBe(true);
  // An exclusion of one of them is seen, wherever it stands in the list.
  expect(files.filter((f) => !shipped(f, [...FILTER, "!desktop/**/common_lock*"]))).toEqual(["desktop/common_lock.ts"]);
});
