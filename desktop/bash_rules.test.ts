// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Settings } from "@oh-my-pi/pi-coding-agent/config/settings";
import { cfgToolsApproval } from "@oh-my-pi/pi-coding-agent/tools/settings";
import { denials, DESKTOP_TOOLS, refusal, setAside, theirRules, toolRules, writeBashRulesOverlay } from "./bash_rules.ts";

// A denial is the gate's to hold; omp's list is empty, so that no rule of theirs answers for LUCID.
test("only the denials of the lists count, each with the folders it is for", () => {
  expect(denials([null, "allow", [{ match: "touch *", approval: "allow" }, 1, null]])).toEqual([]);
  expect(denials([[{ match: "git push*", approval: " Deny " }, { match: "x", approval: "prompt" }], [{ paths: ["/a"], patterns: [{ match: "y", approval: "deny" }, { match: "z", approval: "ALLOW" }] }]]))
    .toEqual([{ match: "git push*", approval: " Deny " }, { paths: ["/a"], patterns: [{ match: "y", approval: "deny" }] }]);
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
    expect(written).toEqual({ bash: { patterns: [] }, tools: { approval: { write: "lucid", mcp__notes_add: "lucid" } } });
    expect(setAside(join(home, "ws"), "bash", "cd x && ls -a")).toStartWith('Your rule that allows "*" does not apply here:');
    expect(setAside(join(home, "ws"), "write", null)).toStartWith("Your setting that allows write does not apply here:");
    expect(setAside(join(home, "ws"), "edit", null)).toBeNull();
  } finally {
    for (const [k, v] of saved) if (v === undefined) delete process.env[k]; else process.env[k] = v;
    rmSync(home, { recursive: true, force: true });
  }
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

// An allow beside a denial costs nobody a command: the gate refuses what is denied, and the rest is asked about.
test("a denial holds for every agent, and an allowed command stays a sub-agent's to ask for", () => withRules({
  "user/config.yml": JSON.stringify({ bash: { patterns: [{ match: "shutdown *", approval: "deny" }, { match: "touch *", approval: "allow" }] }, tools: { approval: { bash: "prompt", eval: "deny" } } }),
  "project/config.yml": JSON.stringify({ bash: { patterns: [{ match: "git push *", approval: "prompt" }, { match: "git push --force*", approval: "deny" }] }, tools: { approval: { write: "prompt" } } }),
}, async (ws) => {
  for (const sub of [true, false]) {
    for (const command of ["shutdown -h now", "ls && shutdown -h now", "git push --force origin main"]) expect(await refusal(ws, "bash", { command }, sub)).toContain("denies this command");
    for (const command of ["touch x", "ls", "git push origin main"]) expect(await refusal(ws, "bash", { command }, sub)).toBeNull();
    expect(await refusal(ws, "eval", { code: "1" }, sub)).toBe("your setting denies eval");
    expect(await refusal(ws, "edit", {}, sub)).toBeNull();
  }
  expect(await refusal(ws, "write", { path: "a" }, true)).toStartWith("the project's setting asks before write");
  expect(await refusal(ws, "write", { path: "a" }, false)).toBeNull();
  // What omp's BashTool cannot say is not allowed by that.
  const broken = () => Promise.reject(new Error("no omp here"));
  expect(await refusal(ws, "bash", { command: "ls" }, false, broken)).toContain("could not be checked against that (no omp here)");
}));

// omp reads these rules when it starts. The gate reads them at every call, so it keeps what was denied.
test("a denial holds when its file is gone, until omp ends", async () => {
  const file = { "project/config.yml": JSON.stringify({ bash: { patterns: [{ match: "touch */no*", approval: "deny" }] }, tools: { approval: { eval: "deny" } } }) };
  const gone = (ws: string) => rmSync(join(ws, ".omp", "config.yml"));
  const stashed = (ws: string) => {
    for (const args of [["init", "-q"], ["stash", "-q", "-u"]]) expect(Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd: ws }).exitCode).toBe(0);
    expect(existsSync(join(ws, ".omp", "config.yml"))).toBe(false);
  };
  for (const remove of [gone, stashed]) await withRules(file, async (ws) => {
    if (remove === stashed) {
      // A stash needs a commit to stash onto.
      writeFileSync(join(ws, "a"), "");
      for (const args of [["init", "-q"], ["add", "a"], ["commit", "-qm", "a"]]) expect(Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd: ws }).exitCode).toBe(0);
    }
    // The very first call of the session is the one that takes the file away.
    expect(await refusal(ws, "bash", { command: "rm .omp/config.yml" }, false)).toBeNull();
    remove(ws);
    // A sub-agent's gate may be a module of its own.
    const again = ((await import(`./bash_rules.ts?again=${remove.name}`)) as typeof import("./bash_rules.ts")).refusal; // a second load is the point
    for (const ask of [refusal, again]) for (const sub of [false, true]) {
      expect(await ask(ws, "bash", { command: "touch ./no" }, sub)).toContain("denies this command");
      expect(await ask(ws, "eval", { code: "1" }, sub)).toBe("the project's setting denies eval");
      expect(await ask(ws, "bash", { command: "touch yes" }, sub)).toBeNull();
    }
    // A new rule counts at once.
    mkdirSync(join(ws, ".omp"), { recursive: true });
    writeFileSync(join(ws, ".omp", "settings.json"), JSON.stringify({ bash: { patterns: [{ match: "curl *", approval: "deny" }] } }));
    expect(await refusal(ws, "bash", { command: "curl x" }, false)).toContain("denies this command");
  });
});

test("the tools LUCID's desktop file answers are the ones it names", async () => {
  const file = Bun.YAML.parse(await Bun.file(join(import.meta.dir, "..", "harness", "omp", "acp_desktop.yml")).text()) as { tools: { approval: Record<string, string> } };
  expect([...DESKTOP_TOOLS].sort()).toEqual(Object.keys(file.tools.approval).sort());
});

// omp puts these under LUCID's `--config` file: a denial there that the list did not repeat would be gone.
test("the files of PI_CONFIG_FILES count, named in the user's own env file too", () => withRules({
  "user/.env": "PI_CONFIG_FILES=~/extra.yml\n",
}, (ws) => {
  writeFileSync(join(ws, "..", "extra.yml"), JSON.stringify({ bash: { patterns: [{ match: "extra *", approval: "deny" }] }, tools: { approval: { eval: "allow" } } }));
  const theirs = theirRules(ws);
  expect(denials(theirs.map((t) => t.patterns))).toEqual([{ match: "extra *", approval: "deny" }]);
  expect(toolRules(theirs.map((t) => t.approval))).toEqual({ eval: "lucid" });
}));
