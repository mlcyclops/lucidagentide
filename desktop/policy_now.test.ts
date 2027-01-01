// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_now.test.ts - the rules for commands and sites read the organization's policy at every question, so a
// change of the file counts without a restart.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { egressDecision, egressPosture } from "./egress_policy.ts";
import { deniedProgram, execStore } from "./exec_policy.ts";
import { __resetManagedCache, dangerModeAllowed, managedConfig } from "./managed_config.ts";

const KEYS = ["LUCID_MANAGED_CONFIG", "ProgramData", "SystemRoot", "PATH"] as const;
const saved = KEYS.map((k) => [k, process.env[k]] as const);
const dir = mkdtempSync(join(tmpdir(), "lucid-policy-now-"));
const file = join(dir, "policy.json");

beforeAll(() => {
  // No policy of this machine: only the file of the test counts.
  Object.assign(process.env, { LUCID_MANAGED_CONFIG: file, ProgramData: dir, SystemRoot: dir, PATH: dir });
  __resetManagedCache();
});
afterAll(() => {
  for (const [k, v] of saved) if (v === undefined) delete process.env[k]; else process.env[k] = v;
  __resetManagedCache();
  rmSync(dir, { recursive: true, force: true });
});

test("a policy that changes while LUCID runs counts at the next question", () => {
  writeFileSync(file, "{}");
  managedConfig(); // what is read once per process is read now
  expect(execStore().denyPrograms ?? []).toEqual([]);
  writeFileSync(file, JSON.stringify({ security: { exec: { denylist: ["curl"] }, egress: { deniedHosts: ["closed.test"], disableDangerMode: true } } }));
  expect(deniedProgram(execStore(), { key: "curl", tier: "T2", risk: "risky", alwaysPrompt: false, reason: "", programs: ["curl"] })).toBe("curl");
  expect(egressPosture().allowAll).toBe(false);
  expect(egressDecision("https://closed.test/x")).toBe("prompt");
});

// A host the user allowed, so that only the policy of this moment can stop it. The store's path is read from HOME when
// the module loads, so the question is asked in a process of its own.
test.skipIf(process.platform === "win32")("a host the organization blocks while LUCID runs asks at the next question", async () => {
  const home = join(dir, "home");
  mkdirSync(join(home, ".omp"), { recursive: true });
  writeFileSync(join(home, ".omp", "lucid-egress.json"), JSON.stringify({ allowHosts: ["closed.test"] }));
  writeFileSync(file, "{}");
  const source = (name: string): string => JSON.stringify(pathToFileURL(join(import.meta.dir, name)).href);
  const script = `
    const { writeFileSync } = await import("node:fs");
    const { egressDecision } = await import(${source("egress_policy.ts")});
    const { managedConfig } = await import(${source("managed_config.ts")});
    managedConfig();
    const before = egressDecision("https://closed.test/x");
    writeFileSync(process.env.LUCID_MANAGED_CONFIG, JSON.stringify({ security: { egress: { deniedHosts: ["closed.test"] } } }));
    console.log(JSON.stringify([before, egressDecision("https://closed.test/x")]));
  `;
  const child = Bun.spawn([process.execPath, "-e", script], { env: { HOME: home, PATH: dir, LUCID_MANAGED_CONFIG: file }, stdout: "pipe" });
  expect(JSON.parse(await new Response(child.stdout).text())).toEqual(["allow", "prompt"]);
});

test("whether allow-all is permitted is the policy of this moment", () => {
  writeFileSync(file, "{}");
  managedConfig();
  writeFileSync(file, JSON.stringify({ security: { exec: { disableDangerMode: true } } }));
  expect([dangerModeAllowed("exec"), dangerModeAllowed("egress")]).toEqual([false, true]);
});
