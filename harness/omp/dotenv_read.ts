// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/dotenv_read.ts - P-SEC.STARTFOLDER1 (ADR-0858): Bun loads this before a program that loads omp's packages in
// the user's folder. Each copy of them reads four files when it loads: ~/.env, omp's two, and the `.env` of the folder the
// program is in, one right after the other. For that last read there is no file, so no variable comes from the folder at
// any moment. Every other read of the file gets it.
//
// This file must not import node:fs, and nothing before it may: such an import takes the functions as they are then.

import { homedir } from "node:os";
import { basename, join } from "node:path";

const fs = process.getBuiltinModule("node:fs");
const read = fs.readFileSync as (...args: unknown[]) => string;
const first = join(homedir(), ".env");
let left = 0; // reads until the folder's, once the first one is seen
fs.readFileSync = ((...args: unknown[]) => {
  if (left > 0 && basename(String(args[0])) === ".env") {
    if (--left === 0) throw Object.assign(new Error(`ENOENT: ${args[0]} is not read here`), { code: "ENOENT" });
  } else left = args[0] === first ? 3 : 0;
  return read(...args);
}) as typeof fs.readFileSync;
