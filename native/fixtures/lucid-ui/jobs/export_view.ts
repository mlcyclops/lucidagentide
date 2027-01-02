// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// native/fixtures/lucid-ui/jobs/export_view.ts - golden fixtures for the Rust port of
// desktop/renderer/jobs_view.ts. Run from the repo root:
//   bun native/fixtures/lucid-ui/jobs/export_view.ts
// It re-runs itself once per DST-free time zone (TZ env), because the TS reads local time through
// `Date`; every case records `tz_offset_min` (minutes east of UTC) so the Rust side never reads the
// wall clock. Output: native/fixtures/lucid-ui/jobs/view.json, shaped {fn: [{input, output}]} where
// `input` is {args: [...], tz_offset_min}. Locale-dependent strings (toLocaleDateString,
// toLocaleString) come from Bun's default en-US locale. `outcome_pill` and `os_task_line` are private
// in the TS; their cases are the text jobRowHtml renders for them. `describe_cron` is cron.ts's, used
// by every row.

import { describeCron } from "../../../../desktop/cron.ts";
import {
  cadenceToCron, cronToCadence, externalWakeHtml, fmtClock, fmtNext, jobFormHtml, jobFormRead, jobFormValues, jobPatch,
  jobRowHtml, jobSpecFrom, jobsHoverHtml, jobsSheetHtml, jobsSubText, jobsTile, NEW_JOB_VALUES, nextThree, osTaskToast,
  repoLabel, stayOpenNote, wakesMachine, type ExternalWakeView, type JobFormValues, type JobsData, type JobTargetView,
  type JobView,
} from "../../../../desktop/renderer/jobs_view.ts";

const ZONES = ["UTC", "Etc/GMT+5", "Asia/Kolkata"];
const OUT = new URL("./view.json", import.meta.url).pathname;

type Case = { input: { args: unknown[]; tz_offset_min: number }; output: unknown };
type Table = Record<string, Case[]>;

// JSON round trip: `undefined` fields drop, as they would on the wire.
const j = (v: unknown): unknown => (v === undefined ? null : JSON.parse(JSON.stringify(v)));

function cases(): Table {
  const tz = -new Date(2026, 9, 8).getTimezoneOffset();
  const t: Table = {};
  const add = (fn: string, args: unknown[], output: unknown) => {
    (t[fn] ??= []).push({ input: { args: j(args) as unknown[], tz_offset_min: tz }, output: j(output) });
  };

  const now = new Date(2026, 9, 8, 14, 0).getTime(); // Thu 14:00 local
  const H = 3600_000, D = 86_400_000;
  const job = (over: Partial<JobView> = {}): JobView => ({
    id: "j1", name: "Nightly triage", prompt: "triage the tickets", cron: "0 2 * * *", armed: true, autoApprove: false,
    maxMinutes: 60, missed: "run-once", createdAt: now - D, nextFireAt: now + 12 * H, history: [],
    target: { laneId: "l1", name: "Customer Portal", cwd: "C:\\work\\portal", repo: "https://github.com/acme/portal.git" }, ...over,
  });
  const data = (over: Partial<JobsData> = {}): JobsData => ({
    jobs: [job()], running: [], upcoming: [{ at: now + 12 * H, jobId: "j1", name: "Nightly triage", lane: "Customer Portal", repo: "acme/portal" }], ...over,
  });
  const reg = { platform: "win32", registered: true };
  const mac = { platform: "darwin", registered: true };
  const linux = { platform: "linux", registered: true };
  const offWin = { platform: "win32", registered: false, reason: "the schedule fires more than 48 times a day; LUCID must stay open for this job" };
  const offNoReason = { platform: "linux", registered: false };

  // fmt_clock
  for (const ms of [now, now + 9 * 60_000, new Date(2026, 0, 1, 0, 5).getTime(), new Date(2026, 11, 31, 23, 59).getTime(), 0]) add("fmt_clock", [ms], fmtClock(ms));

  // fmt_next
  for (const at of [null, now - H, now, now + 30_000, now + 60_000, now + 60_001, now + 25 * 60_000, now + 59 * 60_000 + 29_000, now + 59 * 60_000 + 31_000, now + 3 * H, now + 23 * H + 29 * 60_000, now + 24 * H - 1, now + 24 * H, new Date(2026, 9, 10, 2, 0).getTime(), now + 6 * D]) {
    add("fmt_next", [at, now], fmtNext(at, now));
  }

  // repo_label
  for (const x of [
    { repo: "https://github.com/acme/portal.git", cwd: "C:\\work\\portal" }, { repo: "http://gitlab.local/a/b/c", cwd: "/x" },
    { repo: "acme/portal", cwd: "/x" }, { repo: "portal.git", cwd: "/x" }, { repo: "", cwd: "/home/a/proj/" }, { cwd: "C:\\w\\old" },
    { cwd: "" }, { cwd: "/" }, { repo: "https://", cwd: "/x" },
  ]) add("repo_label", [x], repoLabel(x));

  // wakes_machine
  for (const p of ["win32", "darwin", "linux", null]) add("wakes_machine", [p], wakesMachine(p ?? undefined));

  // stay_open_note and jobs_sub_text
  const sets: JobView[][] = [
    [], [job({ armed: false })], [job()], [job({ osTask: reg })], [job({ osTask: mac })], [job({ osTask: linux })],
    [job({ osTask: reg }), job({ id: "j2", osTask: offWin })], [job({ osTask: mac }), job({ id: "j2", osTask: { platform: "darwin", registered: false, reason: "x" } })],
    [job({ osTask: reg }), job({ id: "j3", osTask: reg }), job({ id: "j2", osTask: offWin }), job({ id: "j4" })],
    [job({ osTask: linux }), job({ id: "j3", osTask: linux }), job({ id: "j2" })], [job({ suspended: "folder gone", osTask: reg })],
    [job({ osTask: reg }), job({ id: "j2", suspended: "x" })],
  ];
  for (const s of sets) { add("stay_open_note", [s], stayOpenNote(s)); add("jobs_sub_text", [s], jobsSubText(s)); }

  // os_task_toast
  for (const o of [undefined, reg, mac, linux, offWin, offNoReason, { platform: "win32", registered: false, reason: "no OS key store" }]) add("os_task_toast", [o ?? null], osTaskToast(o));

  // jobs_tile
  const tiles: (JobsData | null)[] = [
    null, { jobs: [], running: [], upcoming: [] }, data(), data({ jobs: [job({ armed: false })] }), data({ jobs: [job({ armed: false }), job({ id: "j2", armed: false })] }),
    data({ running: ["j1"] }), data({ running: ["j1", "j2"], jobs: [job(), job({ id: "j2" })] }), data({ jobs: [job({ lastOutcome: "error" })] }),
    data({ jobs: [job({ lastOutcome: "timeout" })] }), data({ jobs: [job({ lastOutcome: "waiting" })] }), data({ jobs: [job({ lastOutcome: "interrupted" })] }),
    data({ jobs: [job({ suspended: "folder gone", armed: false })] }), data({ jobs: [job({ osTask: reg })] }),
    data({ jobs: [job({ nextFireAt: now + 5 * H }), job({ id: "j2", nextFireAt: now + 2 * H }), job({ id: "j3", nextFireAt: null })] }),
    data({ jobs: [job({ nextFireAt: null })] }),
  ];
  for (const d of tiles) add("jobs_tile", [d, now], jobsTile(d, now));

  // jobs_hover_html
  const fires = [now + 12 * H, now + 12 * H + 60_000, now + 36 * H, now + 5 * D + 3 * H];
  const hovers: JobsData[] = [
    data(), data({ upcoming: fires.map((at, i) => ({ at, jobId: `j${i}`, name: `job ${i}`, lane: "L", repo: "r" })) }),
    data({ upcoming: [{ at: now + 9 * D, jobId: "j", name: "far", lane: "L", repo: "r" }] }), data({ jobs: [job({ armed: false })], upcoming: [] }),
    data({ upcoming: Array.from({ length: 8 }, (_, i) => ({ at: now + (i + 1) * H, jobId: "j1", name: `<n${i}>`, lane: "L & M", repo: "r" })) }),
    data({ upcoming: [{ at: now - 30_000, jobId: "j1", name: "just now", lane: "L", repo: "r" }, { at: now - 2 * H, jobId: "j1", name: "earlier", lane: "L", repo: "r" }] }),
  ];
  for (const d of hovers) add("jobs_hover_html", [d, now], jobsHoverHtml(d, now));

  // cadence_to_cron
  for (const a of [
    ["daily", "02:30", [], ""], ["daily", " 02:30 ", [], ""], ["daily", "00:00", [], ""], ["daily", "23:59", [], ""],
    ["daily", "25:00", [], ""], ["daily", "24:00", [], ""], ["daily", "2:00", [], ""], ["daily", "12:60", [], ""], ["daily", "ab:cd", [], ""], ["daily", "", [], ""],
    ["weekly", "18:00", [1, 3, 5, 5], ""], ["weekly", "18:00", [], ""], ["weekly", "18:00", [6, 0, 3], ""], ["weekly", "18:00", [7, -1], ""],
    ["weekly", "18:00", [7, 2], ""], ["weekly", "99:00", [1], ""],
    ["cron", "", [], "*/15 9-17 * * 1-5"], ["cron", "", [], "  0 2 * * *  "], ["cron", "", [], "0 0 1,15 * *"], ["cron", "", [], "5-10/2 * * * *"],
    ["cron", "", [], "every tuesday"], ["cron", "", [], ""], ["cron", "", [], "60 * * * *"], ["cron", "", [], "* * * *"], ["cron", "bad", [], "0 9 * * 1-5"],
  ] as [("daily" | "weekly" | "cron"), string, number[], string][]) add("cadence_to_cron", a, cadenceToCron(...a));

  // next_three
  for (const c of ["0 2 * * *", "30 6 * * 1,3", "*/15 9-17 * * 1-5", "0 0 29 2 *", "0 0 31 4 *", "not cron", "0 14 * * *", "0 0 1 1 *"]) add("next_three", [c, now], nextThree(c, now));

  // describe_cron
  for (const c of ["0 2 * * *", "30 6 * * 1,3", "0 18 * * 1,3,5", "*/15 9-17 * * 1-5", "0 9 * * 1-5", "0 2 1 * *", "*/15 * * * *", "5-10/2 * * * *", "not cron", "0 0 * * 0", "0 0 * * 6,0"]) {
    add("describe_cron", [c], describeCron(c));
  }

  // job_row_html, outcome_pill, os_task_line
  const rows: [JobView, boolean][] = [
    [job({ target: { laneId: "l1", name: "Portal", cwd: "C:\\w\\portal", model: "anthropic/claude-haiku-5-5", repo: "https://github.com/acme/portal.git" } }), false],
    [job({ armed: false }), false], [job({ suspended: "the lane's folder no longer exists: C:\\w" }), false], [job(), true],
    [job({ lastOutcome: "waiting" }), false], [job({ lastOutcome: "error" }), false], [job({ lastOutcome: "timeout" }), false], [job({ lastOutcome: "interrupted" }), false],
    [job({ lastOutcome: "ok" }), false], [job({ lastOutcome: "cancelled" }), false], [job({ lastOutcome: "suspended" }), false],
    [job({ osTask: reg }), false], [job({ osTask: mac }), false], [job({ osTask: linux }), false], [job({ osTask: offWin }), false],
    [job({ osTask: offNoReason }), false], [job({ armed: false, osTask: reg }), false], [job({ suspended: "x", osTask: reg }), false],
    [job({ autoApprove: true, maxMinutes: 720, missed: "skip", prompt: "x".repeat(200) }), false], [job({ prompt: "y".repeat(180) }), false],
    [job({ name: "<b>&\"q\"", prompt: "a <tag> & b" }), false], [job({ nextFireAt: null }), false],
    [job({ history: [
      { startedAt: now - 2 * H, endedAt: now - 2 * H + 25 * 60_000, outcome: "ok", laneId: "l1", report: "/r/<a> & b.html" },
      { startedAt: now - 26 * H, endedAt: now - 26 * H + 10_000, outcome: "error", note: "lane stopped", report: "/r/run.sh" },
      { startedAt: now - 50 * H, outcome: "waiting" }, { startedAt: now - 74 * H, endedAt: now - 74 * H, outcome: "timeout" },
      { startedAt: now - 98 * H, endedAt: now - 98 * H + 90 * 60_000, outcome: "cancelled", note: "user" },
      { startedAt: now - 110 * H, endedAt: now - 109 * H, outcome: "interrupted", note: "LUCID was restarted" },
      { startedAt: now - 122 * H, endedAt: now - 121 * H, outcome: "ok" },
    ] }), false],
  ];
  // One pass over the entities esc() writes, so "&amp;lt;" stays "&lt;" (no double unescaping).
  const ENTITY: Record<string, string> = { "&amp;": "&", "&#39;": "'", "&quot;": "\"", "&lt;": "<", "&gt;": ">" };
  for (const [r, running] of rows) {
    const html = jobRowHtml(r, now, running);
    add("job_row_html", [r, now, running], html);
    const pill = /<span class="pill( [a-z]+)?">([^<]*)<\/span>/.exec(html)!;
    add("outcome_pill", [r, running], { text: pill[2], class: (pill[1] ?? "").trim() });
    const os = /data-job-os="(on|off)">.*?<span data-tip="[^"]*">([^<]*)<\/span>/s.exec(html);
    add("os_task_line", [r], os ? { registered: os[1] === "on", text: os[2]!.replace(/&(?:amp|#39|quot|lt|gt);/g, (m) => ENTITY[m]!) } : null);
  }

  // external_wake_html
  const wakes: (ExternalWakeView | undefined)[] = [
    undefined, { userOn: false, on: false, managed: null, platform: "linux" }, { userOn: true, on: true, managed: null, platform: "win32" },
    { userOn: true, on: true, managed: null, platform: "darwin" }, { userOn: true, on: true, managed: null, platform: "linux" },
    { userOn: true, on: false, managed: null, offReason: "no OS key store", platform: "linux" }, { userOn: true, on: false, managed: null },
    { userOn: false, on: false, managed: "off", platform: "win32" }, { userOn: true, on: false, managed: "off" },
    { userOn: false, on: true, managed: "on", platform: "win32" },
    { userOn: false, on: false, managed: "on", offReason: "no OS key store is available to protect the jobs", platform: "linux" },
    { userOn: false, on: false, managed: "on" },
  ];
  for (const w of wakes) add("external_wake_html", [w ?? null], externalWakeHtml(w));

  // jobs_sheet_html and job_form_html
  const targets: JobTargetView[] = [
    { laneId: "l1", name: "Customer Portal", cwd: "C:\\work\\portal", repo: "https://github.com/acme/portal.git", live: true },
    { laneId: "l2", name: "Docs", cwd: "C:\\work\\docs", live: true }, { laneId: "l9", name: "Old", cwd: "C:\\w\\old", live: false },
  ];
  const sheetTargets: JobTargetView[] = [{ laneId: "l1", name: "Portal", cwd: "C:\\w\\portal", live: true }, { laneId: "l9", name: "Old", cwd: "C:\\w\\old", live: false }];
  for (const [d, ts] of [[data(), sheetTargets], [data({ jobs: [], upcoming: [] }), []], [data({ jobs: [job({ osTask: reg })], externalWake: wakes[2] }), targets], [data({ running: ["j1"] }), []]] as [JobsData, JobTargetView[]][]) {
    add("jobs_sheet_html", [d, ts, now], jobsSheetHtml(d, ts, now));
  }
  const saved = () => job({ cron: "30 6 * * 1,3", autoApprove: true, armed: false, maxMinutes: 25, missed: "skip", prompt: "triage <the> tickets" });
  add("job_form_html", [targets, null, null], jobFormHtml(targets));
  add("job_form_html", [[], null, null], jobFormHtml([]));
  add("job_form_html", [targets, jobFormValues(saved()), saved()], jobFormHtml(targets, jobFormValues(saved()), saved()));
  add("job_form_html", [[], jobFormValues(saved()), saved()], jobFormHtml([], jobFormValues(saved()), saved()));
  add("job_form_html", [targets, { ...NEW_JOB_VALUES, kind: "cron", cron: "0 9 * * 1-5" }, null], jobFormHtml(targets, { ...NEW_JOB_VALUES, kind: "cron", cron: "0 9 * * 1-5" }));

  // cron_to_cadence
  for (const c of ["0 2 * * *", "30 6 * * 1,3", " 5 7 * * 3,1,3 ", "*/15 * * * *", "0 2 1 * *", "0 9 * * 1-5", "60 2 * * *", "0 24 * * *", "0 2 * * 7", "", "00 02 * * *", "123 2 * * *"]) {
    add("cron_to_cadence", [c], cronToCadence(c));
  }

  // job_form_values
  for (const x of [saved(), job(), job({ cron: "0 9 * * 1-5" }), job({ target: { name: "n", cwd: "/x" } })]) add("job_form_values", [x], jobFormValues(x));

  // job_form_read: args[0] is the form as {field: string | string[]}; a missing key is FormData's null.
  const fd = (m: Record<string, string | string[]>) => ({ get: (k: string) => ([] as string[]).concat(m[k] ?? [])[0] ?? null, getAll: (k: string) => ([] as string[]).concat(m[k] ?? []) });
  for (const m of [
    { name: "n", target: "l2", prompt: "p", kind: "weekly", hhmm: "08:00", day: ["2", "4"], autoApprove: "on", maxMinutes: "5", missed: "skip" },
    { maxMinutes: "" }, {}, { armed: "on", missed: "weird", maxMinutes: "720" }, { maxMinutes: "abc" }, { maxMinutes: "0" }, { kind: "cron", cron: "*/5 * * * *", day: "3" },
  ] as Record<string, string | string[]>[]) add("job_form_read", [m], jobFormRead(fd(m)));

  // job_spec_from
  const base = jobFormValues(saved());
  const specs: [JobFormValues, JobTargetView[], JobView | undefined][] = [
    [base, targets, saved()], [base, [], saved()], [{ ...base, kind: "cron", cron: "not cron" }, targets, saved()],
    [{ ...base, kind: "weekly", days: [] }, targets, saved()], [{ ...base, targetLaneId: "gone" }, targets, saved()],
    [{ ...NEW_JOB_VALUES, targetLaneId: "gone" }, targets, undefined], [{ ...NEW_JOB_VALUES }, [], undefined],
    [{ ...NEW_JOB_VALUES, name: "n", prompt: "p", targetLaneId: "l2" }, targets, undefined],
    [{ ...NEW_JOB_VALUES, name: "n", prompt: "p", targetLaneId: "l1", maxMinutes: 1, armed: true }, targets, undefined],
    [{ ...NEW_JOB_VALUES, name: "n", prompt: "p", targetLaneId: "l1", maxMinutes: 720 }, targets, undefined],
    [{ ...NEW_JOB_VALUES, name: "n", prompt: "p", targetLaneId: "l1", maxMinutes: 0 }, targets, undefined],
    [{ ...NEW_JOB_VALUES, name: "n", prompt: "p", targetLaneId: "l1", maxMinutes: 721 }, targets, undefined],
    [{ ...NEW_JOB_VALUES, hhmm: "24:00", targetLaneId: "l1" }, targets, undefined],
    [{ ...NEW_JOB_VALUES, kind: "weekly", days: [], targetLaneId: "gone" }, targets, undefined],
    [{ ...NEW_JOB_VALUES, kind: "cron", cron: "*/15 9-17 * * 1-5", targetLaneId: "l9" }, targets, undefined],
  ];
  for (const [v, ts, e] of specs) add("job_spec_from", [v, ts, e ?? null], jobSpecFrom(v, ts, e));

  // job_patch
  const patchIn: JobFormValues[] = [
    base, { ...base, kind: "daily", hhmm: "07:15", maxMinutes: 40, targetLaneId: "l2" }, { ...base, armed: true },
    { ...base, name: "renamed", prompt: "new prompt", autoApprove: false, missed: "run-once" },
  ];
  for (const v of patchIn) {
    const r = jobSpecFrom(v, targets, saved());
    if (r.ok) add("job_patch", [saved(), r.spec], jobPatch(saved(), r.spec));
  }
  // Same lane id and cwd, other name and model: not a target change.
  const same = jobSpecFrom(base, targets, saved());
  if (same.ok) {
    const spec = { ...same.spec, target: { ...saved().target, name: "renamed lane", model: "m" } };
    add("job_patch", [saved(), spec], jobPatch(saved(), spec));
  }

  return t;
}

if (process.argv[2] === "--zone") {
  process.stdout.write(JSON.stringify(cases()));
} else {
  const merged: Table = {};
  for (const zone of ZONES) {
    const p = Bun.spawnSync([process.execPath, import.meta.path, "--zone"], { env: { ...process.env, TZ: zone }, stderr: "inherit" });
    if (p.exitCode !== 0) throw new Error(`export failed in ${zone}`);
    const t = JSON.parse(p.stdout.toString()) as Table;
    for (const [fn, cs] of Object.entries(t)) (merged[fn] ??= []).push(...cs);
  }
  await Bun.write(OUT, `${JSON.stringify(merged, null, 1)}\n`);
  console.log(`wrote ${OUT}: ${Object.entries(merged).map(([k, v]) => `${k}=${v.length}`).join(" ")}`);
}
