// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/lean_start.test.ts - omp and whisper-server only while they are needed. The backend is the real one and starts
// real processes; omp itself is a stand-in that keeps its sessions on disk (harness/mcp/testing/fake_session_omp.ts).
// LEAN_ROUNDS sets how often the races run (default 3).

import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { IdleStop, ompWork, parsePs, readCatalog, type Running, turnEnded, WhisperOnDemand, writeCatalog } from "./lean_start.ts";
import { listIncidents } from "./incident_store.ts";

const REPO = join(import.meta.dir, "..");
const ROOT = mkdtempSync(join(tmpdir(), "lucid-lean-"));
const HOME = join(ROOT, "home");
const WS = join(ROOT, "ws");
const DATA = join(ROOT, "data");
const LOG = join(ROOT, "omp.log");
const ROUNDS = Number(process.env.LEAN_ROUNDS ?? 3);
/** The tests with a backend need a process of their own: its modules keep what the environment said when they were loaded, and
 *  `bun test` runs all files in one process. The last test here starts it. */
const ALONE = process.env.LEAN_ALONE === "1";
for (const folder of [join(HOME, ".omp"), WS, DATA]) mkdirSync(folder, { recursive: true });

const SET: Record<string, string> = {
  HOME, USERPROFILE: HOME, LUCID_GUI_SETTINGS_FILE: join(HOME, ".omp", "lucid-gui.json"), LUCID_DATA_ROOT: DATA, LEAN_LOG: LOG,
};
if (ALONE) Object.assign(process.env, SET);
writeFileSync(SET.LUCID_GUI_SETTINGS_FILE!, JSON.stringify({ workspace: WS }));

/** An `omp` program that runs the stand-in. On Windows the repository's own shim does, as in acp_backend_recovery.test.ts. */
function standIn(): string {
  const run = `await import(${JSON.stringify(pathToFileURL(join(REPO, "harness", "mcp", "testing", "fake_session_omp.ts")).href)});\n`;
  if (process.platform === "win32") {
    const bin = join(ROOT, "node_modules", ".bin");
    const dist = join(ROOT, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist");
    for (const folder of [bin, dist]) mkdirSync(folder, { recursive: true });
    for (const name of ["omp.exe", "omp.bunx"]) copyFileSync(join(REPO, "node_modules", ".bin", name), join(bin, name));
    writeFileSync(join(dist, "cli.js"), run);
    return join(bin, "omp.exe");
  }
  const omp = join(ROOT, "omp");
  writeFileSync(omp, `#!${process.execPath}\n${run}`);
  chmodSync(omp, 0o755);
  return omp;
}
if (ALONE) {
  process.env.LUCID_OMP_BIN = standIn();
  // Without an answer the backend would look for a real omp.
  if (!String(Bun.spawnSync([process.env.LUCID_OMP_BIN, "--version"]).stdout).includes("fake-omp")) throw new Error("the stand-in for omp does not run");
}

// After the environment is set: the modules read it when they are loaded.
type Backend = typeof import("./acp_backend.ts").backend;
const shared = ALONE ? (await import("./acp_backend.ts")).backend : null;
const { restartLine } = await import("./interject_store.ts");

interface Event { pid: number; event: string; session?: string; text?: string; reply?: string; child?: number }
const events = (): Event[] => (existsSync(LOG) ? readFileSync(LOG, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []);
const count = (event: string): number => events().filter((e) => e.event === event).length;
const alive = (pid: number): boolean => { try { process.kill(pid, 0); return true; } catch { return false; } };
const running = (): number[] => events().filter((e) => e.event === "start").map((e) => e.pid).filter(alive);

/** Real processes: their log is looked at until it says so. */
async function until(what: () => boolean, ms = 20_000): Promise<void> {
  const end = Date.now() + ms;
  while (!what()) {
    if (Date.now() > end) throw new Error(`not reached: ${what}\n${JSON.stringify(events().slice(-12))}`);
    await Bun.sleep(5);
  }
}

const sessions = join(HOME, ".omp", "agent", "sessions", "ws");
const sessionFile = (id: string): string | undefined => { const f = join(sessions, `0_${id}.jsonl`); return existsSync(f) ? f : undefined; };
const made: Backend[] = [];
let guest: string | null = null;
/** What the engine's route does with the word of omp (dev.ts, /api/agent/open-work). */
const said = ALONE ? Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  const r = await req.json() as { spawn: string; session: string; open: string[] };
  return Response.json({ ok: true, data: { noted: made.some((backend) => backend.noteOpenWork(r)) } });
} }) : null;
const openWorkUrl = (): string => `http://127.0.0.1:${said!.port}/api/agent/open-work`;
/** The notes the chat stream carried since the test began. */
let notes: string[] = [];
/** A backend of its own, as in an engine that has just started. */
function engine(idleMs: number | null): Backend {
  const backend = new (shared!.constructor as new () => Backend)();
  backend.configureRecovery({ incidentDir: join(ROOT, "incidents"), acpLog: join(ROOT, "acp.log") });
  if (idleMs !== null) backend.startLean({ idleMs, neededElsewhere: () => guest, sessionFile, openWorkUrl });
  made.push(backend);
  return backend;
}
const ask = async (backend: Backend, text: string): Promise<string> => {
  let said = "", failed = "";
  await backend.prompt(text, (e) => { if (e.type === "token") said += e.text; else if (e.type === "no-response") failed = e.reason ?? "nothing"; else if (e.type === "note") notes.push(e.text); });
  if (failed) throw new Error(`"${text}" got no answer: ${failed}`);
  return said;
};
const asleep = (starts: number): Promise<void> => until(() => count("start") === starts && running().length === 0);

beforeEach(() => { rmSync(LOG, { force: true }); rmSync(join(DATA, "omp-catalog.json"), { force: true }); guest = null; notes = []; });
afterEach(async () => {
  for (const backend of made.splice(0)) backend.restart();
  for (const name of ["FAKE_START_MS", "FAKE_RESUME", "FAKE_FORGETS", "FAKE_CONFIG_MS", "FAKE_NEW_MS", "FAKE_SILENT", "FAKE_REFUSES"]) delete process.env[name];
  for (const e of events()) if (e.child && alive(e.child)) process.kill(e.child);
  await until(() => running().length === 0);
});
afterAll(async () => {
  await said?.stop(true);
  if (ALONE) (await import("./settings_store.ts")).flushPendingSettings();
  try { rmSync(ROOT, { recursive: true, force: true }); } catch { /* Windows: a child may still hold a file */ }
});

describe("a process that is stopped when idle", () => {
  test("stops after the idle time, not before, and not while it is used", async () => {
    let stopped = 0;
    const idle = new IdleStop({ idleMs: 120, runs: () => stopped === 0, busy: () => null, stop: () => { stopped = performance.now(); } });
    let last = 0;
    for (let i = 0; i < 8; i++) { last = performance.now(); idle.used(); await Bun.sleep(40); }
    expect(stopped).toBe(0);
    await until(() => stopped > 0);
    expect(stopped - last).toBeGreaterThanOrEqual(119);
  });

  test("the idle time begins when the work ends", async () => {
    let busy = true, stopped = 0;
    const idle = new IdleStop({ idleMs: 60, runs: () => stopped === 0, busy: () => (busy ? "work" : null), stop: () => { stopped = performance.now(); } });
    idle.used();
    await Bun.sleep(200);
    expect(stopped).toBe(0);
    busy = false;
    await until(() => stopped > 0);
  });

  test("a use during the slower look keeps it, and a look that fails counts as work", async () => {
    let stopped = 0, looks = 0;
    const gate = Promise.withResolvers<string | null>();
    const idle = new IdleStop({
      idleMs: 30, runs: () => stopped === 0, busy: () => null, stop: () => { stopped = looks; },
      look: () => (++looks === 1 ? gate.promise : looks === 2 ? Promise.reject(new Error("no ps")) : Promise.resolve(null)),
    });
    idle.used();
    await until(() => looks === 1);
    idle.used();
    await Bun.sleep(60); // longer than the idle time: what the look found is still from before the use
    gate.resolve(null);
    await until(() => stopped > 0);
    expect(stopped).toBe(3);
  });
});

describe("what omp still does without a turn", () => {
  const row = (pid: number, ppid: number, seconds: number, command = "x"): Running => ({ pid, ppid, ageMs: seconds * 1_000, command });
  const omp = { pid: 10, firstPrompt: { date: Date.now() - 95_000, performance: performance.now() - 95_000 } };
  const file = join(ROOT, "s.jsonl");
  const message = (role: string, ...types: string[]) => JSON.stringify({ type: "message", message: { role, content: types.map((type) => ({ type })) } });
  const session = (lines: string[], age = 60_000) => {
    writeFileSync(file, `${JSON.stringify({ type: "session" })}\n${lines.map((l) => `${l}\n`).join("")}`);
    utimesSync(file, new Date(Date.now() - age), new Date(Date.now() - age));
  };
  const work = (rows: Running[], from: string | null = file) => ompWork(omp, from, 1_000, async () => rows);

  test("programs: one from before the first prompt is omp's own, any later one is work", async () => {
    session([message("user", "text"), message("assistant", "text")]);
    const root = row(10, 1, 100);
    expect(await work([root, row(11, 10, 99), row(12, 11, 98)])).toBeNull();
    expect(await work([root, row(11, 10, 94)])).toBe("a program it started runs");
    expect(await work([root, row(12, 11, 90), row(11, 10, 99)])).toBe("a program it started runs");
    expect(await work([root, row(11, 10, 90, "bun cli.js __omp_worker_daemon")])).toBeNull();
    // The clock was set back by an hour after the prompt.
    const back = { ...omp, firstPrompt: { ...omp.firstPrompt, date: Date.now() + 3_600_000 } };
    expect(await ompWork(back, file, 1_000, async () => [root, row(11, 10, 90)])).toBe("a program it started runs");
    expect(await work([row(99, 1, 100)])).toBe("its processes could not be listed");
  });

  test("what ps says", () => {
    expect(parsePs("  10     1       00:07 omp acp\n 11 10 01:02:03 a b\n12 11 2-03:04:05 c\n\n")).toEqual([
      row(10, 1, 7, "omp acp"), row(11, 10, 3_723, "a b"), row(12, 11, 183_845, "c"),
    ]);
  });

  test("the session: open turns and fresh lines are work, a sub-agent's files are not asked", async () => {
    const rows = [row(10, 1, 100)];
    const done = [message("user", "text"), message("assistant", "text")];
    for (const [lines, why] of [
      [done, null],
      [[...done, message("user", "text")], "the last turn has no end"],
      [[...done, message("assistant", "text", "toolCall")], "the last turn has no end"],
      [[...done, message("toolResult", "text")], "the last turn has no end"],
      [[...done, JSON.stringify({ type: "model_change" })], null],
      [[...done, '{"type":"mess'], "the last turn has no end"],
    ] as const) {
      session([...lines]);
      expect(await work(rows)).toBe(why);
    }
    session(done, 0);
    expect(await work(rows)).toBe("the session was written to");
    expect(await work(rows, null)).toBe("the session has no file to look at");
    session(done);
    mkdirSync(join(ROOT, "s"));
    writeFileSync(join(ROOT, "s", "Sub.jsonl"), "{}\n");
    expect(await work(rows)).toBeNull(); // one that never wrote its result: omp says itself whether it runs
  });

  test("a session longer than what is read of it", () => {
    session([message("user", "text"), JSON.stringify({ type: "message", message: { role: "assistant", content: "x".repeat(400_000) } })]);
    expect(turnEnded(file)).toBe(false);
    session([JSON.stringify({ type: "message", message: { role: "user", content: "x".repeat(400_000) } }), message("assistant", "text")]);
    expect(turnEnded(file)).toBe(true);
  });
});

test("the lists shown before omp runs belong to one version and one folder", () => {
  const file = join(ROOT, "catalog", "c.json");
  const lists = { configOptions: [{ id: "model", currentValue: "a" }], modes: [], commands: [{ name: "x" }] };
  writeCatalog(file, "/ws", "1", lists);
  expect(readCatalog(file, "/ws", "1")).toEqual({ ...lists, here: true, at: expect.any(Number) });
  expect(readCatalog(file, "/other", "1")?.here).toBe(false);
  expect(readCatalog(file, "/ws", "2")?.here).toBe(false);
  writeFileSync(file, "{");
  expect(readCatalog(file, "/ws", "1")).toBeNull();
  expect(readdirSync(join(ROOT, "catalog"))).toEqual(["c.json"]);
});

describe("whisper-server", () => {
  const server = (o: { wanted?: boolean; foreign?: boolean; idleMs?: number } = {}) => {
    const s = { starts: 0, stops: 0, up: false, clips: 0 };
    const whisper = new WhisperOnDemand({
      idleMs: o.idleMs ?? 50,
      wanted: () => o.wanted ?? true,
      answers: async () => s.up || !!o.foreign,
      start: async () => { s.starts++; await Bun.sleep(20); s.up = true; },
      owned: () => s.up,
      stop: () => { s.stops++; s.up = false; },
    });
    const clip = (ms = 0) => whisper.use(async () => { s.clips++; await Bun.sleep(ms); return s.up; });
    return { s, whisper, clip };
  };

  test("the first clips start it once; it stops when idle, never during a clip, and the next clip starts it again", async () => {
    const { s, clip } = server();
    expect(await Promise.all([clip(), clip(), clip(200)])).toEqual([true, true, true]);
    expect(s).toMatchObject({ starts: 1, stops: 0, clips: 3 });
    await until(() => s.stops === 1);
    expect(await clip()).toBe(true);
    expect(s.starts).toBe(2);
  });

  test("another program's server is used and left alone", async () => {
    const { s, clip } = server({ foreign: true });
    await clip();
    await Bun.sleep(120);
    expect(s).toMatchObject({ starts: 0, stops: 0, clips: 1 });
  });

  test("other settings, or a server the user stopped: no clip starts it", async () => {
    const other = server({ wanted: false });
    await other.clip();
    expect(other.s).toMatchObject({ starts: 0, clips: 1 });
    const { s, whisper, clip } = server();
    whisper.switched(false);
    await clip();
    expect(s.starts).toBe(0);
    whisper.switched(true);
    await clip();
    expect(s.starts).toBe(1);
  });

  test("a second clip waits for the start that is under way, also when no new start is wanted during it", async () => {
    let up = false, starting = false;
    const whisper = new WhisperOnDemand({
      idleMs: 50, wanted: () => !starting, answers: async () => up, owned: () => up, stop: () => { up = false; },
      start: async () => { starting = true; await Bun.sleep(40); up = true; starting = false; },
    });
    const clip = () => whisper.use(async () => up);
    const first = clip();
    await Bun.sleep(5);
    expect(starting).toBe(true);
    expect(await Promise.all([first, clip()])).toEqual([true, true]);
  });

  test("a start that never ends holds a clip for the limit and no later clip, also after the server was switched off", async () => {
    let starts = 0;
    const whisper = new WhisperOnDemand({
      idleMs: 50, startWaitMs: 80, wanted: () => true, answers: async () => false, owned: () => false, stop: () => {},
      start: () => { starts++; return new Promise(() => {}); },
    });
    const clip = async () => { const at = performance.now(); await whisper.use(async () => {}); return performance.now() - at; };
    const never = Bun.sleep(2000).then(() => -1);
    const [first, second] = await Promise.race([Promise.all([clip(), clip()]), never.then(() => [-1, -1])]);
    expect(first).toBeGreaterThanOrEqual(70);
    expect(second).toBeGreaterThanOrEqual(70);
    expect(Math.max(first!, second!)).toBeLessThan(1000);
    const later = await Promise.race([clip(), never]);
    expect(later).toBeGreaterThanOrEqual(0);
    expect(later).toBeLessThan(40);
    whisper.switched(false);
    const off = await Promise.race([clip(), never]);
    expect(off).toBeGreaterThanOrEqual(0);
    expect(off).toBeLessThan(40);
    expect(starts).toBe(1);
  });

  test("a clip that comes after the server was switched off does not wait for a start that is under way", async () => {
    const whisper = new WhisperOnDemand({
      idleMs: 50, wanted: () => true, answers: async () => false, owned: () => false, stop: () => {},
      start: () => Bun.sleep(300),
    });
    const first = whisper.use(async () => {});
    await Bun.sleep(5);
    whisper.switched(false);
    const at = performance.now();
    await whisper.use(async () => {});
    expect(performance.now() - at).toBeLessThan(100);
    await first;
  });
});

describe.if(ALONE)("omp", () => {
  test("without the switch it starts with the first question for the lists and stays", async () => {
    const backend = engine(null);
    await backend.needed();
    expect(count("start")).toBe(0);
    await backend.getConfig();
    await ask(backend, "hello");
    await Bun.sleep(400);
    expect(running()).toHaveLength(1);
    expect(existsSync(join(DATA, "omp-catalog.json"))).toBe(false);
  }, 30_000);

  test("with it the lists come from the last run, and only the message box starts omp", async () => {
    const first = engine(100);
    const lists = await first.getConfig();
    expect(lists.length).toBe(3);
    await asleep(1);
    const next = engine(100);
    expect(await next.getConfig()).toEqual(lists);
    expect((await next.getModes()).available).toHaveLength(2);
    await next.getCommands();
    expect(count("start")).toBe(1);
    await next.needed();
    expect(count("start")).toBe(2);
    expect(count("session/new")).toBe(2);
    // A changed key or folder makes the lists old: omp is asked again.
    next.restart();
    await next.getConfig();
    expect(count("start")).toBe(3);
  }, 30_000);

  test("the list of models is answered at once, whatever omp does", async () => {
    const at = async (backend: Backend, fresh = false) => { const t = performance.now(); return { ...(await backend.config(fresh)), ms: performance.now() - t }; };
    const first = engine(60_000);
    const nothing = await at(first);
    expect([nothing.data, nothing.asOf]).toEqual([[], 0]);
    expect(count("start")).toBe(0); // the question alone starts nothing
    const own = await at(first, true);
    expect([own.data.length, own.asOf, count("start")]).toEqual([3, undefined, 1]);

    // Something changed: the last list, with its age, until the new omp has answered.
    first.restart();
    const old = await at(first);
    expect(old.data).toEqual(own.data);
    expect(Date.now() - old.asOf!).toBeLessThan(60_000);
    const waits = at(first, true);
    expect((await at(first)).data).toEqual(own.data);
    expect((await waits).asOf).toBeUndefined();
    expect(count("start")).toBe(2);

    // The next run of the app. Who asks for omp's own list gets it from the start that the window asks for.
    const next = engine(60_000);
    const known = await at(next);
    expect(known.data).toEqual(own.data);
    expect(known.asOf).toBeGreaterThan(0);
    const later = at(next, true);
    await Bun.sleep(100);
    expect(count("start")).toBe(2);
    await next.needed();
    expect((await later).asOf).toBeUndefined();
    expect(count("start")).toBe(3);
    for (const { ms } of [nothing, old, known]) expect(ms).toBeLessThan(50);
  }, 30_000);

  test("after the stop the same session goes on: transcript, model, thinking, mode", async () => {
    process.env.FAKE_FORGETS = "1"; // omp's own file does not help
    const backend = engine(120);
    await backend.needed();
    await backend.setConfig("model", "fake/two");
    await backend.setConfig("thinking", "high");
    await backend.setUiMode("plan");
    expect(await ask(backend, "one")).toBe("fake/two high plan: 1 prompts");
    const id = backend.currentSessionId();
    await asleep(1);
    expect(backend.currentSessionId()).toBe(id);
    expect(backend.uiMode()).toBe("plan");
    expect(backend.healthStatus().dead).toBe(false);
    expect(await ask(backend, "two")).toBe("fake/two high plan: 2 prompts");
    expect(backend.currentSessionId()).toBe(id);
    expect(count("session/new")).toBe(1);
    expect(existsSync(join(ROOT, "incidents"))).toBe(false);
  }, 30_000);

  test("asking for every tool stays on, and what was allowed for one turn is gone", async () => {
    const backend = engine(100);
    await backend.setUiMode("ask");
    const inside = backend as unknown as { execTurn: Set<string> };
    await ask(backend, "one");
    inside.execTurn.add("rm");
    await asleep(1);
    await ask(backend, "two");
    expect(backend.permissionMode).toBe("ask");
    expect(inside.execTurn.size).toBe(0);
  }, 30_000);

  test("it stays during a tool, for a guest who may drive, for a program a tool left and for a turn of its own", async () => {
    const backend = engine(80);
    await ask(backend, "[tool 700]");
    expect(count("tool ended")).toBe(1);
    guest = "a guest may drive";
    await Bun.sleep(400);
    expect(running()).toHaveLength(1);
    guest = null;
    await ask(backend, "[late 60]");
    await until(() => count("late") === 1);
    await asleep(1);
    await ask(backend, "[child]");
    await Bun.sleep(900);
    expect(running()).toHaveLength(1);
    process.kill(events().find((e) => e.child)!.child!);
    await asleep(2);
    await ask(backend, "[open]");
    await Bun.sleep(600);
    expect(running()).toHaveLength(1);
  }, 30_000);

  test("a job inside omp that is no process keeps it, and it stops when the job has ended", async () => {
    const backend = engine(80);
    await ask(backend, "[job 1500]");
    await Bun.sleep(900);
    expect(count("job ended")).toBe(0);
    expect(running()).toHaveLength(1);
    await until(() => count("job ended") === 1);
    await asleep(1);
    expect(await ask(backend, "two")).toContain("2 prompts");
  }, 30_000);

  test("an omp that does not say what it has open stays, and so does one for which another speaks", async () => {
    process.env.FAKE_SILENT = "1";
    const backend = engine(80);
    await ask(backend, "one");
    const session = backend.currentSessionId()!;
    await Bun.sleep(600);
    expect(running()).toHaveLength(1);
    expect(backend.noteOpenWork({ spawn: "another", session, open: [] })).toBe(false);
    expect(backend.noteOpenWork({ spawn: "", session, open: [] })).toBe(false);
    await Bun.sleep(1_200);
    expect(running()).toHaveLength(1);
    expect(count("start")).toBe(1);
  }, 30_000);

  test("an empty word from elsewhere does not take back that a job runs", async () => {
    const backend = engine(400); // omp speaks every 200 ms, and its word counts for 600 ms: room for a late one on a busy machine
    // Right behind every word of omp that names something open comes an empty one for the same session.
    const real = backend.noteOpenWork.bind(backend);
    let empties = 0;
    backend.noteOpenWork = (r) => { const noted = real(r); if (r.open.length > 0 && real({ ...r, open: [] })) empties++; return noted; };
    await ask(backend, "[job 2500]");
    await Bun.sleep(1_900);
    expect(empties).toBeGreaterThan(2);
    expect(count("job ended")).toBe(0);
    expect(running()).toHaveLength(1);
    await until(() => count("job ended") === 1);
    await asleep(1);
  }, 30_000);

  test("a word for a session that was never the chat's is not taken and keeps nothing", async () => {
    const backend = engine(80);
    await ask(backend, "one");
    const word = { spawn: (backend as unknown as { openWorkSpawn: string }).openWorkSpawn, session: "not-a-session", open: ["x"] };
    expect(backend.noteOpenWork(word)).toBe(false);
    const other = setInterval(() => backend.noteOpenWork(word), 20);
    try { await asleep(1); } finally { clearInterval(other); }
  }, 30_000);

  test("omp's word has bounds: the entries of what is open, and the sessions kept", async () => {
    const backend = engine(600_000);
    await ask(backend, "one");
    const spawn = (backend as unknown as { openWorkSpawn: string }).openWorkSpawn;
    const first = backend.currentSessionId()!;
    expect(backend.noteOpenWork({ spawn, session: first, open: Array<string>(17).fill("y") })).toBe(false);
    expect(backend.noteOpenWork({ spawn, session: first, open: Array<string>(16).fill("y") })).toBe(true);
    expect(backend.noteOpenWork({ spawn, session: `${first}x`, open: [] })).toBe(false);
    const taken: boolean[] = [];
    for (let i = 0; i < 66; i++) {
      await backend.newSession();
      taken.push(backend.noteOpenWork({ spawn, session: backend.currentSessionId()!, open: [] }));
    }
    expect(taken.filter(Boolean)).toHaveLength(63); // with the first one, 64
    expect(taken.slice(-3)).toEqual([false, false, false]);
    expect(backend.noteOpenWork({ spawn, session: first, open: [] })).toBe(true); // one that is kept still speaks
  }, 60_000);

  test("after a stop the agent is told once that its process is new, and the chat shows it", async () => {
    const backend = engine(100);
    expect(await ask(backend, "[export]")).toContain("1 prompts");
    expect(await ask(backend, "[echo]")).toBe("X=kept");
    expect(notes).toEqual([]);
    await asleep(1);
    const line = restartLine("after an idle time");
    expect(await ask(backend, "[echo] again")).toBe("X=");
    expect(notes).toEqual([line.replace("[LUCID] ", "")]);
    const got = (text: string) => events().find((e) => e.event === "answered" && e.text?.endsWith(text))!.text!;
    expect(got("[echo] again")).toContain(`${line}\n\n[echo] again`);
    expect(await ask(backend, "[echo] third")).toBe("X=");
    expect(got("[echo] third")).not.toContain("was restarted");
    expect(notes).toHaveLength(1);
  }, 30_000);

  test("a stop before the first prompt is not spoken of; a session that changed settings ended is, to the user", async () => {
    const backend = engine(100);
    await backend.needed();
    await asleep(1);
    expect(await ask(backend, "one")).toContain("1 prompts");
    expect(notes).toEqual([]);
    backend.restart(); // a key was saved: the next prompt begins a session
    expect(await ask(backend, "two")).toContain("1 prompts");
    expect(notes).toEqual(["The agent process was restarted after a change of settings or of the folder. This message starts a new chat session; the agent does not know what was said before."]);
    expect(await ask(backend, "three")).toContain("2 prompts");
    backend.restart();
    await backend.newSession(); // the user began one: nothing to say
    expect(await ask(backend, "four")).toContain("1 prompts");
    expect(notes).toHaveLength(1);
    expect(events().some((e) => e.text?.includes("was restarted"))).toBe(false); // the agent of a new session held nothing
  }, 30_000);

  test("a restart for another account goes on in the same conversation", async () => {
    const backend = engine(100);
    expect(await ask(backend, "one")).toContain("1 prompts");
    const id = backend.currentSessionId();
    backend.restartKeepingSession(); // the account in use changed: a new process, the same chat
    expect(backend.currentSessionId()).toBe(id);
    expect(await ask(backend, "two")).toContain("2 prompts");
    expect(backend.currentSessionId()).toBe(id);
    expect(count("session/resume")).toBe(1);
    expect(notes.filter((n) => n.includes("does not know"))).toEqual([]);
  }, 30_000);

  test("two restarts for another account, one after the other or during the wake, keep mode, model and thinking", async () => {
    process.env.FAKE_FORGETS = "1"; // omp's own file does not help
    const backend = engine(5_000);
    expect(await ask(backend, "one")).toContain("1 prompts");
    await backend.setUiMode("plan");
    await backend.setConfig("model", "fake/two");
    await backend.setConfig("thinking", "high");
    backend.restartKeepingSession();
    expect(backend.uiMode()).toBe("plan");
    backend.restartKeepingSession();
    expect(backend.uiMode()).toBe("plan");
    expect(await ask(backend, "two")).toBe("fake/two high plan: 2 prompts");
    expect(backend.uiMode()).toBe("plan");
    // The third comes while the second's process already sets the model again.
    process.env.FAKE_CONFIG_MS = "300";
    backend.restartKeepingSession();
    const sets = count("session/set_config_option");
    const early = backend.needed().catch(() => {});
    await until(() => count("session/set_config_option") > sets);
    backend.restartKeepingSession();
    expect(await ask(backend, "three")).toBe("fake/two high plan: 3 prompts");
    await early;
    expect(running()).toHaveLength(1);
  }, 30_000);

  test("a session opened between two restarts keeps its own mode and model, not those of the one before", async () => {
    process.env.FAKE_FORGETS = "1";
    const backend = engine(5_000);
    await ask(backend, "a");
    const a = backend.currentSessionId()!;
    await backend.newSession();
    await ask(backend, "b");
    await backend.setUiMode("plan");
    await backend.setConfig("model", "fake/two");
    backend.restartKeepingSession();
    await backend.loadSession(a);
    expect(backend.uiMode()).toBe("agent");
    expect(backend.activeModelName()).toBe("fake/one");
    backend.restartKeepingSession();
    expect(await ask(backend, "c")).toBe("fake/one low default: 2 prompts");
  }, 30_000);

  test("a model or a mode omp refuses is an error, and what held before still holds", async () => {
    process.env.FAKE_REFUSES = "fake/two";
    const backend = engine(5_000);
    await expect(backend.setConfig("model", "fake/two")).rejects.toThrow("The agent did not take the change: unknown model: fake/two");
    expect(backend.activeModelName()).toBe("fake/one");
    process.env.FAKE_REFUSES = "plan";
    backend.restart(); // the next omp has the new variable
    await expect(backend.setUiMode("plan")).rejects.toThrow("The agent did not take the change");
    expect((await backend.getModes()).ui).toBe("agent");
  }, 30_000);

  test("a model the new process does not take is told once, with the one the chat goes on with", async () => {
    process.env.FAKE_FORGETS = "1";
    const backend = engine(5_000);
    await ask(backend, "one");
    await backend.setConfig("model", "fake/two");
    process.env.FAKE_REFUSES = "fake/two";
    backend.restartKeepingSession();
    expect(await ask(backend, "two")).toBe("fake/one low default: 2 prompts");
    const said = () => notes.filter((n) => n.includes("could not be set again"));
    expect(said()).toEqual(["The model fake/two could not be set again. This chat goes on with fake/one."]);
    expect(await ask(backend, "three")).toContain("3 prompts");
    expect(said()).toHaveLength(1);
  }, 30_000);

  test("the note about the model stays with its session, and goes when the user picks a model", async () => {
    process.env.FAKE_FORGETS = "1";
    const backend = engine(5_000);
    for (const next of [() => backend.newSession(), () => backend.setConfig("model", "fake/one")]) {
      delete process.env.FAKE_REFUSES;
      backend.restart(); // an omp that takes the model again
      await backend.newSession();
      await ask(backend, "one");
      await backend.setConfig("model", "fake/two");
      process.env.FAKE_REFUSES = "fake/two";
      backend.restartKeepingSession();
      await backend.needed();
      await next();
      await ask(backend, "two");
    }
    expect(notes.filter((n) => n.includes("could not be set again"))).toEqual([]);
  }, 30_000);

  test("opening another session does not open the one that is left first", async () => {
    const backend = engine(100);
    await ask(backend, "a");
    const a = backend.currentSessionId()!;
    await backend.newSession();
    await ask(backend, "b");
    await asleep(1);
    await backend.loadSession(a);
    expect(backend.currentSessionId()).toBe(a);
    expect(count("session/resume")).toBe(0);
    expect(await ask(backend, "c")).toContain("2 prompts");
    await asleep(2);
    await backend.newSession();
    expect(await ask(backend, "d")).toContain("1 prompts");
    expect(count("session/resume")).toBe(0);
  }, 30_000);

  test("a session that cannot be opened now: the prompt says so, nothing is sent, and the next one goes on in it", async () => {
    const backend = engine(100);
    await ask(backend, "one");
    const id = backend.currentSessionId();
    await asleep(1);
    process.env.FAKE_RESUME = "refuse";
    let failed = "";
    await backend.prompt("two", (e) => { if (e.type === "no-response") failed = e.reason ?? ""; });
    expect(failed).toContain("the disk is busy");
    expect(count("session/prompt")).toBe(1);
    expect(backend.currentSessionId()).toBe(id);
    delete process.env.FAKE_RESUME;
    expect(await ask(backend, "three")).toContain("2 prompts");
    expect(running()).toHaveLength(1);
  }, 30_000);

  test("the note about a conversation that could not be opened again is not shown in another session", async () => {
    const backend = engine(100);
    await ask(backend, "kept");
    const kept = backend.currentSessionId()!;
    for (const leave of [() => backend.newSession(), () => backend.loadSession(kept)]) {
      await backend.newSession();
      await ask(backend, "one");
      const lost = backend.currentSessionId()!;
      const starts = count("start");
      await asleep(starts);
      rmSync(sessionFile(lost)!);
      await backend.needed(); // the window asks for omp: the session is found to be gone
      expect(backend.currentSessionId()).not.toBe(lost);
      await leave();
      await ask(backend, "elsewhere");
      expect(notes).toEqual([]);
    }
    rmSync(join(ROOT, "incidents"), { recursive: true });
  }, 60_000);

  test("a session omp no longer has is reported, and the prompt goes to a new one", async () => {
    const backend = engine(100);
    await ask(backend, "one");
    const id = backend.currentSessionId()!;
    await asleep(1);
    rmSync(sessionFile(id)!);
    expect(await ask(backend, "two")).toContain("1 prompts");
    expect(backend.currentSessionId()).not.toBe(id);
    expect(notes).toEqual(["The earlier conversation could not be opened again after an idle time. This message starts a new chat session; the agent does not know what was said before."]);
    expect(await ask(backend, "three")).toContain("2 prompts");
    expect(notes).toHaveLength(1);
    expect(listIncidents(join(ROOT, "incidents")).map((i) => i.kind)).toEqual(["session-unrecoverable"]);
    rmSync(join(ROOT, "incidents"), { recursive: true });
  }, 30_000);

  test("a prompt sent at once waits for the model of the last run", async () => {
    const first = engine(100);
    await first.needed();
    await first.setConfig("model", "fake/two");
    await asleep(1);
    process.env.FAKE_CONFIG_MS = "200";
    expect(await ask(engine(5_000), "one")).toStartWith("fake/two ");
  }, 30_000);

  test("Stop while omp is starting: the prompt is not sent", async () => {
    process.env.FAKE_START_MS = "300";
    const backend = engine(5_000);
    const turn = ask(backend, "one");
    await until(() => count("start") === 1);
    backend.cancel();
    await turn;
    expect(count("session/prompt")).toBe(0);
    expect(await ask(backend, "two")).toContain("1 prompts");
  }, 30_000);

  test("Stop while omp starts again after a stop: the line about the new process waits for the prompt that is sent", async () => {
    const backend = engine(150);
    await ask(backend, "one");
    await asleep(1);
    process.env.FAKE_START_MS = "300";
    const turn = ask(backend, "two");
    await until(() => count("start") === 2);
    backend.cancel();
    await turn;
    expect(count("session/prompt")).toBe(1);
    expect(notes).toEqual([]);
    expect(await ask(backend, "three")).toContain("2 prompts");
    expect(events().find((e) => e.event === "answered" && e.text?.endsWith("three"))!.text).toContain(restartLine("after an idle time"));
    expect(notes).toHaveLength(1);
  }, 30_000);

  test("waiting prompts keep it, and start none", async () => {
    const backend = engine(300);
    await backend.needed();
    for (let i = 0; i < 12; i++) { backend.keepAwake(); await Bun.sleep(50); }
    expect(running()).toHaveLength(1);
    await asleep(1);
    backend.keepAwake();
    await Bun.sleep(500);
    expect(count("start")).toBe(1);
  }, 30_000);

  test("a new start waits until the old process has ended", async () => {
    const backend = engine(80);
    await backend.needed();
    const { acp } = backend as unknown as { acp: { stop(): Promise<boolean> } };
    const stop = acp.stop.bind(acp);
    let ended = false;
    acp.stop = async () => { const ok = await stop(); await Bun.sleep(400); ended = true; return ok; };
    await asleep(1);
    expect(ended).toBe(false);
    await backend.needed();
    expect(ended).toBe(true);
  }, 30_000);

  test("changed settings while it starts: the process with the old ones is not used, and nobody waits for it", async () => {
    process.env.FAKE_START_MS = "300";
    const backend = engine(5_000);
    const early = backend.needed();
    await until(() => count("start") === 1);
    backend.restart();
    expect(await ask(backend, "one")).toContain("1 prompts");
    await early;
    expect(count("start")).toBe(2);
    expect(running()).toHaveLength(1);
    process.env.FAKE_NEW_MS = "300";
    await backend.newSession();
    const opened = count("session/new");
    const second = backend.newSession().catch(() => {});
    await until(() => count("session/new") > opened);
    backend.restart();
    expect(await ask(backend, "two")).toContain("1 prompts");
    await second;
  }, 30_000);

  test("a goal loop wakes it and keeps it", async () => {
    const backend = engine(100);
    await ask(backend, "one");
    await asleep(1);
    let iterations = 0;
    await backend.runGoal({ goal: "g [tool 300]", condition: "c", maxIters: 2 }, (e) => { if (e.type === "goal-iter") iterations++; });
    expect(iterations).toBeGreaterThan(0);
    const main = events().find((e) => e.event === "session/resume")!.pid;
    expect(events().filter((e) => e.pid === main && e.event === "session/prompt")).toHaveLength(iterations);
    expect(count("session/resume")).toBe(1);
    expect(count("tool")).toBe(count("tool ended"));
  }, 60_000);

  test("a side completion has a process of its own, which also stops", async () => {
    const first = engine(100);
    await first.getConfig();
    await asleep(1);
    const backend = engine(100);
    expect(await backend.complete("s", "hello")).toContain("1 prompts");
    expect(count("start")).toBe(2);
    await asleep(2);
    expect(await backend.complete("s", "hello")).toContain("1 prompts");
  }, 30_000);
});

describe.if(ALONE)(`races with real processes, ${ROUNDS} rounds each`, () => {
  /** Every prompt answered once, in one session, by one process at a time; no tool cut. */
  const sound = (texts: string[]) => {
    // Without the line a prompt carries after its process was replaced.
    const answered = events().filter((e) => e.event === "answered").map((e) => e.text?.replace(/^\[LUCID\] The agent process was restarted[^\n]*\n\n/, ""));
    expect(answered.toSorted()).toEqual(texts.toSorted());
    expect(count("tool")).toBe(count("tool ended"));
    expect(running().length).toBeLessThanOrEqual(1);
  };

  test("focus, prompt and stop at any moment of each other", async () => {
    const backend = engine(25);
    const texts: string[] = [];
    for (let round = 0; round < ROUNDS; round++) {
      await Bun.sleep(Math.random() * 90); // around the moment of the stop
      if (round % 2) void backend.needed().catch(() => {});
      if (round % 3 === 0) await Bun.sleep(Math.random() * 60);
      const text = round % 4 ? `p${round}` : `p${round} [tool 40]`;
      texts.push(text);
      expect(await ask(backend, text)).toEndWith(`: ${round + 1} prompts`);
    }
    sound(texts);
    expect(count("session/new")).toBe(1);
    if (ROUNDS >= 50) expect(count("start")).toBeGreaterThan(ROUNDS / 10); // the pauses are random, so a few rounds may all miss the stop
  }, 30_000 + ROUNDS * 6_000);

  test("two sessions, switched while omp stops or starts", async () => {
    const backend = engine(25);
    await ask(backend, "a");
    const a = backend.currentSessionId()!;
    await backend.newSession();
    await ask(backend, "b");
    const b = backend.currentSessionId()!;
    const texts = ["a", "b"];
    const asked = { [a]: 1, [b]: 1 };
    for (let round = 0; round < ROUNDS; round++) {
      const id = round % 2 ? b : a;
      await Bun.sleep(Math.random() * 90);
      if (round % 3 === 0) { void backend.needed().catch(() => {}); await Bun.sleep(Math.random() * 60); }
      await backend.loadSession(id);
      texts.push(`p${round}`);
      expect(await ask(backend, `p${round}`)).toEndWith(`: ${++asked[id]!} prompts`);
    }
    sound(texts);
    expect(events().filter((e) => e.event === "answered" && e.session === a)).toHaveLength(asked[a]!);
  }, 30_000 + ROUNDS * 6_000);

  test("omp dies while idle, and settings change while it starts", async () => {
    const backend = engine(400);
    for (let round = 0; round < ROUNDS; round++) {
      await backend.needed();
      const text = `p${round}`;
      expect(await ask(backend, text)).not.toBe("");
      if (round % 2) { process.kill(running()[0]!, "SIGKILL"); await until(() => backend.healthStatus().dead); }
      else {
        backend.restart();
        const early = backend.needed();
        await Bun.sleep(Math.random() * 80);
        backend.restart();
        await early.catch(() => {});
      }
      expect(await ask(backend, `${text} again`)).not.toBe("");
      // After a death the session goes on in a new process, and the agent is told; after changed settings a session begins.
      const sent = events().find((e) => e.event === "answered" && e.text?.endsWith(`${text} again`))!.text!;
      expect(sent.startsWith(`${restartLine("")}\n\n`)).toBe(round % 2 === 1);
      await until(() => running().length <= 1);
    }
    sound(Array.from({ length: ROUNDS }, (_, i) => [`p${i}`, `p${i} again`]).flat());
  }, 30_000 + ROUNDS * 6_000);

  test("omp dies in the moment it is put to rest: that is a death", async () => {
    const backend = engine(5_000);
    await ask(backend, "one");
    const inside = backend as unknown as { fallAsleep(): void };
    for (const waits of [true, false]) {
      process.kill(running()[0]!, "SIGKILL");
      inside.fallAsleep(); // before this process can hear of the end
      if (waits) await until(() => backend.healthStatus().dead);
      const text = `after ${waits}`;
      expect(await ask(backend, text)).not.toBe("");
      expect(events().find((e) => e.event === "answered" && e.text?.endsWith(text))!.text).toBe(`${restartLine("")}\n\n${text}`);
    }
    // One that only rests is told so.
    inside.fallAsleep();
    await until(() => running().length === 0);
    expect(backend.healthStatus().dead).toBe(false);
    await ask(backend, "rested");
    expect(events().find((e) => e.event === "answered" && e.text?.endsWith("rested"))!.text).toBe(`${restartLine("after an idle time")}\n\nrested`);
  }, 30_000);

  test("the engine ends while omp starts or stops: nothing is left", async () => {
    const script = join(ROOT, "engine.ts");
    writeFileSync(script, `
      const { backend } = await import(${JSON.stringify(pathToFileURL(join(REPO, "desktop", "acp_backend.ts")).href)});
      backend.startLean({ idleMs: 30, neededElsewhere: () => null, sessionFile: () => undefined, openWorkUrl: () => "" });
      void backend.needed().catch(() => {});
      process.on("SIGTERM", () => process.exit(0));
      console.log("up");
      setInterval(() => {}, 1000);
    `);
    for (let round = 0; round < ROUNDS; round++) {
      const starts = count("start");
      const env = { ...process.env, ...SET } as Record<string, string>;
      const child = Bun.spawn([process.execPath, script], { env, stdout: "ignore", stderr: "ignore" });
      await until(() => count("start") > starts).catch((e) => { child.kill("SIGKILL"); throw e; });
      await Bun.sleep(Math.random() * 150);
      child.kill(round % 2 ? "SIGKILL" : "SIGTERM");
      await child.exited;
      await until(() => running().length === 0, 8_000);
    }
  }, 30_000 + ROUNDS * 10_000);
});

test.if(!ALONE)("the tests with real processes, in a process of their own", async () => {
  // Without bwrap on PATH, for every backend in that process: its sandbox hides the stand-in when the temp folder is
  // under /tmp. Set here, in the parent: a PATH changed inside a process does not change what it finds.
  const env = { ...process.env, LEAN_ALONE: "1", ...(process.platform === "win32" ? {} : { PATH: ROOT }) };
  const child = Bun.spawn([process.execPath, "test", "./desktop/lean_start.test.ts"], { cwd: REPO, env, stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text()]);
  if ((await child.exited) !== 0) throw new Error(`${out}\n${err}`.slice(-6_000));
}, 300_000 + ROUNDS * 30_000);
