// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bashRules, writeBashRulesOverlay } from "./bash_rules.ts";

test("without a rule that allows a command LUCID adds none", () => {
  expect(bashRules([])).toEqual([]);
  expect(bashRules([null, "allow", [{ match: "rm *", approval: "deny" }, { match: "x", approval: "prompt" }, 1, null]])).toEqual([]);
});

test("the rules of the profile omp runs with count", () => {
  const keys = ["HOME", "USERPROFILE", "OMP_PROFILE", "PI_PROFILE", "PI_CONFIG_DIR", "OMP_CONFIG_DIR", "PI_CODING_AGENT_DIR", "OMP_CODING_AGENT_DIR", "LUCID_GUI_SETTINGS_FILE"];
  const saved = keys.map((k) => [k, process.env[k]] as const);
  const home = mkdtempSync(join(tmpdir(), "lucid-rules-"));
  try {
    for (const k of keys) delete process.env[k];
    Object.assign(process.env, { HOME: home, USERPROFILE: home, OMP_PROFILE: "work", LUCID_GUI_SETTINGS_FILE: join(home, "gui.json") });
    const agent = join(home, ".omp", "profiles", "work", "agent");
    mkdirSync(agent, { recursive: true });
    writeFileSync(join(agent, "config.yml"), 'bash:\n  patterns:\n    - { match: "*", approval: allow }\n');
    const written = JSON.parse(readFileSync(writeBashRulesOverlay(join(home, "ws")), "utf8"));
    expect(written.bash.patterns).toEqual([{ match: "*", approval: "prompt" }]);
  } finally {
    for (const [k, v] of saved) if (v === undefined) delete process.env[k]; else process.env[k] = v;
    rmSync(home, { recursive: true, force: true });
  }
});

test("with one, what the user and the project deny stays and the rest asks", () => {
  const ask = { match: "*", approval: "prompt" };
  expect(bashRules([[{ match: "git push*", approval: " Deny " }, { match: "*", approval: "allow" }], [{ match: "curl *", approval: "deny" }]]))
    .toEqual([{ match: "git push*", approval: " Deny " }, { match: "curl *", approval: "deny" }, ask]);
  expect(bashRules([[{ paths: ["/a"], patterns: [{ match: "x", approval: "ALLOW" }, { match: "y", approval: "deny" }] }]]))
    .toEqual([{ paths: ["/a"], patterns: [{ match: "y", approval: "deny" }] }, ask]);
});
