// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { bashRulesFile, denying, sessionBashRules } from "./bash_rules.ts";

const rule = (match: string, approval: string) => ({ match, approval });
const settings = (...patterns: unknown[]) => ({ bash: { patterns } });
const ASK = rule("*", "prompt");

describe("the rules for bash commands of a session", () => {
  test("LUCID asks: what the user or the project denies stays denied, everything else is asked", () => {
    const user = settings(rule("git push*", "deny"), rule("ls*", "allow"));
    const project = settings(rule("*", "allow"), rule("make deploy*", " Deny "));
    expect(sessionBashRules([user], [project], "always")).toEqual([rule("git push*", "deny"), rule("make deploy*", " Deny "), ASK]);
    expect(sessionBashRules([], [], "always")).toEqual([ASK]);
  });

  test("an entry for some folders keeps its folders and only its denying rules", () => {
    expect(denying([{ path: "~/work", patterns: [rule("a", "deny"), rule("b", "allow")] }, { path: "~/x", match: "c", approval: "allow" }, { path: "~/y", match: "d", approval: "deny" }, "text", null]))
      .toEqual([{ path: "~/work", patterns: [rule("a", "deny")] }, { path: "~/y", match: "d", approval: "deny" }]);
  });

  test("a terminal: no rule while omp does not ask; when the user made it ask, his rules go first and the rest is asked", () => {
    const project = settings(rule("*", "allow"));
    const mine = settings(rule("ls*", "allow"));
    const write = { tools: { approvalMode: "write" } };
    expect(sessionBashRules([mine], [project], "as set")).toBeNull();
    expect(sessionBashRules([{ ...mine, ...write }], [project], "as set")).toEqual([rule("ls*", "allow"), ASK]);
    expect(sessionBashRules([{ tools: { approval: { bash: "prompt" } } }], [project], "as set")).toEqual([ASK]);
    expect(sessionBashRules([write], [project], "as set", "yolo")).toBeNull();
    expect(sessionBashRules([], [project], "as set", "always-ask")).toEqual([ASK]);
    expect(sessionBashRules([write, { tools: { approvalMode: "yolo" } }], [project], "as set")).toBeNull(); // the later file wins
  });
});

describe("the settings file", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-bash-rules-"));
  afterAll(() => rmSync(home, { recursive: true, force: true }));
  const put = (rel: string, v: unknown): string => { const p = join(home, rel); mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, typeof v === "string" ? v : JSON.stringify(v)); return p; };

  test("holds the rules of the user's omp folder, his profile and the files the start names; one text, one file", () => {
    put(".omp/agent/config.yml", settings(rule("a", "deny")));
    put(".omp/profiles/work/agent/config.yml", settings(rule("b", "deny")));
    const named = put("named.yml", settings(rule("c", "deny")));
    const start = { workspace: join(home, "ws"), asks: "always" as const, home };
    const read = (f: string | null) => (Bun.YAML.parse(readFileSync(f!, "utf8")) as { bash: { patterns: unknown[] } }).bash.patterns;
    const first = bashRulesFile({ ...start, env: {} });
    expect(read(first)).toEqual([rule("a", "deny"), ASK]);
    expect(bashRulesFile({ ...start, env: {} })).toBe(first);
    expect(read(bashRulesFile({ ...start, env: { OMP_PROFILE: "work" }, configs: ["~/named.yml"] }))).toEqual([rule("c", "deny"), rule("b", "deny"), ASK]);
    for (const f of ["config.yml", "config.yaml", "settings.json"]) put(`own/.omp/${f}`, settings(rule(f, "deny")));
    expect(read(bashRulesFile({ ...start, workspace: join(home, "own"), env: {} }))).toEqual([...["a", "config.yaml", "config.yml", "settings.json"].map((m) => rule(m, "deny")), ASK]);
    expect(read(bashRulesFile({ ...start, env: { PI_CONFIG_FILES: named } }))).toEqual([rule("c", "deny"), rule("a", "deny"), ASK]);
  });
});
