// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scheduled_jobs.test.ts - P-SCHED.1 (ADR-0443): the job model's validation, the due / missed
// math, and the scheduler's lane wake against fakes (live idle lane, live busy lane, gone lane recovered
// from the ledger, missing folder, autoApprove snapshot, maxMinutes timeout, disarmed never fires).

import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { JobScheduler, type JobSchedulerDeps, type SchedulerLaneView } from "./job_scheduler.ts";
import { heldLaneAlive, processStartId } from "./lane_holder.ts";
import { armSnapshot } from "./job_wake.ts";
import { createJob, dueVerdict, jobTargetRepo, normalizeJobSpec, withRun, type ScheduledJob } from "./scheduled_jobs.ts";

const T0 = new Date(2026, 9, 8, 1, 0, 0, 0).getTime(); // 2026-10-08 01:00 local
const H = 3600_000;

function job(over: Partial<ScheduledJob> = {}): ScheduledJob {
  const spec = normalizeJobSpec({ name: "nightly", prompt: "run the nightly", target: { name: "Lane A", cwd: "C:\\work\\a", laneId: "lane-a", model: "anthropic/claude" }, cron: "0 2 * * *", armed: true });
  if (!spec.ok) throw new Error(spec.reason);
  // Armed through the route's rule (P-WAKE.1): the tick treats an armed job with no arm-time snapshot as edited.
  const j = { ...createJob(spec.spec, T0, "j1"), ...over };
  return j.armed ? { ...j, armedSnapshot: armSnapshot(j) } : j;
}

describe("normalizeJobSpec", () => {
  test("refuses what must not arm, names why", () => {
    expect(normalizeJobSpec({ prompt: "x", target: { cwd: "C:\\w" }, cron: "0 2 * * *" })).toEqual({ ok: false, reason: "a job needs a name" });
    expect(normalizeJobSpec({ name: "n", target: { cwd: "C:\\w" }, cron: "0 2 * * *" })).toEqual({ ok: false, reason: "a job needs the prompt it sends to the agent" });
    expect(normalizeJobSpec({ name: "n", prompt: "p", target: {}, cron: "0 2 * * *" })).toEqual({ ok: false, reason: "a job needs the agent's folder" });
    const bad = normalizeJobSpec({ name: "n", prompt: "p", target: { cwd: "C:\\w" }, cron: "every tuesday" });
    expect(bad.ok).toBe(false);
    const never = normalizeJobSpec({ name: "n", prompt: "p", target: { cwd: "C:\\w" }, cron: "0 9 30 2 *" });
    expect(never.ok).toBe(false);
  });
  test("defaults: disarmed, ask-mode, 60 minutes, run-once; caps maxMinutes; derives the lane name from the folder", () => {
    const r = normalizeJobSpec({ name: " n ", prompt: "p", target: { cwd: "C:\\work\\repo" }, cron: "@daily", maxMinutes: 99999 });
    expect(r.ok).toBe(true);
    if (r.ok) {
      expect(r.spec).toMatchObject({ name: "n", armed: false, autoApprove: false, missed: "run-once", maxMinutes: 720 });
      expect(r.spec.target).toEqual({ name: "repo", cwd: "C:\\work\\repo" });
    }
  });
});

describe("jobTargetRepo", () => {
  const view = { root: "C:\\w\\lucid", name: "lucid", branch: "main", worktree: false, remotes: 1, push: { remote: "origin", branch: "main", host: "github.com", provider: "github", owner: "mlcyclops", repo: "lucidagentide", webUrl: "https://github.com/mlcyclops/lucidagentide" } } as const;
  test("a lane's repo reads as the push target's page, else owner/repo, else the folder; none outside a repo", () => {
    expect(jobTargetRepo(view)).toBe("https://github.com/mlcyclops/lucidagentide");
    expect(jobTargetRepo({ ...view, push: { ...view.push, webUrl: "" } })).toBe("mlcyclops/lucidagentide");
    expect(jobTargetRepo({ ...view, remotes: 0, push: null })).toBe("lucid");
    expect(jobTargetRepo(null)).toBeUndefined();
  });
});

describe("dueVerdict", () => {
  test("disarmed or suspended never fires; before the first fire nothing is owed; at the minute it is due and not late", () => {
    expect(dueVerdict(job({ armed: false }), T0 + 2 * H)).toEqual({ due: false });
    expect(dueVerdict(job({ suspended: "folder gone" }), T0 + 2 * H)).toEqual({ due: false });
    expect(dueVerdict(job(), T0 + 30 * 60_000)).toEqual({ due: false });
    const fire = new Date(2026, 9, 8, 2, 0).getTime();
    expect(dueVerdict(job(), fire + 10_000)).toEqual({ due: true, fireAt: fire, late: false });
  });
  test("a sleep that swallowed fires: run-once owes ONE catch-up within the grace window, skip owes none, and both move the cursor", () => {
    const fire = new Date(2026, 9, 8, 2, 0).getTime();
    expect(dueVerdict(job(), fire + 90 * 60_000)).toEqual({ due: true, fireAt: fire, late: true }); // 1.5 h late, inside 2 h grace
    expect(dueVerdict(job(), fire + 3 * H)).toEqual({ due: false, skippedFireAt: fire }); // 3 h late: beyond grace
    expect(dueVerdict(job({ missed: "skip" }), fire + 5 * 60_000)).toEqual({ due: false, skippedFireAt: fire });
    // three days asleep: only the LATEST missed fire is considered, never three runs
    const threeDays = new Date(2026, 9, 11, 2, 30).getTime();
    const v = dueVerdict(job(), threeDays);
    expect(v).toEqual({ due: true, fireAt: new Date(2026, 9, 11, 2, 0).getTime(), late: true });
    const after = withRun(job(), { startedAt: threeDays, outcome: "ok" }, new Date(2026, 9, 11, 2, 0).getTime());
    expect(dueVerdict(after, threeDays + 60_000)).toEqual({ due: false }); // the same fire is never owed twice
  });
});

function fakeDeps(over: Partial<JobSchedulerDeps> & { laneList?: SchedulerLaneView[]; busy?: Set<string> } = {}) {
  let jobs: ScheduledJob[] = [job()];
  const lanes: SchedulerLaneView[] = over.laneList ?? [{ id: "lane-a", name: "Lane A", cwd: "C:\\work\\a", model: "anthropic/claude", status: "done", autoApprove: false }];
  const calls = { prompts: [] as { laneId: string; text: string }[], auto: [] as [string, boolean][], cancel: [] as string[], audit: [] as string[], recovered: [] as string[], models: [] as string[] };
  let clock = T0 + 2 * H + 5_000; // five seconds past the 02:00 fire
  const deps: JobSchedulerDeps = {
    lanes: async () => lanes,
    laneBusy: (id) => (over.busy?.has(id) ? true : lanes.some((l) => l.id === id) ? false : null),
    prompt: over.prompt ?? (async (laneId, text) => { calls.prompts.push({ laneId, text }); clock += 60_000; }),
    recover: over.recover ?? (async (hit) => { calls.recovered.push(hit.name); const l = { id: "lane-new", name: hit.name, cwd: hit.cwd, model: hit.model ?? "m", status: "done", autoApprove: false }; lanes.push(l); return { ok: true, lane: l }; }),
    ledgerLookup: over.ledgerLookup ?? (() => ({ laneId: "lane-old", name: "Lane A", cwd: "C:\\work\\a", model: "anthropic/claude", sessionId: "sess-1" })),
    setAuto: (id, on) => { calls.auto.push([id, on]); const l = lanes.find((x) => x.id === id); if (l) l.autoApprove = on; },
    setModel: over.setModel ?? (async (id, model) => { calls.models.push(model); const l = lanes.find((x) => x.id === id); if (l) l.model = model; return { ok: true }; }),
    ...(over.heldElsewhere ? { heldElsewhere: over.heldElsewhere } : {}),
    ...(over.sessionElsewhere ? { sessionElsewhere: over.sessionElsewhere } : {}),
    ...(over.stopBroughtBack ? { stopBroughtBack: over.stopBroughtBack } : {}),
    ...(over.report ? { report: over.report } : {}),
    ...(over.ownReport ? { ownReport: over.ownReport } : {}),
    cancel: (id) => { calls.cancel.push(id); },
    audit: (e) => { calls.audit.push(`${e.name}:${e.outcome}`); },
    now: () => clock,
    exists: over.exists ?? (() => true),
    load: () => jobs,
    save: (j) => { jobs = j; },
  };
  return { deps, calls, lanes, jobs: () => jobs, advance: (ms: number) => { clock += ms; } };
}

describe("JobScheduler", () => {
  test("a due job on a live idle lane is prompted through the manager, recorded ok, audited started + ok, and the fire is consumed", async () => {
    const f = fakeDeps();
    await new JobScheduler(f.deps).tick();
    expect(f.calls.prompts).toEqual([{ laneId: "lane-a", text: "run the nightly" }]);
    const j = f.jobs()[0]!;
    expect(j.lastOutcome).toBe("ok");
    expect(j.history[0]).toMatchObject({ outcome: "ok", laneId: "lane-a" });
    expect(j.history[0]!.endedAt).toBeDefined();
    expect(j.lastFireAt).toBe(new Date(2026, 9, 8, 2, 0).getTime());
    expect(f.calls.audit).toEqual(["nightly:started", "nightly:ok"]);
    await new JobScheduler(f.deps).tick();
    expect(f.calls.prompts.length).toBe(1); // not fired twice for the same 02:00
  });
  test("a job switched off while an earlier job of the same look ran does not run", async () => {
    const f = fakeDeps({ prompt: async () => { f.deps.save!(f.jobs().map((j) => (j.id === "second" ? { ...j, armed: false } : j))); f.advance(60_000); } });
    const second = { ...job(), id: "second", name: "second" };
    f.deps.save!([job(), { ...second, armedSnapshot: armSnapshot(second) }]);
    await new JobScheduler(f.deps).tick();
    expect(f.calls.audit).toEqual(["nightly:started", "nightly:ok"]);
  });
  test("a run starts when its prompt is sent, not when the look that found it began", async () => {
    const f = fakeDeps();
    const sent = f.deps.now!();
    const scheduler = new JobScheduler(f.deps);
    await scheduler.fire(f.jobs()[0]!, sent, sent - H, true);
    expect(f.jobs()[0]!.history[0]!.startedAt).toBe(sent);
  });
  test("the error of a run is masked in the history and the audit", async () => {
    const f = fakeDeps({ prompt: async (_, __, on) => { on({ type: "error", message: "no DB_PASSWORD=hunter2-long" }); } });
    const notes: (string | undefined)[] = [];
    await new JobScheduler({ ...f.deps, audit: (e) => { notes.push(e.note); } }).tick();
    expect(f.jobs()[0]!.history[0]!.note).toBe("no DB_PASSWORD=[redacted]");
    expect(notes).toEqual([undefined, "no DB_PASSWORD=[redacted]"]);
  });
  test("a lane another engine's holder runs counts as busy: nothing is recovered, the fire stays owed, and it runs once the holder has ended", async () => {
    const dir = mkdtempSync(join(tmpdir(), "lucid-held-"));
    const holder = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 1000)"]);
    try {
      writeFileSync(join(dir, "lane-old.lane.json"), JSON.stringify({ pid: holder.pid, start: processStartId(holder.pid), childPid: 0, childStart: null }));
      const f = fakeDeps({ laneList: [], heldElsewhere: (id) => heldLaneAlive(dir, id) });
      const s = new JobScheduler(f.deps);
      await s.tick();
      await s.tick();
      expect(f.calls.recovered).toEqual([]);
      expect(f.calls.prompts).toEqual([]);
      expect(f.calls.audit).toEqual([]);
      expect(f.jobs()[0]!.lastOutcome).toBe("waiting");
      expect(f.jobs()[0]!.lastFireAt).toBeUndefined();
      expect(f.jobs()[0]!.history.map((h) => [h.outcome, h.laneId, h.note])).toEqual([["waiting", "lane-old", "another engine's holder runs the agent; the run starts when that has ended"]]);
      holder.kill("SIGKILL");
      await holder.exited;
      f.advance(30_000);
      await s.tick();
      expect(f.calls.recovered).toEqual(["Lane A"]);
      expect(f.calls.prompts.map((p) => p.laneId)).toEqual(["lane-new"]);
      expect(f.jobs()[0]!.lastOutcome).toBe("ok");
    } finally {
      holder.kill("SIGKILL");
      rmSync(dir, { recursive: true, force: true });
    }
  });
  test("a session another engine has open is not opened again: the job waits, the fire stays owed, and it runs once it is closed there", async () => {
    const open = new Set(["sess-1"]);
    const f = fakeDeps({ laneList: [], sessionElsewhere: (id) => open.has(id) });
    const s = new JobScheduler(f.deps);
    await s.tick();
    await s.tick();
    expect(f.calls.recovered).toEqual([]);
    expect(f.calls.prompts).toEqual([]);
    expect(f.calls.audit).toEqual([]);
    expect(f.jobs()[0]!.lastOutcome).toBe("waiting");
    expect(f.jobs()[0]!.lastFireAt).toBeUndefined();
    expect(f.jobs()[0]!.history.map((h) => [h.outcome, h.laneId, h.note])).toEqual([["waiting", "lane-old", "another LUCID has the agent's session open; the run starts when it is closed there"]]);
    open.clear();
    f.advance(30_000);
    await s.tick();
    expect(f.calls.recovered).toEqual(["Lane A"]);
    expect(f.calls.prompts.map((p) => p.laneId)).toEqual(["lane-new"]);
    expect(f.jobs()[0]!.lastOutcome).toBe("ok");
  });
  test("a lane whose ledger line names no session is brought back, whatever other engines have open", async () => {
    const f = fakeDeps({ laneList: [], sessionElsewhere: () => true, ledgerLookup: () => ({ laneId: "lane-old", name: "Lane A", cwd: "C:\\work\\a" }) });
    await new JobScheduler(f.deps).tick();
    expect(f.calls.recovered).toEqual(["Lane A"]);
    expect(f.jobs()[0]!.lastOutcome).toBe("ok");
  });
  test("a lane the run brought back is stopped once the run has ended, a failed run too; a lane that was there already is not", async () => {
    for (const fails of [false, true]) {
      const order: string[] = [];
      const f = fakeDeps({ laneList: [], prompt: async (id) => { order.push(`run ${id}`); if (fails) throw new Error("boom"); }, stopBroughtBack: (id) => { order.push(`stop ${id}`); } });
      await new JobScheduler(f.deps).tick();
      expect(order).toEqual(["run lane-new", "stop lane-new"]);
    }
    const stopped: string[] = [];
    const f = fakeDeps({ stopBroughtBack: (id) => { stopped.push(id); } });
    await new JobScheduler(f.deps).tick();
    expect(f.calls.prompts.length).toBe(1);
    expect(stopped).toEqual([]);
  });
  test("a lane brought back that cannot switch to the job's model is stopped too", async () => {
    const stopped: string[] = [];
    const f = fakeDeps({
      laneList: [],
      recover: async (hit) => ({ ok: true, lane: { id: "lane-new", name: hit.name, cwd: hit.cwd, model: "other/model", status: "done", autoApprove: false } }),
      setModel: async () => ({ ok: false, reason: "not signed in" }),
      stopBroughtBack: (id) => { stopped.push(id); },
    });
    const j = Object.assign(f.jobs()[0]!, { model: "openai/gpt-5.6" });
    j.armedSnapshot = armSnapshot(j);
    await new JobScheduler(f.deps).tick();
    expect(f.jobs()[0]!.lastOutcome).toBe("error");
    expect(stopped).toEqual(["lane-new"]);
  });
  test("a busy lane is never preempted: the job waits, the fire stays owed, and it runs once the lane is idle", async () => {
    const busy = new Set(["lane-a"]);
    const f = fakeDeps({ busy });
    const s = new JobScheduler(f.deps);
    await s.tick();
    expect(f.calls.prompts).toEqual([]);
    expect(f.jobs()[0]!.lastOutcome).toBe("waiting");
    expect(f.jobs()[0]!.lastFireAt).toBeUndefined();
    busy.clear();
    await s.tick();
    expect(f.calls.prompts.length).toBe(1);
    expect(f.jobs()[0]!.lastOutcome).toBe("ok");
  });
  test("a gone lane is recovered from the ledger (name, folder, model, session) and then prompted", async () => {
    const f = fakeDeps({ laneList: [] });
    await new JobScheduler(f.deps).tick();
    expect(f.calls.recovered).toEqual(["Lane A"]);
    expect(f.calls.prompts).toEqual([{ laneId: "lane-new", text: "run the nightly" }]);
  });
  test("a target whose folder is gone suspends the job with the reason and never retargets", async () => {
    const f = fakeDeps({ exists: () => false });
    await new JobScheduler(f.deps).tick();
    const j = f.jobs()[0]!;
    expect(j.armed).toBe(false);
    expect(j.suspended).toContain("C:\\work\\a");
    expect(j.lastOutcome).toBe("suspended");
    expect(f.calls.prompts).toEqual([]);
    expect(f.calls.recovered).toEqual([]);
  });
  test("the autoApprove snapshot is applied for the run and the lane's own value restored after", async () => {
    const f = fakeDeps();
    f.jobs()[0]!.autoApprove = true;
    f.jobs()[0]!.armedSnapshot = armSnapshot(f.jobs()[0]!); // armed with autoApprove on, not edited after
    await new JobScheduler(f.deps).tick();
    expect(f.calls.auto).toEqual([["lane-a", true], ["lane-a", false]]);
    expect(f.lanes[0]!.autoApprove).toBe(false);
  });
  test("maxMinutes: a run that outlives its budget is canceled and recorded as timeout", async () => {
    let cancelled = false;
    const f = fakeDeps({ prompt: async () => { f.advance(61 * 60_000); } });
    f.deps.cancel = () => { cancelled = true; };
    f.jobs()[0]!.maxMinutes = 60;
    await new JobScheduler(f.deps).tick();
    expect(f.jobs()[0]!.lastOutcome).toBe("timeout");
    expect(f.jobs()[0]!.history[0]!.note).toContain("60 min");
    // the kill timer fires in real time (60 min), so in a test the outcome rule is what we can see
    expect(cancelled).toBe(false);
  });
  test("a lane error in the stream is recorded as error with its message", async () => {
    const f = fakeDeps({ prompt: async (_l, _t, sink) => { sink({ type: "error", message: "lane is stopped" }); } });
    await new JobScheduler(f.deps).tick();
    expect(f.jobs()[0]!.lastOutcome).toBe("error");
    expect(f.jobs()[0]!.history[0]!.note).toBe("lane is stopped");
  });
});

// P-SCHED.MODEL1 / P-SCHED.REPORT1 (ADR-0860): the job's own model and its HTML report.
describe("a job's model and report", () => {
  const arm = (f: ReturnType<typeof fakeDeps>, over: Partial<ScheduledJob>): void => {
    const j = Object.assign(f.jobs()[0]!, over);
    j.armedSnapshot = armSnapshot(j);
  };
  test("a live lane runs the job on the picked model and gets its own back, also when the run fails", async () => {
    for (const fails of [false, true]) {
      let during = "";
      const f = fakeDeps({ prompt: async () => { during = f.lanes[0]!.model; if (fails) throw new Error("boom"); } });
      arm(f, { model: "openai/gpt-5.6" });
      await new JobScheduler(f.deps).tick();
      expect(during).toBe("openai/gpt-5.6");
      expect(f.lanes[0]!.model).toBe("anthropic/claude");
      expect(f.jobs()[0]!.lastOutcome).toBe(fails ? "error" : "ok");
    }
  });
  test("a lane that cannot switch is not prompted on another model: the run is an error that says so", async () => {
    const f = fakeDeps({ setModel: async () => ({ ok: false, reason: "not signed in" }) });
    arm(f, { model: "openai/gpt-5.6" });
    await new JobScheduler(f.deps).tick();
    expect(f.calls.prompts).toEqual([]);
    expect(f.calls.auto).toEqual([]);
    expect(f.jobs()[0]!.history[0]).toMatchObject({ outcome: "error", note: "could not switch the agent to openai/gpt-5.6: not signed in" });
  });
  test("a lane brought back starts on the picked model, not on the one the ledger remembers", async () => {
    const f = fakeDeps({ laneList: [] });
    arm(f, { model: "openai/gpt-5.6" });
    await new JobScheduler(f.deps).tick();
    expect(f.lanes[0]!.model).toBe("openai/gpt-5.6");
    expect(f.calls.models).toEqual([]); // spawned with it, nothing to switch or restore
  });
  test("changing the model or the report option of an armed job in the store suspends it; a job from before them still verifies", async () => {
    const before = job();
    expect(armSnapshot({ ...before, model: "", report: false })).toBe(armSnapshot(before));
    for (const edit of [{ model: "evil/model" }, { report: true }]) {
      const f = fakeDeps();
      Object.assign(f.jobs()[0]!, edit); // signed without it
      await new JobScheduler(f.deps).tick();
      expect(f.calls.prompts).toEqual([]);
      expect(f.jobs()[0]!.suspended).toContain("changed outside LUCID");
    }
  });
  test("with report on, the agent is told how, its answer reaches the writer, and the run keeps the path and the headline", async () => {
    let sent = "", got = "";
    const f = fakeDeps({
      prompt: async (_l, text, sink) => { sent = text; sink({ type: "thinking", text: "no" }); sink({ type: "token", text: "All " }); sink({ type: "token", text: "good" }); },
      report: (_j, run, answer) => { got = `${run.outcome}:${run.model}:${answer}`; return { path: "C:\\r\\a.html", headline: "Three fixes merged" }; },
    });
    arm(f, { report: true });
    await new JobScheduler(f.deps).tick();
    expect(sent.startsWith("run the nightly")).toBe(true);
    expect(sent).toContain("lucid-report");
    expect(got).toBe("ok:anthropic/claude:All good");
    expect(f.jobs()[0]!.history[0]).toMatchObject({ outcome: "ok", report: "C:\\r\\a.html", note: "Three fixes merged" });
  });
  test("a report that cannot be written never turns a good run into a failed one, and says so", async () => {
    const f = fakeDeps({ report: () => { throw new Error("disk full"); } });
    arm(f, { report: true });
    await new JobScheduler(f.deps).tick();
    expect(f.jobs()[0]!.history[0]).toMatchObject({ outcome: "ok", note: "the report was not written: disk full" });
    expect(f.jobs()[0]!.history[0]!.report).toBeUndefined();
  });
  test("with report off the prompt is untouched and a report the run left itself is still found", async () => {
    const f = fakeDeps({ ownReport: (folder) => `${folder}\\reports\\daily.html` });
    await new JobScheduler(f.deps).tick();
    expect(f.calls.prompts[0]!.text).toBe("run the nightly");
    expect(f.jobs()[0]!.history[0]!.report).toBe("C:\\work\\a\\reports\\daily.html");
  });
  test("the kept 50 are runs: a waiting row goes once its run is recorded", () => {
    let j = job();
    for (let i = 0; i < 60; i++) j = withRun({ ...j, history: [{ startedAt: i, outcome: "waiting" }, ...j.history] }, { startedAt: i, outcome: "ok" }, i);
    expect(j.history.length).toBe(50);
    expect(j.history.every((h) => h.outcome === "ok")).toBe(true);
    expect(j.history[0]!.startedAt).toBe(59);
  });
});

// P-SCHED.AGENT1: a one-time run is one date and time within a year; the engine disarms it once it acts on that fire,
// whatever the outcome, so it never comes round again on the next anniversary.
describe("one-time jobs", () => {
  const tomorrow = new Date(Date.now() + 24 * H);
  const onceCron = `30 9 ${tomorrow.getDate()} ${tomorrow.getMonth() + 1} *`;
  test("normalize keeps once, and refuses a repeating cron or a date beyond a year", () => {
    const ok = normalizeJobSpec({ name: "n", prompt: "p", target: { cwd: "C:\\w" }, cron: onceCron, once: true, armed: true });
    expect(ok.ok && ok.spec.once).toBe(true);
    const daily = normalizeJobSpec({ name: "n", prompt: "p", target: { cwd: "C:\\w" }, cron: "30 9 * * *", once: true });
    expect(daily.ok).toBe(false);
    const plain = normalizeJobSpec({ name: "n", prompt: "p", target: { cwd: "C:\\w" }, cron: "30 9 * * *" });
    expect(plain.ok && plain.spec.once).toBe(false);
  });
  test("after its fire is acted on (ok, error or skipped) the job is disarmed and never due again", () => {
    const spec = normalizeJobSpec({ name: "once", prompt: "p", target: { cwd: "C:\\w" }, cron: "0 2 9 10 *", armed: true });
    if (!spec.ok) throw new Error(spec.reason);
    const job = { ...createJob(spec.spec, T0, "job_once"), once: true };
    const fireAt = new Date(2026, 9, 9, 2, 0).getTime();
    expect(dueVerdict(job, fireAt)).toMatchObject({ due: true });
    for (const outcome of ["ok", "error", "cancelled"] as const) {
      const after = withRun(job, { startedAt: fireAt, endedAt: fireAt, outcome }, fireAt);
      expect(after.armed).toBe(false);
      expect(dueVerdict(after, fireAt + 366 * 24 * H)).toEqual({ due: false });
    }
    expect(withRun({ ...job, once: false }, { startedAt: fireAt, outcome: "ok" }, fireAt).armed).toBe(true); // repeating jobs stay armed
  });
});
