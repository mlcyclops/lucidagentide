// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/dotenv_read.ts - P-SEC.STARTFOLDER1 (ADR-0858): Bun loads this before a program that loads omp's packages in
// the user's folder. Each copy of them reads four files when it loads: ~/.env, omp's two, and the `.env` of the folder the
// program is in, one right after the other. For that last read there is no file, so no variable comes from the folder at
// any moment. Every other read of the file gets it.
//
// From the user's own three files omp gets every variable but those of env_names.json: names that say what Bun or omp
// loads or runs, and LUCID's own. With LUCID_PERMITTED_MODELS also no address of a provider, and with LUCID_ENV_ONLY
// only the names in it.
//
// This file must not import node:fs, and nothing before it may: such an import takes the functions as they are then.

import { homedir } from "node:os";
import { basename, join } from "node:path";
import { parseEnv } from "node:util";
import names from "./env_names.json";

const fs = process.getBuiltinModule("node:fs");
const read = fs.readFileSync as (...args: unknown[]) => string;
const first = join(homedir(), ".env");
const only = process.env.LUCID_ENV_ONLY?.split(",");
const managed = Boolean(process.env.LUCID_PERMITTED_MODELS);

/** Whether omp may take `name` from a file. omp reads `OMP_X` as `PI_X` too. */
function taken(name: string): boolean {
  const n = (process.platform === "win32" ? name.toUpperCase() : name).replace(/^OMP_/, "PI_");
  if (names.out.includes(n) || names.absolute.includes(n) || names.outStart.some((s) => n.startsWith(s))) return false;
  if (managed && (names.address.includes(n) || names.addressEnd.some((e) => n.endsWith(e)))) return false;
  return !only || only.includes(name);
}

/** `text` without the names omp may not take: itself when it has none, else written anew. A value that does not read
 *  back as it was is left out. */
export function dotenvFor(text: string): string {
  const all = Object.entries(parseEnv(text)) as [string, string][];
  if (all.every(([name]) => taken(name))) return text;
  return all.filter(([name]) => taken(name)).flatMap(([name, value]) => {
    const quote = ["'", "`", '"'].find((q) => !value.includes(q) && (q !== '"' || !value.includes("\\n")));
    const line = `${name}=${quote}${value}${quote}\n`;
    return quote && parseEnv(line)[name] === value ? [line] : [];
  }).join("");
}

let left = 0; // reads until the folder's, once the first one is seen
fs.readFileSync = ((...args: unknown[]) => {
  if (left > 0 && basename(String(args[0])) === ".env") {
    if (--left === 0) throw Object.assign(new Error(`ENOENT: ${args[0]} is not read here`), { code: "ENOENT" });
    return dotenvFor(read(...args));
  }
  left = args[0] === first ? 3 : 0;
  return left > 0 ? dotenvFor(read(...args)) : read(...args);
}) as typeof fs.readFileSync;
