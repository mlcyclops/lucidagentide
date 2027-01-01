// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Scheduled jobs of the Rust engine while things happen at once: routes side by side while an OS task command
// runs, and the owner of the groups changing while jobs and agents are at work.
//
//   bun native/crates/lucid-engine/tests/real_jobs_switch.ts <path of lucid-engine-rs>

import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { delimiter, dirname, join } from "node:path";
import { asPackage, check, lucid, REPO, until, WINDOWS, type Door } from "./real_common.ts";

const STEPS = {
  chat: true,
  models: { offered: ["anthropic/fake-haiku", "anthropic/fake-1"] },
  prompts: {
    say: [{ chunk: "Hello there." }],
    again: [{ chunk: "Hello again." }],
    held: [{ file: "go" }, { chunk: "Done." }],
  },
};
const RUST = { fleet: "rust", "fleet-goal": "rust", jobs: "rust", controller: "rust" } as const;
const TS = { fleet: "typescript", "fleet-goal": "typescript", jobs: "typescript", controller: "typescript" } as const;

interface Run { outcome: string; endedAt?: number; note?: string }
interface Job { id: string; armed: boolean; history: Run[]; osTask?: { registered: boolean } }

const L = await lucid((root) => {
  // In the home folder, which the sandbox of a lane leaves open.
  const at = (name: string): string => join(root, "home", name);
  writeFileSync(at("steps.json"), JSON.stringify(STEPS));
  const env = { FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: at("steps.json"), FAKE_ACP_TRACE: at("trace"), FAKE_ACP_DIR: join(root, "home") };
  return `Object.assign(process.env, ${JSON.stringify(env)});`;
});
asPackage(L.root);

// An OS scheduler that takes its time, and writes down what it was told.
const slow = join(L.root, "slow");
const told = join(L.root, "systemctl.log");
mkdirSync(slow);
writeFileSync(join(slow, "systemctl"), `#!/bin/sh\necho "$@" >> '${told}'\nsleep 1.5\n`);
chmodSync(join(slow, "systemctl"), 0o755);
// A key store, so a job may be registered: it keeps the one secret in a file.
const kept = join(L.root, "secret");
writeFileSync(join(slow, "secret-tool"), `#!/bin/sh\ncase "$1" in\n  store) cat > '${kept}' ;;\n  lookup) [ -f '${kept}' ] && cat '${kept}' || exit 1 ;;\nesac\n`);
chmodSync(join(slow, "secret-tool"), 0o755);
const calls = (): string[] => (existsSync(told) ? readFileSync(told, "utf8").split("\n").filter(Boolean) : []);

const post = async <T>(path: string, body: unknown): Promise<T> => (await (await L.ask("POST", path, body)).json() as { data: T }).data; // every route here answers { ok, data }
const jobs = async (): Promise<Job[]> => (await (await L.ask("GET", "/api/jobs")).json() as { data: { jobs: Job[] } }).data.jobs;
const job = async (id: string): Promise<Job | undefined> => (await jobs()).find((j) => j.id === id);
const owner = async (): Promise<"rust" | "typescript"> => ((await L.ask("GET", "/api/jobs")).headers.has("date") ? "typescript" : "rust");
const give = async (door: Door, to: typeof RUST | typeof TS): Promise<void> => {
  await L.give(door, to);
  await until(`the groups with ${to.jobs}`, async () => (await owner()) === to.jobs);
};
const spec = { cron: "0 3 1 1 *", armed: true, autoApprove: true, missed: "skip", maxMinutes: 5 };
const answer = async (laneId: string, text: string): Promise<string> => {
  const r = await L.ask("POST", "/api/fleet/prompt", { laneId, text });
  return r.text();
};

/** The list and the OS scheduler agree once two routes that ran side by side are done. */
async function sideBySide(id: string): Promise<void> {
  for (const [what, second, path, body] of [
    ["switched off during an edit", "off", "/api/jobs/update", { id, patch: { armed: false } }],
    ["deleted during an edit", "gone", "/api/jobs/delete", { id }],
  ] as const) {
    const before = calls().length;
    const edit = post("/api/jobs/update", { id, patch: { prompt: `say ${second}` } });
    await until("the OS command of the edit", async () => calls().length > before);
    await post(path, body);
    await edit;
    const left = await job(id);
    check(`${what}: ${second === "off" ? "it stays off" : "it stays gone"}`, second === "off" ? left?.armed === false : left === undefined, left);
    const last = calls().filter((c) => /\b(en|dis)able\b/.test(c)).at(-1);
    check(`${what}: the last word to the OS scheduler is to switch it off`, last?.includes("disable"), calls().slice(before));
    if (second === "off") await post("/api/jobs/update", { id, patch: { armed: true } });
  }
}

await L.run(async () => {
  if (WINDOWS) return;
  // Both engines run agents under the holder, as an installed LUCID does, so an agent lives through a change of owner.
  const holder = process.env.LUCID_TEST_HOLDER || join(REPO, "native", "lucid-holder", "target", "release", "lucid-holder");
  check("the holder is built (cargo build --release in native/lucid-holder)", existsSync(holder), holder);
  const door = await L.start(RUST, {}, { LUCID_HOLDER_BIN: holder, LUCID_JOB_OS_TASKS: "1", PATH: [slow, join(L.root, "bin"), dirname(process.execPath), process.env.PATH].join(delimiter) });
  const folder = (name: string): string => {
    const path = join(L.home, name);
    mkdirSync(path);
    return path;
  };

  // Routes side by side, while the OS command of one of them runs.
  await post("/api/jobs/external-wake", { enabled: true });
  const edited = await post<Job>("/api/jobs", { ...spec, name: "edited", prompt: "say", target: { name: "edited", cwd: folder("edited") } });
  check("the job has an OS task", (await job(edited.id))?.osTask?.registered, await job(edited.id));
  await sideBySide(edited.id);

  // The list cannot be written: the job is refused, and no task stays behind for it.
  const list = join(L.home, ".omp", "lucid-scheduled-jobs.json");
  const whole = readFileSync(list, "utf8");
  writeFileSync(list, whole.slice(0, whole.length / 2));
  const before = calls().length;
  const refused = await (await L.ask("POST", "/api/jobs", { ...spec, name: "refused", prompt: "say", target: { name: "refused", cwd: folder("refused") } })).json() as { ok: boolean };
  check("a job that cannot be saved is refused", !refused.ok, refused);
  const last = calls().slice(before).filter((c) => /\b(en|dis)able\b/.test(c)).at(-1);
  check("a job that cannot be saved leaves no task on", last?.includes("disable"), calls().slice(before));
  writeFileSync(list, whole);
  await post("/api/jobs/external-wake", { enabled: false });
  rmSync(join(slow, "secret-tool"));

  // An agent that lives through both changes of owner, and one job that is held while the owner is to change.
  const made = await (await L.ask("POST", "/api/fleet/spawn", { cwd: folder("keeper"), name: "keeper" })).json() as { data: { lane: { id: string } } }; // the fleet answers { ok, data: { ok, lane } }
  const keeper = made.data.lane.id;
  check("the agent answers", (await answer(keeper, "say")).includes("Hello there."));
  // Another LUCID on this home learns from this file which sessions the Rust agents have open.
  const record = join(L.home, ".omp", "agent", "lucid-live-sessions", `engine-${door.pid}.json`);
  const session = async (): Promise<string | undefined> => (await (await L.ask("GET", "/api/fleet/status")).json() as { data: { lanes: { id: string; sessionId: string | null }[] } }).data.lanes.find((l) => l.id === keeper)?.sessionId ?? undefined;
  const open = await until("the agent's session", session);
  const published = (): string[] => (existsSync(record) ? (JSON.parse(readFileSync(record, "utf8")) as { ids: string[] }).ids : []);
  await until("the agent's session to be published", async () => published().includes(open));
  check("the sessions of Rust agents are published", published().includes(open), published());
  const held = await post<Job>("/api/jobs", { ...spec, armed: false, name: "held", prompt: "held", target: { name: "keeper", cwd: join(L.home, "keeper") } });
  await post("/api/jobs/run", { id: held.id });
  await until("the run", async () => (await job(held.id))?.history[0]?.note === "running");
  await L.give(door, TS);
  await Bun.sleep(3000);
  check("the jobs wait for the run before they change hands", (await owner()) === "rust");
  writeFileSync(join(L.root, "home", "go"), "");
  await until("the groups with typescript", async () => (await owner()) === "typescript");
  check("the record goes with the agents", !existsSync(record), published());
  const ended = (await job(held.id))?.history[0];
  check("the run ended as itself", ended?.outcome === "ok" && ended.endedAt !== undefined, ended);

  await until("the agent under the TypeScript engine", async () => (await (await L.ask("GET", "/api/fleet/status")).json() as { data: { lanes: { id: string }[] } }).data.lanes.some((l) => l.id === keeper));
  check("the agent answers the TypeScript engine", (await answer(keeper, "say")).includes("Hello there."));

  // Back again: the agent gets what is typed and what a job sends.
  await give(door, RUST);
  check("a prompt typed by hand reaches the agent", (await answer(keeper, "again")).includes("Hello again."));
  await post("/api/jobs/update", { id: held.id, patch: { prompt: "say" } });
  await post("/api/jobs/run", { id: held.id });
  const after = await until("the job's run", async () => {
    const run = (await job(held.id))?.history[0];
    return run?.endedAt !== undefined && run.note !== "running" ? run : null;
  });
  check("the job reaches its agent", after.outcome === "ok", after);
  await L.stop(door);
});
