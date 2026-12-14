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
// to it; an OS task runs with no such variable) and ~/.omp. What it starts when none answers: bin/lucid-engine in
// a packaged install (resolveEngineSpawn, as the desktop app does), `bun desktop/dev.ts` only in a source checkout.
//
// Exit codes: 0 woken (and, when this command started the engine, the run ended), 2 usage, 3 refused, 1 no engine.

import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { loadJobs } from "../../desktop/scheduled_jobs.ts";
import { CLI_CLIENT_HEADER } from "../../desktop/job_wake.ts";
import { engineDesktopDir, resolveEngineSpawn, type EngineSpawn } from "../../desktop/engine_launch.ts";
import { herdBun, herdDataRoot } from "./herd_cli.ts";

type Env = Readonly<Record<string, string | undefined>>;

export interface JobCliEngine { port: number; token: string }
export interface JobCliDeps {
  attach: (env: Env) => Promise<{ engine: JobCliEngine; stop: (() => Promise<void>) | null } | null>;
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
  const attached = await deps.attach(env);
  if (!attached) { out(JSON.stringify({ ok: false, error: "no engine: none running and starting one failed" })); return 1; }
  const base = `http://127.0.0.1:${attached.engine.port}`;
  // The client header keeps these token-bearing calls from counting as an attached window (isUiHeartbeat).
  const headers = { "x-lucid-token": attached.engine.token, "content-type": "application/json", [CLI_CLIENT_HEADER]: "job-wake" };
  let leave = false;
  try {
    const res = await f(`${base}/api/jobs/${encodeURIComponent(args.id)}/wake`, { method: "POST", headers, body: JSON.stringify({ trigger: args.trigger, nonce }) });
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

/** Every discovery dir a wake searches, desktop app first: LUCID_DATA_ROOT when set, else the app's userData
 *  (herdDataRoot's rule), then ~/.omp, where a headless engine with no LUCID_DATA_ROOT publishes. */
export function wakeDiscoveryDirs(env: Env, platform: string = process.platform, home: string = homedir(), exists: (p: string) => boolean = existsSync): string[] {
  return [...new Set([herdDataRoot(env, platform, home, exists), join(home, ".omp")])];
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
  const bun = o.bun ?? (packaged ? herdBun(repo, o.platform, o.exists) : o.execPath);
  return { ...resolveEngineSpawn({ packaged, repoRoot: repo, bun, exists: o.exists, platform: o.platform }), cwd: repo };
}

/** The env of an engine a wake spawns: marked, so its /api/engine/shutdown accepts the wake (and no other engine's does). */
export function wakeSpawnEnv(env: Env): Env {
  return { ...env, LUCID_ENGINE_WAKE_SPAWNED: "1" };
}

type Child = { exited: Promise<unknown>; exitCode: number | null; kill: (sig?: number | NodeJS.Signals) => void };

/** Stop an engine this command started: its authenticated shutdown route first (the engine stops its lanes and
 *  exits), then a kill only if it has not exited within `graceMs`. */
export async function shutdownEngine(engine: JobCliEngine, child: Child, deps: { fetch?: typeof fetch; graceMs?: number } = {}): Promise<"shutdown" | "killed"> {
  const f = deps.fetch ?? fetch;
  await f(`http://127.0.0.1:${engine.port}/api/engine/shutdown`, { method: "POST", headers: { "x-lucid-token": engine.token, [CLI_CLIENT_HEADER]: "job-wake" } }).catch(() => null);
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

/** The real attach: a verified engine in any discovery root, else a spawned headless one (hub_tui's handshake). */
export async function attachEngine(env: Env): Promise<{ engine: JobCliEngine; stop: (() => Promise<void>) | null } | null> {
  // Lazy, as lucid_acp.ts does for `lucid hub`: pi-tui stays out of every other launcher subcommand.
  const { attachOrSpawnEngine, findEngine } = await import("./hub_tui.ts");
  for (const root of wakeDiscoveryDirs(env)) {
    const engine = await findEngine({ ...env, LUCID_DATA_ROOT: root });
    if (engine) return { engine, stop: null };
  }
  const spawn = wakeEngineSpawn({ execPath: process.execPath, importMetaDir: import.meta.dir, exists: existsSync, platform: process.platform });
  const a = await attachOrSpawnEngine(wakeSpawnEnv(env), spawn.cwd, { cmd: [spawn.cmd, ...spawn.args], cwd: spawn.cwd });
  if (!a) return null;
  const child = a.child;
  return { engine: a.engine, stop: child ? async () => { await shutdownEngine(a.engine, child); } : null };
}
