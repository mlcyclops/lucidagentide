// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import cases from "./own_settings_cases.json";
import { callGate, TOOL_APPROVAL_ENV } from "./call_gate.ts";
import { changesSettings, namesSettings } from "./own_settings.ts";

test("the settings are found by name and by folder", () => {
  for (const [own, input] of cases.files) expect([input, changesSettings(input, "/ws")]).toEqual([input, own]);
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
    expect(paths.map((path) => changesSettings({ path }, root))).toEqual([true, true, true, true, true, false, false, false]);
    // A tool that changes whole folders.
    expect([["../.omp"], ["../notes"], ["src"], ["."]].map((p) => changesSettings({ paths: p }, join(root, "ws"))).concat([changesSettings({ paths: ["."] }, root, { HOME: root })])).toEqual([true, true, false, false, true]);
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
    const changes = (path: string) => changesSettings({ path }, ws, env);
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
    expect([["src"], ["."], ["src/*.ts"]].map((paths) => changesSettings({ paths }, clone, env))).toEqual([false, false, false]);
    expect([[join(root, ".omp")], [join(root, ".o*", "*.json")], [".."]].map((paths) => changesSettings({ paths }, ws, env))).toEqual([true, true, true]);
  } finally { rmSync(root, { recursive: true, force: true }); }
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
