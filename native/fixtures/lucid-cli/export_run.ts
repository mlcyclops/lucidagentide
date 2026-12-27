// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes run/<mode>.json beside this script: what the TypeScript launcher (harness/launcher/lucid_acp.ts `main`) hands
// omp in each mode. native/crates/lucid-cli/tests/golden_run.rs compares the Rust launcher with these files.
// Run from the repo root, after `bun install --frozen-lockfile`: ~/.bun/bin/bun native/fixtures/lucid-cli/export_run.ts
//
// The script makes a fixture repo, home folder and workspace in a folder beside itself and starts itself again there,
// with the fixture environment and the workspace as the working folder, as a `lucid` is started. That second process
// runs the launcher's `main` once per mode. What the launcher would start, ask or reach is replaced:
//   - the spawn records cmd, args, cwd and env and reports exit 0;
//   - the scanner probe answers as the case says, and the launcher's own step before the probe (resolveScannerEnv)
//     is done here, because the launcher skips it when its probe is replaced;
//   - the sandbox is the real resolveBackend for Linux with a bwrap that is there or not, and the proxy a fixed port;
//   - the engine is the real attachEngine with a discovery and an HTTP answer that are made up.
// Paths are written as <repo>, <home>, <ws>, <start> and <bun>, the platform's name as <platform> (README.md).
import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { userInfo } from "node:os";
import { dirname, join } from "node:path";
import { plugin } from "bun";

type Env = Record<string, string | undefined>;
interface Capabilities { browser: boolean; secretIntake: boolean; creator: boolean; codeGraphAgent: boolean }
interface Case {
  mode: string;
  argv: string[];
  /** The exit code the case is written for; another one stops the export. */
  exit: number;
  /** Why the scanner probe fails; absent: it passes. */
  preflight?: string;
  /** Files of the fixture repo that are not there. */
  absent?: string[];
  /** none: no bwrap on PATH. bwrap: a working one. required: none, and the managed policy requires one. */
  sandbox?: "none" | "bwrap" | "required";
  /** With bwrap: false when the proxy does not come up. */
  proxy?: boolean;
  /** The engine that answers the attach; absent: none is found and none starts. */
  engine?: Capabilities;
}
/** One environment as its difference to another. */
interface EnvDifference { set: Record<string, string>; changed: Record<string, { from: string; to: string }>; removed: Record<string, string> }
interface Spawned { cmd: string; args: string[]; cwd: string; env: EnvDifference }

const HEADLESS: Capabilities = { browser: false, secretIntake: false, creator: false, codeGraphAgent: false };
const WINDOW: Capabilities = { browser: true, secretIntake: true, creator: true, codeGraphAgent: true };
const CASES: Case[] = [
  { mode: "session_bare", argv: [], exit: 0 },
  { mode: "session_prompt", argv: ["-p", "x"], exit: 0 },
  { mode: "session_resume", argv: ["--resume", "fixture-session"], exit: 0 },
  { mode: "session_session_id", argv: ["--session-id", "fixture-session"], exit: 0 },
  { mode: "session_continue", argv: ["-c"], exit: 0 },
  { mode: "session_attended", argv: ["--attended"], exit: 0 },
  { mode: "session_no_engine", argv: ["--no-engine"], exit: 0 },
  { mode: "session_attached_headless", argv: [], exit: 0, engine: HEADLESS },
  { mode: "session_attached_window", argv: [], exit: 0, engine: WINDOW },
  { mode: "acp", argv: ["acp"], exit: 0 },
  { mode: "acp_isolate", argv: ["acp", "--isolate"], exit: 0 },
  { mode: "rpc", argv: ["--mode", "rpc"], exit: 0 },
  { mode: "refused_foreign_extension", argv: ["-e", "mine.ts"], exit: 2 },
  { mode: "refused_missing_overlay", argv: [], exit: 1, absent: ["harness/omp/cache_config.yml"] },
  { mode: "refused_preflight", argv: [], exit: 1, preflight: "scan timeout after 4000ms" },
  { mode: "refused_no_omp", argv: [], exit: 1, absent: ["node_modules/.bin/omp"] },
  { mode: "refused_sandbox_required", argv: [], exit: 1, sandbox: "required" },
  { mode: "sandbox_bwrap_proxy", argv: [], exit: 0, sandbox: "bwrap", proxy: true },
  { mode: "sandbox_bwrap_network_off", argv: [], exit: 0, sandbox: "bwrap", proxy: false },
];
const PROXY_PORT = 43128, ENGINE_PORT = 45990, CLIENT = "tui-0123456789abcdef";

const here = import.meta.dir;
const checkout = join(here, "..", "..", "..");
const [world, commit] = process.argv.slice(2);

if (!world) {
  // The staging commit the launcher is read at: where this branch left staging, or its head on staging itself.
  const sha = [["merge-base", "HEAD", "origin/staging/rust-integration"], ["rev-parse", "HEAD"]]
    .map((args) => Bun.spawnSync(["git", "-C", checkout, ...args]).stdout.toString().trim()).find((out) => /^[0-9a-f]{40}$/.test(out));
  if (!sha) throw new Error("no commit: run this in a git checkout");
  // Not the temp folder: under /tmp the sandbox binds LUCID's own folders a second way, and the files would say so.
  const root = realpathSync(mkdtempSync(join(here, ".world-")));
  if (root.startsWith("/tmp/")) throw new Error("this checkout lies under /tmp: run the export in one that does not");
  try {
    const home = join(root, "home"), bun = join(home, ".bun", "bin", "bun");
    // The start folder and the Bun lie in the home folder, as they do on a user's machine.
    for (const dir of [join(root, "ws"), join(home, "data"), join(home, "bin"), dirname(bun)]) mkdirSync(dir, { recursive: true });
    writeFileSync(bun, "", { mode: 0o755 });
    const env = {
      HOME: home,
      PATH: join(home, "bin"),
      TERM: "xterm-256color",
      LUCID_DATA_ROOT: join(home, "data"),
      LUCID_BUN_BIN: bun,
      BUN_OPTIONS: "--smol", // not passed on to omp
      // Engine addresses of another session, as a `lucid` started from an agent's shell has them.
      LUCID_BROWSER_URL: "http://127.0.0.1:9/inherited/browser",
      LUCID_GIT_URL: "http://127.0.0.1:9/inherited/git",
    };
    const run = Bun.spawnSync([process.execPath, import.meta.path, root, sha], { env, cwd: join(root, "ws"), stdio: ["ignore", "inherit", "inherit"] });
    if (run.exitCode !== 0) throw new Error(`the export stopped with exit ${run.exitCode}`);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
  process.exit(0);
}

// From here on: the process that was started in the fixture world.
const repo = join(world, "repo"), home = join(world, "home"), ws = join(world, "ws");
const start = join(home, "data", "omp-start"), bun = join(home, ".bun", "bin", "bun");
const given: Env = { ...process.env };

/** The fixture repo: harness/omp of this checkout, and an omp installed as the Bun shim the package manager makes. */
function makeRepo(absent: readonly string[]): void {
  rmSync(repo, { recursive: true, force: true });
  cpSync(join(checkout, "harness", "omp"), join(repo, "harness", "omp"), { recursive: true });
  const cli = join(repo, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
  mkdirSync(dirname(cli), { recursive: true });
  writeFileSync(cli, "#!/usr/bin/env bun\n", { mode: 0o755 });
  mkdirSync(join(repo, "node_modules", ".bin"));
  symlinkSync("../@oh-my-pi/pi-coding-agent/dist/cli.js", join(repo, "node_modules", ".bin", "omp"));
  for (const file of absent) rmSync(join(repo, file));
}

/** Paths and the platform's name as their placeholders, in every string of `v`. The longer path first. */
function fixed<T>(v: T): T {
  if (typeof v === "string") {
    let s: string = v;
    for (const [path, name] of [[start, "<start>"], [bun, "<bun>"], [repo, "<repo>"], [ws, "<ws>"], [home, "<home>"]] as const) s = s.split(path).join(name);
    return s.split(`platform (${process.platform})`).join("platform (<platform>)") as T;
  }
  if (Array.isArray(v)) return v.map(fixed) as T;
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fixed(x)])) as T;
  return v;
}

const sorted = <V>(o: Record<string, V>): Record<string, V> => Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)));

function difference(from: Env, to: Env): EnvDifference {
  const set: Record<string, string> = {}, changed: Record<string, { from: string; to: string }> = {}, removed: Record<string, string> = {};
  for (const [name, value] of Object.entries(to)) {
    if (value === undefined) continue;
    const before = from[name];
    if (before === undefined) set[name] = value; else if (before !== value) changed[name] = { from: before, to: value };
  }
  for (const [name, value] of Object.entries(from)) if (value !== undefined && to[name] === undefined) removed[name] = value;
  return { set: sorted(set), changed: sorted(changed), removed: sorted(removed) };
}

makeRepo([]);
// The launcher finds its repo from the folder of desktop/repo_root.ts. Here that folder is the fixture repo's.
plugin({
  name: "fixture repo",
  setup(build) {
    build.onLoad({ filter: /[\\/]desktop[\\/]repo_root\.ts$/ }, ({ path }) => {
      const text = readFileSync(path, "utf8"), own = "sourceDir: import.meta.dir";
      if (!text.includes(own)) throw new Error(`${path} no longer reads its own folder as \`${own}\``);
      return { loader: "ts", contents: text.replace(own, `sourceDir: ${JSON.stringify(join(repo, "desktop"))}`) };
    });
  },
});
// Not static imports: the launcher's files load only in the fixture world, and after the plugin above is in place.
const L = await import(join(checkout, "harness", "launcher", "lucid_acp.ts"));
const { attachEngine } = await import(join(checkout, "harness", "launcher", "tui_attach.ts"));
const { resolveBackend } = await import(join(checkout, "harness", "runs", "sandbox_exec.ts"));
if (L.repoRoot() !== repo) throw new Error(`the launcher's repo is ${L.repoRoot()}, not the fixture repo`);

rmSync(join(here, "run"), { recursive: true, force: true });
mkdirSync(join(here, "run"));
for (const c of CASES) {
  makeRepo(c.absent ?? []);
  for (const name of Object.keys(process.env)) if (!(name in given)) delete process.env[name]; // what the case before set
  process.chdir(ws);
  const calls: string[] = [];
  let stderr = "";
  let spawn: Spawned | null = null;
  const reply = c.engine && {
    clientId: CLIENT,
    env: {
      LUCID_LANE_CHANNEL: "fixture-channel-key",
      LUCID_INTERJECT_TARGET: CLIENT,
      LUCID_ENGINE_ENDPOINT: join(home, "data", "engine-endpoint.json"),
      LUCID_INTERJECT_URL: `http://127.0.0.1:${ENGINE_PORT}/api/interject`,
      LUCID_KG_RECALL_URL: `http://127.0.0.1:${ENGINE_PORT}/api/kg/recall`,
      ...(c.engine.browser ? { LUCID_BROWSER_URL: `http://127.0.0.1:${ENGINE_PORT}/api/browser` } : {}),
    },
    capabilities: c.engine,
  };
  const seams = {
    scannerProbe: async () => { calls.push("preflight"); return c.preflight ? { ok: false, reason: c.preflight } : { ok: true }; },
    spawnFn: (cmd: string, args: string[], o: { cwd: string; env: Env }) => {
      calls.push("spawn");
      spawn = { cmd, args, cwd: o.cwd, env: difference(given, o.env) };
      return { on: (ev: string, cb: (code: number) => void) => { if (ev === "exit") queueMicrotask(() => cb(0)); } };
    },
    sandbox: resolveBackend({ platform: "linux", requireIsolation: c.sandbox === "required", which: () => c.sandbox === "bwrap", probe: () => true }),
    proxyStart: async () => { calls.push("proxy"); return c.proxy ? { host: "127.0.0.1", httpPort: PROXY_PORT, httpProxyUrl: `http://127.0.0.1:${PROXY_PORT}` } : null; },
    stderr: (s: string) => { stderr += s; },
  };
  const attach = (o: { env: Env; stderr: (s: string) => void }) => {
    calls.push("attach");
    return attachEngine({
      ...o,
      find: async () => (reply ? { port: ENGINE_PORT, token: "fixture-engine-token" } : null),
      spawnEngine: async () => null,
      fetchFn: async (_url: string, init: { method: string }) => {
        if (init.method === "DELETE") calls.push("detach");
        return Response.json(init.method === "POST" ? reply : { ok: true, remaining: 1 });
      },
    });
  };
  // As the launcher's own start does (`main(process.argv.slice(2))`), the environment is the process's.
  const scanner = () => L.resolveScannerEnv(process.env, repo);
  const exit = await L.main(c.argv, process.env, {
    tui: (o: object) => { scanner(); return L.runTui({ ...o, ...seams, attach }); },
    acp: (o: object) => { scanner(); return L.runAcp({ ...o, ...seams }); },
    rpc: (o: object) => { scanner(); return L.runRpc({ ...o, ...seams }); },
  });
  if (exit !== c.exit) throw new Error(`${c.mode}: exit ${exit}, written for ${c.exit}\n${stderr}`);
  if (stderr && !stderr.endsWith("\n")) throw new Error(`${c.mode}: stderr does not end with a line end`);
  const golden = fixed({
    source: { sha: commit, launcher: "harness/launcher/lucid_acp.ts", exporter: "native/fixtures/lucid-cli/export_run.ts" },
    mode: c.mode,
    argv: c.argv,
    env: sorted(given),
    cwd: ws,
    stubs: {
      preflight: c.preflight ?? null,
      absent: c.absent ?? [],
      sandbox: c.sandbox ?? "none",
      proxy: c.sandbox === "bwrap" && c.proxy ? PROXY_PORT : null,
      engine: reply ?? null,
    },
    calls,
    spawn,
    stderr: stderr.split("\n").slice(0, -1),
    exit,
  });
  const text = `${JSON.stringify(golden, null, 1)}\n`;
  for (const path of [world, realpathSync(checkout), userInfo().homedir]) if (text.includes(path)) throw new Error(`${c.mode}: a path of this machine is in the file (${path})`);
  writeFileSync(join(here, "run", `${c.mode}.json`), text);
}
