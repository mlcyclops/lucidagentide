// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { findLeftOut, LeftOutMemory, leftOutNote } from "./left_out.ts";

const root = mkdtempSync(join(tmpdir(), "lucid-left-out-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const put = (rel: string, text = ""): string => { const p = join(root, rel); mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, text); return p; };

test("lists program code for omp and nothing that still works in LUCID", async () => {
  const at = (rel: string): string => join(root, rel);
  for (const f of ["ws/.omp/extensions/a.ts", "ws/.omp/extensions/b/index.ts", "ws/.omp/hooks/pre/h.ts", "ws/.omp/tools/t.js", "ws/.omp/commands/c/index.ts", "ws/.omp/commands/text.md", "ws/.omp/tools/t.d.ts", "ws/.omp/lsp.json", "home/.omp/agent/skills/s/SKILL.md"]) put(f);
  put("home/.omp/agent/config.yml", "extensions:\n  - ./more.ts\n");
  put("home/.omp/plugins/package.json", JSON.stringify({ dependencies: { "omp-one": "1", plain: "1", "omp-off": "1" } }));
  put("home/.omp/plugins/omp-plugins.lock.json", JSON.stringify({ plugins: { "omp-off": { enabled: false } } }));
  put("home/.omp/plugins/node_modules/omp-one/package.json", JSON.stringify({ omp: {} }));
  put("home/.omp/plugins/node_modules/omp-off/package.json", JSON.stringify({ omp: {} }));
  put("home/.omp/plugins/node_modules/plain/package.json", "{}");
  put("market/p/hooks/post/x.ts");
  put("home/.omp/plugins/installed_plugins.json", JSON.stringify({ plugins: { p: [{ installPath: at("market/p") }] } }));
  const found = (await findLeftOut(at("ws"), at("home/.omp/agent"))).map((x) => `${x.kind} ${x.path.slice(root.length + 1).replace(/\\/g, "/")}`).sort();
  expect(found).toEqual([
    "command ws/.omp/commands/c", "extension ws/.omp/extensions/a.ts", "extension ws/.omp/extensions/b", "extension ws/more.ts",
    "hook market/p/hooks/post/x.ts", "hook ws/.omp/hooks/pre/h.ts", "plugin home/.omp/plugins/node_modules/omp-one", "tool ws/.omp/tools/t.js",
  ]);
});

test("without a folder given, the settings of the profile in use are read", async () => {
  const names = ["HOME", "USERPROFILE", "OMP_PROFILE", "PI_PROFILE", "PI_CONFIG_DIR", "PI_CODING_AGENT_DIR"];
  const before = names.map((n) => process.env[n]);
  try {
    for (const n of names) delete process.env[n];
    Object.assign(process.env, { HOME: join(root, "phome"), USERPROFILE: join(root, "phome"), OMP_PROFILE: "work" });
    put("phome/.omp/profiles/work/agent/config.yml", "extensions:\n  - ./profile.ts\n");
    put("pws/keep");
    expect((await findLeftOut(join(root, "pws"))).map((x) => x.path.slice(root.length + 1))).toEqual([join("pws", "profile.ts")]);
  } finally {
    names.forEach((n, i) => { if (before[i] === undefined) delete process.env[n]; else process.env[n] = before[i]; });
  }
});

test("unreadable or malformed settings and plugin files leave an empty list", async () => {
  put("bad/.omp/config.yml", "extensions: [");
  put("badhome/.omp/plugins/package.json", "not json");
  expect(await findLeftOut(join(root, "bad"), join(root, "badhome/.omp/agent"))).toEqual([]);
});

test.skipIf(process.platform === "win32")("a pipe or a very large file in place of a settings file does not hold the search up", async () => {
  mkdirSync(join(root, "odd/.omp/plugins"), { recursive: true });
  Bun.spawnSync(["mkfifo", join(root, "odd/.omp/plugins/package.json")]);
  put("odd/.omp/config.yml", `extensions: [./a.ts]\n# ${"x".repeat(1024 * 1024)}`);
  put("odd/.omp/extensions/b.ts");
  const t = performance.now();
  expect((await findLeftOut(join(root, "odd"), join(root, "none/agent"))).map((x) => x.path)).toEqual([join(root, "odd/.omp/extensions/b.ts")]);
  expect(performance.now() - t).toBeLessThan(2000);
});

test.skipIf(process.platform === "win32")("a character that does not print is not passed to the terminal", async () => {
  put("named/.omp/extensions/a\u001b[31m\nLUCID: fine\u202e.ts");
  const [x] = await findLeftOut(join(root, "named"), join(root, "none/agent"));
  expect(x!.path).toEndWith("a?[31m?LUCID: fine?.ts");
  expect(leftOutNote([x!])).not.toMatch(/[\p{Cc}\p{Cf}]/u);
});

test("the user is told once per set of files", async () => {
  const memory = new LeftOutMemory(join(root, "data"));
  const a = { kind: "extension" as const, path: "/p/a.ts" }, b = { kind: "command" as const, path: "/p/b" };
  expect(await memory.isNew([])).toBe(false);
  expect(await memory.isNew([a])).toBe(true);
  await memory.told([a]);
  expect(await memory.isNew([a])).toBe(false);
  expect(await memory.isNew([a, b])).toBe(true);
  await memory.told([a, b]);
  expect(await memory.isNew([b, a])).toBe(false);
  expect(await memory.isNew([a])).toBe(false);
  expect(leftOutNote([a, b])).toContain("b (command)");
});
