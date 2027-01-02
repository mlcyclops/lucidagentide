// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/engine_tests.ts: the first-party TypeScript tests (the scope of `make test-harness`), several test files
// side by side, for the pull request gate of staging (.github/workflows/engine-tests.yml).
//
// One `bun test` over the whole tree takes about 9.5 minutes on the CI host, nearly all of it waiting: the files run
// one after another in one process. Here the files are cut into small batches and each batch is its own `bun test`
// process with its own temp folder and, on Linux, its own network namespace with only loopback up: no test reaches
// the network, and two batches never meet on a port.
//
// The scope is defined by EXCLUSION (Makefile TEST_IGNORES, ADR-0303), never by a positional pattern: every tracked
// or new test file outside the ignored trees is run, each handed to bun as an exact `./path`, and the report of each
// batch has to name exactly the files it was given.
//
// A test that failed only because a wait ran out runs once more, its file alone, after all batches (as `cargo xtask
// test-queue` does for Rust): one that passes there needed more of the machine than it got and is named as unsteady,
// one that fails again is red. No second run for a failed expectation or a thrown error, for a test that looks for a
// race, nor when more than a few files failed.
//
// A skipped test is only accepted with a reason: tools/engine_tests_left_out.json names each one. A skip that no
// entry names fails the run, so a test cannot fall silent unseen. At the end: how many ran, how many were left
// out and why, the ten slowest files.
//
// Usage: bun tools/engine_tests.ts [--jobs N] [--host-network]
//   --jobs N         N batches side by side (default: the CPUs, at most 4)
//   --host-network   where no network namespace can be made (not Linux, or `unshare -rn` refused): run anyway, one
//                    batch at a time, on the host's own network. Without it such a host is an error: tests that
//                    start an engine take fixed loopback ports and would meet whatever else runs there.

import { dlopen, ptr } from "bun:ffi";
import { appendFileSync, mkdirSync, mkdtempSync, openSync, closeSync, readFileSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { gitExe } from "../harness/runs/sandbox_exec.ts";

const REPO = join(import.meta.dir, "..");
/** The trees whose tests are not this gate's to run. Kept equal to the Makefile's TEST_IGNORES by a test. */
export const IGNORES = ["desktop/release/**", "vendor/**", "lucidaddon_audit/**"];
/** What `bun test` takes for a test file. */
const TEST_FILE = /(?:\.test|_test|\.spec|_spec)\.(?:js|jsx|ts|tsx|mjs|cjs|mts|cts)$/;
const BATCH = 12;
/** Loaded CI hosts starve real-I/O tests past bun's 5 s default, as on the Windows gate (ci.yml). */
const TEST_TIMEOUT_MS = 30_000;
/** Far over the slowest batch (under three minutes). The job itself ends after 20 minutes. */
const BATCH_TIMEOUT_MS = 15 * 60_000;

/** `wait`: it failed, and only because a wait ran out. */
export interface Case { file: string; name: string; state: "passed" | "failed" | "skipped"; wait?: true }
/** One reason for skipped tests of one file. `match`: a part of the test's full name ("describe > test"), or
 *  several. An entry never covers a whole file: a skip its `match` does not name fails the run. */
export interface LeftOut { file: string; match: string | string[]; reason: string }

const unescapeXml = (s: string): string =>
  s.replace(/&(quot|apos|lt|gt|amp|#(\d+));/g, (_, n: string, code?: string) => (code ? String.fromCharCode(Number(code)) : ({ quot: '"', apos: "'", lt: "<", gt: ">", amp: "&" })[n]!));

/** What a thrown error of a wait that ran out says (native/xtask/src/queue.rs WAITS). */
const WAITED = /timed out|timeout|in time|still waiting|deadline has elapsed/i;

/** Bun's own time limit of a test, or a plain error that says a wait ran out. An expectation that failed is an
 *  AssertionError and a crash has another type: neither is a matter of a busy machine. */
function waited(chunk: string): boolean {
  const failures = [...chunk.matchAll(/<(?:failure|error)\b([^>]*)>/g)].map((m) => m[1]!);
  return failures.length > 0 && failures.every((a) => {
    const type = /\btype="([^"]*)"/.exec(a)?.[1];
    return type === "TimeoutError" || (type === "Error" && WAITED.test(unescapeXml(/\bmessage="([^"]*)"/.exec(a)?.[1] ?? "")));
  });
}

/** A bun junit report: seconds per test file, and every test with how it ended. */
export function parseJunit(xml: string): { seconds: Map<string, number>; cases: Case[] } {
  const seconds = new Map<string, number>();
  for (const m of xml.matchAll(/<testsuite name="([^"]*)" file="([^"]*)"[^>]*? time="([^"]*)"/g)) {
    if (m[1] === m[2]) seconds.set(unescapeXml(m[1]!), Number(m[3]));
  }
  const cases: Case[] = [];
  for (const chunk of xml.split("<testcase ").slice(1)) {
    const head = /^name="([^"]*)" classname="([^"]*)"[^>]*? file="([^"]*)"/.exec(chunk);
    if (!head) throw new Error(`unreadable testcase in the junit report: ${chunk.slice(0, 120)}`);
    const name = [head[2]!, head[1]!].filter(Boolean).map(unescapeXml).join(" > ");
    const state = chunk.includes("<failure") || chunk.includes("<error") ? "failed" : chunk.includes("<skipped") ? "skipped" : "passed";
    cases.push({ file: unescapeXml(head[3]!), name, state, ...(state === "failed" && waited(chunk) ? { wait: true as const } : {}) });
  }
  return { seconds, cases };
}

/** The reason a skipped test is left out, or null when no entry names it. */
export function reasonFor(c: Case, rules: LeftOut[]): string | null {
  return rules.find((r) => r.file === c.file && [r.match].flat().some((m) => m !== "" && c.name.includes(m)))?.reason ?? null;
}

/** Every test file of the gate: tracked or new, not ignored by git, outside IGNORES. */
export function testFiles(repo = REPO): string[] {
  const out = Bun.spawnSync([gitExe(), "-C", repo, "ls-files", "--cached", "--others", "--exclude-standard", "-z"]);
  if (out.exitCode !== 0) throw new Error(`git ls-files failed: ${out.stderr.toString()}`);
  const ignored = IGNORES.map((p) => p.replace(/\*\*$/, ""));
  return out.stdout.toString().split("\0").filter((f) => TEST_FILE.test(f) && !f.split("/").includes("node_modules") && !ignored.some((p) => f.startsWith(p))).sort();
}

/** A namespace with no network but loopback, where the host allows one (Linux, unprivileged user namespaces).
 *  `unshare -rn` makes the caller root of the new namespace, which it has to be to bring loopback up; the tests
 *  then run one user namespace further in, as the caller's own user again, so that file modes bind them and no
 *  test takes itself for root. */
export function offlinePrefix(): { prefix: string[] } | { lacks: string } {
  if (process.platform !== "linux") return { lacks: `network namespaces are a Linux feature; this is ${process.platform}` };
  // Loopback is brought up by this file itself (--lo-up): the runner image has no `ip`.
  const loUp = [process.execPath, import.meta.path, "--lo-up"];
  const script = '"$1" "$2" "$3" && u=$4 g=$5 && shift 5 && exec unshare -U --map-user="$u" --map-group="$g" -- "$@"';
  const prefix = ["unshare", "-rn", "sh", "-c", script, "sh", ...loUp, String(process.getuid!()), String(process.getgid!())];
  // Each step alone, in the order the prefix takes them: the first that fails is what the host lacks.
  const steps: [string, string[]][] = [
    ["a user and network namespace for this user (`unshare -rn`)", ["unshare", "-rn", "true"]],
    ["the right to bring loopback up inside it", ["unshare", "-rn", ...loUp]],
    ["a second user namespace inside it (`unshare -U --map-user`, util-linux 2.34 or later)", [...prefix, "true"]],
  ];
  for (const [what, argv] of steps) {
    let said: string;
    try {
      const r = Bun.spawnSync(argv, { stdout: "ignore", stderr: "pipe" });
      if (r.exitCode === 0) continue;
      said = r.stderr.toString().trim() || `exit ${r.exitCode}`;
    } catch (e) { said = e instanceof Error ? e.message : String(e); }
    return { lacks: `${what}. \`${argv.slice(0, 6).join(" ")}\` said: ${said.split("\n")[0]}` };
  }
  return { prefix };
}

/** `ip link set lo up` without iproute2: SIOCSIFFLAGS on "lo", run as root of a fresh network namespace. */
function loopbackUp(): number {
  const { symbols: c } = dlopen("libc.so.6", {
    socket: { args: ["i32", "i32", "i32"], returns: "i32" },
    ioctl: { args: ["i32", "u64", "ptr"], returns: "i32" },
  });
  const ifreq = new Uint8Array(40); // char ifr_name[16]; short ifr_flags; padding
  ifreq.set(new TextEncoder().encode("lo"));
  new DataView(ifreq.buffer).setInt16(16, 0x1 | 0x8 | 0x40, true); // IFF_UP | IFF_LOOPBACK | IFF_RUNNING
  const fd = c.socket(2, 2, 0); // AF_INET, SOCK_DGRAM
  if (fd < 0 || c.ioctl(fd, 0x8914, ptr(ifreq)) !== 0) { // SIOCSIFFLAGS
    console.error("engine tests: could not bring loopback up (socket or SIOCSIFFLAGS refused)");
    return 1;
  }
  return 0;
}

interface BatchResult { index: number; files: string[]; exit: number | null; log: string; seconds: Map<string, number>; cases: Case[]; problems: string[] }

async function runBatch(index: number, files: string[], work: string, prefix: string[]): Promise<BatchResult> {
  const dir = join(work, `batch-${index}`);
  mkdirSync(join(dir, "tmp"), { recursive: true });
  const xml = join(dir, "junit.xml"), logPath = join(dir, "log.txt");
  const log = openSync(logPath, "w");
  const child = Bun.spawn(
    [...prefix, process.execPath, "test", "--timeout", String(TEST_TIMEOUT_MS), "--max-concurrency", "8", "--reporter=junit", `--reporter-outfile=${xml}`, ...files.map((f) => `./${f}`)],
    { cwd: REPO, env: { ...process.env, CI: "true", TMPDIR: join(dir, "tmp") }, stdin: "ignore", stdout: log, stderr: log, timeout: BATCH_TIMEOUT_MS, killSignal: "SIGKILL" },
  );
  const exit = await child.exited;
  closeSync(log);
  const problems: string[] = [];
  let seconds = new Map<string, number>(), cases: Case[] = [];
  try { ({ seconds, cases } = parseJunit(readFileSync(xml, "utf8"))); }
  catch (e) { problems.push(`no readable report: ${e instanceof Error ? e.message : String(e)}`); }
  if (child.signalCode) problems.push(`ended by ${child.signalCode}${child.killed ? ` (over ${BATCH_TIMEOUT_MS / 60_000} minutes)` : ""}`);
  const ran = new Set(seconds.keys());
  for (const f of files) if (!ran.has(f)) problems.push(`not run: ${f}`);
  for (const f of ran) if (!files.includes(f)) problems.push(`run but not asked for: ${f}`);
  if (exit !== 0 && !problems.length && !cases.some((c) => c.state === "failed")) problems.push(`bun test exited ${exit} with no failed test (an error outside a test; see the log above)`);
  const said = readFileSync(logPath, "utf8");
  // Also beside a failed test: that one may pass its second run, and this must not go with it.
  if (said.includes("\n# Unhandled error between tests\n")) problems.push("an error between tests (see the log above)");
  return { index, files, exit, log: said, seconds, cases, problems };
}

/** More failed files than this are no matter of a busy machine (native/xtask/src/queue.rs FEW). */
export const FEW = 5;
/** One loss in many rounds is what such a test is there to find, and the loss can show as a wait. Matched against
 *  the words of a file or test name. */
const RACE = /\b(?:race|races|racing|concurrent|concurrently|lost|at once|same time|two processes|two writers)\b/i;
const looksForRaces = (name: string): boolean => RACE.test(name.replace(/[^a-z0-9]+/gi, " "));

/** Runs the file of each failed test that may run again once more, alone, and parts the failed tests into those that
 *  failed (again) and those that passed there. */
export async function again(failed: Case[], run: (file: string) => Promise<Pick<BatchResult, "cases" | "problems" | "log">>): Promise<{ still: Case[]; unsteady: Case[] }> {
  const still: Case[] = [], unsteady: Case[] = [];
  const files = [...new Set(failed.map((c) => c.file))];
  const few = files.length <= FEW;
  for (const file of files) {
    const mine = failed.filter((c) => c.file === file);
    const chance = few ? mine.filter((c) => c.wait && !looksForRaces(c.file) && !looksForRaces(c.name)) : [];
    still.push(...mine.filter((c) => !chance.includes(c)));
    if (!chance.length) continue;
    const r = await run(file);
    if (r.log) console.log(`\n--- alone: ${file}\n${r.log.trimEnd()}`);
    for (const c of chance) {
      // Two tests of one file may share a name: then all of them have to pass.
      const same = r.cases.filter((x) => x.name === c.name);
      (!r.problems.length && same.length && same.every((x) => x.state === "passed") ? unsteady : still).push(c);
    }
  }
  return { still, unsteady };
}

async function main(): Promise<number> {
  const { values } = parseArgs({ options: { jobs: { type: "string" }, "host-network": { type: "boolean" }, "lo-up": { type: "boolean" } } });
  if (values["lo-up"]) return loopbackUp();
  const jobs = Math.max(1, Number(values.jobs) || Math.min(4, availableParallelism()));
  const rules = JSON.parse(readFileSync(join(import.meta.dir, "engine_tests_left_out.json"), "utf8")) as LeftOut[];
  const files = testFiles();
  const offline = values["host-network"] ? { prefix: [] } : offlinePrefix();
  if ("lacks" in offline) {
    const say = `engine tests: nothing was run. The tests run without a network, and this host lacks ${offline.lacks}`;
    console.error(`${process.env.GITHUB_ACTIONS ? "::error title=Engine tests did not run::" : ""}${say}`);
    console.error("--host-network runs them on the host's own network instead, one batch at a time.");
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### Engine tests\n\n${say}\n`);
    return 2;
  }
  const prefix = offline.prefix;
  // Without a namespace of their own, batches would share the host's loopback ports: then one at a time.
  const side = prefix.length ? jobs : 1;
  const network = prefix.length ? "none (a network namespace per batch, loopback only)" : "THE HOST'S (--host-network)";
  console.log(`engine tests: ${files.length} test files, ${side} batches of ${BATCH} side by side, network: ${network}`);

  const work = mkdtempSync(join(tmpdir(), "engine-tests-"));
  const started = performance.now();
  const queue: string[][] = [];
  for (let i = 0; i < files.length; i += BATCH) queue.push(files.slice(i, i + BATCH));
  const results: BatchResult[] = [];
  let next = 0;
  await Promise.all(Array.from({ length: side }, async () => {
    for (let i = next++; i < queue.length; i = next++) {
      const r = await runBatch(i, queue[i]!, work, prefix);
      results.push(r);
      const bad = r.problems.length || r.cases.some((c) => c.state === "failed");
      console.log(`${process.env.GITHUB_ACTIONS ? "::group::" : "--- "}batch ${i + 1}/${queue.length}${bad ? " FAILED" : ""}: ${r.files[0]} .. ${r.files[r.files.length - 1]}`);
      console.log(r.log.trimEnd());
      if (process.env.GITHUB_ACTIONS) console.log("::endgroup::");
    }
  }));
  const cases = results.flatMap((r) => r.cases);
  let index = queue.length;
  const { still: failed, unsteady } = await again(cases.filter((c) => c.state === "failed"), (file) => runBatch(index++, [file], work, prefix));
  const wall = (performance.now() - started) / 1000;
  rmSync(work, { recursive: true, force: true });
  const skipped = cases.filter((c) => c.state === "skipped").map((c) => ({ c, reason: reasonFor(c, rules) }));
  const unnamed = skipped.filter((s) => s.reason === null);
  const problems = results.flatMap((r) => r.problems.map((p) => `batch ${r.index + 1}: ${p}`));
  const passed = cases.length - failed.length - skipped.length; // the unsteady ones passed, the second time
  const slowest = results.flatMap((r) => [...r.seconds]).sort((a, b) => b[1] - a[1]).slice(0, 10);
  const ranFiles = results.reduce((n, r) => n + r.seconds.size, 0);

  const lines: string[] = [
    `engine tests: ${ranFiles} of ${files.length} files; ${cases.length} tests: ${passed + failed.length} ran (${passed} passed, ${failed.length} failed), ${skipped.length} left out; ${Math.floor(wall / 60)}m${String(Math.round(wall % 60)).padStart(2, "0")}s, ${side} side by side, network: ${network}`,
    "",
    `left out (${skipped.length}), by reason:`,
  ];
  const byReason = new Map<string, Case[]>();
  for (const s of skipped) byReason.set(s.reason ?? "NO REASON NAMED", [...(byReason.get(s.reason ?? "NO REASON NAMED") ?? []), s.c]);
  for (const [reason, list] of byReason) {
    lines.push(`  ${reason} (${list.length})`);
    for (const c of list) lines.push(`    ${c.file}: ${c.name}`);
  }
  lines.push("", "ten slowest files:");
  for (const [f, s] of slowest) lines.push(`  ${s.toFixed(1).padStart(6)}s  ${f}`);
  if (unsteady.length) lines.push("", `UNSTEADY: passed only when run again alone (${unsteady.length}):`, ...unsteady.map((c) => `  ${c.file}: ${c.name}`));
  if (failed.length) lines.push("", `failed (${failed.length}):`, ...failed.map((c) => `  ${c.file}: ${c.name}`));
  if (unnamed.length) lines.push("", `${unnamed.length} skipped with NO REASON NAMED (listed above): add an entry with the reason to tools/engine_tests_left_out.json, or make the test run`);
  if (problems.length) lines.push("", `problems (${problems.length}):`, ...problems.map((p) => `  ${p}`));
  console.log(`\n${lines.join("\n")}`);
  if (process.env.GITHUB_ACTIONS) for (const c of unsteady) console.log(`::warning title=Unsteady test::${c.file}: ${c.name.replaceAll("%", "%25")}`);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### Engine tests\n\n\`\`\`text\n${lines.join("\n")}\n\`\`\`\n`);
  return failed.length || unnamed.length || problems.length ? 1 : 0;
}

if (import.meta.main) process.exit(await main());
