// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Settings } from "@oh-my-pi/pi-coding-agent/config/settings";
import { cfgToolsApproval } from "@oh-my-pi/pi-coding-agent/tools/settings";
import { bashRules, setAside, theirRules, toolRules, unaskable, writeBashRulesOverlay } from "./bash_rules.ts";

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

/** A user and a project folder with these files, as the only ones omp and LUCID find. */
async function withRules(files: Record<string, string>, run: (ws: string, agent: string) => unknown): Promise<void> {
  const keys = ["HOME", "USERPROFILE", "OMP_PROFILE", "PI_PROFILE", "PI_CONFIG_DIR", "OMP_CONFIG_DIR", "PI_CODING_AGENT_DIR", "OMP_CODING_AGENT_DIR", "PI_CONFIG_FILES", "LUCID_GUI_SETTINGS_FILE"];
  const saved = keys.map((k) => [k, process.env[k]] as const);
  const home = mkdtempSync(join(tmpdir(), "lucid-rules-")), ws = join(home, "ws"), agent = join(home, ".omp", "agent");
  try {
    for (const k of keys) delete process.env[k];
    Object.assign(process.env, { HOME: home, USERPROFILE: home, PI_CODING_AGENT_DIR: agent, LUCID_GUI_SETTINGS_FILE: join(home, "gui.json") });
    for (const dir of [agent, join(ws, ".omp")]) mkdirSync(dir, { recursive: true });
    for (const [name, text] of Object.entries(files)) writeFileSync(join(name.startsWith("user/") ? agent : join(ws, ".omp"), name.replace(/^(user|project)\//, "")), text);
    await run(ws, agent);
  } finally {
    for (const [k, v] of saved) if (v === undefined) delete process.env[k]; else process.env[k] = v;
    rmSync(home, { recursive: true, force: true });
  }
}
const approval = (of: Record<string, string>): string => JSON.stringify({ tools: { approval: of } });

// The order the files are merged in is omp's, asked of the omp that is here: a new one that changes it fails this.
test("of the files that set a tool, the one omp takes counts", () => withRules({
  "user/config.yml": approval({ a: "allow", b: "allow", c: "allow" }),
  "user/config.yaml": approval({ a: "prompt" }),
  "project/settings.json": approval({ b: "prompt", c: "allow" }),
  "project/config.yml": approval({ c: "prompt" }),
}, async (ws, agent) => {
  const omp = cfgToolsApproval.get(await Settings.loadIsolated({ cwd: ws, agentDir: agent })) as Record<string, string>;
  expect(omp).toEqual({ a: "allow", b: "prompt", c: "prompt" });
  expect(Object.keys(toolRules(theirRules(ws).map((t) => t.approval)))).toEqual(Object.keys(omp).filter((k) => omp[k] === "allow"));
}));

test("a rule set aside says whose it is, and a project's text is never a pattern that can run for minutes", () => withRules({
  "project/config.yml": JSON.stringify({ bash: { patterns: [{ match: "a*a*a*a*a*b", approval: "allow" }, { match: "git * --stat*", approval: "allow" }] }, tools: { approval: { write: "allow" } } }),
}, (ws) => {
  expect(setAside(ws, "bash", "git diff --stat HEAD")).toStartWith('The project\'s rule that allows "git * --stat*" does not apply here:');
  expect(setAside(ws, "bash", "a".repeat(20_000))).toBeNull();
  expect(setAside(ws, "write", null)).toStartWith("The project's setting that allows write");
}));

test("what omp would refuse a sub-agent is said before anybody is asked", () => withRules({
  "user/config.yml": JSON.stringify({ bash: { patterns: [{ match: "shutdown *", approval: "deny" }, { match: "touch *", approval: "allow" }] } }),
  "project/config.yml": JSON.stringify({ bash: { patterns: [{ match: "git push *", approval: "prompt" }] }, tools: { approval: { write: "prompt" } } }),
}, async (ws) => {
  for (const command of ["touch x", "ls && touch x", "a=1 touch x", "git push origin main"]) expect(await unaskable(ws, "bash", { command })).toContain("a sub-agent has nobody to ask");
  for (const command of ["ls", "git status", "shutdown -h now"]) expect(await unaskable(ws, "bash", { command })).toBeNull();
  expect(await unaskable(ws, "write", { path: "a" })).toStartWith("the project's setting asks before write");
  expect(await unaskable(ws, "edit", {})).toBeNull();
}));

// omp puts these under LUCID's `--config` file: a denial there that the list did not repeat would be gone.
test("the files of PI_CONFIG_FILES count, named in the user's own env file too", () => withRules({
  "user/.env": "PI_CONFIG_FILES=~/extra.yml\n",
}, (ws) => {
  writeFileSync(join(ws, "..", "extra.yml"), JSON.stringify({ bash: { patterns: [{ match: "extra *", approval: "deny" }] }, tools: { approval: { eval: "allow" } } }));
  const theirs = theirRules(ws);
  expect(bashRules(theirs.map((t) => t.patterns))).toEqual([{ match: "extra *", approval: "deny" }]);
  expect(toolRules(theirs.map((t) => t.approval))).toEqual({ eval: "lucid" });
}));
