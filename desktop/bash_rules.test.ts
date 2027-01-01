// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bashRules, setAside, toolRules, writeBashRulesOverlay } from "./bash_rules.ts";

// omp joins a list that is not empty before the user's, and replaces theirs with an empty one: an empty list is only
// right where there is nothing of theirs to keep.
test("without a rule that denies or asks LUCID's list is empty, so their allow rules are gone", () => {
  expect(bashRules([])).toEqual([]);
  expect(bashRules([null, "allow", [{ match: "touch *", approval: "allow" }, 1, null]])).toEqual([]);
  expect(bashRules([[{ match: "rm *", approval: "deny" }, { match: "x", approval: "prompt" }]]))
    .toEqual([{ match: "rm *", approval: "deny" }, { match: "x", approval: "prompt" }]);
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
    writeFileSync(join(agent, "config.yml"), 'bash:\n  patterns:\n    - { match: "rm *", approval: deny }\n    - { match: "*", approval: allow }\ntools:\n  approval:\n    write: allow\n    mcp__notes_add: Allow\n    bash: deny\n');
    const written = JSON.parse(readFileSync(writeBashRulesOverlay(join(home, "ws")), "utf8"));
    expect(written).toEqual({ bash: { patterns: [{ match: "rm *", approval: "deny" }, { match: "*", approval: "prompt" }] }, tools: { approval: { write: "lucid", mcp__notes_add: "lucid" } } });
    expect(setAside(join(home, "ws"), "bash", "cd x && ls -a")).toStartWith('Your rule that allows "*" does not apply here:');
    expect(setAside(join(home, "ws"), "write", null)).toStartWith("Your setting that allows write does not apply here:");
    expect(setAside(join(home, "ws"), "edit", null)).toBeNull();
  } finally {
    for (const [k, v] of saved) if (v === undefined) delete process.env[k]; else process.env[k] = v;
    rmSync(home, { recursive: true, force: true });
  }
});

// No rule for every command is added: with an allow rule of theirs, a sub-agent keeps its shell.
test("with one, every denial comes first and every other rule asks", () => {
  expect(bashRules([[{ match: "git push*", approval: " Deny " }, { match: "touch *", approval: "allow" }], [{ match: "curl *", approval: "deny" }]]))
    .toEqual([{ match: "git push*", approval: " Deny " }, { match: "curl *", approval: "deny" }, { match: "touch *", approval: "prompt" }]);
  expect(bashRules([[{ paths: ["/a"], patterns: [{ match: "x", approval: "ALLOW" }, { match: "y", approval: "deny" }] }]]))
    .toEqual([{ paths: ["/a"], patterns: [{ match: "y", approval: "deny" }] }, { paths: ["/a"], patterns: [{ match: "x", approval: "prompt" }] }]);
});

// What denies or asks is left to omp, which has it from their own files.
test("a tool counts as allowed when the later file says so", () => {
  expect(toolRules([{ write: "allow", edit: "allow" }, { write: "deny", edit: "prompt", lsp: " Allow" }, null])).toEqual({ lsp: "lucid" });
});
