// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli.ts - P-WAKE.1 (ADR-0483 item 1): `lucid job wake <jobId> [--trigger <name>] --nonce <n>`,
// the ONE command an OS task or a cloud agent runs. It never starts omp: it finds a verified engine through the
// discovery file and the nonce handshake (ADR-0419/0305), starts LUCID's own headless engine if none answers,
// and asks it to wake the job on the UI-token route POST /api/jobs/<id>/wake. The engine decides; this
// process only carries the job id, the trigger name and the nonce. An engine this command started is stopped
// again once the run ends (or the job's maxMinutes cap passes).
//
// Exit codes: 0 woken (and, when this command started the engine, the run ended), 2 usage, 3 refused, 1 no engine.

type Env = Readonly<Record<string, string | undefined>>;

export interface JobCliEngine { port: number; token: string }
export interface JobCliDeps {
  attach: (env: Env) => Promise<{ engine: JobCliEngine; stop: (() => Promise<void>) | null } | null>;
  fetch?: typeof fetch;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
  out?: (line: string) => void;
}

export const JOB_HELP = "usage: lucid job wake <jobId> [--trigger <name>] --nonce <nonce>\n" +
  "  Wake an ARMED scheduled job: finds or starts the LUCID engine and asks it to fire the job. Only a job the user armed,\n" +
  "  presenting the nonce minted when it was armed, inside its schedule window, runs; anything else is refused and audited.\n";

export function parseJobArgv(argv: readonly string[]): { id: string; trigger: string; nonce: string } | null {
  if (argv[0] !== "wake" || !argv[1] || argv[1].startsWith("-")) return null;
  let trigger = "manual", nonce = "";
  for (let i = 2; i < argv.length; i++) {
    const a = argv[i], v = argv[i + 1];
    if ((a === "--trigger" || a === "--nonce") && v !== undefined) { if (a === "--trigger") trigger = v; else nonce = v; i++; }
    else return null;
  }
  return { id: argv[1], trigger, nonce };
}

export async function runJobCli(argv: readonly string[], env: Env, deps: JobCliDeps): Promise<number> {
  const out = deps.out ?? ((l: string) => { process.stdout.write(`${l}\n`); });
  const args = parseJobArgv(argv);
  if (!args) { process.stderr.write(JOB_HELP); return 2; }
  const f = deps.fetch ?? fetch;
  const sleep = deps.sleep ?? ((ms: number) => Bun.sleep(ms));
  const now = deps.now ?? Date.now;
  const attached = await deps.attach(env);
  if (!attached) { out(JSON.stringify({ ok: false, error: "no engine: none running and starting one failed" })); return 1; }
  const base = `http://127.0.0.1:${attached.engine.port}`;
  const headers = { "x-lucid-token": attached.engine.token, "content-type": "application/json" };
  try {
    const res = await f(`${base}/api/jobs/${encodeURIComponent(args.id)}/wake`, { method: "POST", headers, body: JSON.stringify({ trigger: args.trigger, nonce: args.nonce }) });
    const body = (await res.json().catch(() => ({}))) as { ok?: boolean; refused?: string; data?: { fireAt?: number } };
    out(JSON.stringify(body));
    if (!body.ok) return 3;
    if (!attached.stop) return 0;
    // This command started the engine: keep it up until the run ends, then stop it (no window is attached to a
    // headless engine it spawned). Bounded by the job's own cap.
    let deadline = now() + 15 * 60_000;
    for (;;) {
      await sleep(5000);
      const r = await f(`${base}/api/jobs`, { headers }).then((x) => x.json()).catch(() => null) as { data?: { running?: string[]; jobs?: { id: string; maxMinutes?: number }[] } } | null;
      const job = r?.data?.jobs?.find((j) => j.id === args.id);
      if (job?.maxMinutes) deadline = Math.max(deadline, (body.data?.fireAt ?? now()) + (job.maxMinutes + 5) * 60_000);
      if (!r?.data?.running?.includes(args.id) || now() > deadline) break;
    }
    return 0;
  } finally {
    if (attached.stop) await attached.stop();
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
