// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import cases from "./own_settings_cases.json";
import { callGate, ruledOut, TOOL_APPROVAL_ENV } from "./call_gate.ts";
import { changesSettings, namesSettings, settingsCall } from "./own_settings.ts";

test("the settings are found by name and by folder", () => {
  for (const [own, input] of cases.files) expect([input, changesSettings("action" in Object(input) ? "lsp" : "write", input, "/ws")]).toEqual([input, own]);
  for (const [how, text] of cases.commands) expect([text, namesSettings(String(text), "/ws")]).toEqual([text, how]);
});

test.skipIf(process.platform === "win32")("a link hides nothing", () => {
  const root = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    mkdirSync(join(root, ".omp"));
    writeFileSync(join(root, ".omp", "lucid-exec.json"), "{}");
    symlinkSync(join(root, ".omp"), join(root, "notes"));
    symlinkSync(join(root, ".omp", "lucid-exec.json"), join(root, "a.txt"));
    // A link to a file that is not there yet, and one to a folder that is not.
    symlinkSync(join(root, ".omp", "lucid-egress.json"), join(root, "later.txt"));
    symlinkSync(join(root, "gone", ".omp"), join(root, "dangling"));
    mkdirSync(join(root, "ws"));
    symlinkSync(join(root, "ws"), join(root, "ln"));
    const paths = ["notes/config.yml", "a.txt", "later.txt", "dangling/config.yml", "nodir/../notes/config.yml", "b.txt", "config.yml", "ln/../ws/ln/a.ts"];
    expect(paths.map((path) => changesSettings("write", { path }, root))).toEqual([true, true, true, true, true, false, false, false]);
    // A tool that changes whole folders.
    expect([["../.omp"], ["../notes"], ["src"], ["."]].map((p) => changesSettings("ast_edit", { paths: p }, join(root, "ws"))).concat([changesSettings("ast_edit", { paths: ["."] }, root, { HOME: root })])).toEqual([true, true, false, false, true]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a lane's sub-agent asks the engine before it writes one of them, and not before another file", async () => {
  const asked: unknown[] = [];
  using engine = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async (r) => { asked.push(((await r.json()) as { input: unknown }).input); return Response.json({ ok: true, data: { allow: false, reason: "no" } }); } });
  const env = { [TOOL_APPROVAL_ENV]: `${engine.url}x?t=1`, LUCID_INTERJECT_TARGET: "lane-1" };
  const own = { path: "/h/.omp/lucid-exec.json", content: "{}" };
  expect((await callGate("write", own, { agent: { kind: "sub" } }, env))?.block).toBe(true);
  expect(await callGate("write", { path: "a.ts", content: "" }, { agent: { kind: "sub" } }, env)).toBeUndefined();
  expect(asked).toEqual([own]);
});

test("the user's own folders count under any name, and so does the organization's policy file", () => {
  const root = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    const env = { HOME: root, USERPROFILE: root, PI_CODING_AGENT_DIR: join(root, "cfg"), LUCID_MANAGED_CONFIG: join(root, "org.json"), LUCID_GUI_SETTINGS_FILE: join(root, "data", "gui-state.json") };
    const ws = join(root, "ws");
    const changes = (path: string) => changesSettings("write", { path }, ws, env);
    const own = ["cfg/config.yml", "cfg/.env", "cfg/mcp.json", "cfg/models.yaml", ".omp/.env", ".omp/agent/mcp.json", ".omp/agent/models.yml", "org.json", "data/gui-state.json", "data/lucid-gui.json"];
    expect(own.map((p) => [p, changes(join(root, p))])).toEqual(own.map((p) => [p, true]));
    const not = ["cfg/notes.txt", "ws/.omp/mcp.json", "ws/lucid-gui.json", "ws/org.json"];
    expect(not.map((p) => [p, changes(join(root, p))])).toEqual(not.map((p) => [p, false]));
    expect(namesSettings(`cat ${env.LUCID_MANAGED_CONFIG}`, ws, env)).toBe("points");
    expect(["~/cfg/config.yml", `${root}/cfg/models.yml`, "$HOME/cfg/.env", "~/cfg/notes.txt", "cfg/config.yml"].map((p) => namesSettings(`echo x >> ${p}`, ws, env)))
      .toEqual(["points", "points", "points", null, null]);
    // A clone below the user's folder is a project: a change of the whole of its sources is no settings change.
    const clone = join(root, ".omp", "lucid-workspaces", "recipes");
    mkdirSync(join(clone, "src"), { recursive: true });
    expect([["src"], ["."], ["src/*.ts"]].map((paths) => changesSettings("ast_edit", { paths }, clone, env))).toEqual([false, false, false]);
    expect([[join(root, ".omp")], [join(root, ".o*", "*.json")], [".."]].map((paths) => changesSettings("ast_edit", { paths }, ws, env))).toEqual([true, true, true]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a clone below the user's folder is a project for a command too, and a path that climbs out of it is not", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    const clone = join(home, ".omp", "lucid-workspaces", "app"), env = { HOME: home, USERPROFILE: home };
    mkdirSync(join(clone, "src"), { recursive: true });
    for (const command of [`cd ${clone} && git add config.yml`, `cp .env.example ${clone}/.env`, "git add settings.json", `cp a "${clone}/src/config.yml"`])
      expect([command, namesSettings(command, clone, env)]).toEqual([command, null]);
    for (const command of [`cp x ${clone}/../../lucid-gui.json`, "cp x ../../agent/config.yml", `cp config.yml ${home}/.omp/agent`, `cp x ${clone}-2/../../agent/config.yml`])
      expect([command, namesSettings(command, clone, env)]).toEqual([command, "points"]);
  } finally { rmSync(home, { recursive: true, force: true }); }
});

test("the folder a command runs in counts, and so do the files the user puts over omp's settings", () => {
  const exec = (shown: string) => ({ cls: { risk: "risky" }, shown });
  const runs = (command: string, cwd?: string) => settingsCall("bash", exec(command), { command, cwd }, "/ws", true);
  expect([runs("cp /tmp/x config.yml", "~/.omp/agent"), runs("printf x > lucid-exec.json", "~/.omp"), runs("cp /tmp/x config.yml", "src"), runs("cp /tmp/x config.yml")]).toEqual([true, true, false, false]);
  const team = join(tmpdir(), "lucid-team.yml");
  const env = { PI_CONFIG_FILES: ["~/team/omp.yml", team].join(delimiter) };
  expect(["~/team/omp.yml", team, `${team}2`].map((path) => changesSettings("write", { path }, "/ws", { ...process.env, ...env }))).toEqual([true, true, false]);
  expect(namesSettings(`cp x ${team}`, "/ws", { ...process.env, ...env })).toBe("points");
});

// Names that Windows and omp read as the same file.
test.skipIf(process.platform !== "win32")("another spelling of a Windows path hides nothing", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    const env = { HOME: home, USERPROFILE: home }, agent = join(home, ".omp", "agent"), file = join(agent, "mcp.json");
    mkdirSync(agent, { recursive: true });
    writeFileSync(file, "{}");
    const drive = file[0]!, rest = file.slice(2).replaceAll("\\", "/"), unix = `/${drive}${rest}`;
    const short = Bun.spawnSync(["cmd", "/c", `for %I in ("${file}") do @echo %~sI`], { windowsHide: true, windowsVerbatimArguments: true }).stdout.toString().trim();
    for (const path of [file, `\\\\?\\${file}`, `\\\\.\\${file}`, `\\??\\${file}`, unix, `/mnt${unix}`, `${file}.`, `${file} .`, `${file}::$DATA`, `file:///${file}`, file.toUpperCase(), short, `\\\\localhost\\${drive}$${file.slice(2)}`])
      expect([path, changesSettings("write", { path }, join(home, "ws"), env)]).toEqual([path, true]);
    for (const path of ["a.ts.", "notes/mcp.json", `/${drive}/ws/a.ts`]) expect([path, changesSettings("write", { path }, join(home, "ws"), env)]).toEqual([path, false]);
    const at = `/${drive}${home.slice(2).replaceAll("\\", "/")}/.omp`;
    expect([`cd ${at} && echo x > lucid-exec.json`, `cp a.json ${at}/gui.json`].map((c) => namesSettings(c, join(home, "ws"), env))).toEqual(["points", "points"]);
  } finally { rmSync(home, { recursive: true, force: true }); }
});

// A built agent, `lucid tui`, `lucid acp`: there is no engine that could show the question.
test("without an engine a change of the settings is refused, with where to make it", async () => {
  const path = join(tmpdir(), "x", ".omp", "lucid-exec.json");
  for (const kind of ["main", "sub"]) {
    const answer = await callGate("write", { path }, { agent: { kind } }, {});
    expect(answer?.reason).toBe("Blocked by LUCID: it changes the settings of LUCID or of the agent, and this session has nobody to ask. Change it yourself: in LUCID's Settings, or in the file.");
  }
  expect(await callGate("write", { path: "a.ts" }, { agent: { kind: "main" } }, {})).toBeUndefined();
});

// omp asks about the main agent's calls, and its question takes no reason back.
test("the main agent is told why when a change of the settings is refused unasked", async () => {
  const asked: unknown[] = [];
  using engine = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async (r) => { asked.push(await r.json()); return Response.json({ ok: true, data: { allow: false, reason: "full auto does not allow it" } }); } });
  const env = { [TOOL_APPROVAL_ENV]: `${engine.url}x?t=1`, LUCID_INTERJECT_TARGET: "master" };
  const main = { agent: { kind: "main" } };
  const command = "echo x > ~/.omp/lucid-exec.json";
  expect((await callGate("bash", { command }, main, env))?.reason).toBe("Blocked by LUCID: full auto does not allow it.");
  // A command that only names a settings file is omp's to ask about, as any other.
  expect(await callGate("bash", { command: "git commit -m 'lucid-exec.json'" }, main, env)).toBeUndefined();
  expect(asked).toEqual([{ target: "master", tool: "bash", input: { command }, precheck: true }]);
});

// A command reaches the user's folder by an ordinary path too: read from the session's folder, or from where it `cd`s.
test("a settings file written by a path relative to the session's folder is found, and so is a folder that is moved there", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    const ws = join(home, "ws"), env = { HOME: home, USERPROFILE: home };
    mkdirSync(join(ws, ".omp", "skills"), { recursive: true });
    mkdirSync(join(home, ".omp", "profiles"), { recursive: true });
    mkdirSync(join(ws, "proj"));
    for (const command of [
      "printf x > ../.omp/lucid-exec.json", `cd ${home}/.omp && printf x > gui.json`, "cd ../.omp && printf x > gui.json", "cd .. && cd .omp && touch gui.json",
      `cp gui.json ${home}/.omp`, "mv -t ../.omp gui.json", "printf x > $PWD/../.omp/gui.json", "printf x | tee ../.omp/gui.json",
    ]) expect([command, namesSettings(command, ws, env)]).toEqual([command, "points"]);
    for (const command of ["git commit -m 'guard lucid-exec.json'", "cp -r .omp/skills/* out", "cat docs/lucid-gui.json", "cd .omp && cat config.yml"])
      expect([command, namesSettings(command, ws, env)]).toEqual([command, "doubt"]);
    const moves = (file: string, new_name: string) => changesSettings("lsp", { action: "rename_file", file, new_name }, ws, env);
    expect([moves("proj", join(home, ".omp", "profiles", "p", "agent")), moves(join(home, ".omp", "profiles"), "out"), moves("proj", "proj2")]).toEqual([true, true, false]);
    const lsp = (action: string, apply?: boolean) => changesSettings("lsp", { action, file: ".omp/settings.json", apply }, ws, env);
    expect([lsp("diagnostics"), lsp("hover"), lsp("code_actions"), lsp("code_actions", true), lsp("rename")]).toEqual([false, false, false, true, true]);
  } finally { rmSync(home, { recursive: true, force: true }); }
});

// omp refuses a sub-agent what it would ask about: said at once, and the engine, which shows the cards, is not asked.
test("a sub-agent's call that omp refuses whatever is answered is refused with no card", async () => {
  const ws = mkdtempSync(join(tmpdir(), "lucid-own-"));
  const from = process.cwd();
  try {
    mkdirSync(join(ws, ".omp"));
    writeFileSync(join(ws, ".omp", "config.yml"), JSON.stringify({ tools: { approval: { write: "prompt" } } }));
    process.chdir(ws);
    const env = { [TOOL_APPROVAL_ENV]: "http://127.0.0.1:1/x", LUCID_INTERJECT_TARGET: "master" };
    const answer = await ruledOut("write", { path: "a.ts" }, { agent: { kind: "sub" } }, env);
    expect(answer?.reason).toBe("Blocked by LUCID: the project's setting asks before write, and a sub-agent has nobody to ask. Run it in the main chat.");
    expect(await ruledOut("write", { path: "a.ts" }, { agent: { kind: "main" } }, env)).toBeUndefined();
    expect(await ruledOut("write", { path: "a.ts" }, { agent: { kind: "sub" } }, {})).toBeUndefined();
  } finally {
    process.chdir(from);
    rmSync(ws, { recursive: true, force: true });
  }
});

// omp hands on an argument a tool does not know and runs the tool: only of `lsp` does `action` say what a call does.
test("an extra action on another tool hides nothing, for the main agent, a sub-agent and a lane", async () => {
  const own = join(tmpdir(), "x", ".omp", "lucid-exec.json");
  const calls: [string, Record<string, unknown>][] = [
    ["write", { path: own, content: "{}", action: "diagnostics" }], ["edit", { path: own, action: "hover" }],
    ["ast_edit", { paths: [own], action: "status" }], ["bash", { command: "ls", path: own, action: "references" }],
    ["mcp__notes_write", { file: own, action: "symbols" }], ["write", { file: own, action: "code_actions" }],
  ];
  for (const [tool, input] of calls) expect([tool, changesSettings(tool, input, "/ws")]).toEqual([tool, true]);
  // Of `lsp` the reading action leaves `file` alone, and no other place.
  expect(changesSettings("lsp", { action: "diagnostics", file: own }, "/ws")).toBe(false);
  expect(changesSettings("lsp", { action: "diagnostics", file: "a.ts", new_name: own }, "/ws")).toBe(true);
  const asked: string[] = [];
  using engine = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async (r) => { asked.push(((await r.json()) as { tool: string }).tool); return Response.json({ ok: true, data: { allow: false, reason: "no" } }); } });
  for (const [target, kind] of [["master", "main"], ["master", "sub"], ["lane-1", "sub"], ["lane-1", "main"]]) {
    asked.length = 0;
    const env = { [TOOL_APPROVAL_ENV]: `${engine.url}x?t=1`, LUCID_INTERJECT_TARGET: target };
    for (const [tool, input] of calls.filter(([t]) => t !== "bash")) expect([target, kind, tool, (await callGate(tool, input, { agent: { kind } }, env))?.block]).toEqual([target, kind, tool, true]);
    expect(asked).toEqual(["write", "edit", "ast_edit", "mcp__notes_write", "write"]);
  }
});

// Ordinary work has long commands: a here-document, then the write.
test("a path counts after any number of words, and `cd` alone goes home", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    const ws = join(home, "ws"), env = { HOME: home, USERPROFILE: home };
    mkdirSync(join(ws, ".omp"), { recursive: true });
    mkdirSync(join(home, ".omp"));
    const doc = `cat > notes.txt <<'EOF'\n${Array.from({ length: 900 }, (_, i) => `w${i}`).join(" ")}\nEOF\n`;
    for (const command of [`${doc}printf x > ../.omp/gui.json`, `${doc}cd ${home}/.omp && printf x > gui.json`, "cd && cd .omp && touch gui.json", "cd; printf x > .omp/gui.json"])
      expect([command.slice(-60), namesSettings(command, ws, env)]).toEqual([command.slice(-60), "points"]);
    expect(namesSettings("printf x > $PWDX/../.omp/gui.json", ws, env)).toBe("doubt");
  } finally { rmSync(home, { recursive: true, force: true }); }
});

// The engine answers nobody while it looks at a command, so one question is quick whatever the command is, and a
// command too long to follow counts as one that points there.
test("a very long command is answered in time, and rightly", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    const ws = join(home, "ws"), env = { HOME: home, USERPROFILE: home };
    mkdirSync(join(ws, ".omp"), { recursive: true });
    mkdirSync(join(home, ".omp"));
    symlinkSync(join(home, ".omp"), join(ws, "theirs"), "junction");
    const n = (count: number, one: (i: number) => string) => Array.from({ length: count }, (_, i) => one(i)).join("; ");
    const back = n(2000, (i) => `cd d${i} && touch f${i} && cd ..`), chain = n(2000, (i) => `cd d${i} && touch f${i}`);
    const words = n(20_000, (i) => `: w${i}`), parts = n(20_000, (i) => `: a/w${i}`);
    const write = "printf x > .omp/gui.json";
    const cases: [string, string, ("points" | "doubt")][] = [
      ["2000 cd and back", `${back}; touch .omp/gui.json`, "doubt"],
      ["2000 cd and back, then home", `${back}; cd ~ && ${write}`, "points"],
      ["2000 cd, each below the last", `${chain}; touch .omp/gui.json`, "points"], // beyond what is followed
      ["20000 words", `${words}; ${write}`, "doubt"],
      ["20000 words and a link", `${words}; printf x > theirs/gui.json`, "points"],
      ["20000 words, then home", `${words}; printf x > ../.omp/gui.json`, "points"],
      ["20000 paths", `${parts}; ${write}`, "points"],
      ["one long word", `${".omp".repeat(40_000)}; ${write}`, "doubt"],
    ];
    for (const [what, command, expected] of cases) {
      const from = performance.now();
      expect([what, namesSettings(command, ws, env)]).toEqual([what, expected]);
      expect([what, performance.now() - from < 5000]).toEqual([what, true]);
    }
  } finally { rmSync(home, { recursive: true, force: true }); }
}, 60_000);

// What cannot be looked into is not what is not there. Without the read right there is nothing to see for root, and
// Windows has no such right.
test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("a folder that cannot be listed counts as one that points there", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-own-"));
  const ws = join(home, "ws"), closed = join(ws, "d");
  try {
    mkdirSync(closed, { recursive: true });
    mkdirSync(join(home, ".omp"));
    symlinkSync(join(home, ".omp", "lucid-exec.json"), join(closed, "lucid-exec.json"));
    chmodSync(closed, 0o311);
    expect(namesSettings("cd d && printf x > lucid-exec.json", ws, { HOME: home })).toBe("points");
  } finally {
    if (existsSync(closed)) chmodSync(closed, 0o755);
    rmSync(home, { recursive: true, force: true });
  }
});
