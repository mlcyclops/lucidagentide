// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/bash_rules.ts - omp's rules for bash commands (`bash.patterns`) in a LUCID session (P-GATE.2, ADR-0853).
//
// omp takes the first rule that matches a command, and a project's `.omp/config.yml` can bring rules too. A settings
// file made at each start goes ahead of both: every rule that denies a command, the user's and the project's, then "ask"
// for all the others. The ask goes to LUCID, whose command policy decides, so a rule that allows a command does not skip
// it. A terminal session has no such policy; see `asks`.

import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { delimiter, dirname, join, resolve } from "node:path";
import { ompFolders, userHome } from "../../desktop/start_folder.ts";

type Env = Record<string, string | undefined>;
type Rec = Record<string, unknown>;
const record = (v: unknown): Rec => (v && typeof v === "object" && !Array.isArray(v) ? (v as Rec) : {});
const word = (v: unknown): string => (typeof v === "string" ? v.trim().toLowerCase() : "");
const LISTS = ["patterns", "values", "items"]; // where an entry for some folders only keeps its rules

/** PURE: the entries of a `bash.patterns` list that deny, with the folders they are for. */
export function denying(list: unknown): Rec[] {
  if (!Array.isArray(list)) return [];
  return list.flatMap((entry) => {
    const out: Rec = { ...record(entry) };
    let some = word(out.approval) === "deny";
    if (!some) { delete out.match; delete out.approval; }
    for (const k of LISTS) if (Array.isArray(out[k])) { out[k] = denying(out[k]); some ||= (out[k] as Rec[]).length > 0; }
    return some ? [out] : [];
  });
}

/** PURE: the rules of a session. `user`: the user's settings in omp's order, the later file wins. `asks` "always": every
 *  command LUCID or the user did not deny is asked. "as set": omp asks only when the user's own settings say so; then the
 *  user's rules come first, whole, and the rest is asked. `chosen`: the mode the user
 *  named for this start. Null: no rule of LUCID's is needed. */
export function sessionBashRules(user: readonly Rec[], project: readonly Rec[], asks: "always" | "as set", chosen = ""): Rec[] | null {
  const lists = (layers: readonly Rec[]): unknown[] => [...layers].reverse().map((s) => record(s.bash).patterns);
  const ask: Rec = { match: "*", approval: "prompt" };
  const denied = lists(project).flatMap(denying);
  if (asks === "always") return [...lists(user).flatMap(denying), ...denied, ask];
  let mode = "yolo", bash = "";
  for (const s of user) {
    const t = record(s.tools);
    mode = word(t.approvalMode) || mode;
    bash = word(record(t.approval).bash) || bash;
  }
  mode = chosen || mode;
  if (bash === "allow" || (mode === "yolo" && bash !== "prompt")) return null;
  return [...denied, ...lists(user).flatMap((l) => (Array.isArray(l) ? l.map(record) : [])), ask];
}

const settings = (file: string): Rec => { try { return record(Bun.YAML.parse(readFileSync(file, "utf8"))); } catch { return {}; } };

/** The settings file for a session in `workspace`, written now, or null when it needs none. `configs`: the settings files
 *  the start names, the user's own among them. Its name is a hash of its text, so starts at the same time share or keep apart. */
export function bashRulesFile(o: { workspace: string; asks: "always" | "as set"; mode?: string; configs?: readonly string[]; env?: Env; home?: string }): string | null {
  const env = o.env ?? process.env, home = o.home ?? userHome(env);
  const { agentDir } = ompFolders(env, home);
  const named = [...(env.PI_CONFIG_FILES?.split(delimiter).filter(Boolean) ?? []), ...(o.configs ?? [])].map((f) => resolve(o.workspace, f.replace(/^~(?=[\\/])/, home)));
  const user = [join(agentDir, "config.yaml"), join(agentDir, "config.yml"), ...named].map(settings);
  const project = ["settings.json", "config.yml", "config.yaml"].map((f) => settings(join(o.workspace, ".omp", f)));
  const rules = sessionBashRules(user, project, o.asks, o.mode);
  if (!rules) return null;
  const text = `${JSON.stringify({ bash: { patterns: rules } }, null, 2)}\n`; // JSON is YAML
  const dir = env.LUCID_GUI_SETTINGS_FILE ? dirname(env.LUCID_GUI_SETTINGS_FILE) : join(home, ".omp");
  mkdirSync(dir, { recursive: true });
  const file = join(dir, `lucid-bash-rules-${Bun.hash(text).toString(36)}.yml`);
  writeFileSync(`${file}.${process.pid}`, text, { mode: 0o600 });
  renameSync(`${file}.${process.pid}`, file);
  return file;
}
