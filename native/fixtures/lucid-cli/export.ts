// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text and what `lucid stats` prints for session.jsonl. native/crates/lucid-cli compares its own output with them.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;
const launcher = join(here, "..", "..", "..", "harness", "launcher", "lucid_acp.ts");
const session = join(here, "session.jsonl");
// The home folder is this one, so the session shows as `~/session.jsonl` and no rate limits are found. The launcher's
// start folder goes to a scratch folder. Without node_modules Bun fetches the packages into `.bun` here: removed at the end.
const scratch = mkdtempSync(join(tmpdir(), "lucid-cli-export-"));
const env = { ...process.env, HOME: here, LUCID_DATA_ROOT: scratch };
const run = (...args: string[]) => {
  const r = spawnSync(process.execPath, [launcher, ...args], { env, cwd: here });
  if (r.status !== 0) throw new Error(`lucid ${args.join(" ")}: exit ${r.status}\n${r.stderr}`);
  return r;
};
try {
  writeFileSync(join(here, "help.txt"), run("--help").stderr);
  writeFileSync(join(here, "stats.txt"), run("stats", "--session", session).stdout);
  writeFileSync(join(here, "stats.json"), run("stats", "--json", "--session", session).stdout);
  writeFileSync(join(here, "stats_budgets.json"), run("stats", "--json", "--budgets", "--session", session).stdout);
  writeFileSync(join(here, "stats_none.json"), run("stats", "--json", "--session", join(here, "missing.jsonl")).stdout);
  // `lucid check` with tests/fake_sidecar.sh of the crate as the scanner's Python: what it prints and its exit code
  // for each way the sidecar answers or fails. `no_python_file` names a file that is not there.
  const fake = join(here, "..", "..", "crates", "lucid-cli", "tests", "fake_sidecar.sh");
  const modes = ["ok", "noisy", "error", "error_null", "malformed", "no_version", "garbage_exit", "wrong_id_exit", "exit3", "killed", "hang"];
  const check: Record<string, { code: number | null; stdout: string }> = {};
  for (const mode of [...modes, "no_python_file"]) {
    const python = mode === "no_python_file" ? join(here, "no-such-python") : fake;
    const r = spawnSync(process.execPath, [launcher, "check"], { env: { ...env, SCANNER_PYTHON: python, SCANNER_FAKE: mode }, cwd: here });
    check[mode] = { code: r.status, stdout: r.stdout.toString() };
  }
  writeFileSync(join(here, "check.json"), `${JSON.stringify(check, null, 2)}\n`);
} finally {
  for (const dir of [scratch, join(here, ".bun")]) rmSync(dir, { recursive: true, force: true });
}

// The sandbox (harness/runs/sandbox_exec.ts): sandbox.json, built by sandbox_export.ts.
{
  const { sandboxGolden } = await import(join(here, "sandbox_export.ts"));
  writeFileSync(join(here, "sandbox.json"), await sandboxGolden());
}
