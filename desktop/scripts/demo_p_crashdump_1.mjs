// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_crashdump_1.mjs - P-CRASHDUMP.1 (ADR-0748): a forced main-process crash in a dev build
// leaves a minidump in the folder crashDumpDirFor() names (macOS/Linux: <userData>/crash-dumps; Windows:
// %LOCALAPPDATA%\<userData name>\crash-dumps). Runs the real built main (dist/main.js, `bun run build` first)
// with LUCID_DEV_FORCE_CRASH=1 against a throwaway --user-data-dir and, on Windows, a throwaway LOCALAPPDATA,
// so the user's own data is never touched and nothing is left behind. Usage (from desktop/): bun scripts/demo_p_crashdump_1.mjs

import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { crashDumpDirFor } from "../crash_dumps.ts";

const PORT = "7886";
const base = mkdtempSync(join(tmpdir(), "crashdump-demo-"));
const userData = join(base, "ud");
const localAppData = join(base, "local");
mkdirSync(localAppData);
try {
  // The electron package exports its binary path (electron.exe on Windows): no .cmd shim, no shell, no quoting.
  const electron = createRequire(import.meta.url)("electron");
  const r = spawnSync(electron, [".", `--user-data-dir=${userData}`], {
    env: { ...process.env, LUCID_DEV_FORCE_CRASH: "1", LUCID_PORT: PORT, LOCALAPPDATA: localAppData },
    stdio: "inherit",
    timeout: 60_000,
  });
  if (r.error) throw r.error;
  if (r.status === 0) throw new Error("electron exited cleanly: the forced crash did not happen");
  // A non-default LUCID_PORT suffixes userData before main picks the dump folder.
  const dumpDir = crashDumpDirFor(`${userData}-${PORT}`, process.platform, localAppData);
  if (!dumpDir) throw new Error("crashDumpDirFor returned null");
  const dumps = readdirSync(dumpDir, { recursive: true }).filter((n) => /\.dmp$/i.test(String(n)));
  if (dumps.length === 0) throw new Error(`no minidump under ${dumpDir}`);
  console.log(`demo-P-CRASHDUMP.1 OK: ${dumps.length} minidump(s) under ${dumpDir}: ${dumps.join(", ")}`);
} finally {
  rmSync(base, { recursive: true, force: true });
}
