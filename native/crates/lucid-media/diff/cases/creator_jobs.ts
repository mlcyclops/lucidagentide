// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for creator_jobs: export default function cases(): Record<string, unknown[]>.
import {
  CREATOR_JOB_STATES, canTransition, createJob, finishJob, foldJobs, jobDurationMs, jobStats, jobsDir, jobsLedger,
  listJobs, recordJobArtifact, requestJobCancel, startJob,
  type CreatorJob, type JobAdmissionSnapshot, type JobIo,
} from "../../../../../desktop/creator_jobs.ts";

const admitted: JobAdmissionSnapshot = { ok: true, cpuPct: 22, memPct: 40.5, gpuPct: 15, vramPct: 30, gpuEvidenceMissing: false, reason: "" };
const refused: JobAdmissionSnapshot = { ok: false, cpuPct: 97, memPct: 94, gpuPct: null, vramPct: null, gpuEvidenceMissing: true, reason: "memory 94% for 42s" };

const job = (over: Partial<CreatorJob>): CreatorJob => ({
  id: "j", kind: "image", state: "queued", label: "L", provider: "local", createdAt: 10, startedAt: null, endedAt: null,
  cancelRequested: false, error: "", artifacts: [], admission: null, ...over,
});
const line = (v: unknown): string => JSON.stringify(v);
const create = (j: CreatorJob, at = 1): string => line({ op: "create", at, id: j.id, job: j });

function fakeIo(): JobIo & { raw: Record<string, string> } {
  let seq = 0;
  let clock = 1_700_000_000_000;
  const raw: Record<string, string> = {};
  return {
    raw,
    ensureDir: () => {},
    readText: (p) => raw[p] ?? "",
    appendLine: (p, l) => { raw[p] = (raw[p] ?? "") + l + "\n"; },
    now: () => (clock += 1000),
    id: () => `job${++seq}`,
  };
}

type Op =
  | { fn: "createJob"; input: Parameters<typeof createJob>[2] }
  | { fn: "startJob"; id: string; admission?: JobAdmissionSnapshot }
  | { fn: "recordJobArtifact"; id: string; artifactId: string }
  | { fn: "finishJob"; id: string; state: "done" | "failed" | "cancelled"; error: string }
  | { fn: "requestJobCancel"; id: string }
  | { fn: "listJobs" };

/** Runs a script of IO operations against the deterministic fake IO; `out` holds each result plus the files. */
function scenario(base: string, ops: Op[]): { in: unknown; out: unknown } {
  const io = fakeIo();
  const results: unknown[] = [];
  for (const op of ops) {
    if (op.fn === "createJob") results.push(createJob(io, base, op.input));
    else if (op.fn === "startJob") results.push(startJob(io, base, op.id, op.admission));
    else if (op.fn === "recordJobArtifact") results.push(recordJobArtifact(io, base, op.id, op.artifactId));
    else if (op.fn === "finishJob") results.push(finishJob(io, base, op.id, op.state, op.error));
    else if (op.fn === "requestJobCancel") results.push(requestJobCancel(io, base, op.id));
    else results.push(listJobs(io, base));
  }
  return { in: { base, ops }, out: { results, files: io.raw } };
}

export default function cases(): Record<string, unknown[]> {
  const bases = ["/creator", "/creator/", "", "/", "a//b", "rel/dir", "C:\\Users\\me", "/données/créateur", "//double//", "/a/b/c/"];

  const transitions: unknown[] = [];
  for (const from of CREATOR_JOB_STATES) for (const to of CREATOR_JOB_STATES) transitions.push({ in: { from, to }, out: canTransition(from, to) });

  const ledgers = [
    "",
    "\n\n   \n",
    "garbage",
    create(job({ id: "a" })),
    [create(job({ id: "a", createdAt: 5 })), create(job({ id: "b", createdAt: 7 }))].join("\n"),
    [create(job({ id: "a" })), line({ op: "start", at: 20, id: "a", admission: admitted }), line({ op: "artifact", at: 21, id: "a", artifact: "x" }), line({ op: "artifact", at: 22, id: "a", artifact: "" }), line({ op: "finish", at: 30, id: "a", state: "done" })].join("\n"),
    [create(job({ id: "a" })), line({ op: "finish", at: 30, id: "a", state: "done" })].join("\n"),
    [create(job({ id: "a" })), line({ op: "finish", at: 30, id: "a", state: "failed", error: "boom" }), line({ op: "finish", at: 31, id: "a", state: "done" })].join("\n"),
    [create(job({ id: "a" })), line({ op: "finish", at: 30, id: "a", state: "bogus" })].join("\n"),
    [create(job({ id: "a" })), line({ op: "cancel-request", at: 3, id: "a" }), line({ op: "finish", at: 4, id: "a", state: "cancelled" })].join("\n"),
    [create(job({ id: "a", state: "done" })), line({ op: "cancel-request", at: 3, id: "a" })].join("\n"),
    [create(job({ id: "a", label: "first" })), create(job({ id: "b" })), create(job({ id: "a", label: "second" }))].join("\n"),
    [create(job({ id: "a", admission: admitted })), line({ op: "start", at: 9, id: "a" })].join("\n"),
    [create(job({ id: "a" })), line({ op: "start", at: 9, id: "a", admission: refused }), line({ op: "start", at: 10, id: "a" })].join("\n"),
    line({ op: "create", at: 1, id: "x" }) + "\n" + line({ op: "create", id: "x", job: job({ id: "y" }) }),
    line({ op: 5, id: "a" }) + "\n" + line({ op: "create", id: 5, job: job({}) }),
    line({ op: "start", at: 1, id: "ghost" }),
    create(job({ id: "u", label: "ünïcødé 🎬 label", artifacts: ["a1", "a2"] })) + "\r\n" + line({ op: "artifact", at: 2, id: "u", artifact: "a3" }) + "\r\n",
    Array.from({ length: 205 }, (_, i) => create(job({ id: `n${i}`, createdAt: i % 7 }))).join("\n"),
    '{"op":"create","at":1,"id":"x","jo\n{"op":"frobnicate","at":2,"id":"y"}\n' + create(job({ id: "ok" })),
  ];

  const jobsSets: CreatorJob[][] = [
    [],
    [job({ state: "queued" })],
    [job({ state: "running" })],
    [job({ state: "done" })],
    [job({ state: "failed" })],
    [job({ state: "cancelled" })],
    [job({ state: "refused" })],
    [job({ state: "queued" }), job({ state: "running" }), job({ state: "done" }), job({ state: "cancelled" })],
    CREATOR_JOB_STATES.map((state) => job({ state })),
    Array.from({ length: 12 }, (_, i) => job({ id: `j${i}`, state: CREATOR_JOB_STATES[i % 6]! })),
  ];

  const durations: [CreatorJob, number][] = [
    [job({}), 100],
    [job({ startedAt: 10 }), 100],
    [job({ startedAt: 10 }), 5],
    [job({ startedAt: 10, endedAt: 50 }), 1_000_000],
    [job({ startedAt: 10, endedAt: 5 }), 1_000_000],
    [job({ startedAt: 0 }), 0],
    [job({ startedAt: 1_700_000_000_000 }), 1_700_000_005_000],
    [job({ startedAt: 1_700_000_000_000, endedAt: 1_700_000_000_000 }), 0],
    [job({ startedAt: null, endedAt: 50 }), 100],
    [job({ startedAt: 100, endedAt: null }), 100],
  ];

  const scenarios = [
    scenario("/creator", [
      { fn: "createJob", input: { kind: "image", label: "neon alley", provider: "comfyui", admission: admitted } },
      { fn: "startJob", id: "job1", admission: admitted },
      { fn: "recordJobArtifact", id: "job1", artifactId: "art_1" },
      { fn: "recordJobArtifact", id: "job1", artifactId: "" },
      { fn: "finishJob", id: "job1", state: "done", error: "" },
      { fn: "finishJob", id: "job1", state: "failed", error: "late" },
      { fn: "listJobs" },
    ]),
    scenario("/creator", [
      { fn: "createJob", input: { kind: "render", label: "batch", admission: refused } },
      { fn: "startJob", id: "job1" },
      { fn: "requestJobCancel", id: "job1" },
      { fn: "listJobs" },
    ]),
    scenario("/c/", [
      { fn: "createJob", input: { kind: "gif", label: "🎞".repeat(101), provider: "p".repeat(45) } },
      { fn: "requestJobCancel", id: "job1" },
      { fn: "requestJobCancel", id: "ghost" },
      { fn: "finishJob", id: "job1", state: "cancelled", error: "é".repeat(600) },
      { fn: "requestJobCancel", id: "job1" },
      { fn: "listJobs" },
    ]),
    scenario("", [
      { fn: "createJob", input: { kind: "probe", label: "" } },
      { fn: "finishJob", id: "job1", state: "done", error: "" },
      { fn: "finishJob", id: "job1", state: "failed", error: "queued straight to failed" },
      { fn: "startJob", id: "job1" },
      { fn: "listJobs" },
    ]),
    scenario("/creator", [
      { fn: "createJob", input: { kind: "sheet", label: "a" } },
      { fn: "createJob", input: { kind: "meme", label: "b" } },
      { fn: "startJob", id: "job2" },
      { fn: "requestJobCancel", id: "job2" },
      { fn: "finishJob", id: "job2", state: "cancelled", error: "" },
      { fn: "recordJobArtifact", id: "job2", artifactId: "after-settle" },
      { fn: "listJobs" },
    ]),
  ];

  return {
    jobsDir: bases.map((b) => ({ in: b, out: jobsDir(b) })),
    jobsLedger: bases.map((b) => ({ in: b, out: jobsLedger(b) })),
    canTransition: transitions,
    foldJobs: ledgers.map((l) => ({ in: l, out: foldJobs(l) })),
    jobStats: jobsSets.map((js) => ({ in: js, out: jobStats(js) })),
    jobDurationMs: durations.map(([j, now]) => ({ in: { job: j, now }, out: jobDurationMs(j, now) })),
    scenario: scenarios,
  };
}
