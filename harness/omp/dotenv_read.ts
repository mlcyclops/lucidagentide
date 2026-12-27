// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/dotenv_read.ts - P-SEC.STARTFOLDER1 (ADR-0858): Bun loads this before a program that loads omp's packages in
// the user's folder. Each copy of them reads four files when it loads: ~/.env, omp's two, and the `.env` of the folder the
// program is in, one right after the other. For that last read there is no file, so no variable comes from the folder at
// any moment. Every other read of the file gets it.
//
// From the user's own three files omp gets every variable but these, by env_names.json:
//   out, absolute       what Bun or omp loads or runs, and LUCID's own
//   shell               only from the environment LUCID was started with
//   user                also from ~/.env, but not from omp's two files
//   address, managed    none with LUCID_PERMITTED_MODELS: addresses of providers and of telemetry
// With LUCID_ENV_ONLY only the names in it. A name that is left out and has no other value goes to the engine as a line
// on stderr, from omp's first process and once per file:
//
//   [LUCID] env {"file":"/home/u/.omp/.env","names":["HTTPS_PROXY"]}
//
// This file must not import node:fs, and nothing before it may: such an import takes the functions as they are then.

import { homedir } from "node:os";
import { basename, join } from "node:path";
import { parseEnv } from "node:util";
import names from "./env_names.json";
import { writeStderrNotice } from "./stderr_notice.ts";

const fs = process.getBuiltinModule("node:fs");
const read = fs.readFileSync as (...args: unknown[]) => string;
const first = join(homedir(), ".env");
const only = process.env.LUCID_ENV_ONLY?.split(",");
const managed = Boolean(process.env.LUCID_PERMITTED_MODELS);
// start_preload.ts sets it for what omp starts of itself.
const tells = Bun.isMainThread && process.env.LUCID_OMP_BUN === undefined;
const told = new Set<string>();

/** Whether omp may take `name` from a file: ~/.env, or with `omps` one of omp's two. omp reads `OMP_X` as `PI_X` too. */
function taken(name: string, omps: boolean): boolean {
  const n = (process.platform === "win32" ? name.toUpperCase() : name).replace(/^OMP_/, "PI_");
  const on = (list: string[], starts: string[]): boolean => list.includes(n) || starts.some((s) => n.startsWith(s));
  if (on(names.out, names.outStart) || names.absolute.includes(n) || on(names.shell, names.shellStart)) return false;
  if (omps && on(names.user, names.userStart)) return false;
  return !managed || !on(names.address, names.managedStart) && !names.addressEnd.some((e) => n.endsWith(e));
}

/** For omp, the text of `file`. */
function dotenvOf(file: string, text: string): string {
  const omps = file !== first;
  const left = Object.keys(parseEnv(text)).filter((n) => !taken(n, omps) && !n.startsWith("LUCID_") && !process.env[n] && (!only || only.includes(n)));
  if (tells && left.length > 0 && !told.has(file)) {
    told.add(file);
    writeStderrNotice(`\n[LUCID] env ${JSON.stringify({ file, names: left })}\n`);
  }
  return dotenvFor(text, omps);
}

/** `text` without the names omp may not take: itself when it has none, else written anew. A value that does not read
 *  back as it was is left out. */
export function dotenvFor(text: string, omps: boolean): string {
  const kept = (name: string): boolean => taken(name, omps) && (!only || only.includes(name));
  const all = Object.entries(parseEnv(text)) as [string, string][];
  if (all.every(([name]) => kept(name))) return text;
  return all.filter(([name]) => kept(name)).flatMap(([name, value]) => {
    const quote = ["'", "`", '"'].find((q) => !value.includes(q) && (q !== '"' || !value.includes("\\n")));
    const line = `${name}=${quote}${value}${quote}\n`;
    return quote && parseEnv(line)[name] === value ? [line] : [];
  }).join("");
}

let left = 0; // reads until the folder's, once the first one is seen
fs.readFileSync = ((...args: unknown[]) => {
  const file = String(args[0]);
  if (left > 0 && basename(file) === ".env") {
    if (--left === 0) throw Object.assign(new Error(`ENOENT: ${file} is not read here`), { code: "ENOENT" });
    return dotenvOf(file, read(...args));
  }
  left = args[0] === first ? 3 : 0;
  return left > 0 ? dotenvOf(file, read(...args)) : read(...args);
}) as typeof fs.readFileSync;
