// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/preflight.ts: the Linux pull request check, before the push, in the CI runner's own image. A program the
// image lacks, or a test that only fails there, shows here instead of after a CI round.
//
// Usage: bun tools/preflight.ts [--tests] [--engine] [--base REF] [--body FILE] [--list]
//   (none)       the quick part, about 9 minutes cold, cheapest first, so a red one shows in the first minute:
//                licence headers and engine owners, the Bun tests that read the whole source tree, the UX gate, fmt,
//                cargo-deny, clippy for the Mac and for Windows (with stand-ins for their C compilers, as clippy
//                links nothing), then the Linux row of .github/workflows/rust-app.yml up to its clippy, with the
//                choice of the tests it would run, and `cargo doc -D warnings` of those crates
//   --tests      the rest of that row too: its tests, narrowed by `cargo xtask affected`, and what follows them
//   --engine     the rest of .github/workflows/engine-tests.yml too (tsc, the whole Bun suite)
//   --base REF   what the change is compared with (default origin/master; give the branch the PR goes into).
//                With uncommitted changes the whole workspace is tested, as `affected` reads commits only.
//   --body FILE  the PR body for the UX gate (default: that of the branch's open PR, as `gh pr view` gives it)
//   --list       print the steps and stop
//
// The steps are read from the workflow files, so they cannot drift from CI. Differences: `uses:` steps are what
// the image and this script provide; apt-get packages are baked into an image layer of their own (no sudo here);
// every step runs even after a failed one, so one run names everything. The installed packages of the worktree
// are hidden, as the runner's checkout has none: with them the tests that start a real omp would run among all
// the others, and in CI they run in a step of their own.
//
// Needs rootless podman and localhost/github-runner:latest (r630), and the Bun the workflow pins. The worktree and
// its clone are mounted at the same paths with `:O`: nothing written there reaches the host. Build output and
// downloads stay in ~/.cache/lucid-preflight (PREFLIGHT_CACHE), so a second run is warm.

import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { requireProgram } from "../desktop/exe_path.ts";

const REPO = join(import.meta.dir, "..");
const BASE_IMAGE = "localhost/github-runner:latest";
const TEMP = "/tmp/preflight-temp";
const BUN_IN = "/opt/preflight/bin/bun";

export interface Step {
  name?: string; id?: string; if?: string; uses?: string; run?: string; shell?: string;
  "working-directory"?: string; env?: Record<string, string>; with?: Record<string, string>;
}
interface Workflow {
  env?: Record<string, string>;
  defaults?: { run?: { "working-directory"?: string } };
  jobs: Record<string, { steps: Step[] }>;
}
export interface Context { temp: string; outputs: Record<string, Record<string, string>> }

const RUST = ".github/workflows/rust-app.yml", ENGINE = ".github/workflows/engine-tests.yml";
/** The steps of the two jobs that are among the quick checks. */
const OWNERS = "licence headers, engine owners", FMT = "fmt";
/** The other systems whose code clippy can look at from here. Their C compiler is a stand-in that writes an empty
 *  file for each output a build script asks for: nothing is linked. */
export const CROSS = ["aarch64-apple-darwin", "x86_64-pc-windows-gnu"];
export const STUBS = {
  cc: '#!/bin/sh\nwhile [ $# -gt 0 ]; do case "$1" in -o) : > "$2"; shift;; -Fo*) : > "${1#-Fo}";; esac; shift; done\n',
  ar: '#!/bin/sh\nfor a in "$@"; do case "$a" in *.a|*.lib) : >> "$a"; exit 0;; esac; done\n',
};

function crossClippy(target: string): Step {
  const var_ = (name: string) => `${name}_${target.replaceAll("-", "_")}`;
  return {
    name: `clippy for ${target}`,
    run: `cargo clippy --workspace --all-targets --all-features --locked --target ${target} -- -D warnings`,
    "working-directory": "native",
    env: Object.fromEntries((["CC", "CXX", "AR"] as const).map((v) => [var_(v), `\${{ runner.temp }}/stub/${v === "AR" ? "ar" : "cc"}`])),
  };
}

/** The value of a GitHub expression, for the few forms these two jobs use. Anything else throws: a step that
 *  cannot be decided must not be left out in silence. */
export function evaluate(expression: string, ctx: Context): unknown {
  expression = expression.replace(/^\$\{\{|\}\}$/g, "").trim();
  const tokens = expression.match(/'(?:[^']|'')*'|==|!=|&&|\|\||[!()]|\d+|[A-Za-z_][\w.-]*(?:\(\))?|\S/g) ?? [];
  const js = tokens.map((t) => {
    if (/^(==|!=|&&|\|\||[!()]|\d+)$/.test(t)) return t;
    if (t.startsWith("'")) return JSON.stringify(t.slice(1, -1).replaceAll("''", "'"));
    if (t === "always()") return "true";
    if (t === "cancelled()") return "false";
    if (t === "runner.os") return '"Linux"';
    if (t === "runner.temp") return JSON.stringify(ctx.temp);
    const output = /^steps\.([\w-]+)\.outputs\.([\w-]+)$/.exec(t);
    if (output) return JSON.stringify(ctx.outputs[output[1]!]?.[output[2]!] ?? "");
    throw new Error(`preflight cannot evaluate \`${t}\` in \`${expression}\`: teach tools/preflight.ts about it`);
  });
  return new Function(`return (${js.join(" ")});`)();
}

const filled = (text: string, ctx: Context) => text.replace(/\$\{\{(.*?)\}\}/g, (_, e: string) => String(evaluate(e.trim(), ctx)));

/** The packages the job's `sudo apt-get install` lines name: they go into the image layer. */
export function aptPackages(steps: Step[]): string[] {
  const lines = steps.flatMap((s) => s.run?.match(/apt-get install[^\n&|;]*/g) ?? []);
  return [...new Set(lines.flatMap((l) => l.split(/\s+/).slice(2).filter((w) => w && !w.startsWith("-"))))].sort();
}

export interface Planned { check: string; file: Workflow; step: Step }

function job(path: string, name: string): { file: Workflow; steps: Step[] } {
  const file = Bun.YAML.parse(readFileSync(join(REPO, path), "utf8")) as Workflow;
  const steps = file.jobs[name]?.steps;
  if (!steps) throw new Error(`${path}: no job ${name}`);
  return { file, steps };
}

/** Without `--tests` the Linux row ends here. */
const QUICK_ENDS = "clippy (-D warnings)";

/** The Bun tests that hold every source file to a rule, whoever wrote it. Seconds, and they need no package. */
const TREE_TESTS = [
  "desktop/spawn_bare_name.test.ts", "desktop/start_folder_sites.test.ts", "tools/engine_owners.test.ts",
  "tools/parity_owners.test.ts", "tools/parity_inventory_check.test.ts", "tools/parity_engine_boundary.test.ts",
];

/** `cargo doc` of the crates the tests were chosen for. With `--tests` the row's own step documents them all. */
const QUICK_DOC: Step = {
  name: "doc (-D warnings) of the affected crates",
  if: "steps.tests.outputs.scope != 'none'",
  env: { RUSTDOCFLAGS: "-D warnings" },
  run: `p='\${{ steps.tests.outputs.packages }}'
if [ "$p" = '*' ]; then cargo doc --workspace --no-deps --locked; else cargo doc --no-deps --locked $(printf -- '-p %s ' \${p//,/ }); fi`,
};

/** Every step that runs a command, in the order of preflight: the cheapest checks first. */
export function plan(engine: boolean, base: string, tests: boolean): Planned[] {
  const of = (check: string, path: string, name: string, keep: (s: Step) => boolean = () => true): Planned[] => {
    const { file, steps } = job(path, name);
    return steps.filter((s) => s.run && keep(s)).map((step) => ({ check, file, step }));
  };
  const owners = of("owners", ENGINE, "engine", (s) => s.name === OWNERS);
  if (!owners.length) throw new Error(`${ENGINE}: no step "${OWNERS}"`);
  const rust = of("rust", RUST, "test", (s) => s.name !== FMT);
  const end = rust.findIndex((p) => p.step.name === QUICK_ENDS);
  if (end < 0) throw new Error(`${RUST}: no step "${QUICK_ENDS}"`);
  return [
    ...owners,
    { check: "tree", file: { jobs: {} }, step: { name: "Bun tests that read the whole source tree", run: `bun test ${TREE_TESTS.map((t) => `./${t}`).join(" ")}`, "working-directory": "." } },
    // .github/workflows/ux-gate.yml asks GitHub for the stack of a PR; before the push there is the branch.
    { check: "ux", file: { jobs: {} }, step: { name: "UX gate", run: `bun tools/ux_pr_gate.ts --base '${base}'`, "working-directory": "." } },
    ...of("fmt", RUST, "test", (s) => s.name === FMT),
    ...of("deny", RUST, "deny"),
    ...CROSS.map((t) => ({ check: "cross", file: { env: job(RUST, "test").file.env, jobs: {} }, step: crossClippy(t) })),
    ...(tests ? rust : [...rust.slice(0, end + 1), { check: "rust", file: job(RUST, "test").file, step: QUICK_DOC }]),
    ...(engine ? of("engine", ENGINE, "engine", (s) => s.name !== OWNERS) : []),
  ];
}

const sh = (argv: string[], cwd = REPO) => {
  const r = Bun.spawnSync(argv, { cwd, stderr: "inherit" });
  if (r.exitCode !== 0) throw new Error(`${argv.join(" ")}: exit ${r.exitCode}`);
  return r.stdout.toString().trim();
};

/** In the container: one step after the other. With `whole`, every test of the workspace. */
function inside(steps: Planned[], base: string, whole: boolean): number {
  mkdirSync(process.env.HOME!, { recursive: true, mode: 0o700 });
  mkdirSync(join(TEMP, "stub"), { recursive: true });
  for (const [name, text] of Object.entries(STUBS)) writeFileSync(join(TEMP, "stub", name), text, { mode: 0o755 });
  const results: { name: string; ok: boolean; seconds: number }[] = [];
  const contexts: Record<string, Context> = {};
  let path = process.env.PATH!;
  for (const [i, { check, file, step }] of steps.entries()) {
    const ctx = (contexts[check] ??= { temp: TEMP, outputs: {} });
    // sudo apt-get is the image layer's work.
    if (/\bapt-get\b/.test(step.run!)) continue;
    if (step.if && !evaluate(step.if, ctx)) continue;
    const name = `${check}: ${step.name ?? step.id ?? step.run!.split("\n")[0]}`;
    console.log(`\n=== ${name}`);
    const out = join(TEMP, `output-${i}`), summary = join(TEMP, `summary-${i}`), paths = join(TEMP, `path-${i}`), script = join(TEMP, "step.sh");
    for (const f of [out, summary, paths]) writeFileSync(f, "");
    // The one expression that needs GitHub's event: what the change is compared with.
    writeFileSync(script, check === "rust" && step.id === "tests" ? `cargo xtask affected ${whole ? "" : `'${base}'`}` : filled(step.run!, ctx));
    const env = Object.fromEntries(Object.entries({ ...file.env, ...step.env }).map(([k, v]) => [k, filled(String(v), ctx)]));
    const started = performance.now();
    const r = Bun.spawnSync(["bash", "--noprofile", "--norc", "-eo", "pipefail", script], {
      cwd: resolve(REPO, filled(step["working-directory"] ?? file.defaults?.run?.["working-directory"] ?? ".", ctx)),
      env: { ...process.env, PATH: path, RUNNER_TEMP: TEMP, GITHUB_OUTPUT: out, GITHUB_STEP_SUMMARY: summary, GITHUB_PATH: paths, GITHUB_ENV: join(TEMP, "env"), ...env },
      stdin: "ignore", stdout: "inherit", stderr: "inherit",
    });
    const ok = r.exitCode === 0, seconds = (performance.now() - started) / 1000;
    if (!ok) console.log(`\n--- FAILED: ${name}`);
    results.push({ name, ok, seconds });
    const lines = (f: string) => readFileSync(f, "utf8").split("\n").filter(Boolean);
    if (step.id) ctx.outputs[step.id] = Object.fromEntries(lines(out).filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));
    path = [...lines(paths).reverse(), path].join(":");
    appendFileSync(join(TEMP, "summary"), readFileSync(summary));
  }
  const summaries = existsSync(join(TEMP, "summary")) ? readFileSync(join(TEMP, "summary"), "utf8") : "";
  console.log(`\n${summaries}`);
  for (const r of results) console.log(`${r.ok ? "ok    " : "FAILED"} ${r.seconds.toFixed(0).padStart(5)} s  ${r.name}`);
  const failed = results.filter((r) => !r.ok).length;
  const again = unsteady(summaries);
  if (again.length) console.log(`\npassed only when run again:\n${again.map((t) => `  ${t}`).join("\n")}`);
  const also = again.length ? `, ${again.length} unsteady (named above)` : "";
  console.log(failed ? `preflight: ${failed} step(s) FAILED${also}` : `preflight: ${results.length} steps passed${also}`);
  return failed ? 1 : 0;
}

/** The tests that passed only when run again, from what `cargo xtask test-queue` and tools/engine_tests.ts add to a
 *  step's summary. */
export function unsteady(summary: string): string[] {
  const names: string[] = [];
  // test-queue: "package program-hash: exit status: N" for each program, its failed tests indented below.
  for (const [, block] of summary.matchAll(/^### Unsteady: .*\n\n```text\n([\s\S]*?)\n```$/gm)) {
    for (const entry of block!.split(/\n(?=\S)/)) {
      const program = entry.split("\n")[0]!.replace(/-[0-9a-f]+(\.exe)?: .*$/, "");
      const tests = [...entry.matchAll(/^  test (\S+) \.\.\. FAILED$/gm)].map((m) => `${program} ${m[1]}`);
      names.push(...(tests.length ? tests : [program]));
    }
  }
  // Engine tests: "UNSTEADY: ... (n):", then "  file: name" for each.
  for (const [, block] of summary.matchAll(/^UNSTEADY: .*\n((?:  .*\n)+)/gm)) names.push(...block!.trimEnd().split("\n").map((l) => l.trim()));
  return names;
}

/** The Bun of the version the workflow pins: the image has none. */
function pinnedBun(version: string): string {
  const candidates = [process.env.PREFLIGHT_BUN, join(homedir(), `.cache/bun${version.replaceAll(".", "")}/bun`), process.execPath];
  for (const c of candidates) {
    if (c && existsSync(c) && Bun.spawnSync([c, "--version"]).stdout.toString().trim() === version) return realpathSync(c);
  }
  throw new Error(`preflight needs Bun ${version}, the version CI runs: put it at ${candidates[1]} or name it in PREFLIGHT_BUN`);
}

/** The runner's image with the job's apt packages and the standard libraries of the other systems, built once per
 *  base image and list. */
function image(packages: string[], toolchain: string): string {
  const base = sh(["podman", "image", "inspect", "--format", "{{.Id}}", BASE_IMAGE]);
  const containerfile = `FROM ${BASE_IMAGE}\nUSER root\nRUN apt-get update && apt-get install -y --no-install-recommends ${packages.join(" ")}\nUSER runner\nRUN rustup target add --toolchain ${toolchain} ${CROSS.join(" ")}\n`;
  const tag = `localhost/lucid-preflight:${createHash("sha256").update(base + containerfile).digest("hex").slice(0, 16)}`;
  if (Bun.spawnSync(["podman", "image", "exists", tag]).exitCode !== 0) {
    const empty = mkdtempSync(join(tmpdir(), "preflight-image-"));
    const r = Bun.spawnSync(["podman", "build", "--pull=never", "-t", tag, "-f", "-", empty], { stdin: new TextEncoder().encode(containerfile), stdout: "inherit", stderr: "inherit" });
    rmSync(empty, { recursive: true, force: true });
    if (r.exitCode !== 0) throw new Error("podman build failed");
  }
  return tag;
}

/** The `podman run` of one preflight. `clone` is the folder that holds the worktree's git data, `hidden` are the
 *  worktree's folders of installed packages: each gets the empty folder of the same name in `cache` over it. */
export function podmanRun(o: { tag: string; worktree: string; clone: string; cache: string; hidden: string[]; bun: string; uid: number; gid: number; body: string; args: string[] }): string[] {
  const overlays = [...new Set([o.clone, o.worktree])].flatMap((dir) => ["-v", `${dir}:${dir}:O`]);
  const kept: [string, string][] = [
    ...["native/target", "native/lucid-scanner/target", "native/lucid-holder/target"].map((t): [string, string] => [t.replaceAll("/", "-"), join(o.worktree, t)]),
    ...o.hidden.map((d): [string, string] => [d.replaceAll("/", "-"), join(o.worktree, d)]),
    ["cargo", "/cache/cargo"], ["bun", "/cache/bun"],
  ];
  return [
    "podman", "run", "--rm", "--init", "--userns=keep-id", "--user", `${o.uid}:${o.gid}`, "--security-opt", "seccomp=unconfined",
    // What a runner has (github-runner@.container).
    "--cpus=16", "--memory=24g", "--memory-swap=24g", "--pids-limit=4096", "--cpu-shares=512",
    ...overlays,
    ...kept.flatMap(([from, to]) => ["-v", `${join(o.cache, from)}:${to}`]),
    "-v", `${o.bun}:${BUN_IN}:ro`,
    "-e", "CI=true", "-e", "GITHUB_ACTIONS=true", "-e", `PR_BODY=${o.body}`, "-e", "HOME=/tmp/home", "-e", "CARGO_HOME=/cache/cargo", "-e", "BUN_INSTALL_CACHE_DIR=/cache/bun",
    "-e", `PATH=${dirname(BUN_IN)}:/usr/local/cargo/bin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`,
    "-w", o.worktree, o.tag, BUN_IN, "tools/preflight.ts", "--inside", ...o.args,
  ];
}

function main(): number {
  const { values } = parseArgs({ options: { tests: { type: "boolean" }, engine: { type: "boolean" }, base: { type: "string" }, body: { type: "string" }, list: { type: "boolean" }, inside: { type: "boolean" }, whole: { type: "boolean" } } });
  const base = values.base ?? "origin/master";
  const steps = plan(!!values.engine, base, !!values.tests);
  if (values.inside) return inside(steps, base, !!values.whole);
  // Of all steps, so that the quick run and the one with the tests use one image.
  const packages = aptPackages(plan(!!values.engine, base, true).map((p) => p.step));
  if (values.list) {
    console.log(`apt: ${packages.join(" ")}`);
    for (const { check, step } of steps) console.log(`${check}: ${step.name ?? step.id ?? step.run!.split("\n")[0]}${step.if ? `  [if ${step.if}]` : ""}`);
    return 0;
  }
  const bun = pinnedBun(job(RUST, "test").steps.find((s) => s.uses?.startsWith("oven-sh/setup-bun@"))!.with!["bun-version"]!);
  const git = requireProgram("git");
  const whole = sh([git, "status", "--porcelain"]) !== "";
  if (whole && values.tests) console.log("preflight: uncommitted changes, so the whole workspace is tested (commit to narrow it)");
  if (!values.tests) console.log("preflight: the quick part; the Rust tests run with --tests");
  const body = values.body ? readFileSync(values.body, "utf8") : openPrBody();
  const worktree = sh([git, "rev-parse", "--show-toplevel"]);
  const common = sh([git, "rev-parse", "--path-format=absolute", "--git-common-dir"]);
  const cache = process.env.PREFLIGHT_CACHE ?? join(homedir(), ".cache/lucid-preflight");
  const hidden = sh([git, "ls-files", "--others", "--ignored", "--exclude-standard", "--directory"], worktree)
    .split("\n").filter((d) => /(^|\/)node_modules\/$/.test(d)).map((d) => d.slice(0, -1));
  // Empty each time, as after the runner's checkout.
  for (const d of hidden) rmSync(join(cache, d.replaceAll("/", "-")), { recursive: true, force: true });
  for (const dir of ["native-target", "native-lucid-scanner-target", "native-lucid-holder-target", "cargo", "bun", ...hidden]) mkdirSync(join(cache, dir.replaceAll("/", "-")), { recursive: true });
  const argv = podmanRun({
    tag: image(packages, job(RUST, "test").file.env!.RUSTUP_TOOLCHAIN!), worktree, clone: common.endsWith("/.git") ? dirname(common) : common, cache, hidden, bun, uid: process.getuid!(), gid: process.getgid!(), body,
    args: [...(values.tests ? ["--tests"] : []), ...(values.engine ? ["--engine"] : []), ...(whole ? ["--whole"] : []), `--base=${base}`],
  });
  return Bun.spawnSync(argv, { stdin: "ignore", stdout: "inherit", stderr: "inherit" }).exitCode;
}

/** The body of the branch's open PR, or nothing: then the UX gate says what the change needs in it. */
function openPrBody(): string {
  try {
    const r = Bun.spawnSync([requireProgram("gh"), "pr", "view", "--json", "body", "--jq", ".body"], { cwd: REPO, stdout: "pipe", stderr: "ignore" });
    return r.exitCode === 0 ? r.stdout.toString() : "";
  } catch {
    return ""; // no gh on this machine
  }
}

if (import.meta.main) process.exit(main());
