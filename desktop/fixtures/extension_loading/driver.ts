// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/fixtures/extension_loading/driver.ts - starts omp through the app's own code (P-GATE.2, ADR-0853).
//
//   bun driver.ts <start> <workspace> <prompt> [file to replace] [its new text]
//
// Run by desktop/extension_loading.test.ts inside a temp copy of the repo with a temp HOME, so every module below
// resolves its extensions from that copy. Prints one JSON line `RESULT {"said": "...", "names": [...], "asks": [...]}`: what the user is
// told, and the slash commands (`chat`) skills (`skills`) or left-out files (`left out`) LUCID lists, and the tool calls it asked about (`chat`).
// With a file named, `chat` runs one turn, replaces the file, opens a new session and runs the turn again; `chat again`
// starts omp again for the same session instead.

import { rmSync, writeFileSync } from "node:fs";

const [start, ws, prompt, file, body] = process.argv.slice(2) as [string, string, string, string?, string?];
const said: string[] = [];
let names: string[] = [];
const asks: string[] = [];
/** The parts of a turn that are not a message to the user. */
const WORK = ["token", "thinking", "tool", "tool-meta", "tool-image", "subagent", "usage", "progress", "slow", "waiting", "permission", "turn-snapshot", "judgment", "done"];
const finish = (): never => {
  process.stdout.write(`\nRESULT ${JSON.stringify({ said: said.join("\n"), names, asks })}\n`);
  process.exit(0);
};

if (process.env.LUCID_TEST_GONE) {
  await Promise.all([import("../../acp_backend.ts"), import("../../fleet_lanes.ts"), import("../../agent_run.ts")]);
  for (const f of JSON.parse(process.env.LUCID_TEST_GONE) as string[]) rmSync(f);
}

if (start === "chat" || start === "chat again" || start === "side completion") {
  const { backend } = await import("../../acp_backend.ts");
  if (start === "side completion") said.push(await backend.complete("", prompt));
  else {
    const turn = async (): Promise<void> => {
      try {
        await backend.prompt(prompt, (e) => {
          if (!WORK.includes(e.type)) said.push(JSON.stringify(e));
          if (e.type === "permission") asks.push(JSON.stringify(e));
          if (e.type === "permission") setTimeout(() => backend.resolvePermission(e.id, e.options.find((o) => /allow/i.test(o.kind ?? o.optionId))?.optionId ?? null)); // the ask is parked after its event
        });
      } catch (e) { said.push(e instanceof Error ? e.message : String(e)); }
    };
    await turn();
    names = (await backend.getCommands().catch(() => [])).map((c: { name: string }) => c.name); // none when the session was refused
    if (file) {
      process.stdout.write("\nFIRST TURN DONE\n");
      if (body) writeFileSync(file, body); else rmSync(file);
      try { 
        if (start === "chat again") {
          const id = backend.currentSessionId()!;
          backend.restart();
          said.push((await backend.resumeSession(id)).error ?? "");
        } else await backend.newSession();
      } catch (e) { said.push(e instanceof Error ? e.message : String(e)); }
      await turn();
    }
  }
} else if (start === "agent lane") {
  const { containLaneSpawn, fleetLaneArgv, interjectChildEnv } = await import("../../acp_backend.ts");
  const { FleetLaneManager } = await import("../../fleet_lanes.ts");
  const fleet = new FleetLaneManager({ argv: fleetLaneArgv, masterModel: () => "fake/fake-1", env: (id) => interjectChildEnv(id), contain: containLaneSpawn });
  fleet.setAutoDefault(true);
  const r = await fleet.spawn({ cwd: ws });
  if (!r.ok || !r.lane) said.push(r.reason ?? "refused");
  else await fleet.prompt(r.lane.id, prompt, (e) => { if (!WORK.includes(e.type)) said.push(JSON.stringify(e)); });
} else if (start.startsWith("steps of ")) {
  // The prompt is a list of [step, its prompt] (fixtures/session_start_cases.json). Each says how long it took.
  const { backend, containLaneSpawn, fleetLaneArgv, interjectChildEnv } = await import("../../acp_backend.ts");
  const { FleetLaneManager } = await import("../../fleet_lanes.ts");
  const fleet = new FleetLaneManager({ argv: fleetLaneArgv, masterModel: () => "fake/fake-1", env: (id) => interjectChildEnv(id), contain: containLaneSpawn });
  fleet.setAutoDefault(true);
  const hear = (e: { type: string }): void => { if (!WORK.includes(e.type)) said.push(JSON.stringify(e)); };
  let first: string | null = null;
  for (const [i, [step, text]] of (JSON.parse(prompt) as [string, string][]).entries()) {
    const began = Date.now();
    try {
      if (start === "steps of side completion") await backend.complete("", text, { noMcp: true });
      else if (start === "steps of agent lane") {
        const r = await fleet.spawn({ cwd: ws });
        if (r.ok && r.lane) await fleet.prompt(r.lane.id, text, hear); else said.push(r.reason ?? "refused");
      } else {
        if (step === "new" && i > 0) await backend.newSession();
        else if (step === "load") await backend.loadSession(first!);
        else if (step === "restart") { const id = backend.currentSessionId()!; backend.restart(); said.push((await backend.resumeSession(id)).error ?? ""); }
        await backend.prompt(text, (e) => {
          hear(e);
          if (e.type === "permission") setTimeout(() => backend.resolvePermission(e.id, e.options.find((o) => /allow/i.test(o.kind ?? o.optionId))?.optionId ?? null));
        });
        first ??= backend.currentSessionId();
      }
    } catch (e) { said.push(e instanceof Error ? e.message : String(e)); }
    process.stdout.write(`\nTOOK ${Date.now() - began}\n`);
  }
} else if (start === "built agent") {
  const { runBuiltAgent } = await import("../../agent_run.ts");
  const { emptySpec } = await import("../../../harness/agent/spec.ts");
  const spec = { ...emptySpec("writer", Date.now()), tools: ["write", "task", "wait"] };
  const r = await runBuiltAgent({ spec, prompt, model: "fake/fake-1", workspace: ws, timeoutMs: 60_000 });
  said.push(r.error ?? "", r.reason ?? "", r.output ?? "");
} else if (start === "built agent in parts") {
  // Two parts with an approval between them, which is two starts of omp in the same folder.
  const { approveAgentRun, startAgentRun } = await import("../../agent_run.ts");
  const { emptySpec } = await import("../../../harness/agent/spec.ts");
  const spec = { ...emptySpec("writer", Date.now()), tools: ["write"] };
  const [first] = spec.nodes;
  spec.nodes = [first!, { id: "ok", kind: "approval", label: "Review" }, { id: "second", kind: "prompt", label: "Two", prompt: "two" }];
  spec.edges = [{ id: "e1", from: first!.id, to: "ok" }, { id: "e2", from: "ok", to: "second" }];
  const halted = await startAgentRun({ spec, prompt, model: "fake/fake-1", workspace: ws, timeoutMs: 60_000 });
  const done = await approveAgentRun(halted.runId!, true);
  said.push(halted.error ?? "", halted.paused ? "PAUSED" : "", done.error ?? "", done.reason ?? "", done.output ?? "");
} else if (start === "skills") {
  const { listSkills } = await import("../../skills_data.ts");
  names = (await listSkills(ws)).map((k) => k.name);
} else if (start === "left out") {
  // What /api/left-out answers and records: the list, and the note until the user has seen it.
  const { findLeftOut, LeftOutMemory, leftOutNote } = await import("../../../harness/launcher/left_out.ts");
  const items = await findLeftOut(ws);
  const memory = new LeftOutMemory();
  names = items.map((x) => x.path);
  if (await memory.isNew(items)) { said.push(leftOutNote(items)); await memory.told(items); }
} else throw new Error(`unknown start: ${start}`);
finish();
