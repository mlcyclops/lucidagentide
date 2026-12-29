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
// Where it looks: the desktop app's userData discovery dir (Electron starts its engine with LUCID_DATA_ROOT set
// to it; an OS task runs with no such variable), every other instance's (`<name>-<port>`, the Creator flavor's) and
// ~/.omp. What it starts when none answers: bin/lucid-engine in a packaged install (resolveEngineSpawn, as the
// desktop app does), `bun desktop/dev.ts` only in a source checkout, always with the app's data root as its
// LUCID_DATA_ROOT, so its UI token is published only where the app's own engine publishes it, never in ~/.omp
// (wakeDataRoot). No app data root on the machine: no engine is started.
//
// Exit codes: 0 woken (and, when this command started the engine, the run ended), 2 usage, 3 refused, 1 no engine.

import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { loadJobs } from "../../desktop/scheduled_jobs.ts";
import { CLI_CLIENT_HEADER } from "../../desktop/job_wake.ts";
import { engineDesktopDir, resolveEngineSpawn, type EngineSpawn } from "../../desktop/engine_launch.ts";
import { herdBun, herdDataRoot, IDE_USER_DATA } from "./herd_cli.ts";

type Env = Readonly<Record<string, string | undefined>>;

export interface JobCliEngine { port: number; token: string }
/** An engine to ask, and how to stop it when this command started it (null: it was already running). */
export interface JobCliAttached { engine: JobCliEngine; stop: (() => Promise<void>) | null }
export interface JobCliDeps {
  /** The engines to ask, in order, produced lazily: the next one is found or started only when the previous one
   *  answered that the job is not its own (WAKE_NOT_MINE). */
  engines: (env: Env) => AsyncIterable<JobCliAttached>;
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

/** Refusals that mean "this engine is not the job's": the job was armed under another engine's vault key (the shared
 *  job store holds the Agent's and the Creator's jobs), or this engine's own policy turns external wake off. The wake
 *  then asks the next engine, which applies its own policy and its own key (review of #771, N4). */
export const WAKE_NOT_MINE: ReadonlySet<string> = new Set(["signed-elsewhere", "external-wake-disabled"]);

type WakeBody = { ok?: boolean; refused?: string; data?: { fireAt?: number } };

export async function runJobCli(argv: readonly string[], env: Env, deps: JobCliDeps): Promise<number> {
  const out = deps.out ?? ((l: string) => { process.stdout.write(`${l}\n`); });
  const args = parseJobArgv(argv);
  if (!args) { process.stderr.write(JOB_HELP); return 2; }
  const f = deps.fetch ?? fetch;
  const nonce = (deps.nonce ?? ((id: string) => loadJobs().find((j) => j.id === id)?.wakeNonce))(args.id);
  const sleep = deps.sleep ?? ((ms: number) => Bun.sleep(ms));
  const now = deps.now ?? Date.now;
  // The client header keeps these token-bearing calls from counting as an attached window (isUiHeartbeat).
  const headersOf = (e: JobCliEngine) => ({ "x-lucid-token": e.token, "content-type": "application/json", [CLI_CLIENT_HEADER]: "job-wake" });
  let attached: JobCliAttached | null = null;
  let body: WakeBody = {};
  let notMine: WakeBody | null = null;
  for await (const a of deps.engines(env)) {
    let b: WakeBody;
    try {
      const res = await f(`http://127.0.0.1:${a.engine.port}/api/jobs/${encodeURIComponent(args.id)}/wake`, { method: "POST", headers: headersOf(a.engine), body: JSON.stringify({ trigger: args.trigger, nonce }) });
      b = (await res.json().catch(() => ({}))) as WakeBody;
    } catch (e) { if (a.stop) await a.stop(); throw e; }
    if (!b.ok && b.refused && WAKE_NOT_MINE.has(b.refused)) { notMine = b; if (a.stop) await a.stop(); continue; }
    attached = a; body = b;
    break;
  }
  if (!attached) {
    out(JSON.stringify(notMine ?? { ok: false, error: "no engine: none running and starting one failed" }));
    return notMine ? 3 : 1;
  }
  const base = `http://127.0.0.1:${attached.engine.port}`;
  const headers = headersOf(attached.engine);
  let leave = false;
  try {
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

/** Every discovery dir a wake searches: LUCID_DATA_ROOT when set, else the app's userData (herdDataRoot's rule);
 *  then every other LUCID desktop instance's userData: a non-default LUCID_PORT instance publishes in
 *  `<name>-<port>` (main.ts), the Creator flavor in its own product folder and its `-<port>` siblings; then ~/.omp,
 *  where a standalone dev engine publishes. `list` reads the app-data base dir (names only). */
export function wakeDiscoveryDirs(env: Env, platform: string = process.platform, home: string = homedir(), exists: (p: string) => boolean = existsSync, list: (dir: string) => string[] = (d) => { try { return readdirSync(d); } catch { return []; } }): string[] {
  const base = appDataBase(env, platform, home);
  const names = list(base);
  const instances = [IDE_USER_DATA, CREATOR_USER_DATA].flatMap((n) => [n, ...names.filter((x) => new RegExp(`^${n}-\\d+$`).test(x)).sort()])
    .map((n) => join(base, n)).filter((d) => exists(d));
  return [...new Set([herdDataRoot(env, platform, home, exists), ...instances, join(home, ".omp")])];
}

/** The per-user app-data base Electron puts userData under (herd_cli.ts herdDataRoot's rule). */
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
 *  userData), so it publishes its token-bearing discovery file where the app's own engine does, 0600, and reads
 *  the app's settings. NEVER ~/.omp: a contained lane has read-write on all of it (Windows AppContainer grants it),
 *  so a token published there would let a prompt-injected job lane call the UI-only job routes. Null when the only
 *  root is ~/.omp (no desktop app data on this machine): the wake then starts no engine. */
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
 *  token-bearing discovery file, its settings and its lane holders are the app's, never ~/.omp. */
export function wakeSpawnEnv(env: Env, dataRoot: string): Env {
  return { ...env, LUCID_DATA_ROOT: dataRoot, LUCID_ENGINE_WAKE_SPAWNED: "1" };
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

/** The real engines, in order: every verified engine in the discovery roots (the Agent's, other instances', the
 *  Creator's, a dev engine's), then a headless one started at the desktop app's data root (hub_tui's handshake) when
 *  none of them was that root's own. Lazy: runJobCli stops iterating at the first engine that takes the wake. */
export async function* wakeEngines(env: Env): AsyncGenerator<JobCliAttached> {
  // Lazy, as lucid_acp.ts does for `lucid hub`: pi-tui stays out of every other launcher subcommand.
  const { attachOrSpawnEngine, findEngine } = await import("./hub_tui.ts");
  const root = wakeDataRoot(env);
  let rootAnswered = false;
  for (const dir of wakeDiscoveryDirs(env)) {
    const engine = await findEngine({ ...env, LUCID_DATA_ROOT: dir });
    if (!engine) continue;
    if (root && sameDir(dir, root, process.platform)) rootAnswered = true;
    yield { engine, stop: null };
  }
  if (!root || rootAnswered) return; // no desktop app data: never start an engine that would publish its token in ~/.omp
  const spawn = wakeEngineSpawn({ execPath: process.execPath, importMetaDir: import.meta.dir, exists: existsSync, platform: process.platform });
  const a = await attachOrSpawnEngine(wakeSpawnEnv(env, root), spawn.cwd, { cmd: [spawn.cmd, ...spawn.args], cwd: spawn.cwd });
  if (!a) return;
  const child = a.child;
  yield { engine: a.engine, stop: child ? async () => { await shutdownEngine(a.engine, child); } : null };
}
