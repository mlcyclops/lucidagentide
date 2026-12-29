// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Increment P-TUI.1, Addendum 1 (ADR-0868), named P-CLI.1 since ADR-R012: the prompt cache of lucid in a terminal,
// against a REAL provider.
//
// omp has no scripted provider selectable from its command line (its mock provider is test-only), so this step needs
// a real model and the operator's omp sign-in: it runs only with LUCID_CLI_CACHE_DEMO=1 and costs two short turns.
// It uses the real launcher (gate, scanner preflight, sandbox) with --no-engine, in a scratch folder; with
// LUCID_LAUNCHER_BIN set the launcher is that program (the Rust `lucid` at <repo>/bin/lucid):
//   [1] omp resolves the launcher's --config files to cacheKeepalive false, idle compaction off, and omp's own ask,
//       edit mode and tool approvals (Ruling 3: the terminal loads cache_config.yml and its quiet overlay only)
//   [2] turn 1 (`lucid -p`) and turn 2 (`lucid -c -p`, same session) both answer
//   [3] the session file shows cacheRead > 0 on turn 2: the prefix the first turn wrote was read back
//   [4] no cache keepalive request (`cache_touch`) in omp's log for the run
//
// Run with: LUCID_CLI_CACHE_DEMO=1 bun run desktop/scripts/demo_p_cli_1_cache.ts
// LUCID_OMP_BIN picks the omp (the launcher's own lookup otherwise). Model: omp's configured default.

import { closeSync, fstatSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { assets, buildTuiArgs, resolveOmp } from "../../harness/launcher/lucid_acp.ts";

function assert(cond: unknown, msg: string): void {
  if (!cond) { console.error("  \u2717 " + msg); throw new Error(msg); }
  console.log("  \u2713 " + msg);
}

console.log("== #ADR-0868 P-CLI.1 Addendum 1: the prompt cache of lucid in a terminal (real provider) ==\n");
if (process.env.LUCID_CLI_CACHE_DEMO !== "1") {
  console.log("  skipped: set LUCID_CLI_CACHE_DEMO=1 to run two real turns (needs an omp sign-in)");
  process.exit(0);
}
const repo = join(import.meta.dir, "..", "..");
// The launcher under test: the program LUCID_LAUNCHER_BIN names, else the TypeScript launcher on Bun.
const launcherBin = process.env.LUCID_LAUNCHER_BIN?.trim();
const launcher = launcherBin ? [launcherBin] : ["bun", join(repo, "harness", "launcher", "lucid_acp.ts")];
console.log(`  launcher: ${launcher.join(" ")}\n`);
const a = assets(repo);
const omp = resolveOmp(process.env, repo);
assert(omp, `omp found (${omp})`);
const ws = mkdtempSync(join(tmpdir(), "lucid-tui1-cache-"));
const started = Date.now();
/** The file's text when it changed since `started`, else null. One open file: its time and its text come from the same
 *  handle, never a check on the path and then a read of it. */
function readSince(path: string): string | null {
  let fd: number;
  try { fd = openSync(path, "r"); } catch { return null; }
  try { return fstatSync(fd).mtimeMs >= started ? readFileSync(fd, "utf8") : null; } finally { closeSync(fd); }
}

try {
  console.log("[1] the launcher's overlays, as omp resolves them");
  const argv = buildTuiArgs({ repo: a.repo, welcome: false });
  const configs = argv.flatMap((x, i) => (x === "--config" ? ["--config", argv[i + 1]!] : []));
  const get = (key: string, with_: string[] = configs) => Bun.spawnSync([omp!, "config", "get", key, ...with_], { cwd: ws }).stdout.toString().trim();
  assert(get("providers.anthropic.cacheKeepalive") === "false", "providers.anthropic.cacheKeepalive: false");
  assert(get("compaction.idleEnabled") === "false", "compaction.idleEnabled: false");
  assert(get("ask.enabled") === "true" && get("edit.mode") === get("edit.mode", []) && get("tools.approval") === get("tools.approval", []), "ask, edit mode and tool approvals are omp's own (no LUCID overlay changes them)");

  console.log("\n[2] two turns in one session through the real launcher");
  const turn = (extra: string[], prompt: string) => {
    const r = Bun.spawnSync([...launcher, "tui", "--no-engine", ...extra, "-p", prompt], { cwd: ws, env: { ...process.env, LUCID_WELCOME: "off", LUCID_BUN_BIN: process.env.LUCID_BUN_BIN ?? process.execPath }, timeout: 180_000 });
    return { code: r.exitCode, out: r.stdout.toString().trim() };
  };
  const t1 = turn([], "Reply with exactly the word: alpha");
  assert(t1.code === 0 && /alpha/i.test(t1.out), `turn 1 answered: ${t1.out.split("\n").pop()}`);
  const t2 = turn(["-c"], "Reply with exactly the word: beta");
  assert(t2.code === 0 && /beta/i.test(t2.out), `turn 2 answered: ${t2.out.split("\n").pop()}`);

  console.log("\n[3] cache reads in the session file");
  const sessions = join(homedir(), ".omp", "agent", "sessions");
  const files = readdirSync(sessions, { recursive: true }).map(String).filter((f) => f.endsWith(".jsonl")).map((f) => ({ f: join(sessions, f), text: readSince(join(sessions, f)) }))
    .filter((x) => x.text?.includes(ws));
  assert(files.length === 1, `one session file for the scratch folder (${files[0]?.f})`);
  const usages = files[0]!.text!.split("\n").filter(Boolean).map((l) => JSON.parse(l) as { message?: { role?: string; usage?: { cacheRead?: number; cacheWrite?: number; input?: number } } })
    .filter((e) => e.message?.role === "assistant" && e.message.usage).map((e) => e.message!.usage!);
  for (const [i, u] of usages.entries()) console.log(`    turn ${i + 1}: input ${u.input ?? 0}, cacheWrite ${u.cacheWrite ?? 0}, cacheRead ${u.cacheRead ?? 0}`);
  assert(usages.length >= 2, "two assistant replies recorded");
  assert((usages.at(-1)!.cacheRead ?? 0) > 0, "turn 2 read the cached prefix (cacheRead > 0)");

  console.log("\n[4] no keepalive request");
  const logs = join(homedir(), ".omp", "logs");
  let names: string[] = [];
  try { names = readdirSync(logs); } catch { /* no log folder: nothing was logged */ }
  const touched = names.some((f) => readSince(join(logs, f))?.includes("cache_touch") === true);
  assert(!touched, "omp's logs for the run name no cache_touch");
  console.log("\nP-CLI.1 cache demo passed.");
} finally {
  rmSync(ws, { recursive: true, force: true });
}
