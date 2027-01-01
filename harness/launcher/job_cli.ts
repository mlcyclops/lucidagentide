// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli.ts - P-WAKE.1 (ADR-0483 item 1): `lucid job wake <jobId> [--trigger <name>]`, the ONE
// command an OS task or a cloud agent runs. It never starts omp: it finds a verified engine through the discovery
// file and the nonce handshake (ADR-0419/0305), starts LUCID's own headless engine if none answers, and asks it
// to wake the job on the UI-token route POST /api/jobs/<id>/wake. The engine decides; this process carries the job
// id, the trigger name and the job's wake nonce, which it reads from the user's 0600 job store (never from argv:
// any local user can read a process's argv with `ps`). An engine this command started is stopped again once no job
// is running or waiting for a busy lane (bounded by each such job's maxMinutes cap), and never when a desktop
// window has attached to it meanwhile. It is stopped through its authenticated POST /api/engine/shutdown, so the
// engine stops its lanes itself (a signal is a hard terminate on Windows); a kill is only the fallback.
//
// Which engines it looks for: the one on the desktop app's userData (Electron starts its engine with LUCID_DATA_ROOT
// set to it; an OS task runs with no such variable), those on every other instance's (`<name>-<port>`, the Creator
// flavor's) and on ~/.omp, each through that data folder's key in ~/.lucid-engine. What it starts when none answers: bin/lucid-engine in a packaged install (resolveEngineSpawn, as the
// desktop app does), `bun desktop/dev.ts` only in a source checkout, always with the app's data root as its
// LUCID_DATA_ROOT, so it is the app's engine to every client and reads the app's settings (wakeDataRoot). No app
// data root on the machine: no engine is started. It publishes its token files in ~/.lucid-engine (ADR-R014), which
// is made before the start. The first try takes the usual port. When the engine finds it held (or another wake's
// engine on the data folder), the holder is joined once it publishes; else a second try takes a free port, without
// lane holders.
//
// Exit codes: 0 woken (and, when this command started the engine, the run ended), 2 usage, 3 refused, 1 no engine.

import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { ENGINE_EXIT_PORT_BUSY } from "../../desktop/engine_boot.ts";
import { discoveryDir, engineDataDir, makeEngineFilesDir } from "../../desktop/engine_discovery.ts";
import { loadJobs } from "../../desktop/scheduled_jobs.ts";
import { CLI_CLIENT_HEADER } from "../../desktop/job_wake.ts";
import { engineDesktopDir, resolveEngineSpawn, type EngineSpawn } from "../../desktop/engine_launch.ts";
import { herdDataRoot, IDE_USER_DATA, RUST_USER_DATA } from "./data_root.ts";
import { herdBun } from "./herd_cli.ts";

type Env = Readonly<Record<string, string | undefined>>;

export interface JobCliEngine { port: number; token: string }
/** The engine a wake talks to; `stop` when this command started it. */
export interface JobCliAttached { engine: JobCliEngine; stop: (() => Promise<void>) | null }
export interface JobCliDeps {
  attach: (env: Env) => Promise<JobCliAttached | null>;
  /** The job's wake nonce from the same-user job store. */
  nonce?: (id: string) => string | undefined;
  fetch?: typeof fetch;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
  out?: (line: string) => void;
}

export const JOB_HELP = "usage: lucid job wake <jobId> [--trigger <name>]\n" +
  "  Wake an ARMED scheduled job: finds or starts the LUCID engine and asks it to fire the job. Only a job the user armed,\n" +
  "  presenting the nonce minted when it was armed (read from your own job store), inside its schedule window, runs;\n" +
  "  anything else is refused and audited.\n";

export function parseJobArgv(argv: readonly string[]): { id: string; trigger: string } | null {
  if (argv[0] !== "wake" || !argv[1] || argv[1].startsWith("-")) return null;
  let trigger = "manual";
  for (let i = 2; i < argv.length; i++) {
    if (argv[i] === "--trigger" && argv[i + 1] !== undefined) { trigger = argv[i + 1]!; i++; }
    else return null;
  }
  return { id: argv[1], trigger };
}

export async function runJobCli(argv: readonly string[], env: Env, deps: JobCliDeps): Promise<number> {
  const out = deps.out ?? ((l: string) => { process.stdout.write(`${l}\n`); });
  const args = parseJobArgv(argv);
  if (!args) { process.stderr.write(JOB_HELP); return 2; }
  const f = deps.fetch ?? fetch;
  const nonce = (deps.nonce ?? ((id: string) => loadJobs().find((j) => j.id === id)?.wakeNonce))(args.id);
  const sleep = deps.sleep ?? ((ms: number) => Bun.sleep(ms));
  const now = deps.now ?? Date.now;
  const attach = async (): Promise<JobCliAttached | null> => {
    let why = "none running and starting one failed";
    try {
      const found = await deps.attach(env);
      if (found) return found;
    } catch (e) { why = e instanceof Error ? e.message : String(e); }
    out(JSON.stringify({ ok: false, error: `no engine: ${why}` }));
    return null;
  };
  // The client header keeps these token-bearing calls from counting as an attached window (isUiHeartbeat).
  const calls = ({ engine }: JobCliAttached) => ({ base: `http://127.0.0.1:${engine.port}`, headers: { "x-lucid-token": engine.token, "content-type": "application/json", [CLI_CLIENT_HEADER]: "job-wake" } });
  let attached = await attach();
  if (!attached) return 1;
  let { base, headers } = calls(attached);
  let leave = false;
  try {
    const wake = () => f(`${base}/api/jobs/${encodeURIComponent(args.id)}/wake`, { method: "POST", headers, body: JSON.stringify({ trigger: args.trigger, nonce }) });
    let res: Response;
    try { res = await wake(); }
    catch (e) {
      if (attached.stop) throw e;
      // A joined engine may have ended meanwhile (another wake stops the one it started): attach once more. The claim
      // on a job keeps a wake that did arrive from running it twice.
      const next = await attach();
      if (!next) return 1;
      attached = next;
      ({ base, headers } = calls(next));
      res = await wake();
    }
    const body = (await res.json().catch(() => ({}))) as { ok?: boolean; refused?: string; data?: { fireAt?: number } };
    out(JSON.stringify(body));
    if (!body.ok) return 3;
    if (!attached.stop) return 0;
    // This command started the engine: keep it up while ANY job is claimed, running or waiting for a busy lane (a
    // second wake or the tick may have started one meanwhile), each bounded by its own cap from when it was first
    // seen (this job: from its fire), then stop it. A window that attached meanwhile owns the engine from then on.
    let deadline = now() + 15 * 60_000;
    const firstSeen = new Map<string, number>([[args.id, body.data?.fireAt ?? now()]]);
    for (;;) {
      await sleep(5000);
      const r = await f(`${base}/api/jobs`, { headers }).then((x) => x.json()).catch(() => null) as { data?: { running?: string[]; uiAttached?: boolean; jobs?: { id: string; maxMinutes?: number; lastOutcome?: string }[] } } | null;
      if (r?.data?.uiAttached) { leave = true; out(JSON.stringify({ ok: true, note: "a LUCID window attached to the engine; it stays running" })); break; }
      const running = new Set(r?.data?.running ?? []);
      const owed = (r?.data?.jobs ?? []).filter((j) => running.has(j.id) || j.lastOutcome === "waiting");
      for (const id of running) if (!owed.some((j) => j.id === id)) owed.push({ id });
      for (const j of owed) {
        if (!firstSeen.has(j.id)) firstSeen.set(j.id, now());
        if (j.maxMinutes) deadline = Math.max(deadline, firstSeen.get(j.id)! + (j.maxMinutes + 5) * 60_000);
      }
      if (!owed.length || now() > deadline) break;
    }
    return 0;
  } finally {
    if (attached.stop && !leave) await attached.stop();
  }
}

/** The Creator flavor's userData folder name (app.setName(productName), build_flavor.ts CREATOR_FLAVOR). */
const CREATOR_USER_DATA = "LucidCreator";

/** The data folder of every engine a wake looks for: LUCID_DATA_ROOT when set, else the app's userData (herdDataRoot's
 *  rule); then every other LUCID desktop instance's userData: a non-default LUCID_PORT instance has `<name>-<port>`
 *  (main.ts), the Rust app its own folder with a port, the Creator flavor its own product folder and its `-<port>` siblings; then ~/.omp, a standalone dev
 *  engine's. `list` reads the app-data base dir (names only). */
export function wakeDiscoveryDirs(env: Env, platform: string = process.platform, home: string = homedir(), exists: (p: string) => boolean = existsSync, list: (dir: string) => string[] = (d) => { try { return readdirSync(d); } catch { return []; } }): string[] {
  const base = appDataBase(env, platform, home);
  const names = list(base);
  const instances = [IDE_USER_DATA, RUST_USER_DATA, CREATOR_USER_DATA].flatMap((n) => [n, ...names.filter((x) => new RegExp(`^${n}-\\d+$`).test(x)).sort()])
    .map((n) => join(base, n)).filter((d) => exists(d));
  return [...new Set([herdDataRoot(env, platform, home, exists), ...instances, join(home, ".omp")])];
}

/** The per-user app-data base Electron puts userData under (data_root.ts herdDataRoot's rule). */
function appDataBase(env: Env, platform: string, home: string): string {
  return platform === "win32" ? env.APPDATA || join(home, "AppData", "Roaming")
    : platform === "darwin" ? join(home, "Library", "Application Support")
    : env.XDG_CONFIG_HOME || join(home, ".config");
}

const sameDir = (a: string, b: string, platform: string) => {
  const n = (p: string) => { const s = p.replace(/\\/g, "/").replace(/\/+$/, ""); return platform === "win32" || platform === "darwin" ? s.toLowerCase() : s; };
  return n(a) === n(b);
};

/** P-WAKE.1 (ADR-0483): the data root of an engine a wake starts: the desktop app's (LUCID_DATA_ROOT, else its
 *  userData), so clients find it as the app's engine and it reads the app's settings; only as the desktop app's
 *  engine, never as one on ~/.omp. Null when the only root is ~/.omp (no desktop app data on this machine): the wake
 *  then starts no engine. */
export function wakeDataRoot(env: Env, platform: string = process.platform, home: string = homedir(), exists: (p: string) => boolean = existsSync): string | null {
  const root = herdDataRoot(env, platform, home, exists);
  return sameDir(root, join(home, ".omp"), platform) ? null : root;
}

/** What `lucid job wake` starts when no engine answers. `importMetaDir` is this module's dir: a source checkout
 *  has desktop/renderer beside it; a compiled `bin/lucid` sees a virtual bunfs dir, so the repo comes from the
 *  binary (engineDesktopDir, the engine's own rule). Packaged: bin/lucid-engine (resolveEngineSpawn, the desktop
 *  app's rule), with the bundled bun on dev.ts only as that rule's fallback for a package without the binary. */
export function wakeEngineSpawn(o: { execPath: string; importMetaDir: string; exists: (p: string) => boolean; platform: NodeJS.Platform; bun?: string }): EngineSpawn & { cwd: string } {
  const sourceDesktop = join(o.importMetaDir, "..", "..", "desktop");
  const desktop = engineDesktopDir(sourceDesktop, o.execPath, o.exists);
  const repo = join(desktop, "..");
  const packaged = desktop !== sourceDesktop;
  // herdBun is null when the package carries no bundled bun; resolveEngineSpawn uses bun only as the fallback for a
  // package without bin/lucid-engine, so this process's own runtime is the last resort there.
  const bun = o.bun ?? (packaged ? herdBun(repo, o.platform, o.exists) ?? o.execPath : o.execPath);
  return { ...resolveEngineSpawn({ packaged, repoRoot: repo, bun, exists: o.exists, platform: o.platform }), cwd: repo };
}

/** The env of an engine a wake spawns: marked, so its /api/engine/shutdown accepts the wake (and no other engine's
 *  does) and it never serves its token in a page; and rooted at the desktop app's data root (wakeDataRoot), so its
 *  discovery folder and its settings are the app's, never those of ~/.omp. The first try keeps the caller's port.
 *  `ownPort`, the second: a free one (PORT=0, ADR-0538), and no lane holders, the lanes stay with the engine that
 *  has them. */
export function wakeSpawnEnv(env: Env, dataRoot: string, ownPort = false): Env {
  return { ...env, ...(ownPort ? { PORT: "0", LUCID_LANE_HOLDERS: "0" } : {}), LUCID_DATA_ROOT: dataRoot, LUCID_ENGINE_WAKE_SPAWNED: "1" };
}

/** Make the folder an engine with `env` publishes in, before it is started: an engine a command started ends when it
 *  cannot publish (ADR-R014). The data folder comes first, its real path names the folder; one that cannot be made is
 *  the engine's own error. Throws, naming the folder, when the home folder or the token folder cannot be made or no
 *  file can be made in it. */
function makePublishDir(env: Env): void {
  try { mkdirSync(engineDataDir(env), { recursive: true }); } catch { /* the engine says why */ }
  mkdirSync(homedir(), { recursive: true });
  makeEngineFilesDir();
  const dir = discoveryDir(env);
  const probe = join(dir, `.probe-${crypto.randomUUID()}`);
  const make = () => { mkdirSync(dir, { recursive: true, mode: 0o700 }); writeFileSync(probe, "", { flag: "wx" }); };
  // An engine that ends removes its empty folder, so one that went meanwhile is made once more.
  try { make(); } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
    make();
  }
  rmSync(probe, { force: true });
}

type Child = { exited: Promise<unknown>; exitCode: number | null; kill: (sig?: number | NodeJS.Signals) => void };

/** Stop an engine this command started: its authenticated shutdown route first (the engine stops its lanes and
 *  exits), then a kill only if it has not exited within `graceMs`. */
export async function shutdownEngine(engine: JobCliEngine, child: Child, deps: { fetch?: typeof fetch; graceMs?: number } = {}): Promise<"shutdown" | "killed"> {
  const f = deps.fetch ?? fetch;
  // Without the content type the engine's front gate (desktop/origin_guard.ts) refuses every POST.
  await f(`http://127.0.0.1:${engine.port}/api/engine/shutdown`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": engine.token, [CLI_CLIENT_HEADER]: "job-wake" } }).catch(() => null);
  const { promise: grace, resolve } = Promise.withResolvers<"timeout">();
  const t = setTimeout(() => resolve("timeout"), deps.graceMs ?? 10_000);
  (t as { unref?: () => void }).unref?.();
  if (child.exitCode === null && (await Promise.race([child.exited.then(() => "exited" as const), grace])) === "timeout") {
    try { child.kill(); } catch { /* gone */ }
    await child.exited;
    return "killed";
  }
  return "shutdown";
}

/** A wake waits this long for an engine in all; the holder of a held port gets the shorter time to publish. */
const WHOLE_WAIT_MS = 45_000, PUBLISH_WAIT_MS = 3000;

/** The real attach: a verified engine in any discovery root, else a spawned headless one (hub_tui's handshake).
 *  Throws when the folder a started engine publishes in cannot be made or written. */
export async function attachEngine(env: Env): Promise<JobCliAttached | null> {
  // Lazy, as lucid_acp.ts does for `lucid hub`: pi-tui stays out of every other launcher subcommand.
  const { attachOrSpawnEngine, findEngine } = await import("./hub_tui.ts");
  const running = async (): Promise<JobCliAttached | null> => {
    for (const root of wakeDiscoveryDirs(env)) {
      const engine = await findEngine({ ...env, LUCID_DATA_ROOT: root });
      if (engine) return { engine, stop: null };
    }
    return null;
  };
  const runningBy = async (until: number): Promise<JobCliAttached | null> => {
    for (;;) {
      const found = await running();
      if (found || Date.now() >= until) return found;
      await Bun.sleep(250); // polling the discovery files: there is no event to await
    }
  };
  const found = await running();
  if (found) return found;
  const root = wakeDataRoot(env);
  if (!root) return null; // no desktop app data: never start an unattended engine on ~/.omp
  const spawn = wakeEngineSpawn({ execPath: process.execPath, importMetaDir: import.meta.dir, exists: existsSync, platform: process.platform });
  makePublishDir(wakeSpawnEnv(env, root));
  const deadline = Date.now() + WHOLE_WAIT_MS;
  /** One start. "held": the engine found its port, or the wake engine of the data folder, taken. */
  const start = async (ownPort: boolean): Promise<JobCliAttached | "held" | null> => {
    let code: number | undefined;
    // A spawn that fails is no engine, as one that ends is.
    const a = await attachOrSpawnEngine(wakeSpawnEnv(env, root, ownPort), spawn.cwd, { cmd: [spawn.cmd, ...spawn.args], cwd: spawn.cwd, exited: (c) => { code = c; } }).catch(() => null);
    if (!a) return code === ENGINE_EXIT_PORT_BUSY ? "held" : null;
    const { engine, child } = a;
    if (child && engine.pid === child.pid) return { engine, stop: async () => { await shutdownEngine(engine, child); } };
    // Not the engine this command started: joined, never stopped, and its own start ends.
    if (child) { child.kill(); await child.exited; }
    return { engine, stop: null };
  };
  const first = await start(false);
  if (first !== "held") return first;
  const holder = await runningBy(Date.now() + PUBLISH_WAIT_MS);
  if (holder) return holder;
  const second = await start(true);
  return second === "held" ? runningBy(deadline) : second;
}
