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
  for (const [own, text] of cases.commands) expect([text, namesSettings(String(text))]).toEqual([text, own]);
});

test.skipIf(process.platform === "win32")("a link hides nothing", () => {
  const root = mkdtempSync(join(tmpdir(), "lucid-own-"));
  try {
    mkdirSync(join(root, ".omp"));
    writeFileSync(join(root, ".omp", "lucid-exec.json"), "{}");
    symlinkSync(join(root, ".omp"), join(root, "notes"));
    symlinkSync(join(root, ".omp", "lucid-exec.json"), join(root, "a.txt"));
    expect(["notes/config.yml", "a.txt", "b.txt", "config.yml"].map((path) => changesSettings({ path }, root))).toEqual([true, true, false, false]);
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
