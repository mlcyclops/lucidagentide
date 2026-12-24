// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The time limit of a program that writes files of a group (owned_program.ts), with a helper that outlives it. That it ends
// with its engine is in engine_owners.test.ts.

import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { _resetOwnersForTest, parseTable, readOwnerTable, takeOwners } from "./engine_owners.ts";
import { programsRunning, runProgram } from "./owned_program.ts";

const dir = mkdtempSync(join(tmpdir(), "lucid-owned-program-"));
afterAll(() => { _resetOwnersForTest(); rmSync(dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }); });

test("the time limit of a program ends its helpers too", async () => {
  const table = readOwnerTable(join(import.meta.dir, ".."));
  takeOwners(Object.fromEntries(parseTable(table).table!.groups.map((g) => [g.name, "typescript"])), table);
  const file = join(dir, "written");
  // It holds the program's output open and writes for ten seconds, which is longer than the test waits.
  const helper = `const end = Date.now() + 10_000; const t = setInterval(() => { require("node:fs").appendFileSync(${JSON.stringify(file)}, "x"); if (Date.now() > end) clearInterval(t); }, 20);`;
  const program = `Bun.spawn([process.execPath, "-e", ${JSON.stringify(helper)}], { stdout: "inherit", stderr: "inherit" }); setInterval(() => {}, 1000);`;
  const began = performance.now();
  const { code } = await runProgram([process.execPath, "-e", program], { timeoutMs: 1_500 });
  expect(performance.now() - began).toBeLessThan(8_000);
  expect(code).not.toBe(0);
  expect(programsRunning()).toBe(0);
  expect(existsSync(file)).toBe(true); // the helper had begun
  await Bun.sleep(300);
  const { size } = statSync(file);
  await Bun.sleep(300);
  expect(statSync(file).size).toBe(size);
}, 30_000);
