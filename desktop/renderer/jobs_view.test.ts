// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/jobs_view.test.ts - P-SCHED.2 (ADR-0443): the tile's show/attn rules, the hover grid's
// day/hour placement and row shape, the cadence builder, and the sheet's rows.

import { describe, expect, test } from "bun:test";
import { cadenceToCron, cronToCadence, externalWakeHtml, fmtNext, jobFormHtml, jobFormRead, jobFormValues, jobPatch, jobSpecFrom, NEW_JOB_VALUES, jobRowHtml, jobsHoverHtml, jobsSheetHtml, runListHtml, jobsSubText, jobsTile, osTaskToast, stayOpenNote, type JobView, type JobsData } from "./jobs_view.ts";

const now = new Date(2026, 9, 8, 14, 0).getTime(); // Thu 14:00
const H = 3600_000;
function job(over: Partial<JobView> = {}): JobView {
  return { id: "j1", name: "Nightly triage", prompt: "triage the tickets", cron: "0 2 * * *", armed: true, autoApprove: false, maxMinutes: 60, missed: "run-once", createdAt: now - 86_400_000, nextFireAt: now + 12 * H, history: [], target: { laneId: "l1", name: "Customer Portal", cwd: "C:\\work\\portal", repo: "https://github.com/acme/portal.git" }, ...over };
}
function data(over: Partial<JobsData> = {}): JobsData {
  return { jobs: [job()], running: [], upcoming: [{ at: now + 12 * H, jobId: "j1", name: "Nightly triage", lane: "Customer Portal", repo: "acme/portal" }], ...over };
}

describe("jobsTile", () => {
  test("no tile without jobs; the next fire once armed; `attn` on running, waiting, failed or suspended", () => {
    expect(jobsTile(null, now)).toBeNull();
    expect(jobsTile({ jobs: [], running: [], upcoming: [] }, now)).toBeNull();
    expect(jobsTile(data(), now)).toMatchObject({ n: "in 12h", label: "jobs", attn: false });
    expect(jobsTile(data({ jobs: [job({ armed: false })] }), now)).toMatchObject({ n: "off", attn: false });
    expect(jobsTile(data({ running: ["j1"] }), now)).toMatchObject({ n: "1 live", attn: true });
    expect(jobsTile(data({ jobs: [job({ lastOutcome: "error" })] }), now)?.attn).toBe(true);
    expect(jobsTile(data({ jobs: [job({ suspended: "folder gone", armed: false })] }), now)?.attn).toBe(true);
    expect(jobsTile(data(), now)?.tip).toContain("LUCID must stay open");
  });
  test("fmtNext: minutes, hours, then weekday + clock", () => {
    expect(fmtNext(now + 30_000, now)).toBe("now");
    expect(fmtNext(now + 25 * 60_000, now)).toBe("in 25m");
    expect(fmtNext(now + 3 * H, now)).toBe("in 3h");
    expect(fmtNext(new Date(2026, 9, 10, 2, 0).getTime(), now)).toBe("Sat 02:00");
    expect(fmtNext(null, now)).toBe("none");
  });
});

describe("jobsHoverHtml", () => {
  test("places each fire in its day column and hour row (today first), marks a crowded cell, lists the next five as single-line rows", () => {
    const fires = [now + 12 * H, now + 12 * H + 60_000, now + 36 * H, now + 5 * 86_400_000 + 3 * H];
    const h = jobsHoverHtml(data({ upcoming: fires.map((at, i) => ({ at, jobId: `j${i}`, name: `job ${i}`, lane: "L", repo: "r" })) }), now);
    const cells = h.match(/<div class="jg-c[^"]*"/g) ?? [];
    expect(cells.length).toBe(7 * 24);
    // today 02:00 (tomorrow actually: now is Thu 14:00, +12h = Fri 02:00 => day 1, hour 2)
    const idx = (day: number, hour: number) => hour * 7 + day;
    expect(cells[idx(1, 2)]).toContain("many"); // two fires in the same hour
    expect(cells[idx(2, 2)]).toContain("one"); // +36h = Sat 02:00
    expect(cells[idx(5, 17)]).toContain("one"); // +5d 3h = Tue 17:00
    expect(cells[idx(0, 14)]).not.toContain("one");
    expect(h.match(/jn-row/g)?.length).toBe(4);
    expect(h).toContain("today");
    expect(h).toContain("LUCID must stay open");
  });
  test("fires beyond the week are ignored; with none it says so", () => {
    const h = jobsHoverHtml(data({ upcoming: [{ at: now + 9 * 86_400_000, jobId: "j", name: "far", lane: "L", repo: "r" }] }), now);
    expect(h).not.toContain('jg-c one');
    expect(h).toContain("No fires in the next seven days");
  });
});

describe("cadenceToCron", () => {
  test("daily and weekly build from the pickers; cron passes through only when it parses; bad input is null", () => {
    expect(cadenceToCron("daily", "02:30", [], "")).toBe("30 2 * * *");
    expect(cadenceToCron("weekly", "18:00", [1, 3, 5, 5], "")).toBe("0 18 * * 1,3,5");
    expect(cadenceToCron("weekly", "18:00", [], "")).toBeNull();
    expect(cadenceToCron("daily", "25:00", [], "")).toBeNull();
    expect(cadenceToCron("cron", "", [], "*/15 9-17 * * 1-5")).toBe("*/15 9-17 * * 1-5");
    expect(cadenceToCron("cron", "", [], "every tuesday")).toBeNull();
  });
});

describe("the sheet", () => {
  test("a row names the job, its schedule in words, the target with repo and model, and offers Arm/Disarm, Run now, History, Delete", () => {
    const r = jobRowHtml(job({ target: { laneId: "l1", name: "Portal", cwd: "C:\\w\\portal", model: "anthropic/claude-haiku-5-5", repo: "https://github.com/acme/portal.git" } }), now, false);
    expect(r).toContain("every day at 02:00");
    expect(r).toContain("acme/portal");
    expect(r).toContain("claude-haiku-5-5");
    expect(r).toContain('data-arm-to="0"'); // armed -> Disarm
    expect(r).toContain("data-job-run");
    expect(r).toContain("data-job-del");
    expect(jobRowHtml(job({ armed: false }), now, false)).toContain('data-arm-to="1"');
    expect(jobRowHtml(job({ suspended: "the lane's folder no longer exists: C:\\w" }), now, false)).toContain("suspended");
    expect(jobRowHtml(job(), now, true)).toContain("running");
  });
  test("the sheet lists live lanes and remembered lanes as targets and carries the add form with a disarmed default", () => {
    const h = jobsSheetHtml(data(), [{ laneId: "l1", name: "Portal", cwd: "C:\\w\\portal", live: true }, { laneId: "l9", name: "Old", cwd: "C:\\w\\old", live: false }], now);
    expect(h).toContain("Portal · portal</option>");
    expect(h).toContain("Old · old (remembered)</option>");
    expect(h).toContain('name="armed"');
    expect(h).not.toContain('name="armed" checked');
    expect(h).toContain("data-job-form");
  });
});

describe("the OS task state (P-WAKE.1, ADR-0483)", () => {
  const reg = { platform: "win32", registered: true };
  const mac = { platform: "darwin", registered: true };
  const linux = { platform: "linux", registered: true };
  test("a registered task on Windows says it wakes this machine, and no copy says LUCID must stay open", () => {
    const d = data({ jobs: [job({ osTask: reg })] });
    expect(jobRowHtml(d.jobs[0]!, now, false)).toContain("wakes this machine");
    for (const t of [jobsTile(d, now)!.tip, jobsHoverHtml(d, now), jobsSheetHtml(d, [], now)]) expect(t).not.toContain("must stay open");
  });
  test("on macOS and Linux no copy claims the task wakes the machine; it says the machine must be awake", () => {
    for (const [osTask, word] of [[mac, "the Mac"], [linux, "this machine"]] as const) {
      const d = data({ jobs: [job({ osTask })], externalWake: { userOn: true, on: true, managed: null, platform: osTask.platform } });
      const texts = [jobRowHtml(d.jobs[0]!, now, false), jobsTile(d, now)!.tip, jobsHoverHtml(d, now), jobsSheetHtml(d, [], now), jobsSubText(d.jobs), osTaskToast(osTask), externalWakeHtml(d.externalWake)];
      for (const t of texts) {
        expect(t).not.toMatch(/wakes? (this machine|the Mac)(?! from sleep)/);
        expect(t).not.toContain("must stay open");
      }
      expect(jobRowHtml(d.jobs[0]!, now, false)).toContain(`while ${word} is awake`);
      expect(osTaskToast(osTask)).toContain(`does not wake ${word} from sleep`);
      expect(externalWakeHtml(d.externalWake)).toContain(`does not wake ${word} from sleep`);
    }
    expect(stayOpenNote([job({ osTask: mac }), job({ id: "j2", osTask: { platform: "darwin", registered: false, reason: "x" } })])).toBe("1 of 2 armed jobs needs LUCID open; the other starts LUCID while the Mac is awake.");
  });
  test("an organization switch that is on but cannot work says why, not that it is on", () => {
    const h = externalWakeHtml({ userOn: false, on: false, managed: "on", offReason: "no OS key store is available to protect the jobs", platform: "linux" });
    expect(h).toContain("but it is off: no OS key store is available");
  });
  test("an unregistered task shows its reason; a mix counts the jobs that need LUCID open", () => {
    const off = job({ id: "j2", osTask: { platform: "win32", registered: false, reason: "the schedule fires more than 48 times a day; LUCID must stay open for this job" } });
    expect(jobRowHtml(off, now, false)).toContain("No OS task: the schedule fires more than 48 times a day");
    expect(stayOpenNote([job({ osTask: reg }), off])).toBe("1 of 2 armed jobs needs LUCID open; the other wakes this machine.");
    expect(stayOpenNote([job({ osTask: reg }), job({ id: "j3", osTask: reg }), off, job({ id: "j4" })])).toBe("2 of 4 armed jobs need LUCID open; the other 2 wake this machine.");
    expect(jobRowHtml(job({ armed: false, osTask: reg }), now, false)).not.toContain("data-job-os");
    expect(osTaskToast(off.osTask)).toBe("LUCID must stay open (the schedule fires more than 48 times a day).");
  });
  test("the sheet subtitle is the same text the redraw writes, and it follows arming", () => {
    const disarmed = [job({ armed: false, osTask: undefined })];
    const armed = [job({ osTask: reg })];
    expect(jobsSheetHtml(data({ jobs: armed }), [], now)).toContain(`<span class="jobs-sub">${jobsSubText(armed)}</span>`);
    expect(jobsSubText(disarmed)).toContain("LUCID must stay open for a job to run.");
    expect(jobsSubText(armed)).toContain("Each armed job wakes this machine and starts LUCID, so LUCID can be closed.");
  });
});

describe("P-JOBEDIT.1 edit a saved job", () => {
  const targets = [{ laneId: "l1", name: "Customer Portal", cwd: "C:\\work\\portal", repo: "https://github.com/acme/portal.git", live: true }, { laneId: "l2", name: "Docs", cwd: "C:\\work\\docs", live: true }];
  const saved = () => job({ cron: "30 6 * * 1,3", autoApprove: true, armed: false, maxMinutes: 25, missed: "skip", prompt: "triage <the> tickets" });
  const fd = (m: Record<string, string | string[]>) => ({ get: (k: string) => ([] as string[]).concat(m[k] ?? [])[0] ?? null, getAll: (k: string) => ([] as string[]).concat(m[k] ?? []) });

  test("every row offers Edit", () => {
    expect(jobRowHtml(job(), now, false)).toContain('data-job-edit="j1"');
  });
  test("prefill carries every field, and an untouched save round-trips to an empty patch", () => {
    const v = jobFormValues(saved());
    expect(v).toMatchObject({ name: "Nightly triage", targetLaneId: "l1", kind: "weekly", hhmm: "06:30", days: [1, 3], autoApprove: true, armed: false, maxMinutes: 25, missed: "skip" });
    const r = jobSpecFrom(v, targets, saved());
    expect(r.ok && jobPatch(saved(), r.spec)).toEqual({});
    const h = jobFormHtml(targets, v, saved());
    expect(h).toContain('data-job-editing="j1"');
    expect(h).toContain("triage &lt;the&gt; tickets</textarea>");
    expect(h).toMatch(/value="skip" selected/);
    expect(h).toMatch(/<option value="l1" selected>/);
    expect(h).toMatch(/value="weekly" selected/);
    expect(h).toContain("data-job-edit-cancel");
    expect(jobFormHtml(targets)).not.toContain("data-job-editing");
  });
  test("cadence inverse: daily, weekly, and anything else stays a cron expression", () => {
    expect(cronToCadence("0 2 * * *")).toMatchObject({ kind: "daily", hhmm: "02:00" });
    for (const c of ["*/15 * * * *", "0 2 1 * *", "0 9 * * 1-5"]) expect(cronToCadence(c)).toMatchObject({ kind: "cron", cron: c });
    expect(jobFormValues(job({ cron: "0 9 * * 1-5" })).cron).toBe("0 9 * * 1-5");
  });
  test("the patch holds only the changed fields, in the shape /api/jobs/update merges", () => {
    const v = { ...jobFormValues(saved()), kind: "daily" as const, hhmm: "07:15", maxMinutes: 40, targetLaneId: "l2" };
    const r = jobSpecFrom(v, targets, saved());
    if (!r.ok) throw new Error(r.error);
    const p = jobPatch(saved(), r.spec);
    expect(Object.keys(p).sort()).toEqual(["cron", "maxMinutes", "target"]);
    expect(p.cron).toBe("15 7 * * *");
    expect(p.target).toMatchObject({ laneId: "l2", cwd: "C:\\work\\docs" });
  });
  test("a saved agent that left the list is kept while unchanged", () => {
    const r = jobSpecFrom(jobFormValues(saved()), [], saved());
    expect(r.ok && r.spec.target.cwd).toBe("C:\\work\\portal");
    expect(jobFormHtml([], jobFormValues(saved()), saved())).toMatch(/<option value="l1" selected>/);
  });
  test("validation is the create path's: bad schedule, no days, unknown agent", () => {
    const base = jobFormValues(saved());
    expect(jobSpecFrom({ ...base, kind: "cron", cron: "not cron" }, targets, saved()).ok).toBe(false);
    expect(jobSpecFrom({ ...base, kind: "weekly", days: [] }, targets, saved()).ok).toBe(false);
    expect(jobSpecFrom({ ...base, targetLaneId: "gone" }, targets, saved()).ok).toBe(false);
    expect(jobSpecFrom({ ...NEW_JOB_VALUES, targetLaneId: "gone" }, targets).ok).toBe(false);
  });
  test("reading the form: checkboxes, numbers, defaults", () => {
    const v = jobFormRead(fd({ name: "n", target: "l2", prompt: "p", kind: "weekly", hhmm: "08:00", day: ["2", "4"], autoApprove: "on", maxMinutes: "5", missed: "skip" }));
    expect(v).toMatchObject({ days: [2, 4], autoApprove: true, armed: false, maxMinutes: 5, missed: "skip" });
    expect(jobFormRead(fd({ maxMinutes: "" })).maxMinutes).toBe(60);
  });
});

// P-SCHED.REPORT1 (ADR-0860): the run list under a job.
describe("runListHtml", () => {
  const now = Date.now();
  const base = { id: "j", name: "n", prompt: "p", cron: "0 2 * * *", armed: true, autoApprove: false, maxMinutes: 60, missed: "run-once" as const, createdAt: 0, nextFireAt: null, target: { name: "a", cwd: "C:\\w" } };
  test("only an HTML report can be opened; any path can be copied, and without the desktop shell only that", () => {
    const j: JobView = { ...base, history: [
      { startedAt: now, endedAt: now + 1, outcome: "ok", report: "C:\\r\\a.html" },
      { startedAt: now, endedAt: now + 1, outcome: "ok", report: "C:\\r\\evil.exe" },
    ] };
    const desktop = runListHtml(j, false, true);
    expect(desktop).toContain('data-run-open="C:\\r\\a.html"');
    expect(desktop).not.toContain('data-run-open="C:\\r\\evil.exe"');
    const web = runListHtml(j, false, false);
    expect(web).not.toContain("data-run-open");
    expect(web).not.toContain("data-run-folder");
    expect(web.match(/data-run-copy/g)).toHaveLength(2);
  });
  test("a run with no end is Running only while its job runs, and only the newest one", () => {
    const j: JobView = { ...base, history: [{ startedAt: now, outcome: "ok", note: "running" }, { startedAt: now - 9, outcome: "ok", note: "running" }] };
    expect(runListHtml(j, true, false).match(/>(Running|Interrupted)</g)).toEqual([">Running<", ">Interrupted<"]);
    expect(runListHtml(j, false, false)).not.toContain(">Running<");
  });
});
