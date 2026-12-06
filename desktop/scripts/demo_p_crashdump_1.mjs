// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_crashdump_1.mjs - P-CRASHDUMP.1 (ADR-0748): a forced main-process crash in a dev build
// leaves a minidump under <userData>/crash-dumps. Runs the real built main (dist/main.js, `bun run build` first)
// with LUCID_DEV_FORCE_CRASH=1 against a throwaway --user-data-dir, so the user's own data is never touched.
// Usage (from desktop/): node scripts/demo_p_crashdump_1.mjs

import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PORT = "7886";
const base = mkdtempSync(join(tmpdir(), "crashdump-demo-"));
const userData = join(base, "ud");
try {
  const r = spawnSync(join("node_modules", ".bin", process.platform === "win32" ? "electron.cmd" : "electron"), [".", `--user-data-dir=${userData}`], {
    env: { ...process.env, LUCID_DEV_FORCE_CRASH: "1", LUCID_PORT: PORT },
    stdio: "inherit",
    timeout: 60_000,
  });
  if (r.status === 0) throw new Error("electron exited cleanly: the forced crash did not happen");
  const dumpDir = join(`${userData}-${PORT}`, "crash-dumps"); // a non-default LUCID_PORT suffixes userData
  const dumps = readdirSync(dumpDir, { recursive: true }).filter((n) => /\.dmp$/i.test(String(n)));
  if (dumps.length === 0) throw new Error(`no minidump under ${dumpDir}`);
  console.log(`demo-P-CRASHDUMP.1 OK: ${dumps.length} minidump(s) under ${dumpDir}: ${dumps.join(", ")}`);
} finally {
  rmSync(base, { recursive: true, force: true });
}
