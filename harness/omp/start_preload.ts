// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/start_preload.ts - P-SEC.STARTFOLDER1 (ADR-0858): Bun loads this before omp (omp_bin.ts ompLaunch).
//
// omp starts in LUCID's start folder and goes to the workspace afterwards (--cwd). What it starts from there keeps to
// the same rule: its helper processes (on Linux and macOS every start omp makes of itself, see omp_bun) and its worker
// threads get Bun's flags and this file, and no copy of omp's packages takes variables from the workspace's `.env`
// (dotenv_read.ts). What the user set in the shell, in ~/.env or in ~/.omp stays. The tools' own programs are not touched.

import "./dotenv_read.ts"; // stays first, and nothing here imports node:fs
import { join } from "node:path";

const omp = process.argv[1]!;
const self = import.meta.path;
if (process.platform === "win32") {
  const { flagStartsOf, realPathsIn } = require("../../desktop/omp_bin.ts") as typeof import("../../desktop/omp_bin.ts"); // imports node:fs
  flagStartsOf(omp, process.execArgv); // Bun's flags of this start, this file among them
  realPathsIn(import.meta.dir); // the extensions omp is given lie beside this file
} else {
  // omp builds each start of itself from process.execPath, also those its daemon and its native code make.
  const bun = process.execPath;
  Object.assign(process.env, { LUCID_OMP_BUN: bun, LUCID_OMP_SCRIPT: omp });
  const program = process.execPath = join(import.meta.dir, "omp_bun");
  // Without `env`, Bun.spawn passes the environment of the start, which has neither name.
  for (const name of ["spawn", "spawnSync"] as const) {
    const start = Bun[name] as (cmd: unknown, options?: object) => unknown;
    Object.assign(Bun, { [name]: (first: string[] | { cmd: string[] }, options?: { env?: object }) => {
      const o = Array.isArray(first) ? { ...options, cmd: first } : first as { cmd: string[]; env?: object };
      return start(o.cmd?.[0] === program ? { ...o, env: o.env ?? process.env } : o);
    } });
  }
}

// A worker thread shares the process's folder but not this file, unless it is named.
const OmpWorker = globalThis.Worker;
globalThis.Worker = class extends OmpWorker {
  constructor(url: string | URL, options?: WorkerOptions) {
    super(url, String(url) === omp || String(url) === Bun.pathToFileURL(omp).href ? { ...options, preload: self } as WorkerOptions : options);
  }
};
