// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/bash_rules.ts - omp's rules for shell commands (`bash.patterns`) in a session LUCID decides about. omp joins
// the lists of all settings files and takes the first rule that fits, and a rule that allows a command keeps its
// question from LUCID. So when the user or the project has one, LUCID's file comes first: every rule that denies, then
// "ask" for the rest. Without one nothing is written over omp's own way, which lets a sub-agent's command through to
// the gate. Rust: native/crates/lucid-models/src/omp_start/bash_rules.rs.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { ompFolders } from "./start_folder.ts";

const stateDir = (): string => dirname(process.env.LUCID_GUI_SETTINGS_FILE || join(homedir(), ".omp", "lucid-gui.json"));
type Rule = Record<string, unknown>;
/** Where an entry that is for some folders only keeps its rules. */
const LISTS = ["patterns", "values", "items"] as const;
const entries = (rules: unknown): Rule[] => (Array.isArray(rules) ? rules.filter((r): r is Rule => !!r && typeof r === "object" && !Array.isArray(r)) : []);
const said = (rule: Rule): unknown => (typeof rule.approval === "string" ? rule.approval.trim().toLowerCase() : rule.approval);

/** Whether a list has a rule that neither denies nor asks. */
const allowing = (rules: unknown): boolean =>
  entries(rules).some((r) => (said(r) !== undefined && said(r) !== "deny" && said(r) !== "prompt") || LISTS.some((l) => allowing(r[l])));

/** The entries of a list that deny, with the folders they are for. */
function denying(rules: unknown): Rule[] {
  return entries(rules).flatMap((rule) => {
    const kept = { ...rule };
    let any = said(rule) === "deny";
    if (!any) { delete kept.match; delete kept.approval; }
    for (const list of LISTS) {
      if (!Array.isArray(kept[list])) continue;
      const inner = denying(kept[list]);
      any ||= inner.length > 0;
      kept[list] = inner;
    }
    return any ? [kept] : [];
  });
}

/** LUCID's list for the lists of the user and of the project, in omp's order. */
export function bashRules(lists: readonly unknown[]): Rule[] {
  return lists.some(allowing) ? [...lists.flatMap(denying), { match: "*", approval: "prompt" }] : [];
}

/** Writes LUCID's settings file for a session in `workspace`. Throws when a file that is there cannot be read. */
export function writeBashRulesOverlay(workspace: string): string {
  const { agentDir } = ompFolders(), project = join(workspace, ".omp");
  const files = [join(agentDir, "config.yml"), join(agentDir, "config.yaml"), join(project, "config.yml"), join(project, "settings.json")];
  const lists = files.filter((f) => existsSync(f)).map((file) => {
    const text = readFileSync(file, "utf8");
    try { return (Bun.YAML.parse(text) as { bash?: { patterns?: unknown } } | null)?.bash?.patterns; } catch { return null; } // omp does not read it either
  });
  mkdirSync(stateDir(), { recursive: true });
  const file = join(stateDir(), `lucid-bash-rules-${createHash("sha256").update(resolve(workspace)).digest("hex").slice(0, 16)}.json`);
  writeFileSync(file, `${JSON.stringify({ bash: { patterns: bashRules(lists) } })}\n`, "utf8");
  return file;
}
