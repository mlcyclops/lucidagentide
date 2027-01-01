// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/bash_rules.ts - what the user's and the project's rules mean in a session LUCID decides about. A rule that
// allows a command (`bash.patterns`) or a tool (`tools.approval`) keeps omp's question from LUCID, so LUCID's file,
// which omp reads over theirs, takes the allowing away. Rules that deny or ask stay. Rust:
// native/crates/lucid-models/src/omp_start/bash_rules.rs.
//
// omp takes the first command rule that fits, joins a list that is not empty before the lower ones, and replaces them
// with an empty one. So without a rule that denies or asks, LUCID's list is empty: nothing of theirs is left, and omp
// asks about the main agent's commands while a sub-agent's go to the gate. With one, LUCID lists every denial first and
// then every other rule as one that asks. Nobody can be asked in a sub-agent, so omp refuses it the commands that fit.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { ompFolders } from "./start_folder.ts";

const stateDir = (): string => dirname(process.env.LUCID_GUI_SETTINGS_FILE || join(homedir(), ".omp", "lucid-gui.json"));
type Rule = Record<string, unknown>;
/** Where an entry that is for some folders only keeps its rules. */
const LISTS = ["patterns", "values", "items"] as const;
const record = (v: unknown): Rule => (v && typeof v === "object" && !Array.isArray(v) ? (v as Rule) : {});
const entries = (rules: unknown): Rule[] => (Array.isArray(rules) ? rules.filter((r): r is Rule => !!r && typeof r === "object" && !Array.isArray(r)) : []);
const said = (value: unknown): string | undefined => (value === undefined ? undefined : String(value).trim().toLowerCase());

/** The entries of a list that `as` gives an answer for, with the folders they are for, each saying that answer. */
function restated(rules: unknown, as: (approval: string) => string | null): Rule[] {
  return entries(rules).flatMap((rule) => {
    const kept = { ...rule };
    const approval = said(rule.approval);
    const answer = approval === undefined ? null : as(approval);
    let any = answer !== null;
    if (answer === null) { delete kept.match; delete kept.approval; } else if (answer !== approval) kept.approval = answer;
    for (const list of LISTS) {
      if (!Array.isArray(kept[list])) continue;
      const inner = restated(kept[list], as);
      any ||= inner.length > 0;
      kept[list] = inner;
    }
    return any ? [kept] : [];
  });
}

/** LUCID's list for the lists of the user and of the project, in omp's order. */
export function bashRules(lists: readonly unknown[]): Rule[] {
  // A denial as its author wrote it; every other rule as one that asks.
  const denied = lists.flatMap((l) => restated(l, (a) => (a === "deny" ? a : null)));
  const asked = lists.flatMap((l) => restated(l, (a) => (a === "deny" ? null : "prompt")));
  const restricts = denied.length > 0 || lists.some((l) => restated(l, (a) => (a === "prompt" ? a : null)).length > 0);
  return restricts ? [...denied, ...asked] : [];
}

/** LUCID's `tools.approval` for theirs. A tool they allow gets a value omp does not know, so its approval mode decides:
 *  it asks LUCID about the main agent, and nobody about a sub-agent. The later file wins, as in omp. */
export function toolRules(approvals: readonly unknown[]): Record<string, "lucid"> {
  const merged: Rule = Object.assign({}, ...approvals.map(record));
  return Object.fromEntries(Object.entries(merged).flatMap(([tool, value]) => (said(value) === "allow" ? [[tool, "lucid" as const]] : [])));
}

/** The rules of the files omp reads them from, in its order; one that is not there or that omp cannot read has none. */
function theirRules(workspace: string): { patterns: unknown; approval: unknown }[] {
  const { agentDir } = ompFolders(), project = join(workspace, ".omp");
  const own = (process.env.PI_CONFIG_FILES ?? "").split(delimiter).filter(Boolean).map((f) => resolve(workspace, f));
  const files = [join(agentDir, "config.yml"), join(agentDir, "config.yaml"), join(project, "config.yml"), join(project, "settings.json"), ...own];
  return files.filter((f) => existsSync(f)).map((file) => {
    const text = readFileSync(file, "utf8");
    try {
      const settings = record(Bun.YAML.parse(text));
      return { patterns: record(settings.bash).patterns, approval: record(settings.tools).approval };
    } catch { return { patterns: null, approval: null }; } // omp does not read it either
  });
}

/** Writes LUCID's settings file for a session in `workspace`. Throws when a file that is there cannot be read. */
export function writeBashRulesOverlay(workspace: string): string {
  const theirs = theirRules(workspace);
  const approval = toolRules(theirs.map((t) => t.approval));
  mkdirSync(stateDir(), { recursive: true });
  const file = join(stateDir(), `lucid-bash-rules-${createHash("sha256").update(resolve(workspace)).digest("hex").slice(0, 16)}.json`);
  const overlay = { bash: { patterns: bashRules(theirs.map((t) => t.patterns)) }, ...(Object.keys(approval).length ? { tools: { approval } } : {}) };
  writeFileSync(file, `${JSON.stringify(overlay)}\n`, "utf8");
  return file;
}

/** One line for a card: the rule of theirs that would have let this call through unasked, when there is one. */
export function setAside(workspace: string, tool: string, command: string | null): string | null {
  let theirs: ReturnType<typeof theirRules>;
  try { theirs = theirRules(workspace); } catch { return null; } // a line less on the card
  const why = "does not apply here: LUCID decides what runs, so that it can still ask.";
  if (command !== null) {
    const parts = [command, ...command.split(/&&|\|\||[;|\n]/)].map((p) => p.trim());
    const fits = (match: string): boolean => {
      const pattern = new RegExp(`^${match.trim().split("*").map((p) => p.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*")}$`, "s");
      return parts.some((p) => pattern.test(p));
    };
    const all = (rules: unknown): Rule[] => entries(rules).flatMap((r) => [r, ...LISTS.flatMap((l) => all(r[l]))]);
    const rule = theirs.flatMap((t) => all(t.patterns)).find((r) => said(r.approval) === "allow" && typeof r.match === "string" && fits(r.match));
    if (rule) return `Your rule that allows "${String(rule.match).slice(0, 80)}" ${why}`;
  }
  return theirs.some((t) => said(record(t.approval)[tool]) === "allow") ? `Your setting that allows ${tool} ${why}` : null;
}
