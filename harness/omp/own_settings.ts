// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/own_settings.ts - whether a call changes the files that decide what the agent may do: LUCID's own settings
// and those of omp. The sandbox leaves the home folder open, so a person is asked, whatever else is allowed. A command
// is read as text; one that hides the name of the file is not found here and is rated as any other. Rust:
// native/crates/lucid-session/src/agent_turn/own_settings.rs, with the same cases (own_settings_cases.json).

import { realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";

/** For the person and for the agent. */
export const CHANGES_SETTINGS = "it changes the settings of LUCID or of the agent";
/** LUCID's, wherever they are. */
const LUCIDS = /(?:^|\/)lucid-(?:exec|egress|whitelist|gui)\.json$/;
/** Others, in a folder `.omp` or in the agent's folder below one. */
const OTHERS = /(?:^|\/)\.omp\/(?:(?:[^/]+\/)*agent\/)?(?:lucid-[^/]*\.json|gui\.json|settings\.json|config\.ya?ml)$/;
/** The arguments that name what a tool changes. */
const PLACES = ["path", "paths", "rename", "file_path", "destination"] as const;
/** The file a line of patch text names. */
const PATCH_FILE = /^[^\w\n]{0,16}(?:(?:Add|Update|Delete) File:|Move to:|open )(.*)$|^\s{0,16}[[\u00b6](.*)$/gim;

const isOwn = (path: string): boolean => {
  const plain = path.replaceAll("\\", "/").replace(/\/(?:\.?\/)+/g, "/").toLowerCase();
  return LUCIDS.test(plain) || OTHERS.test(plain);
};
/** The file itself, also when a part of the way to it is a link. */
function real(path: string, folder: string): string {
  const plain = path.replace(/^file:\/\//, "");
  const full = plain.startsWith("~/") ? join(homedir(), plain.slice(2)) : resolve(folder, plain);
  try { return realpathSync(full); } catch { /* not there yet */ }
  try { return join(realpathSync(dirname(full)), basename(full)); } catch { return full; }
}

/** Whether a tool that changes files gets to one of them with these arguments. It works in `folder`. */
export function changesSettings(input: unknown, folder: string): boolean {
  const args = (input && typeof input === "object" ? input : {}) as Record<string, unknown>;
  const texts = (v: unknown): string[] => (Array.isArray(v) ? v.flatMap(texts) : typeof v === "string" ? [v] : []);
  const patched = [args.input, args._input].flatMap(texts).flatMap((t) => [...t.matchAll(PATCH_FILE)].map((m) => (m[1] ?? m[2]!).split("#")[0]!.replace(/\]+\s*$/, "")));
  return [...PLACES.flatMap((k) => texts(args[k])), ...patched].map((p) => p.trim()).some((p) => p !== "" && (isOwn(p) || isOwn(real(p, folder))));
}

/** Whether a command or a piece of code names one of them. */
export function namesSettings(text: string): boolean {
  return /lucid-(?:exec|egress|whitelist|gui)\.json|\.omp[^\s"']*[*?{]/i.test(text)
    || (/\.omp/i.test(text) && /lucid-|gui\.json|settings\.json|config\.ya?ml/i.test(text));
}
