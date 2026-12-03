// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { BUILTIN_SKILLS, builtinSkillRoot, SHOPPING_SKILLS, shoppingSkillsDir, shoppingSkillSettings, setBuiltinSkillOverrides, builtinSkillOverrides } from "./shopping_skills.ts";
import { inspectSkill, listSkills, removeSkill } from "./skills_data.ts";
import { rootTrust, rootRemovable, ROOT_LABEL } from "./skills_gov.ts";
import { ScannerClient, type ScanResponse } from "../harness/security/scanner_client.ts";

const temp: string[] = [];
const nativeWork = new Set<Promise<void>>();
const previousSettings = process.env.LUCID_GUI_SETTINGS_FILE;
// Cold SDK/provider discovery can exceed Bun's 5s unit-test default. Keep its actual work alive through
// teardown even when a test times out, so it cannot read restored env or deleted fixtures mid-discovery.
function nativeTest(name: string, body: () => Promise<void>): void {
  test(name, async () => {
    const work = body();
    nativeWork.add(work);
    try { await work; } finally { nativeWork.delete(work); }
  }, 60_000);
}
afterEach(async () => {
  await Promise.allSettled([...nativeWork]);
  if (previousSettings === undefined) delete process.env.LUCID_GUI_SETTINGS_FILE; else process.env.LUCID_GUI_SETTINGS_FILE = previousSettings;
  for (const dir of temp.splice(0)) rmSync(dir, {recursive:true, force:true});
}, 60_000);
function fixture() {
  const dir = mkdtempSync(join(tmpdir(), "lucid-shopping-")); temp.push(dir);
  const global = join(dir, "global"), project = join(dir, ".omp");
  mkdirSync(global); mkdirSync(project);
  process.env.LUCID_GUI_SETTINGS_FILE = join(dir, "gui.json");
  return { dir, global, project };
}
nativeTest("native overlay preserves config arrays and disables only its selected source root", async () => {
  const f = fixture();
  writeFileSync(join(f.global, "config.yaml"), 'skills:\n  customDirectories:\n    - "global skills"\n  ignoredSkills: ["user-ignored"]\n');
  writeFileSync(join(f.project, "config.yml"), 'skills:\n  customDirectories: ["project skills"]\n  ignoredSkills: ["project-ignored"]\n');
  expect(setBuiltinSkillOverrides({"builtin:comparison-report":false, "bundled:code-review":false})).toBe(true);
  const plan = await shoppingSkillSettings(f.dir, false, {agentDir:f.global});
  expect(plan.customDirectories).toEqual([resolve(f.dir, "global skills"), resolve(f.dir, "project skills"), ...BUILTIN_SKILLS.filter(n => n !== "comparison-report").map(builtinSkillRoot)]);
  expect(plan.ignoredSkills).toEqual(["user-ignored", "project-ignored"]);
  expect(builtinSkillOverrides()).toEqual({"builtin:comparison-report":false});
  const management = await shoppingSkillSettings(f.dir, true, {agentDir:f.global});
  expect(management.customDirectories).toContain(join(shoppingSkillsDir(), "comparison-report"));
  setBuiltinSkillOverrides({});
  expect((await shoppingSkillSettings(f.dir, false, {agentDir:f.global})).customDirectories).toContain(join(shoppingSkillsDir(), "comparison-report"));
});
nativeTest("native .omp/settings.json custom roots and ignored entries survive the late overlay", async () => {
  const f = fixture();
  writeFileSync(join(f.project, "settings.json"), JSON.stringify({skills:{customDirectories:["legacy skills"],ignoredSkills:["legacy-ignored"]}}));
  const plan = await shoppingSkillSettings(f.dir, false, {agentDir:f.global});
  expect(plan.customDirectories).toContain(resolve(f.dir, "legacy skills"));
  expect(plan.ignoredSkills).toContain("legacy-ignored");
});
nativeTest("malformed global config and corrupt override state fail instead of enabling skills", async () => {
  const f = fixture();
  writeFileSync(join(f.global, "config.yml"), 'skills: [');
  await expect(shoppingSkillSettings(f.dir, false, {agentDir:f.global})).rejects.toThrow();
  writeFileSync(join(f.dir, "lucid-skill-enabled.json"), '{broken');
  expect(() => builtinSkillOverrides()).toThrow();
  expect(() => setBuiltinSkillOverrides({"builtin:comparison-report":"yes"})).toThrow();
});
nativeTest("every on-disk builtin is trusted immutable and inspects real resources", async () => {
  const f = fixture();
  const rows = await listSkills(f.dir);
  for (const name of BUILTIN_SKILLS) {
    const row = rows.find(r => r.name === name);
    expect(row?.root).toBe("builtin"); expect(row?.trust).toBe("trusted"); expect(row?.removable).toBe(false);
    const view = await inspectSkill(name, f.dir);
    expect(view.ok).toBe(true); expect(view.resources?.some(r => r.dir === "references")).toBe(true);
    expect(view.provenance).toContain("Original first-party");
    expect((await removeSkill(name, f.dir)).ok).toBe(false);
  }
  const report = await inspectSkill("comparison-report", f.dir);
  expect(report.resources?.find(r => r.dir === "assets")?.files).toContain("report-template.html");
  expect(report.resources?.find(r => r.dir === "scripts")?.files).toContain("generate-report.mjs");
  expect(rootTrust("builtin", "quarantined")).toBe("trusted"); expect(rootRemovable("builtin")).toBe(false); expect(ROOT_LABEL.builtin).toBe("Built-in");
});
nativeTest("native custom-directory precedence preserves a differing authored copy as an alias", async () => {
  const f = fixture();
  const custom = join(f.project, "skills", "comparison-report");
  mkdirSync(custom, {recursive:true});
  writeFileSync(join(custom, "SKILL.md"), '---\nname: comparison-report\ndescription: A locally authored different report skill for native collision regression.\n---\nLocal report instructions.\n');
  const rows = await listSkills(f.dir);
  expect(rows.find(r => r.name === "comparison-report")?.root).toBe("builtin");
  expect(rows.some(r => r.name.endsWith("/comparison-report") && r.root === "project")).toBe(true);
});
nativeTest("disabling the installed report leaves a user's same-name skill available to native discovery", async () => {
  const f = fixture();
  const custom = join(f.project, "skills", "comparison-report");
  mkdirSync(custom, {recursive:true});
  writeFileSync(join(custom, "SKILL.md"), '---\nname: comparison-report\ndescription: A user-owned comparison report skill that must survive disabling the install.\n---\nUser report instructions.\n');
  setBuiltinSkillOverrides({"builtin:comparison-report":false});
  const {discoverSkills} = await import("@oh-my-pi/pi-coding-agent");
  const plan = await shoppingSkillSettings(f.dir, false, {agentDir:f.global});
  const result = await discoverSkills(f.dir, undefined, plan);
  const report = result.skills.find(s => s.name === "comparison-report");
  expect(report?.baseDir).toBe(custom);
  const userRow = (await listSkills(f.dir)).find(s => s.root === "project" && s.name.endsWith("/comparison-report"));
  expect(userRow?.invocation).toBe("/skill:comparison-report");
  expect(result.skills.some(s => `/skill:${s.name}` === userRow?.invocation && s.baseDir === custom)).toBe(true);
  expect(result.skills.some(s => s.baseDir === join(shoppingSkillsDir(), "comparison-report", "comparison-report"))).toBe(false);
});
function sourceFiles(dir: string): string[] {
  return readdirSync(dir, {withFileTypes:true}).flatMap(e => e.isDirectory() ? sourceFiles(join(dir,e.name)) : [join(dir,e.name)]);
}
async function scanFiles(files: string[], scan: (text: string) => Promise<ScanResponse>): Promise<void> {
  if (!files.length) throw new Error("No built-in shopping resources found");
  for (const file of files) {
    const result = await scan(readFileSync(file, "utf8"));
    if (!result || !Array.isArray(result.findings) || typeof result.scanner_version !== "string" || !result.scanner_version || result.findings.length) throw new Error(`Built-in scan rejected: ${file}`);
  }
}
test("every shipped shopping resource passes the REAL Unicode sidecar; unavailable is failure", async () => {
  const scanner = new ScannerClient();
  try { scanner.start(); await scanFiles(sourceFiles(shoppingSkillsDir()), text => scanner.scan(text)); }
  finally { scanner.stop(); }
}, 60_000);
test("scan gate rejects dead, malformed and flagged scanner responses", async () => {
  const file = join(shoppingSkillsDir(), "comparison-report", "comparison-report", "SKILL.md");
  await expect(scanFiles([file], async () => { throw new Error("sidecar unavailable"); })).rejects.toThrow("sidecar unavailable");
  await expect(scanFiles([file], async () => undefined as unknown as ScanResponse)).rejects.toThrow("scan rejected");
  await expect(scanFiles([file], async () => ({id:"x",scanner_version:"test",findings:[{type:"zero-width",codepoint:"U+200B",index:0,severity:"high"}]}))).rejects.toThrow("scan rejected");
});
