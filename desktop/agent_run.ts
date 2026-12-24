// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_run.ts — P-AGENT.4-live (ADR-0133): run a BUILT agent one-shot INSIDE LUCID.
//
// Compile -> materialize -> spawn omp with the mandatory security gate loaded FIRST, then LUCID's
// agent_tools_extension with the spec's tool list, then the compiled system prompt (TAIL). No file of the run's
// folder is program code.
//
// Fail-closed BEFORE spawning: a spec that isn't runnable-trust (P-AGENT.5 `canAutoRun`) is refused; an
// invalid spec is refused. Runs in an isolated per-agent dir under `.omp/agent-runs/` (v1 doesn't touch the
// user's workspace). Bounded by a hard timeout so a wedged run can't hang the engine.

import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { buildAgent } from "../harness/agent/compiler.ts";
import { materializeBundle } from "../harness/agent/runner.ts";
import { canAutoRun } from "../harness/agent/import_gate.ts";
import { SegmentedRun, subagentGuard, parseBranchChoice, type SubagentBoundary } from "../harness/agent/segments.ts";
import { loadSpecFile, loadSpecTrust } from "../harness/agent/file_store.ts";
import { TraceRecorder } from "../harness/agent/trace.ts"; // P-AGENT.13: best-effort run provenance
import { buildKmsFetchRequest } from "../harness/agent/kms.ts"; // P-AGENT.16: provider-sourced secrets
import { connectorStatus, runConnector } from "./addon_seam.ts"; // P-AGENT.16: enterprise kms connector
import { AGENT_SESSION, sessionArgs } from "../harness/launcher/omp_start.ts"; // P-GATE.2 (ADR-0853)
import { GUARD } from "../harness/omp/loaded_marks.ts";
import { protectionRefusal, refusalIn } from "../harness/omp/protection_refusal.ts";
import { ompSessionLaunch } from "./omp_bin.ts";
import { engineOmpBin as ompBin } from "./omp_engine.ts";
import { vaultRedactEnv } from "./vault_env.ts";
import { SESSION_START_MS, SessionStart } from "./session_start.ts";
import { inWorkspace, lucidStart } from "./start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)
import { resolvedRepo } from "./repo_root.ts"; // P-GATE-PATH.1 (ADR-0356): one probed repo root, never import.meta.dir
import { validateSpec, type AgentSpec } from "../harness/agent/spec.ts";
import type { TrustLabel } from "../harness/contracts.ts";

export interface AgentRunResult {
  ok: boolean;
  output?: string;
  error?: string;
  blocked?: boolean; // true when refused by the trust gate (not a runtime error)
  reason?: string;
  /** P-AGENT.13: the run's stable trace id (invariant #9) — look the trace up via /api/agent/trace. */
  runId?: string;
  /** P-AGENT.11a: set when the run is HALTED at an approval boundary — resume via approveAgentRun(). */
  paused?: { runId: string; nodeId: string; label: string; outputSoFar: string };
}

/** P-AGENT.16: outcome of resolving a spec's provider-sourced secrets through the kms connector.
 *  `skipped` = nothing to fetch, or no connector installed (ADR-0144: the connector is an enhancement —
 *  absent connector keeps today's vault flow). A FAILED fetch attempt is fail-closed: the run refuses
 *  rather than executing half-credentialed (mirrors the connector's all-or-nothing batches). */
export interface ProviderSecretsResult {
  ok: boolean;
  env?: Record<string, string>;
  skipped?: boolean;
  detail: string;
}

export function resolveProviderSecrets(spec: AgentSpec, runDir: string): ProviderSecretsResult {
  const outFile = join(runDir, "secrets.env.json");
  const request = buildKmsFetchRequest(spec, outFile);
  if (!request) return { ok: true, skipped: true, detail: "no provider-sourced secrets declared" };
  if (!connectorStatus("kms").installed)
    return { ok: true, skipped: true, detail: `${request.requests.length} provider ref(s) declared but the enterprise kms connector is not installed; using the local vault flow` };
  const requestFile = join(runDir, "secrets.request.json");
  try {
    mkdirSync(runDir, { recursive: true });
    writeFileSync(requestFile, JSON.stringify(request), { mode: 0o600 });
    const r = runConnector("kms", "fetch", requestFile);
    if (!r.ok) return { ok: false, detail: r.detail };
    // inject-then-DROP: read the 0600 env file and delete it immediately — values live only in this
    // process's memory and the child run env, never on disk beyond this block.
    let parsed: unknown;
    try {
      parsed = JSON.parse(readFileSync(outFile, "utf8"));
    } catch (e) {
      return { ok: false, detail: `connector reported success but the env file was unreadable: ${e instanceof Error ? e.message : String(e)}` };
    }
    if (typeof parsed !== "object" || parsed === null) return { ok: false, detail: "env file was not an object" };
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) if (typeof v === "string") env[k] = v;
    if (Object.keys(env).length !== request.requests.length) return { ok: false, detail: "env file was missing requested secrets (refusing a partial credential set)" };
    return { ok: true, env, detail: `fetched ${request.requests.length} provider secret(s) just-in-time` };
  } finally {
    try { rmSync(requestFile); } catch { /* never written */ }
    try { rmSync(outFile); } catch { /* never written or already dropped */ }
  }
}

export interface AgentRunOpts {
  spec: AgentSpec;
  prompt: string;
  model: string;
  workspace: string;
  trustLabel?: TrustLabel; // defaults to "trusted" (locally authored); imported specs pass their stored label
  timeoutMs?: number;
  /** P-AGENT.16: provider-fetched secrets for this run's child env (set by startAgentRun / execChildAgent). */
  env?: Record<string, string>;
}

/** Run a built agent one-shot. Returns its final text, a trust-gate refusal, or a runtime error. Never throws
 *  for the expected refusal paths (invalid spec / not runnable / empty prompt). */
export async function runBuiltAgent(opts: AgentRunOpts): Promise<AgentRunResult> {
  // P-AGENT.5: only a runnable-trust spec may auto-run — checked BEFORE anything is compiled or spawned.
  const gate = canAutoRun(opts.trustLabel ?? "trusted");
  if (!gate.allowed) return { ok: false, blocked: true, reason: gate.reason };

  const v = validateSpec(opts.spec);
  if (!v.ok) return { ok: false, error: `invalid spec: ${v.errors.join("; ")}` };
  if (!opts.prompt.trim()) return { ok: false, error: "enter a task for the agent to run" };

  const runDir = join(opts.workspace, ".omp", "agent-runs", v.spec!.spec_id);
  const run = materializeBundle(buildAgent(v.spec!), runDir);
  return spawnGatedOmp({ runDir, model: opts.model, systemPrompt: run.systemPrompt, tools: v.spec!.tools, prompt: opts.prompt, timeoutMs: opts.timeoutMs, env: opts.env });
}

interface SpawnOpts {
  runDir: string;
  model: string;
  systemPrompt: string;
  /** The spec's tool list: the only tools this run may call. */
  tools: readonly string[];
  prompt: string;
  timeoutMs?: number;
  /** P-AGENT.16: provider-fetched secrets for THIS run's child env only (inject-then-drop). */
  env?: Record<string, string>;
}

/** One gated omp run (shared by the one-shot path and the P-AGENT.11a segment runner), in omp's RPC mode without a
 *  person (`--no-ui`): the task goes in once the session has reported its extensions (session_start.ts). They come from
 *  sessionArgs (P-GATE.2, ADR-0853): the security gate first (invariant #4), then agent_tools_extension with the spec's
 *  tool list. A session that cannot have both is a refusal, never a run without them. The texts in the arguments go in as
 *  `--flag=value`, so omp reads each as text whatever it begins with. ADR-0504: a built agent on an Azure model signs in
 *  exactly like the chat. */
async function spawnGatedOmp(o: SpawnOpts): Promise<AgentRunResult> {
  let launch: string[];
  let args: string[];
  try {
    launch = ompSessionLaunch(ompBin(), o.runDir, { ...process.env, ...o.env });
    args = ["--mode", "rpc", "--no-ui", "--no-lsp", "--no-session", ...sessionArgs({ ...AGENT_SESSION, repo: resolvedRepo().root, agentTools: o.tools, workspace: o.runDir }), `--model=${o.model}`, `--append-system-prompt=${o.systemPrompt}`];
  } catch (e) {
    const reason = e instanceof Error ? e.message : String(e);
    return { ok: false, blocked: true, reason, error: reason };
  }
  const starts = SessionStart.of(args)!; // sessionArgs always names the gate
  const until = Date.now() + SESSION_START_MS;
  const limitMs = o.timeoutMs ?? 120_000;
  try {
    const proc = Bun.spawn([...launch, ...inWorkspace(args, o.runDir)], { // ompBin(), ADR-0838, ADR-0858
      ...lucidStart({ ...process.env, ...o.env, ...vaultRedactEnv(o.env ?? {}), ...starts.env }), // P-AGENT.16: o.env is for this child only, never persisted
      stdin: "pipe", stdout: "pipe", stderr: "pipe", windowsHide: true,
    });
    const late = Promise.withResolvers<never>();
    const timer = setTimeout(() => late.reject(new Error(`the agent did not finish in ${Math.round(limitMs / 1000)} s`)), limitMs);
    try {
      return await Promise.race([converse(proc, starts, until, o.prompt), late.promise]);
    } finally {
      clearTimeout(timer);
      starts.end();
      proc.kill("SIGKILL"); // a run that came to its end has closed omp's input and seen it leave
    }
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}

/** A line omp writes in RPC mode, as far as a run reads it. */
interface Frame { id?: string; type?: string; success?: boolean; error?: string | { message?: string }; data?: { sessionId?: string; text?: string | null; agentInvoked?: boolean; commands?: { name: string; aliases?: string[]; source: string }[] }; status?: string; sessionSettled?: boolean }

/** Ask omp for its session, wait for that session's report, give it the task, and return its last answer. */
async function converse(proc: Bun.Subprocess<"pipe", "pipe", "pipe">, starts: SessionStart, until: number, prompt: string): Promise<AgentRunResult> {
  let err = "";
  const reading = (async () => {
    const text = new TextDecoder();
    for await (const chunk of proc.stderr) err = (err + starts.read(text.decode(chunk, { stream: true }))).slice(-64_000);
  })().catch(() => {});
  const seen: Frame[] = [];
  let wake = Promise.withResolvers<void>();
  let ended = false;
  void (async () => {
    const text = new TextDecoder();
    let rest = "";
    for await (const chunk of proc.stdout) {
      const lines = (rest + text.decode(chunk, { stream: true })).split("\n");
      rest = lines.pop()!;
      for (const line of lines) try { seen.push(JSON.parse(line) as Frame); } catch { /* not a frame */ }
      wake.resolve();
    }
  })().catch(() => {}).finally(() => { ended = true; starts.end(); wake.resolve(); });
  /** The next frame that fits; frames before it are dropped. Throws omp's own reason when omp ends first. */
  const next = async (fits: (f: Frame) => boolean): Promise<Frame> => {
    for (;;) {
      const i = seen.findIndex(fits);
      if (i >= 0) return seen.splice(0, i + 1).at(-1)!;
      if (ended) {
        await Promise.race([reading, Bun.sleep(1000)]);
        throw new Error(refusalIn(err) ?? (err.trim().slice(0, 500) || `omp exited ${await proc.exited}`));
      }
      wake = Promise.withResolvers<void>();
      await wake.promise;
    }
  };
  const ask = async (command: { type: string; [k: string]: unknown }): Promise<Frame> => {
    proc.stdin.write(`${JSON.stringify({ id: command.type, ...command })}\n`);
    Promise.resolve(proc.stdin.flush()).catch(() => {}); // omp ended: next() says why
    const f = await next((x) => x.type === "response" && x.id === command.type);
    if (f.success === false) throw new Error(typeof f.error === "string" ? f.error : `omp refused ${command.type}`);
    return f;
  };

  const silent = Promise.withResolvers<null>();
  const timer = setTimeout(() => silent.resolve(null), until - Date.now());
  const state = await Promise.race([ask({ type: "get_state" }), silent.promise]).finally(() => clearTimeout(timer));
  const refused = state?.data?.sessionId ? await starts.confirm(state.data.sessionId, until) : protectionRefusal([GUARD], "silent");
  if (refused) return { ok: false, blocked: true, reason: refused, error: refused };

  await ask({ type: "set_event_filter", events: [] }); // the run reads the answer at the end
  // A task may begin with one of the user's text commands or a skill, which omp expands. It is no command of omp's own:
  // with a leading space omp reads it as text.
  const command = /^\/([^\s:]+)/.exec(prompt)?.[1];
  const builtin = command && (await ask({ type: "get_available_commands" })).data?.commands?.some((c) => c.source === "builtin" && (c.name === command || c.aliases?.includes(command)));
  const taken = await ask({ type: "prompt", message: builtin ? ` ${prompt}` : prompt });
  if (taken.data?.agentInvoked !== false) {
    const done = await next((f) => f.type === "prompt_result" && f.id === "prompt");
    if (done.status !== "completed") return { ok: false, error: (typeof done.error === "object" ? done.error.message : done.error)?.slice(0, 500) || `the agent ended: ${done.status}` };
    if (!done.sessionSettled) await next((f) => f.type === "session_settled"); // work it left running comes back as another turn
  }
  const output = ((await ask({ type: "get_last_assistant_text" })).data?.text ?? "").trim();
  Promise.resolve(proc.stdin.end()).catch(() => {}); // omp leaves when its input ends
  const grace = setTimeout(() => proc.kill("SIGKILL"), 5000);
  await proc.exited.finally(() => clearTimeout(grace));
  return { ok: true, output };
}

// ── P-AGENT.11a (ADR-0139): segmented runs with ENFORCED approval halts ─────────────────────────────────
//
// The SegmentedRun machine (harness/agent/segments.ts) owns the halt; this registry only parks paused
// machines between the /api/agent/run request and the human's approve/deny. Entries expire after 30
// minutes — an expired approval is a refusal (fail-closed), never an auto-continue.

interface PausedEntry {
  machine: SegmentedRun;
  runDir: string;
  model: string;
  tools: readonly string[];
  prompt: string;
  timeoutMs?: number;
  parkedAt: number;
  workspace: string; // P-AGENT.11b: child specs + trust labels are loaded from here
  lineage: string[]; // P-AGENT.11b: spec_id chain root→current for the cycle/depth guards
  runId: string; // P-AGENT.13: stable run/trace id; ALSO the approval-resume handle (one id per run)
  recorder: TraceRecorder; // P-AGENT.13: fail-soft provenance — recording never breaks the run
  env?: Record<string, string>; // P-AGENT.16: provider-fetched secrets (memory-only; parked runs keep them ≤ TTL)
}

const PAUSE_TTL_MS = 30 * 60_000;
const pausedRuns = new Map<string, PausedEntry>(); // dynamic registry keyed by minted run id

function prunePaused(now: number): void {
  for (const [id, e] of pausedRuns) if (now - e.parkedAt > PAUSE_TTL_MS) pausedRuns.delete(id);
}

/** P-AGENT.11b: execute a subagent boundary — the CHILD agent under the CHILD's allow-list + trust label.
 *  Every guard hole is a run failure (fail-closed), never a skipped step. */
async function execChildAgent(entry: PausedEntry, boundary: SubagentBoundary): Promise<AgentRunResult> {
  const childSpec = boundary.specId ? loadSpecFile(entry.workspace, boundary.specId) : null;
  const guard = subagentGuard(entry.lineage, boundary, childSpec);
  if (!guard.ok) return { ok: false, error: guard.error };
  const trust = loadSpecTrust(entry.workspace, boundary.specId!);
  const gate = canAutoRun(trust.trustLabel);
  if (!gate.allowed) return { ok: false, blocked: true, reason: `sub-agent "${childSpec!.name}": ${gate.reason}` };
  const childDir = join(entry.workspace, ".omp", "agent-runs", childSpec!.spec_id);
  materializeBundle(buildAgent(childSpec!), childDir);
  const prior = entry.machine.transcript().filter((t) => t.trim()).join("\n\n");
  const childPrompt = `You are delegated the step \"${boundary.label}\" by a parent agent. Parent task: ${entry.prompt}${prior ? `\n\nContext from the parent agent's work so far:\n${prior}` : ""}`;
  const childRunId = `run_${crypto.randomUUID()}`;
  const childLineage = [...entry.lineage, childSpec!.spec_id];
  const childRecorder = new TraceRecorder(entry.workspace, { run_id: childRunId, spec_id: childSpec!.spec_id, name: childSpec!.name, model: entry.model, prompt: childPrompt, lineage: childLineage });
  // P-AGENT.16: the CHILD's own provider-sourced secrets, fetched under the CHILD's declarations — a parent
  // never hands its credentials down. A failed fetch attempt refuses the child (fail-closed), which fails
  // the parent's subagent step exactly like any other child failure.
  const secretsT0 = Date.now();
  const childSecrets = resolveProviderSecrets(childSpec!, childDir);
  if (!childSecrets.skipped)
    childRecorder.step({ kind: "secrets", node_ids: [], label: "provider secrets", started_at: secretsT0, finished_at: Date.now(), ok: childSecrets.ok, detail: childSecrets.detail });
  if (!childSecrets.ok) {
    childRecorder.status("blocked");
    return { ok: false, blocked: true, reason: `sub-agent "${childSpec!.name}" secrets: ${childSecrets.detail}`, runId: childRunId };
  }
  const child = await driveSegments({
    machine: new SegmentedRun(childSpec!),
    runDir: childDir,
    model: entry.model,
    tools: childSpec!.tools, // the CHILD's own list
    prompt: childPrompt,
    timeoutMs: entry.timeoutMs,
    parkedAt: Date.now(),
    workspace: entry.workspace,
    lineage: childLineage,
    runId: childRunId,
    recorder: childRecorder,
    env: childSecrets.env,
  });
  // Defensive: the guard refuses children with approval nodes, so a nested park is unreachable — but if it
  // ever happened it would strand a machine; fail loudly instead.
  if (child.paused) return { ok: false, error: `sub-agent "${childSpec!.name}" halted at a nested approval (unsupported)` };
  return child;
}

/** Drive the machine until it halts (approval), completes, or a segment fails. Subagent boundaries are
 *  resolved INLINE (the child runs now, under its own allow-list); approval boundaries park the run. */
async function driveSegments(entry: PausedEntry): Promise<AgentRunResult> {
  const m = entry.machine;
  const rec = entry.recorder;
  for (;;) {
    if (m.state === "running") {
      const seg = m.currentSegment(); // the ONLY source of an executable prompt (keystone)
      // P-AGENT.15: the segment's reliability policy — bounded retries with linear backoff, and the
      // TIGHTEST node timeout constraining the whole segment spawn.
      let r: AgentRunResult = { ok: false, error: "segment did not run" };
      for (let attempt = 0; attempt <= seg.policy.retryMax; attempt++) {
        if (attempt > 0) await Bun.sleep(Math.min(10_000, seg.policy.backoffMs * attempt));
        const t0 = Date.now();
        r = await spawnGatedOmp({
          runDir: entry.runDir,
          model: entry.model,
          systemPrompt: seg.systemPrompt,
          tools: entry.tools,
          prompt: entry.prompt,
          timeoutMs: seg.policy.timeoutMs ?? entry.timeoutMs,
          env: entry.env, // P-AGENT.16
        });
        rec.step({
          kind: "segment",
          node_ids: seg.nodeIds,
          label: attempt ? `part ${seg.index + 1} (retry ${attempt}/${seg.policy.retryMax})` : `part ${seg.index + 1}`,
          started_at: t0,
          finished_at: Date.now(),
          ok: r.ok,
          detail: r.ok ? (r.output ?? "") : (r.error ?? "segment failed"),
        });
        if (r.ok) break;
      }
      if (!r.ok) { rec.status("error"); return { ...r, runId: entry.runId }; } // retries exhausted — the run fails
      m.recordSegmentOutput(r.output ?? "");
      continue;
    }
    if (m.state === "at-branch") {
      // P-AGENT.11c: the decision came back in the segment output as a `CHOICE: <option>` line. No parseable
      // choice → the run FAILS with the expected options named — the runner never guesses a path.
      const b = m.pendingBranch()!;
      const choice = parseBranchChoice(m.transcript().at(-1) ?? "", b.options);
      if (!choice) {
        const expected = b.options.map((o) => o.label).join(", ");
        rec.step({ kind: "branch", node_ids: [b.nodeId], label: b.label, started_at: Date.now(), finished_at: Date.now(), ok: false, detail: `no parseable CHOICE line; expected one of: ${expected}` });
        rec.status("error");
        return { ok: false, error: `branch "${b.label}": the agent did not emit a parseable CHOICE line (expected one of: ${expected})`, runId: entry.runId };
      }
      m.takeBranch(choice.edgeId);
      rec.step({ kind: "branch", node_ids: [b.nodeId], label: b.label, started_at: Date.now(), finished_at: Date.now(), ok: true, detail: `chose "${choice.label}"; the not-taken path is skipped` });
      continue;
    }
    if (m.state === "awaiting-subagent") {
      const boundary = m.pendingSubagent()!;
      const t0 = Date.now();
      const child = await execChildAgent(entry, boundary);
      rec.step({ kind: "subagent", node_ids: [boundary.nodeId], label: boundary.label, started_at: t0, finished_at: Date.now(), ok: child.ok, detail: child.ok ? `child ${child.runId ?? "?"}: ${child.output ?? ""}` : (child.error ?? child.reason ?? "sub-agent failed") });
      if (!child.ok) { rec.status(child.blocked ? "blocked" : "error"); return { ...child, runId: entry.runId }; }
      m.recordSubagentOutput(`Sub-agent \"${boundary.label}\" output:\n${child.output ?? ""}`);
      continue;
    }
    break;
  }
  if (m.state === "awaiting-approval") {
    entry.parkedAt = Date.now();
    pausedRuns.set(entry.runId, entry); // the run's stable id IS the approval handle (invariant #9)
    const halt = m.pendingApproval()!;
    rec.status("awaiting-approval");
    return { ok: true, runId: entry.runId, paused: { runId: entry.runId, nodeId: halt.nodeId, label: halt.label, outputSoFar: m.transcript().filter((t) => t.trim()).join("\n\n") } };
  }
  if (m.state === "denied") { rec.status("denied"); return { ok: false, blocked: true, reason: m.denyReason, runId: entry.runId }; }
  rec.status("completed", m.finalOutput());
  return { ok: true, output: m.finalOutput(), runId: entry.runId };
}

/** Entry point used by /api/agent/run: one-shot for approval-free specs, segmented otherwise. */
export async function startAgentRun(opts: AgentRunOpts): Promise<AgentRunResult> {
  prunePaused(Date.now());
  const runId = `run_${crypto.randomUUID()}`; // stable per run (invariant #9): trace id + approval handle
  // P-AGENT.11a/.11b: approval or subagent nodes need the segment runner; plain specs stay one-shot.
  const hasBoundary = opts.spec.nodes?.some?.((n) => n.kind === "approval" || n.kind === "subagent");
  if (!hasBoundary) {
    // P-AGENT.13: the one-shot path is a single-step trace (refusals + errors are audit-worthy too).
    const rec = new TraceRecorder(opts.workspace, {
      run_id: runId,
      spec_id: opts.spec.spec_id ?? "unknown",
      name: opts.spec.name ?? "agent",
      model: opts.model,
      prompt: opts.prompt,
      lineage: [opts.spec.spec_id ?? "unknown"],
    });
    // P-AGENT.16: provider-sourced secrets, fetched just-in-time (skipped when none declared / no connector).
    const secretsT0 = Date.now();
    const secrets = resolveProviderSecrets(opts.spec, join(opts.workspace, ".omp", "agent-runs", opts.spec.spec_id ?? "unknown"));
    if (!secrets.skipped)
      rec.step({ kind: "secrets", node_ids: [], label: "provider secrets", started_at: secretsT0, finished_at: Date.now(), ok: secrets.ok, detail: secrets.detail });
    if (!secrets.ok) {
      rec.status("blocked");
      return { ok: false, blocked: true, reason: `provider secrets: ${secrets.detail}`, runId };
    }
    const t0 = Date.now();
    const r = await runBuiltAgent({ ...opts, env: secrets.env });
    rec.step({ kind: "segment", node_ids: (opts.spec.nodes ?? []).map((n) => n.id), label: "one-shot run", started_at: t0, finished_at: Date.now(), ok: r.ok, detail: r.ok ? (r.output ?? "") : (r.error ?? r.reason ?? "run failed") });
    rec.status(r.ok ? "completed" : r.blocked ? "blocked" : "error", r.output);
    return { ...r, runId };
  }

  // Same fail-closed pre-flight as the one-shot path: trust gate, then validation, then materialize.
  const gate = canAutoRun(opts.trustLabel ?? "trusted");
  if (!gate.allowed) return { ok: false, blocked: true, reason: gate.reason };
  const v = validateSpec(opts.spec);
  if (!v.ok) return { ok: false, error: `invalid spec: ${v.errors.join("; ")}` };
  if (!opts.prompt.trim()) return { ok: false, error: "enter a task for the agent to run" };

  const runDir = join(opts.workspace, ".omp", "agent-runs", v.spec!.spec_id);
  materializeBundle(buildAgent(v.spec!), runDir);
  const recorder = new TraceRecorder(opts.workspace, { run_id: runId, spec_id: v.spec!.spec_id, name: v.spec!.name, model: opts.model, prompt: opts.prompt, lineage: [v.spec!.spec_id] });
  // P-AGENT.16: provider-sourced secrets before the first segment; a failed attempt refuses the run.
  const secretsT0 = Date.now();
  const secrets = resolveProviderSecrets(v.spec!, runDir);
  if (!secrets.skipped)
    recorder.step({ kind: "secrets", node_ids: [], label: "provider secrets", started_at: secretsT0, finished_at: Date.now(), ok: secrets.ok, detail: secrets.detail });
  if (!secrets.ok) {
    recorder.status("blocked");
    return { ok: false, blocked: true, reason: `provider secrets: ${secrets.detail}`, runId };
  }
  return driveSegments({
    machine: new SegmentedRun(v.spec!),
    runDir,
    model: opts.model,
    tools: v.spec!.tools,
    prompt: opts.prompt,
    timeoutMs: opts.timeoutMs,
    parkedAt: Date.now(),
    workspace: opts.workspace,
    lineage: [v.spec!.spec_id],
    runId,
    recorder,
    env: secrets.env,
  });
}

/** Resolve a parked approval. Unknown/expired run ids are refusals (fail-closed), never auto-continues. */
export async function approveAgentRun(runId: string, approve: boolean, reason?: string): Promise<AgentRunResult> {
  prunePaused(Date.now());
  const entry = pausedRuns.get(runId);
  if (!entry) return { ok: false, error: "unknown or expired approval. Run the agent again" };
  pausedRuns.delete(runId); // consumed either way; a resumed run re-parks under the SAME stable id
  const halt = entry.machine.pendingApproval();
  const t0 = Date.now();
  if (!approve) {
    entry.machine.deny(reason || "denied by the user at the approval checkpoint");
    entry.recorder.step({ kind: "approval", node_ids: halt ? [halt.nodeId] : [], label: halt?.label ?? "approval", started_at: t0, finished_at: Date.now(), ok: false, detail: entry.machine.denyReason });
    entry.recorder.status("denied");
    return { ok: false, blocked: true, reason: entry.machine.denyReason, runId: entry.runId };
  }
  entry.recorder.step({ kind: "approval", node_ids: halt ? [halt.nodeId] : [], label: halt?.label ?? "approval", started_at: t0, finished_at: Date.now(), ok: true, detail: "approved by the user" });
  entry.machine.approve();
  return driveSegments(entry);
}
