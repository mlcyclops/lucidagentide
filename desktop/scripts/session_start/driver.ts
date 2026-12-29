// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/session_start/driver.ts - runs one plan through the app's own code, in a copy of the repo with a temp
// HOME (session_start/rig.ts starts it):  bun driver.ts '{"start":"chat","steps":["new"],"prompts":["..."],"ws":"/..."}'
// Prints `RESULT {"steps":[{"said":"...","ms":123}]}`: per step what the user reads and how long it took.

import { rmSync, writeFileSync } from "node:fs";

const plan = JSON.parse(process.argv[2]!) as { start: string; steps: string[]; prompts: string[]; ws: string; idleChange?: Record<string, string | null> };
const steps: { said: string; ms: number }[] = [];
/** The parts of a turn that are not a message to the user. */
const WORK = ["token", "thinking", "tool", "tool-meta", "tool-image", "subagent", "usage", "progress", "slow", "waiting", "permission", "turn-snapshot", "judgment", "done", "status"];
const text = (e: unknown): string => (e instanceof Error ? e.message : String(e));

async function step(run: (say: (t: string) => void) => Promise<void>): Promise<void> {
  const began = performance.now();
  const said: string[] = [];
  try { await run((t) => { if (t) said.push(t); }); } catch (e) { said.push(text(e)); }
  steps.push({ said: said.join("\n"), ms: Math.round(performance.now() - began) });
}

if (plan.start === "agent lane") {
  const { containLaneSpawn, fleetLaneArgv, interjectChildEnv } = await import("../../acp_backend.ts");
  const { FleetLaneManager } = await import("../../fleet_lanes.ts");
  const fleet = new FleetLaneManager({ argv: fleetLaneArgv, masterModel: () => "fake/fake-1", env: (id) => interjectChildEnv(id), contain: containLaneSpawn });
  fleet.setAutoDefault(true);
  await step(async (say) => {
    const r = await fleet.spawn({ cwd: plan.ws });
    if (!r.ok || !r.lane) say(r.reason ?? "refused");
    else await fleet.prompt(r.lane.id, plan.prompts[0]!, (e) => { if (!WORK.includes(e.type)) say(JSON.stringify(e)); });
  });
} else if (plan.start === "built agent") {
  const { runBuiltAgent } = await import("../../agent_run.ts");
  const { emptySpec } = await import("../../../harness/agent/spec.ts");
  await step(async (say) => {
    const r = await runBuiltAgent({ spec: { ...emptySpec("writer", Date.now()), tools: ["write", "bash", "task", "wait"] }, prompt: plan.prompts[0]!, model: "fake/fake-1", workspace: plan.ws, timeoutMs: 60_000 });
    say(r.error ?? r.reason ?? "");
  });
} else {
  const { backend } = await import("../../acp_backend.ts");
  let first: string | null = null;
  // "idle": omp on demand (lean_start.ts) has stopped omp, and the prompt starts it again.
  const { sessionPathById } = await import("../../../tools/memory_data.ts");
  // "stay": omp on demand must not have stopped omp after several idle times.
  if (plan.steps.includes("idle") || plan.steps.includes("stay") || process.env.LUCID_TEST_ON_DEMAND === "1") {
    // What dev.ts does with the word of omp about what it has open (/api/agent/open-work, open_work_extension.ts).
    const word = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      return Response.json({ ok: true, data: { noted: backend.noteOpenWork(await req.json() as { spawn: string; session: string; open: string[] }) } });
    } });
    backend.startLean({ idleMs: 1_500, neededElsewhere: () => null, sessionFile: sessionPathById, openWorkUrl: () => `http://127.0.0.1:${word.port}/api/agent/open-work` });
  }
  for (const [i, what] of plan.steps.entries()) {
    const prompt = plan.prompts[i]!;
    await step(async (say) => {
      if (plan.start === "side completion") { say(await backend.complete("", prompt)); return; }
      if (what === "new" && i > 0) await backend.newSession();
      if (what === "idle") {
        for (const end = Date.now() + 60_000; (backend as unknown as { acp: unknown }).acp; await Bun.sleep(100)) if (Date.now() > end) throw new Error("omp was not stopped");
        for (const [file, text] of Object.entries(plan.idleChange ?? {})) if (text === null) rmSync(file); else writeFileSync(file, text);
      }
      if (what === "stay") {
        await Bun.sleep(8_000);
        if (!(backend as unknown as { acp: unknown }).acp) throw new Error("omp was stopped");
      }
      if (what === "load") await backend.loadSession(first!);
      if (what === "restart") { const id = backend.currentSessionId()!; backend.restart(); await backend.loadSession(id); }
      await backend.prompt(prompt, (e) => {
        if (!WORK.includes(e.type)) say(JSON.stringify(e));
        if (e.type === "permission") setTimeout(() => backend.resolvePermission(e.id, e.options.find((o) => /allow/i.test(o.kind ?? o.optionId))?.optionId ?? null)); // the ask is parked after its event
      });
      first ??= backend.currentSessionId();
    });
  }
}
process.stdout.write(`\nRESULT ${JSON.stringify({ steps })}\n`);
process.exit(0);
