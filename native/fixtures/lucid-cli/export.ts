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

// engine.json: what the engine attach, `job wake` and the data root lookup of the TypeScript give for fixed inputs
// (harness/launcher/tui_attach.ts, job_cli.ts, herd_cli.ts). No engine runs: `fetch` is a function here.
{
  const { attachEngine } = await import("../../../harness/launcher/tui_attach.ts");
  const { JOB_HELP, parseJobArgv, runJobCli, wakeDataRoot, wakeDiscoveryDirs } = await import("../../../harness/launcher/job_cli.ts");
  const { herdDataRoot } = await import("../../../harness/launcher/herd_cli.ts");
  type Json = Record<string, unknown>;

  const jobArgv = [
    ["wake", "job_a"], ["wake", "job_a", "--trigger", "os-task"], ["wake", "j", "--trigger", "a", "--trigger", "-b"],
    [], ["wake"], ["wake", ""], ["wake", "-x"], ["list", "job_a"], ["wake", "j", "--trigger"], ["wake", "j", "extra"],
  ].map((argv) => ({ argv, parsed: parseJobArgv(argv) }));

  const ide = "lucidagentide-desktop";
  const roots = [
    { env: {}, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: {}, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { XDG_CONFIG_HOME: "/x" }, platform: "linux", home: "/home/u", present: [`/x/${ide}`, `/x/${ide}-5400`, "/x/LucidCreator-7"], names: ["LucidCreator-7", `${ide}-5400`, `${ide}-old`, `${ide}-12`, ide] },
    { env: { LUCID_DATA_ROOT: "/d" }, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { LUCID_DATA_ROOT: "/home/u/.omp/" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "/Users/U/.OMP" }, platform: "darwin", home: "/Users/u", present: [`/Users/u/Library/Application Support/${ide}`], names: [ide, "LucidCreator"] },
    { env: { LUCID_DATA_ROOT: "/home/u/.omp///" }, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { LUCID_DATA_ROOT: "/home/u\\.omp" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "/home/U/.omp" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "/home/u/.omp/sub" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { APPDATA: "C:/Users/u/AppData/Roaming", LUCID_DATA_ROOT: "c:/users/u/.omp" }, platform: "win32", home: "C:/Users/u", present: [`C:/Users/u/AppData/Roaming/${ide}`], names: [ide] },
    { env: { XDG_CONFIG_HOME: "/home/u" }, platform: "linux", home: "/home/u", present: [], names: [".omp"] },
  ].map((c) => {
    const exists = (p: string) => (c.present as string[]).includes(p);
    return {
      ...c,
      root: herdDataRoot(c.env, c.platform, c.home, exists),
      dirs: wakeDiscoveryDirs(c.env, c.platform, c.home, exists, () => c.names),
      engineRoot: wakeDataRoot(c.env, c.platform, c.home, exists),
    };
  });

  const disc = { v: 1, pid: process.pid, port: 5999, nonce: "n".repeat(32), version: "test", flavor: "lucid", startedAt: "2026-01-01T00:00:00.000Z", token: "ui-token" };
  const vars = { LUCID_LANE_CHANNEL: "ab".repeat(32), LUCID_INTERJECT_TARGET: "cli-abc123" };
  const caps = (browser: boolean) => ({ browser, secretIntake: browser, creator: false, codeGraphAgent: true });
  const attach = [];
  for (const [name, status, reply] of [
    ["headless", 200, { clientId: "cli-abc123", env: vars, capabilities: caps(false) }],
    ["window", 200, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
    ["refused", 403, { ok: false }],
    ["stopping", 503, { ok: false, error: "engine is stopping" }],
    ["no route", 404, { ok: false }],
    ["a variable that is not LUCID's", 200, { clientId: "cli-abc123", env: { ...vars, PATH: "/evil" }, capabilities: caps(false) }],
    ["a variable that is not text", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_N: 1 }, capabilities: caps(false) }],
    ["no client id", 200, { clientId: "", env: vars, capabilities: caps(false) }],
    ["no capabilities", 200, { clientId: "cli-abc123", env: vars }],
    ["variables as a list", 200, { clientId: "cli-abc123", env: ["LUCID_A"], capabilities: caps(false) }],
    ["not an object", 200, null],
    ["a list", 200, [{ clientId: "cli-abc123", env: vars, capabilities: caps(false) }]],
    ["wrapped in data", 200, { ok: true, data: { clientId: "cli-abc123", env: vars, capabilities: caps(false) } }],
    ["no variables", 200, { clientId: "cli-abc123", capabilities: caps(false) }],
    ["variables null", 200, { clientId: "cli-abc123", env: null, capabilities: caps(false) }],
    ["an empty set of variables", 200, { clientId: "cli-abc123", env: {}, capabilities: caps(false) }],
    ["a variable in lower case", 200, { clientId: "cli-abc123", env: { lucid_a: "a" }, capabilities: caps(false) }],
    ["a variable with a space before it", 200, { clientId: "cli-abc123", env: { " LUCID_A": "a" }, capabilities: caps(false) }],
    ["the scanner's folder", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_SCANNER_DIR: "/x" }, capabilities: caps(false) }],
    ["a variable the route drops", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_WEB_READ_URL: "http://127.0.0.1:1/x" }, capabilities: caps(false) }],
    ["a variable named by the prefix alone", 200, { clientId: "cli-abc123", env: { LUCID_: "a" }, capabilities: caps(false) }],
    ["a variable without the underscore", 200, { clientId: "cli-abc123", env: { LUCIDX: "a" }, capabilities: caps(false) }],
    ["the loader's variable", 200, { clientId: "cli-abc123", env: { ...vars, LD_PRELOAD: "/x.so" }, capabilities: caps(false) }],
    ["Bun's options", 200, { clientId: "cli-abc123", env: { BUN_OPTIONS: "--preload /x.ts" }, capabilities: caps(false) }],
    ["a variable that is null", 200, { clientId: "cli-abc123", env: { LUCID_A: null }, capabilities: caps(false) }],
    ["a variable that is true", 200, { clientId: "cli-abc123", env: { LUCID_A: true }, capabilities: caps(false) }],
    ["a variable that is an object", 200, { clientId: "cli-abc123", env: { LUCID_A: { b: "c" } }, capabilities: caps(false) }],
    ["an empty variable", 200, { clientId: "cli-abc123", env: { LUCID_DEV_URL: "" }, capabilities: caps(false) }],
    ["a client id that is a number", 200, { clientId: 7, env: vars, capabilities: caps(false) }],
    ["capabilities null", 200, { clientId: "cli-abc123", env: vars, capabilities: null }],
    ["capabilities as text", 200, { clientId: "cli-abc123", env: vars, capabilities: "browser" }],
    ["capabilities as a list", 200, { clientId: "cli-abc123", env: vars, capabilities: [] }],
    ["a window that is not true", 200, { clientId: "cli-abc123", env: vars, capabilities: { browser: "true", secretIntake: 1 } }],
    ["no capability named", 200, { clientId: "cli-abc123", env: vars, capabilities: {} }],
    ["created", 201, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
    ["a well-formed reply with a refusing status", 409, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
    ["a well-formed reply with a server error", 500, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
  ] as const) {
    let stderr = "";
    const r = await attachEngine({
      env: { HOME: scratch }, pid: 4242, stderr: (s) => { stderr += s; }, find: async () => disc as never, spawnEngine: async () => null,
      fetchFn: (async () => new Response(JSON.stringify(reply), { status })) as unknown as typeof fetch,
    });
    attach.push({ name, status, reply, stderr, attached: r ? { env: r.env, notices: r.notices, secretNotice: r.secretNotice } : null });
  }
  let none = "";
  await attachEngine({ env: { HOME: scratch, LUCID_DATA_ROOT: scratch }, pid: 4242, stderr: (s) => { none += s; }, find: async () => null, spawnEngine: async () => null });
  attach.push({ name: "no engine", status: 0, reply: null, stderr: none, attached: null });

  const job = [];
  for (const c of [
    { name: "woken by a running engine", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: true, data: { fireAt: 5 } }, polls: [] as Json[] },
    { name: "refused", argv: ["wake", "job a/b", "--trigger", "os-task"], engine: true, started: true, nonce: undefined, wake: { ok: false, refused: "not-armed" }, polls: [] as Json[] },
    { name: "no engine", argv: ["wake", "job_a"], engine: false, started: false, nonce: "N", wake: {}, polls: [] as Json[] },
    { name: "a started engine stays up while another job runs or waits", argv: ["wake", "job_a"], engine: true, started: true, nonce: "N", wake: { ok: true, data: { fireAt: 0 } }, polls: [
      { running: ["job_b"], jobs: [{ id: "job_a", maxMinutes: 30, lastOutcome: "ok" }, { id: "job_b", maxMinutes: 30 }] },
      { running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "waiting" }] },
      { running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "ok" }] },
    ] },
    { name: "a window attached to the started engine", argv: ["wake", "job_a"], engine: true, started: true, nonce: "N", wake: { ok: true }, polls: [{ running: ["job_a"], uiAttached: true }] },
    { name: "an answer without ok", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { data: { fireAt: 1 } }, polls: [] as Json[] },
    { name: "ok that is null", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: null }, polls: [] as Json[] },
    { name: "ok that is zero", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: 0 }, polls: [] as Json[] },
    { name: "ok that is empty text", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: "" }, polls: [] as Json[] },
    { name: "ok that is false with a reason", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: false, refused: "outside-window" }, polls: [] as Json[] },
    { name: "an empty answer", argv: ["wake", "job_a"], engine: true, started: true, nonce: "N", wake: {}, polls: [] as Json[] },
  ]) {
    const out: string[] = [];
    const calls: { method: string; path: string; body: string; client: string | null }[] = [];
    let polled = 0, stopped = false;
    const code = await runJobCli(c.argv, {}, {
      attach: async () => (c.engine ? { engine: { port: 1, token: "t" }, stop: c.started ? async () => { stopped = true; } : null } : null),
      nonce: () => c.nonce,
      fetch: (async (url: string, init: RequestInit = {}) => {
        calls.push({ method: init.method ?? "GET", path: new URL(url).pathname, body: String(init.body ?? ""), client: new Headers(init.headers).get("x-lucid-client") });
        return Response.json(url.endsWith("/wake") ? c.wake : { ok: true, data: c.polls[Math.min(polled++, c.polls.length - 1)] });
      }) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: (l) => { out.push(l); },
    });
    job.push({ ...c, code, out, calls, stopped });
  }
  writeFileSync(join(here, "engine.json"), `${JSON.stringify({ jobHelp: JOB_HELP, jobArgv, roots, attach, job }, null, 2)}\n`);
}
