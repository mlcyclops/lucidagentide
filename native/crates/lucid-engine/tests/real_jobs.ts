// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "jobs" before the REAL engine (desktop/dev.ts): every job route through the public port, once with the
// TypeScript engine owning the group (with "fleet" and "fleet-goal", which go together) and once with this program
// owning it, each on temporary folders of its own. Both must give the window the same answers, write the same list and
// report, and record the same events. No OS task is registered (LUCID_JOB_OS_TASKS=0). The agent is the house fake one.
// Needs native/lucid-holder/target/release/lucid-holder. Run by hand like real_fleet.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_jobs.ts BINARY'

import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { reportInstructions } from "../../../../desktop/job_report.ts";
import { asPackage, check, lucid, until } from "./real_common.ts";

type Owner = "rust" | "typescript";
interface Seen { what: string; status: number; body: unknown }
interface Job { id: string; name: string; armed: boolean; history?: { outcome: string }[] }

// A run's answer is not opened on the desktop this runs on.
for (const name of ["DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"]) delete process.env[name];
process.env.LUCID_JOB_REPORT_OPEN = "0";

const REPORT = { headline: "All green", status: "ok", summary: "Nothing failed.", stats: [{ label: "tests", value: "12" }] };
const STEPS = {
  chat: true,
  models: { offered: ["anthropic/fake-haiku", "anthropic/fake-1"] },
  prompts: {
    say: [{ chunk: "Hello " }, { chunk: "there." }],
    [reportInstructions().slice(-40)]: [{ chunk: `Done.\n\n\`\`\`lucid-report\n${JSON.stringify(REPORT)}\n\`\`\`\n` }],
    refuse: [{ error: "the model refused" }],
  },
};

async function run(by: Owner): Promise<Seen[]> {
  const L = await lucid((root) => {
    // In the home folder, which the sandbox of a lane leaves open.
    const at = (name: string): string => join(root, "home", name);
    writeFileSync(at("steps.json"), JSON.stringify(STEPS));
    const env = { FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: at("steps.json"), FAKE_ACP_TRACE: at("trace"), FAKE_ACP_DIR: join(root, "home") };
    return `Object.assign(process.env, ${JSON.stringify(env)});`;
  });
  asPackage(L.root);
  const out: Seen[] = [];
  const store = join(L.home, ".omp", "lucid-scheduled-jobs.json");
  await L.run(async () => {
    const door = await L.start({ fleet: by, "fleet-goal": by, jobs: by, controller: by });
    const read = async (what: string, response: Promise<Response>): Promise<{ ok?: boolean; data?: unknown }> => {
      const r = await response;
      const body = await r.json() as { ok?: boolean; data?: unknown }; // every job route answers JSON
      check(`${what}: answered by ${by}`, r.headers.has("date") === (by === "typescript"), { status: r.status, body });
      out.push({ what, status: r.status, body });
      return body;
    };
    const post = (what: string, route: string, body: unknown) => read(what, L.ask("POST", `/api/jobs${route}`, body));
    const list = async (what: string): Promise<Job[]> => ((await read(what, L.ask("GET", "/api/jobs"))).data as { jobs: Job[] }).jobs;
    const jobs = async (): Promise<Job[]> => ((await (await L.ask("GET", "/api/jobs")).json()) as { data: { jobs: Job[] } }).data.jobs;
    const ran = (id: string, runs: number) => until(`run ${runs} of ${id}`, async () => {
      const h = (await jobs()).find((j) => j.id === id)?.history ?? [];
      // "waiting" is a run that has not begun: the agent is still busy with the one before.
      return h.length >= runs && h.every((r) => r.outcome !== "running" && r.outcome !== "waiting");
    });
    const made = async (what: string, spec: unknown): Promise<string> => {
      const answer = (await post(what, "", spec)).data as { id?: string } | undefined; // the new job; checked below
      if (!answer?.id) throw new Error(`FAIL: ${what} ${JSON.stringify(out.at(-1))}`);
      return answer.id;
    };
    const stored = (what: string): void => {
      out.push({ what, status: 0, body: existsSync(store) ? JSON.parse(readFileSync(store, "utf8")) : null });
    };

    await list("no job");
    await read("no target", L.ask("GET", "/api/jobs/targets"));
    const spawned = await (await L.ask("POST", "/api/fleet/spawn", { cwd: L.ws, name: "one" })).json() as { data: { lane: { id: string } } };
    const laneId = spawned.data.lane.id;
    await until("the lane", async () => ((await (await L.ask("GET", "/api/fleet/status")).json()) as { data: { lanes: { id: string; status: string }[] } }).data.lanes.find((l) => l.id === laneId && l.status !== "starting" && l.status !== "working"));
    await read("a target", L.ask("GET", "/api/jobs/targets"));

    const target = { name: "one", cwd: L.ws, laneId };
    const spec = { name: "nightly", prompt: "say", target, cron: "30 3 * * *", armed: false, autoApprove: false, maxMinutes: 5, missed: "skip" };
    for (const [what, bad] of [
      ["nothing", {}], ["no prompt", { ...spec, prompt: " " }], ["no folder", { ...spec, target: { name: "one" } }],
      ["a bad schedule", { ...spec, cron: "61 * * * *" }], ["a schedule that never comes", { ...spec, cron: "0 0 31 2 *" }],
      ["no name", { ...spec, name: "" }], ["too long", { ...spec, prompt: "x".repeat(20_001) }], ["once and wrong", { ...spec, missed: "later", maxMinutes: -1 }],
    ] as const) await post(`a job of ${what}`, "", bad);

    const off = await made("a job switched off", spec);
    const armed = await made("an armed job", { ...spec, name: "armed", armed: true });
    const report = await made("a job with a report", { ...spec, name: "with report", report: true, armed: true, cron: "45 4 * * 1" });
    await list("three jobs");
    stored("the list after they were made");

    await post("an edit of nothing", "/update", { id: "job_nothing", patch: {} });
    await post("another prompt", "/update", { id: armed, patch: { prompt: "say" , name: "renamed" } });
    await post("another schedule", "/update", { id: armed, patch: { cron: "15 2 * * *" } });
    await post("switched off", "/update", { id: armed, patch: { armed: false } });
    await post("switched on", "/update", { id: off, patch: { armed: true } });
    await post("a bad edit", "/update", { id: off, patch: { cron: "nonsense" } });
    stored("the list after the edits");

    await post("no run of nothing", "/run", { id: "job_nothing" });
    await post("run now", "/run", { id: off });
    await ran(off, 1);
    await post("run with a report", "/run", { id: report });
    await ran(report, 1);
    await list("after two runs");

    // A gone agent is brought back for its job, on its recorded session.
    await (await L.ask("POST", "/api/fleet/remove", { laneId, force: true })).json();
    await post("run on a removed agent", "/run", { id: off });
    await ran(off, 2);
    await list("after the agent was brought back");
    await read("the targets after", L.ask("GET", "/api/jobs/targets"));

    await post("no wake of nothing", "/job_nothing/wake", { nonce: "x" });
    await post("no wake while it is off outside", `/${off}/wake`, { nonce: "x", trigger: "os task;<>" });
    await post("outside on", "/external-wake", { enabled: true });
    await list("outside on shows");
    await post("a wake with a wrong nonce", `/${off}/wake`, { nonce: "x" });
    await post("outside off", "/external-wake", { enabled: false });

    // The list is changed by hand: an armed job whose text is not what was signed.
    const edited = JSON.parse(readFileSync(store, "utf8")) as { jobs: Record<string, unknown>[] };
    for (const j of edited.jobs) if (j.id === report) j.prompt = "say";
    writeFileSync(store, JSON.stringify(edited));
    await post("an edit of a changed job", "/update", { id: report, patch: { maxMinutes: 7 } });
    await post("a wake of a changed job", `/${report}/wake`, { nonce: "x" });
    stored("the changed job is not signed again");
    await post("switched off and on", "/update", { id: report, patch: { armed: false } });
    await post("armed again", "/update", { id: report, patch: { armed: true } });

    // No key: the next arm makes one, and what was signed before is another install's.
    rmSync(join(L.data, "lucid-engine-vault", "job-arm.key")); // there, or this throws
    await post("an edit under another key", "/update", { id: off, patch: { maxMinutes: 9 } });
    const other = (await list("under another key")).find((j) => j.id === off);
    check("signed under the other key, the job stays armed and as edited", other?.armed, other);
    stored("the list under another key");

    // The folder of a job's agent moves. The route is the TypeScript engine's whoever owns the jobs.
    const [from, to, on] = ["proj", "proj-moved", "proj-pointed"].map((d) => join(L.home, d)) as [string, string, string];
    mkdirSync(from);
    mkdirSync(on);
    writeFileSync(join(from, "a.txt"), "a\n");
    const mover = await made("a job in a folder that moves", { ...spec, name: "mover", armed: true, target: { name: "mover", cwd: from, laneId: "lane-00000000" } });
    for (const [what, change] of [
      ["the folder moves", { from, to, mode: "move", rewrite: false }],
      ["the agent points at another folder", { from: to, to: on, mode: "point", rewrite: false }],
    ] as const) {
      const answer = await (await L.ask("POST", "/api/agents/folder", change)).json() as { ok: boolean; data?: { jobsMoved?: number } };
      out.push({ what, status: 0, body: [answer.ok, answer.data?.jobsMoved ?? answer] });
      check(`${what}: ${by}`, answer.ok && answer.data?.jobsMoved === 1, answer);
      const job = (await list(`${what}, the job`)).find((j) => j.id === mover);
      check(`${what}, the job stays armed: ${by}`, job?.armed, job);
      stored(`${what}, the list`);
    }
    await post("the moved job's prompt", "/update", { id: mover, patch: { maxMinutes: 6 } });
    stored("signed again under the new folder");
    await post("no more mover", "/delete", { id: mover });

    await post("no delete of nothing", "/delete", { id: "job_nothing" });
    await post("deleted", "/delete", { id: armed });
    await list("two jobs");

    const reports = join(L.data, "job-reports");
    for (const file of existsSync(reports) ? (readdirSync(reports, { recursive: true }) as string[]).filter((f) => f.endsWith(".html")).sort() : []) {
      out.push({ what: "a report file", status: 0, body: [file, readFileSync(join(reports, file), "utf8")] });
    }
    // This program posts its events behind the request, in their order: the delete's is the last.
    const events = await until("the events", async () => {
      const all = ((await (await L.ask("GET", "/api/audit")).json()) as { data: { events: Record<string, unknown>[] } }).data.events;
      return all.some((e) => e.tool === "scheduled_job" && String(e.reason).startsWith("deleted")) ? all : null;
    });
    out.push({ what: "the events", status: 0, body: events.filter((e) => e.tool === "scheduled_job").map((e) => [e.type, e.decision, e.severity, e.reason]).map(String) });

    // A list that cannot be read is not written over by this program.
    writeFileSync(store, "{\"jobs\": [");
    await list("a list that cannot be read");
    const answer = await (await L.ask("POST", "/api/jobs", spec)).json() as { ok: boolean };
    check(`a new job on a list that cannot be read: ${by}`, by === "typescript" ? answer.ok : !answer.ok && readFileSync(store, "utf8") === "{\"jobs\": [", answer);
    await L.stop(door);
  });
  return same(out, L.root);
}

/** What differs between two runs by chance gets one name: folders, ids, nonces, signatures, sessions and times. */
function same(seen: Seen[], root: string): Seen[] {
  const names = new Map<string, string>();
  const named = (kind: string, found: string): string => {
    const known = names.get(found) ?? `${kind}${[...names.values()].filter((n) => n.startsWith(kind)).length}`;
    names.set(found, known);
    return known;
  };
  const text = JSON.stringify(seen)
    .replaceAll(root, "ROOT")
    .replace(/job[_-][a-z0-9]{6,}[_-][a-z0-9]{1,6}/g, (id) => named("JOB", id))
    .replace(/lane-[0-9a-f]{8}/g, (id) => named("LANE", id))
    .replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, (id) => named("SESSION", id))
    .replace(/("(?:wakeNonce|armedSnapshot|armKeyId)":")[A-Za-z0-9_-]+/g, "$1SIGNED")
    .replace(/\b1[7-9]\d{11}\b/g, "1111")
    .replace(/\d{4}-\d\d-\d\d[_T]\d\d[:\d.]*Z?/g, "DATE")
    .replace(/\d{1,2}\/\d{1,2}\/\d{4}, \d{1,2}:\d\d:\d\d [AP]M/g, "WHEN")
    .replace(/\b\d{1,2}:\d\d(:\d\d)? [AP]M\b/g, "CLOCK")
    .replace(/"durationMs":\d+/g, "\"durationMs\":N")
    .replace(/\b\d+(\.\d+)?(ms| ?s| seconds?)\b/g, "SPAN");
  // Events are a set: ids that were still by chance when they were recorded would order them.
  return (JSON.parse(text) as Seen[]).map((s) => (s.what === "the events" ? { ...s, body: (s.body as string[]).toSorted() } : s)); // the list built above
}

const [typescript, rust] = [await run("typescript"), await run("rust")];
for (const [i, ts] of typescript.entries()) {
  check(`${ts.what}: the same`, Bun.deepEquals(ts, rust[i], true), { typescript: ts, rust: rust[i] });
}
check("as many looks", typescript.length === rust.length, [typescript.length, rust.length]);
