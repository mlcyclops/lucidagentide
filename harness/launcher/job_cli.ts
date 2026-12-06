// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli.ts - P-WAKE.1 (ADR-0483 item 1): `lucid job wake <jobId> [--trigger <name>]`, the ONE
// command an OS task or a cloud agent runs. It never starts omp: it finds a verified engine through the discovery
// file and the nonce handshake (ADR-0419/0305), starts LUCID's own headless engine if none answers, and asks it
// to wake the job on the UI-token route POST /api/jobs/<id>/wake. The engine decides; this process carries the job
// id, the trigger name and the job's wake nonce, which it reads from the user's 0600 job store (never from argv:
// any local user can read a process's argv with `ps`). An engine this command started is stopped again once the
// run ends (a run still waiting for a busy lane keeps it up, bounded by the job's maxMinutes cap), and never when
// a desktop window has attached to it meanwhile.
//
// Exit codes: 0 woken (and, when this command started the engine, the run ended), 2 usage, 3 refused, 1 no engine.

import { loadJobs } from "../../desktop/scheduled_jobs.ts";
import { CLI_CLIENT_HEADER } from "../../desktop/job_wake.ts";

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
    // This command started the engine: keep it up while the run is claimed, running or waiting for a busy lane,
    // bounded by the job's own cap, then stop it. A window that attached meanwhile owns the engine from then on.
    let deadline = now() + 15 * 60_000;
    for (;;) {
      await sleep(5000);
      const r = await f(`${base}/api/jobs`, { headers }).then((x) => x.json()).catch(() => null) as { data?: { running?: string[]; uiAttached?: boolean; jobs?: { id: string; maxMinutes?: number; lastOutcome?: string }[] } } | null;
      if (r?.data?.uiAttached) { leave = true; out(JSON.stringify({ ok: true, note: "a LUCID window attached to the engine; it stays running" })); break; }
      const job = r?.data?.jobs?.find((j) => j.id === args.id);
      if (job?.maxMinutes) deadline = Math.max(deadline, (body.data?.fireAt ?? now()) + (job.maxMinutes + 5) * 60_000);
      const owed = r?.data?.running?.includes(args.id) || job?.lastOutcome === "waiting";
      if (!owed || now() > deadline) break;
    }
    return 0;
  } finally {
    if (attached.stop && !leave) await attached.stop();
  }
}

/** The real attach: the hub's discovery + handshake, spawning the headless engine when none answers. */
export async function attachEngine(env: Env): Promise<{ engine: JobCliEngine; stop: (() => Promise<void>) | null } | null> {
  // Lazy, as lucid_acp.ts does for `lucid hub`: pi-tui stays out of every other launcher subcommand.
  const { attachOrSpawnEngine } = await import("./hub_tui.ts");
  const a = await attachOrSpawnEngine(env);
  if (!a) return null;
  const child = a.child;
  return { engine: a.engine, stop: child ? async () => { try { child.kill("SIGTERM"); } catch { /* gone */ } await child.exited; } : null };
}
