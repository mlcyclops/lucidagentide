// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/bash_rules.ts - what the user's and the project's rules mean in a session LUCID decides about. A rule that
// allows a command (`bash.patterns`) or a tool (`tools.approval`) keeps omp's question from LUCID, so LUCID's file,
// which omp reads over theirs, takes the allowing away. Rust: native/crates/lucid-models/src/omp_start/bash_rules.rs.
//
// For shell commands LUCID's list is empty, which replaces theirs: omp asks about every command of the main agent and a
// sub-agent's go to the gate. What their rules deny, the security gate refuses itself (`refusal`), with omp's own
// reading of a command. Kept in omp's list instead, a denial would bring their allowing rules back with it (omp joins a
// list that is not empty with the lower ones), and each of those restated as one that asks would cost a sub-agent,
// which has nobody to ask, the commands the user allows.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { ompFolders, userHome, usersOwn } from "./start_folder.ts";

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

/** What the lists of the user and of the project deny, each entry with the folders it is for. */
export const denials = (lists: readonly unknown[]): Rule[] => lists.flatMap((l) => restated(l, (a) => (a === "deny" ? a : null)));

/** LUCID's `tools.approval` for theirs. A tool they allow gets a value omp does not know, so its approval mode decides:
 *  it asks LUCID about the main agent, and nobody about a sub-agent. The later file wins, as in omp. */
export function toolRules(approvals: readonly unknown[]): Record<string, "lucid"> {
  const merged: Rule = Object.assign({}, ...approvals.map(record));
  return Object.fromEntries(Object.entries(merged).flatMap(([tool, value]) => (said(value) === "allow" ? [[tool, "lucid" as const]] : [])));
}

/** The files omp takes these rules from, lowest first, and who wrote each. In omp 19.8.7: of the user's folder the
 *  first of `config.yml` and `config.yaml` that is there (config/settings.ts `#loadExistingMainYaml`,
 *  MAIN_CONFIG_FILENAMES); of the project `.omp/settings.json` and over it `.omp/config.yml` (discovery/builtin.ts
 *  `loadSettings`); over both the files of `PI_CONFIG_FILES`. bash_rules.test.ts asks omp itself. */
function theirFiles(workspace: string): { file: string; project: boolean }[] {
  const { agentDir } = ompFolders(), project = join(workspace, ".omp");
  const user = [join(agentDir, "config.yml"), join(agentDir, "config.yaml")].find((f) => existsSync(f));
  // The user's, from the environment or an env file of his, as the session's omp gets it; `~` is his home to omp.
  const own = (usersOwn(process.env).PI_CONFIG_FILES ?? "").split(delimiter).filter(Boolean)
    .map((f) => resolve(workspace, f.replace(/^~(?=$|[\\/])/, userHome())));
  return [
    ...(user ? [{ file: user, project: false }] : []),
    ...[join(project, "settings.json"), join(project, "config.yml")].map((file) => ({ file, project: true })),
    ...own.map((file) => ({ file, project: false })),
  ].filter((f) => existsSync(f.file));
}

/** The rules of those files; one that omp cannot read has none. */
export function theirRules(workspace: string): { patterns: unknown; approval: unknown; project: boolean }[] {
  return theirFiles(workspace).map(({ file, project }) => {
    const text = readFileSync(file, "utf8");
    try {
      const settings = record(Bun.YAML.parse(text));
      return { patterns: record(settings.bash).patterns, approval: record(settings.tools).approval, project };
    } catch { return { patterns: null, approval: null, project }; } // omp does not read it either
  });
}

/** Writes LUCID's settings file for a session in `workspace`. Throws when a file that is there cannot be read. */
export function writeBashRulesOverlay(workspace: string): string {
  const theirs = theirRules(workspace);
  const approval = toolRules(theirs.map((t) => t.approval));
  mkdirSync(stateDir(), { recursive: true });
  const file = join(stateDir(), `lucid-bash-rules-${createHash("sha256").update(resolve(workspace)).digest("hex").slice(0, 16)}.json`);
  const overlay = { bash: { patterns: [] }, ...(Object.keys(approval).length ? { tools: { approval } } : {}) };
  writeFileSync(file, `${JSON.stringify(overlay)}\n`, "utf8");
  return file;
}

/** Whether a rule's `match` fits: anchored, `*` for any run of characters. The pieces between the stars are looked
 *  for from left to right, as omp does: a regular expression made of a project's text could run for minutes. */
function fits(match: string, text: string): boolean {
  const pieces = match.trim().split("*"), first = pieces[0]!;
  if (pieces.length === 1) return text === first;
  const last = pieces[pieces.length - 1]!, end = text.length - last.length;
  if (end < first.length || !text.startsWith(first) || !text.endsWith(last)) return false;
  let at = first.length;
  for (const piece of pieces.slice(1, -1)) {
    const found = text.indexOf(piece, at);
    if (found < 0 || found + piece.length > end) return false;
    at = found + piece.length;
  }
  return true;
}

const all = (rules: unknown): Rule[] => entries(rules).flatMap((r) => [r, ...LISTS.flatMap((l) => all(r[l]))]);
const whose = (project: boolean): string => (project ? "The project's" : "Your");
/** Who set `tool` to `value`, as the file that wins says it, or null when the tool is not set to that. */
function setTo(theirs: ReturnType<typeof theirRules>, tool: string, value: string): string | null {
  const last = theirs.findLast((t) => record(t.approval)[tool] !== undefined);
  return last && said(record(last.approval)[tool]) === value ? whose(last.project) : null;
}

/** One line for a card: the rule that would have let this call through unasked, when there is one. */
export function setAside(workspace: string, tool: string, command: string | null): string | null {
  let theirs: ReturnType<typeof theirRules>;
  try { theirs = theirRules(workspace); } catch { return null; } // a line less on the card
  const why = "does not apply here: LUCID decides what runs, so that it can still ask.";
  if (command !== null) {
    const parts = [command, ...command.split(/&&|\|\||[;|\n]/)].map((p) => p.trim());
    for (const t of theirs) {
      const rule = all(t.patterns).find((r) => said(r.approval) === "allow" && typeof r.match === "string" && parts.some((p) => fits(String(r.match), p)));
      if (rule) return `${whose(t.project)} rule that allows "${String(rule.match).slice(0, 80)}" ${why}`;
    }
  }
  const allows = setTo(theirs, tool, "allow");
  return allows ? `${allows} setting that allows ${tool} ${why}` : null;
}

/** The tools whose `tools.approval` LUCID's harness/omp/acp_desktop.yml answers, over what the user or a project says:
 *  omp asks a sub-agent about none of them. */
export const DESKTOP_TOOLS: ReadonlySet<string> = new Set(["bash", "eval", "debug", "security_scan", "github", "gitlab", "browser", "browser_open", "web_search"]);

// Loaded at first need, not with this module: the engine imports it too, and omp's tools are heavy.
const loadOmpBash = () => Promise.all([import("@oh-my-pi/pi-coding-agent/tools/bash"), import("@oh-my-pi/pi-coding-agent/config/settings")]);

interface Denied { commands: Map<string, Rule>; tools: Map<string, string> }
// On the realm, not in the module: omp may load an extension, and what it imports, anew for a sub-agent.
const realm = globalThis as { lucidDenied?: Map<string, Denied> };

/** What was denied to the sessions in `workspace` since this omp started, with what is denied now. As in omp, a denial
 *  holds until the next start: a command that removes the file, or a switch to a branch without it, does not end it. */
function denied(workspace: string, theirs: ReturnType<typeof theirRules>): Denied {
  const all = (realm.lucidDenied ??= new Map());
  let kept = all.get(workspace);
  if (!kept) all.set(workspace, (kept = { commands: new Map(), tools: new Map() }));
  for (const rule of denials(theirs.map((t) => t.patterns))) kept.commands.set(JSON.stringify(rule), rule);
  for (const tool of theirs.flatMap((t) => Object.keys(record(t.approval)))) {
    const who = setTo(theirs, tool, "deny");
    if (who) kept.tools.set(tool, who);
  }
  return kept;
}

/** Why the call is refused whatever anybody answers, or null. A denial of the user or the project holds here for every
 *  agent, also where LUCID's settings files stand over it. `asksNobody`: a sub-agent, which omp refuses a tool it would
 *  ask about, so a card for it would be a yes that does nothing. Throws when their files cannot be read; a command that
 *  cannot be checked against a denial is refused. */
export async function refusal(workspace: string, tool: string, input: unknown, asksNobody: boolean, load: typeof loadOmpBash = loadOmpBash): Promise<string | null> {
  const theirs = theirRules(workspace), kept = denied(workspace, theirs);
  const denies = kept.tools.get(tool);
  if (denies) return `${denies.toLowerCase()} setting denies ${tool}`;
  const asks = asksNobody && !DESKTOP_TOOLS.has(tool) ? setTo(theirs, tool, "prompt") : null;
  if (asks) return `${asks.toLowerCase()} setting asks before ${tool}, and a sub-agent has nobody to ask. Run it in the main chat`;
  const command = record(input).command, patterns = [...kept.commands.values()];
  if (tool !== "bash" || typeof command !== "string" || !patterns.length) return null;
  try {
    const [{ BashTool }, { Settings }] = await load();
    const bash = new BashTool({ cwd: workspace, settings: Settings.isolated({ "bash.patterns": patterns }) } as unknown as ConstructorParameters<typeof BashTool>[0]);
    const decided = bash.approval({ command });
    return typeof decided === "object" && decided.policy === "deny" ? "a rule for bash of you or of the project denies this command" : null;
  } catch (e) {
    return `you or the project deny some commands, and this one could not be checked against that (${e instanceof Error ? e.message : String(e)})`;
  }
}
