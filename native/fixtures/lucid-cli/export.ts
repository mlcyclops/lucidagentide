// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text and what `lucid stats` prints for session.jsonl. native/crates/lucid-cli compares its own output with them.
// Also the omp arguments of each mode, the appended policy texts and the refusal words, from the launcher's builders.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { MASTER_APPENDED_POLICY, cliMasterSession } from "../../../desktop/master_extensions.ts";
import { partLabel, protectionRefusal } from "../../../harness/omp/protection_refusal.ts";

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

  // The omp arguments of each mode (argv.json), the policy texts (native/crates/lucid-cli/policy/) and the refusal
  // words (refusal.json), from the launcher's own builders. The launcher is loaded here and not at the top: loading it
  // makes LUCID's start folder, which goes to scratch only once the variable is set.
  process.env.LUCID_DATA_ROOT = scratch;
  const root = join(here, "..", "..", "..");
  const { APPENDED_POLICY, buildAcpArgs, buildRpcArgs, buildTuiArgs, repoRoot } = await import(launcher);
  const refusalSource = join(root, "harness", "omp", "protection_refusal.ts");
  const repo: string = repoRoot();
  // The checkout's path reads as a fixed one, so the file is the same wherever it is made.
  const fixed = (args: string[]) => args.map((a) => a.split(repo).join("/opt/lucid"));
  const json = (v: unknown) => `${JSON.stringify(v, null, 1)}\n`;
  const prompt = ["--model", "haiku", "-p", "hi"];
  const headless = cliMasterSession({ hasMain: false, creator: false, codeGraph: false });
  const window = cliMasterSession({ hasMain: true, creator: true, codeGraph: true });
  writeFileSync(join(here, "argv.json"), json({
    session: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt })),
    session_attached_headless: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: headless })),
    session_attached_window: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: window })),
    session_own_config: fixed(buildTuiArgs({ repo, passthru: ["--config", "/mine.yml", "--", "--config is a word here"] })),
    acp: fixed(buildAcpArgs({ repo })),
    acp_isolate: fixed(buildAcpArgs({ repo, isolate: true })),
    rpc: fixed(buildRpcArgs({ repo, passthru: ["--mode", "rpc", "--resume", "s1"] })),
  }));
  const policy = join(root, "native", "crates", "lucid-cli", "policy");
  writeFileSync(join(policy, "appended.txt"), APPENDED_POLICY);
  writeFileSync(join(policy, "master.txt"), MASTER_APPENDED_POLICY);
  const unprinted: number[][] = [];
  for (let c = 0; c <= 0x10ffff; c++) {
    if ((c >= 0xd800 && c <= 0xdfff) || c === 0x3f || partLabel(String.fromCodePoint(c)) !== "?") continue;
    const last = unprinted.at(-1);
    if (last && last[1] === c - 1) last[1] = c; else unprinted.push([c, c]);
  }
  const labels = /const LABELS[^{]*\{([^}]*)\}/.exec(readFileSync(refusalSource, "utf8"))![1]!;
  const names = [...labels.matchAll(/^\s*"?([\w.]+)"?:/gm)].map((m) => m[1]!);
  const cases: [string[], "absent" | "foreign" | "one of" | "silent"][] = [
    [[], "absent"], [["security_extension.ts"], "absent"], [["mcp_result_gate", "session_config.yml"], "absent"],
    [["mine.ts", "a\u001b[2Jb\u202e"], "foreign"], [["session_guard_extension"], "silent"],
    [["checkin_extension", "commit_gate_extension"], "one of"], [["checkin_extension"], "one of"],
  ];
  writeFileSync(join(here, "refusal.json"), json({
    unprinted: unprinted.map(([from, to]) => `${from!.toString(16)}-${to!.toString(16)}`),
    labels: names.map((n) => [n, partLabel(n)]),
    refusals: cases.map(([parts, why]) => ({ parts, why, text: protectionRefusal(parts, why) })),
  }));
} finally {
  for (const dir of [scratch, join(here, ".bun")]) rmSync(dir, { recursive: true, force: true });
}
