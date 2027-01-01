// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Groups this engine gives up (engine_owners.ts) and the calls the Rust engine makes to it (internal_routes.ts): the
// rules alone, every kind of writer in a process of its own, and the REAL engine (desktop/dev.ts) on a socket file with a
// start line. Home, data root and workspace are temporary folders; the agent is the house fake one; nothing leaves the
// machine.

import { afterEach, describe, expect, test } from "bun:test";
import { createHash, createHmac, randomBytes } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { groupLock } from "./common_lock.ts";
import { discoveryDir, discoveryPath, readDiscovery } from "./engine_discovery.ts";
import { CHALLENGE_HEADER, type EngineHandoff, engineProof, HANDOFF_ENV, handoffLine } from "./engine_handoff.ts";
import { _resetOwnersForTest, mustOwn, noGroupHeld, NotOwner, OwnersError, owns, parseTable, readOwnerTable, refusedRequest, takeGroups, takenGroups, takeOwners } from "./engine_owners.ts";
import { INCIDENT_KEEP, recordIncident } from "./incident_store.ts";
import { APP_VERSION } from "./version.ts";
import { AGENT_HEADER, AGENT_PREPARE, AGENT_RESTART, BLOCK_RECORD, BUSY, CHAT_ANSWER, CHAT_ASK, CHAT_ENDED, CHAT_WROTE, CHAT_EVENTS, CHAT_FOLDER_GRANTED, CHAT_FOLDERS, CHAT_HANDOFF, CHAT_HELD, CHAT_LIMIT, CHAT_NEEDED, CHAT_NOTE, CHAT_PREAMBLE, CHAT_SYNC, COMMAND_EVENT, CREDENTIALS_RELOAD, CURRENT_SESSION, INTERNAL_HEADER, MODEL_COMPLETE, RELAY_HOST, REPO_CLONE, SECURITY_EVENT, SHARE_ACT, SHARE_AUDIT, SHARE_CONTEXT, SHARE_LANE, SHARE_STATE, SHARE_TAPS, SHARE_TRANSCRIBE, HISTORY_LIVE, HISTORY_STEPS, PLUGIN_STATE, SKILLS_DISCOVER, WORKSPACE_CHANGED, SIDE_VIEW } from "./internal_routes.ts";
import { buildFakeOmp, isolatedHome } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const TABLE_TEXT = readOwnerTable(REPO);
const TABLE = parseTable(TABLE_TEXT).table!;
const ALL = TABLE.groups.map((g) => g.name);
/** The owners of a run in which the Rust engine has `lost`. */
const without = (...lost: string[]): Record<string, string> => Object.fromEntries(ALL.map((g) => [g, lost.includes(g) ? "rust" : "typescript"]));
const GIVEABLE = ALL.filter((g) => g !== "center");

const table = (): string => TABLE_TEXT;

const cleanup: (() => unknown)[] = [];
afterEach(async () => { _resetOwnersForTest(); while (cleanup.length) await cleanup.pop()!(); });
function folder(): string {
  const root = mkdtempSync(join(tmpdir(), "lucid-owners-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  return root;
}
async function until<T>(what: string, probe: () => T | null | undefined | false, ms = 60_000): Promise<T> {
  for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(25)) { const v = probe(); if (v) return v; }
  throw new Error(`timed out waiting for ${what}`);
}

describe("the part an engine is given", () => {
  const refusal = (owners: Record<string, string>, table = TABLE_TEXT): string => {
    try { takeOwners(owners, table); } catch (e) { expect(e).toBeInstanceOf(OwnersError); return (e as Error).message; }
    return "";
  };

  test("without one it owns everything", () => {
    expect(owns("skills")).toBe(true);
    expect(() => mustOwn("skills")).not.toThrow();
    expect(refusedRequest("POST", "/api/skills/remove")).toBeNull();
  });

  test("a group that went away is refused by name, the others are not", () => {
    takeOwners(without("skills"), TABLE_TEXT);
    expect([owns("skills"), owns("usage"), owns("center")]).toEqual([false, true, true]);
    expect(() => mustOwn("skills")).toThrow(new NotOwner("skills", "rust"));
    expect(refusedRequest("POST", "/api/skills/remove")).toMatchObject({ group: "skills", owner: "rust" });
    expect(refusedRequest("GET", "/api/usage")).toBeNull();
    expect(owns("no-such-group")).toBe(false);
  });

  test("a request goes with the group whose files it writes, and the Rust engine may ask only for what is lent", () => {
    takeOwners(without("skills", "voice", "assist", "reports"), TABLE_TEXT);
    for (const [method, path] of [["POST", "/api/voice-settings"], ["GET", "/api/voice/endpoints"], ["POST", "/api/voice/endpoints/import"], ["POST", "/api/voice/endpoints/activate"], ["POST", "/api/voice/endpoints/remove"], ["GET", "/api/left-out"]] as const) {
      expect(`${path} ${refusedRequest(method, path)?.group}`).toBe(`${path} undefined`);
    }
    expect(refusedRequest("POST", "/api/skill-studio/draft")).toMatchObject({ group: "skills" });
    expect(refusedRequest("POST", "/api/skill/activated")).toMatchObject({ group: "skills" });
    for (const [method, path, group] of [["GET", "/api/voices", "voice"], ["POST", "/api/tts/speak", "voice"], ["POST", "/api/transcribe", "voice"], ["GET", "/api/compliance/report", "reports"], ["POST", "/api/report/archive", "reports"], ["POST", "/api/report/restore", "reports"], ["POST", "/api/report/delete", "reports"]] as const) {
      expect(`${path} ${refusedRequest(method, path)?.group}`).toBe(`${path} ${group}`);
      expect(`${path} ${refusedRequest(method, path, true)?.group}`).toBe(`${path} undefined`);
    }
  });

  test("it is refused as a whole when a group is unknown, missing or nobody's, or the table cannot be used", () => {
    expect(refusal({ ...without(), games: "typescript" })).toContain('names the group "games"');
    const { skills: _, ...short } = without();
    expect(refusal(short)).toContain('"skills" to no engine');
    expect(refusal({ ...without(), skills: "nobody" })).toContain('"skills" to no engine');
    expect(refusal({})).toContain("to no engine");
    expect(refusal(without(), "{")).toContain("cannot be used");
    expect(refusal(without(), TABLE_TEXT.replace('"owner": "typescript"', '"owner": "nobody"'))).toContain("cannot be used");
    expect(refusal(without("center"))).toContain('without the group "center"');
    expect(() => readOwnerTable(join(REPO, "no-such-folder"))).toThrow(OwnersError);
    expect(owns("skills")).toBe(true); // nothing of a refused part counts
  });

  test("an engine holds its own lock, shares its groups with one on another port and is stopped by a group in Rust", async () => {
    const data = folder(), PORT_A = 5319, PORT_B = 5320;
    const free = async (g: string): Promise<boolean> => { const l = await groupLock(data, g, 0); l?.release(); return l !== null; };
    takeOwners(without("skills"), TABLE_TEXT);
    const other = (await groupLock(data, "usage", 0))!;
    await expect(takeGroups(data, PORT_A, 50)).rejects.toThrow('still holds the group "usage"');
    expect(takenGroups()).toBeNull();
    expect(await free(`engine-${PORT_A}`)).toBe(true);
    other.release();
    // The lock lasts as long as the process that takes it: one of its own, so that the folder can be deleted.
    const hold = async (port: number): Promise<() => Promise<void>> => {
      const holder = Bun.spawn([process.execPath, "-e", `const o = await import(${JSON.stringify(join(import.meta.dir, "engine_owners.ts"))});
o.takeOwners(${JSON.stringify(without("skills"))}, o.readOwnerTable(${JSON.stringify(REPO)}));
await o.takeGroups(${JSON.stringify(data)}, ${port}, 1000);
console.log("held", o.takenGroups().length);
setInterval(() => {}, 1000);`], { stdout: "pipe", stderr: "inherit" });
      const end = async (): Promise<void> => { holder.kill("SIGKILL"); await holder.exited; };
      cleanup.push(end);
      expect(new TextDecoder().decode((await holder.stdout.getReader().read()).value)).toContain(`held ${ALL.length - 1}`);
      return end;
    };
    const skills = (await groupLock(data, "skills", 0))!; // not one of theirs
    const endA = await hold(PORT_A), endB = await hold(PORT_B);
    skills.release();
    expect(await Promise.all([`engine-${PORT_A}`, `engine-${PORT_B}`, "usage"].map(free))).toEqual([false, false, true]);
    await expect(takeGroups(data, PORT_A, 0)).rejects.toThrow(`on port ${PORT_A} still runs`);
    await expect(noGroupHeld(data, 0, table)).rejects.toThrow("another LUCID runs on");
    if (process.platform !== "win32") {
      // The holder looks after the rights of the file.
      const file = join(data, "locks", `engine-${PORT_A}.lock`);
      chmodSync(file, 0o600);
      await until("the rights to be gone", () => (statSync(file).mode & 0o777) === 0);
      expect(await free(`engine-${PORT_A}`)).toBe(false);
    }
    await endA();
    await expect(noGroupHeld(data, 0, table)).rejects.toThrow("another LUCID runs on");
    await endB();
    (await noGroupHeld(data, 1_000, table))!.release(); // held, the folder could not be deleted on Windows
  }, 30_000);

  test("an engine that shares nothing holds its own lock and nothing else", async () => {
    const data = folder();
    const own = await noGroupHeld(data, 0, table);
    expect(await groupLock(data, "alone-0", 0)).toBeNull();
    // A second one takes the next slot; a freed slot is used again, so the files stay few.
    const next = await noGroupHeld(data, 0, table);
    expect(readdirSync(join(data, "locks")).sort()).toEqual(["alone-0.lock", "alone-1.lock"]);
    next!.release();
    (await noGroupHeld(data, 0, table))!.release();
    expect(readdirSync(join(data, "locks")).sort()).toEqual(["alone-0.lock", "alone-1.lock"]);
    own!.release();
  });

  test("only the lock of a group or of a program in front of an engine stops it, whatever else lies there", async () => {
    const data = folder(), locks = join(data, "locks");
    writeFileSync(locks, ""); // a file in place of the folder: nobody can lock there, so nobody takes a group
    expect(await noGroupHeld(data, 0, table)).toBeNull();
    rmSync(locks);
    mkdirSync(join(locks, "usage.lock"), { recursive: true });
    mkdirSync(join(locks, "x.lock"));
    writeFileSync(join(locks, "skills.lock"), "what a sync program made of it ".repeat(50));
    writeFileSync(join(locks, "skills (copy).lock"), "x");
    const others = [await groupLock(data, "whisper-9111", 0), await groupLock(data, "lane-holders", 0)];
    expect(others).not.toContain(null);
    (await noGroupHeld(data, 0, table))!.release();
    // Something that is no lock of a group stops an engine behind the program in front as little.
    const taken = Bun.spawnSync([process.execPath, "-e", `const o = await import(${JSON.stringify(join(import.meta.dir, "engine_owners.ts"))});
o.takeOwners(${JSON.stringify(without())}, o.readOwnerTable(${JSON.stringify(REPO)}));
await o.takeGroups(${JSON.stringify(data)}, 5321, 0);`]);
    expect([taken.exitCode, taken.stderr.toString()]).toEqual([0, ""]);
    for (const name of ["front-door-5319", "engine-5319"]) {
      const lock = (await groupLock(data, name, 0))!;
      await expect(noGroupHeld(data, 0, table)).rejects.toThrow(/another LUCID runs on .* Quit every LUCID/);
      lock.release();
    }
    for (const lock of others) lock!.release();
  });
});

/** Path to content, for every file under the folders. */
function snapshot(...dirs: string[]): Map<string, string> {
  const out = new Map<string, string>();
  for (const dir of dirs) if (existsSync(dir)) for (const f of readdirSync(dir, { recursive: true, encoding: "utf8" })) {
    const p = join(dir, f);
    if (/[\\/]\.omp[\\/]natives[\\/]/.test(p)) continue; // on Windows omp's packages unpack their libraries there
    try { if (statSync(p).isFile()) out.set(p.replaceAll("\\", "/"), createHash("sha256").update(readFileSync(p)).digest("hex")); } catch { /* gone or in use */ }
  }
  return out;
}
/** Not the whole home: programs such as uv keep caches there. */
const places = (h: Home): string[] => [h.data, join(h.home, ".omp"), h.ws, join(h.root, "project")];
const changed = (a: Map<string, string>, b: Map<string, string>): string[] => [...new Set([...a.keys(), ...b.keys()])].filter((k) => a.get(k) !== b.get(k)).sort();
/** What an engine may write whatever it owns. */
const ALWAYS = /\/(lucid-(events\.ndjson|audit\.jsonl|blocks\.jsonl)|incidents\/[^/]+|locks\/[a-z-]+\.lock)$/;

interface Home { root: string; data: string; home: string; ws: string; env: Record<string, string> }
function newHome(settings: Record<string, unknown> = {}): Home {
  const root = folder();
  const [data, home, ws] = ["data", "home", "ws"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string];
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$|NODE_ENV$)/i.test(k)) env[k] = v;
  const file = join(data, "gui.json");
  writeFileSync(file, JSON.stringify({ workspace: ws, ...settings }));
  const bin = join(root, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 }); // the fake agent needs this checkout and bun
  const record = `require("node:fs").writeFileSync(${JSON.stringify(join(root, "child-"))} + process.pid + ".json", JSON.stringify({ argv: process.argv.slice(1), env: process.env }));`;
  Object.assign(env, isolatedHome(home), {
    LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: file, LUCID_OMP_BIN: buildFakeOmp(join(root, "shim"), REPO, record), LUCID_JOB_OS_TASKS: "0",
    LUCID_BUILD_FLAVOR: "creator", LUCID_MAIN_PID: String(process.pid),
  });
  const path = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  env[path] = [bin, dirname(process.execPath), env[path]].join(delimiter);
  return { root, data, home, ws, env };
}

/** Run a writer of every group's files in `h`, with `lost` given to the Rust engine. */
function writers(h: Home, lost: string[], more: Record<string, string> = {}): Record<string, string> {
  const p = Bun.spawnSync([process.execPath, join(import.meta.dir, "scripts", "engine_owner_writers.ts"), ...lost], { env: { ...h.env, TEST_WORKSPACE: h.ws, TEST_INCIDENT: "none", TEST_ASSET: "none", ...more } });
  if (p.exitCode !== 0) throw new Error(p.stderr.toString());
  return JSON.parse(p.stdout.toString().trim().split("\n").at(-1)!) as Record<string, string>;
}
const at = (p: string, text: string): void => { mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, text); };
/** Something for every writer to change. */
function seed(h: Home): void {
  const omp = join(h.home, ".omp");
  at(join(omp, "lucid-briefs", "seed-evals.md"), "# seed");
  at(join(omp, "lucid-briefs", "archived", "old-evals.md"), "# old");
  at(join(omp, "lucid-briefs", "archived", "gone-evals.md"), "# gone");
  at(join(h.ws, ".omp", "commands", "seeded.json"), "{}");
  at(join(omp, "agent", "sessions", "p", "s.jsonl"), `${JSON.stringify({ type: "message", message: { role: "assistant", model: "m", usage: { input: 1, output: 1 } } })}\n`);
  at(join(omp, "lucid-cui.kg.enc"), "not opened here");
  at(join(h.ws, ".omp", "skills", "seeded-skill", "SKILL.md"), "---\nname: seeded-skill\ndescription: d\n---\ntext");
  at(join(h.ws, ".env"), "SEEDED_NAME=seeded-value\n");
  // A value that LUCID wrote into a project's .env, which the owner of the settings takes out again.
  const env = join(h.root, "project", ".env");
  at(env, "WRITTEN=by-lucid\n");
  const salt = Buffer.alloc(16, 7);
  const digest = `${salt.toString("hex")}:${createHmac("sha256", salt).update("WRITTEN=by-lucid").digest("hex")}`;
  at(join(h.data, "vault-env-materialized.json"), JSON.stringify([{ path: env, names: ["WRITTEN"], until: 1, digests: [digest] }]));
}

test("a writer of a group that went away changes nothing, also where its caller hides the error", () => {
  const h = newHome({ personalizationEnabled: true });
  seed(h);
  const control = newHome({ personalizationEnabled: true });
  seed(control);

  // First with everything owned, which leaves more to change.
  const first = writers(h, []);
  const asset = (JSON.parse(first["knowledge: asset"]!) as { asset: { id: string } }).asset.id;
  const incident = readdirSync(join(h.data, "incidents")).find((f) => f.endsWith(".json"))!.replace(".json", "");
  rmSync(join(h.home, ".omp", "lucid-personal.kg.protectors.json")); // so that opening the store would write it again
  const more = { TEST_ASSET: asset, TEST_INCIDENT: incident };
  // As many as are kept: one more, and the owner deletes the oldest.
  for (let i = 0; i < INCIDENT_KEEP; i++) recordIncident({ kind: "unclean-shutdown", outcome: "recovered", product: "LUCID", version: "0", platform: "test", arch: "test", summary: "test", events: [] }, join(h.data, "incidents"), Date.now() + 1_000 * i);
  const kept = readdirSync(join(h.data, "incidents"));
  expect(kept.length).toBe(2 * INCIDENT_KEEP);
  at(join(h.data, "vault-env-materialized.json"), readFileSync(join(control.data, "vault-env-materialized.json"), "utf8").replaceAll(JSON.stringify(control.root).slice(1, -1), JSON.stringify(h.root).slice(1, -1)));
  at(join(h.root, "project", ".env"), "WRITTEN=by-lucid\n");

  const before = snapshot(...places(h));
  const lost = writers(h, GIVEABLE, more);
  const after = snapshot(...places(h));
  expect(changed(before, after).filter((f) => !ALWAYS.test(f))).toEqual([]);
  expect(readdirSync(join(h.data, "incidents"))).toEqual(expect.arrayContaining(kept));
  expect(after.get(join(h.data, "incidents", `${incident}.json`).replaceAll("\\", "/"))).toBe(before.get(join(h.data, "incidents", `${incident}.json`).replaceAll("\\", "/"))!);
  expect(readdirSync(join(h.data, "incidents")).length).toBe(kept.length + 2); // the new one is there
  for (const f of ["lucid-events.ndjson", "lucid-audit.jsonl", "lucid-blocks.jsonl"]) expect(changed(before, after).some((c) => c.endsWith(`/${f}`))).toBe(true);
  // All others say whose the group is. These had nothing to do, or keep their word never to fail.
  const quiet = ["skills: switched off", "skills: remove", "skills: scan", "usage: ledger", "usage: activity", "reports: brief", "reports: archive", "reports: restore", "reports: delete",
    "knowledge: registry", "knowledge: pack log", "personal: store", "personal: second store", "settings: journal", "settings: all env blanked", "always: block", "always: event", "always: incident"];
  expect(Object.keys(lost).filter((k) => !lost[k]!.includes("does not own"))).toEqual(quiet);

  // On files that nothing has touched yet, where the first of each would be made.
  const fresh = newHome({ personalizationEnabled: true });
  seed(fresh);
  const untouched = snapshot(...places(fresh));
  writers(fresh, GIVEABLE);
  expect(changed(untouched, snapshot(...places(fresh))).filter((f) => !ALWAYS.test(f))).toEqual([]);

  // The same calls on the same files while this engine owns them: every group has something to show.
  const start = snapshot(...places(control));
  writers(control, []);
  const names = changed(start, snapshot(...places(control))).join("\n");
  for (const f of ["skills/installed/SKILL.md", "skills/seeded-skill/SKILL.md", "ws/.env", "project/.env", "trainer-active.json", "mine.json", "seeded.json", "lucid-skill-enabled.json", "lucid-skill-scans.jsonl", "artifact.json", "lucid-usage-ledger.json", "lucid-code-activity.json", "b1-executive.md", "seed-evals.md", "archived/old-evals.md", "archived/gone-evals.md",
    "kg_registry.json", "kb_graph.duckdb", "kb_graph_vec.duckdb", "assets.json", "kgw/imports/", "lucid-kbpack.jsonl", "lucid-personal.kg.enc", "lucid-personal-2.kg.enc", "p.protectors.json", "lucid-cui.kg.enc", "trainer.duckdb",
    "lucid-chatbg.json", "lucid-agents.json", ".gitignore", "vault-env-materialized.json"]) expect(names).toContain(f);
}, 120_000);

const token = (): string => randomBytes(32).toString("hex");
const PORT = 45_319; // only a name here: nobody listens on it, every request goes to the socket file
interface Engine { proc: Bun.Subprocess<Blob | "ignore", "pipe", "pipe">; socket: string; ui: string; internal: string; out: () => string; err: () => string }
let sockets = 0;
function spawnEngine(h: Home, line: EngineHandoff): Engine {
  const proc = Bun.spawn([process.execPath, "--preload", join(import.meta.dir, "scripts", "settings_no_key_store.ts"), join(import.meta.dir, "dev.ts")], {
    cwd: REPO, env: { ...h.env, PORT: "0", [HANDOFF_ENV]: "stdin" }, stdin: new Blob([handoffLine(line)]), stdout: "pipe", stderr: "pipe",
  });
  cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
  const text = { out: "", err: "" };
  const drain = async (s: ReadableStream<Uint8Array>, k: "out" | "err"): Promise<void> => { const d = new TextDecoder(); for await (const c of s) text[k] += d.decode(c, { stream: true }); };
  void drain(proc.stdout, "out");
  void drain(proc.stderr, "err");
  return { proc, socket: line.engineSocket ?? "", ui: line.mainToken, internal: line.internalToken ?? "", out: () => text.out, err: () => text.err };
}
const startLine = (h: Home, more: Partial<EngineHandoff> = {}): EngineHandoff => ({ mainToken: token(), publicPort: PORT, engineSocket: join(h.root, `${++sockets}.sock`), internalToken: token(), ...more });
async function boot(h: Home, more: Partial<EngineHandoff> = {}): Promise<Engine> {
  const e = spawnEngine(h, startLine(h, more));
  await until("the engine", () => { if (e.proc.exitCode !== null) throw new Error(`the engine exited: ${e.err()}`); return e.out().includes("→ http://localhost:"); });
  return e;
}
async function refuses(h: Home, more: Partial<EngineHandoff>): Promise<string> {
  const e = spawnEngine(h, startLine(h, more));
  expect(await e.proc.exited).toBe(1);
  await until("its reason", () => e.err().includes("not started"));
  return e.err();
}

interface Reply { status: number; text: string; json: any }
/** One request on the engine's socket file. */
function ask(e: Engine, method: string, path: string, headers: Record<string, string>, body?: unknown): Promise<Reply> {
  const { promise, resolve, reject } = Promise.withResolvers<Reply>();
  const payload = method === "GET" || method === "HEAD" ? "" : JSON.stringify(body ?? {});
  const lines = [`${method} ${path} HTTP/1.1`, `Host: 127.0.0.1:${PORT}`, "Connection: close", ...Object.entries(headers).map(([k, v]) => `${k}: ${v}`), ...(payload ? ["Content-Type: application/json", `Content-Length: ${Buffer.byteLength(payload)}`] : [])];
  const s = connect(e.socket, () => s.write(`${lines.join("\r\n")}\r\n\r\n${payload}`));
  let got = "";
  s.setEncoding("utf8");
  s.on("data", (d) => { got += d; });
  s.on("error", reject);
  s.on("close", () => {
    const [head = "", ...rest] = got.split("\r\n\r\n");
    let text = rest.join("\r\n\r\n");
    if (/transfer-encoding: chunked/i.test(head)) text = text.replace(/(^|\r\n)[0-9a-f]+\r\n/gi, "");
    let json: unknown = null;
    try { json = JSON.parse(text); } catch { /* not JSON */ }
    resolve({ status: Number(head.split(" ")[1]), text, json });
  });
  return promise;
}
const ui = (e: Engine, method: string, path: string, body?: unknown): Promise<Reply> => ask(e, method, path, { "x-lucid-token": e.ui }, body);

describe("the real engine", () => {
  test("answers nothing for the groups it gave up, keeps their files through 1,000 requests and starts none of their timers", async () => {
    const mailbox = (h: Home): void => { const dir = join(h.home, ".omp", "creator_endpoints"); mkdirSync(dir, { recursive: true }); writeFileSync(join(dir, "broken.json"), "x"); };
    const sttBusy = await fetch("http://127.0.0.1:9111/health", { signal: AbortSignal.timeout(1_000) }).then(() => true, () => false);
    /** Programs that note that they were started. */
    const fakes = (h: Home): void => {
      if (process.platform === "win32") return; // a script cannot stand in for them there
      const noted = (name: string): string => `#!${process.execPath}\nrequire("node:fs").writeFileSync(${JSON.stringify(join(h.root, "started-"))} + ${JSON.stringify(name)} + "-" + process.argv[2], ""); process.exit(1);\n`;
      mkdirSync(join(h.home, ".local", "bin"), { recursive: true });
      writeFileSync(join(h.home, ".local", "bin", "headroom"), noted("headroom"), { mode: 0o755 });
      // An engine that starts whisper ends whoever listens on its port: never while somebody does.
      if (sttBusy) return;
      writeFileSync(join(h.root, "whisper"), noted("whisper"), { mode: 0o755 });
      h.env.LUCID_WHISPER_BIN = join(h.root, "whisper");
      mkdirSync(join(h.home, ".omp", "whisper"), { recursive: true });
      for (const tier of ["tiny", "tiny.en", "base", "base.en", "small", "small.en"]) writeFileSync(join(h.home, ".omp", "whisper", `ggml-${tier}.bin`), "x");
    };
    const settings = { personalizationEnabled: true, headroomEnabled: true, sttProvider: "whisper" };
    const started = (h: Home): string[] => readdirSync(h.root).filter((f) => f.startsWith("started-")).sort();

    const h = newHome(settings);
    seed(h);
    writers(h, []);
    mailbox(h);
    fakes(h);
    // Another program writes the settings, and is away.
    Object.assign(h.env, { LUCID_SETTINGS_ROLE: "sender", LUCID_SETTINGS_OWNER_URL: "http://127.0.0.1:9/internal/settings/change" });
    const before = snapshot(...places(h));
    // It keeps the chat, whose turns must not write files of the others.
    const given = GIVEABLE.filter((g) => g !== "chat");
    const e = await boot(h, { owners: without(...given), settingsToken: token() });

    const requests: [string, string][] = TABLE.groups.filter((g) => given.includes(g.name)).flatMap((g) => g.routes.filter((r) => !r.includes(" /internal/")).flatMap((r): [string, string][] => {
      const [method, path] = r.split(" ") as [string, string];
      const real = path.replace(/\*+$/, "x").replaceAll("*", "x");
      return method === "ANY" ? [["GET", real], ["POST", real]] : [[method, real]];
    }));
    let asked = 0;
    const wrong: string[] = [];
    while (asked < 1_000) {
      // 25 at a time.
      const batch = Array.from({ length: 25 }, () => requests[asked++ % requests.length]!);
      for (const [i, r] of (await Promise.all(batch.map(([m, p]) => ui(e, m, p, { id: "x", name: "a-skill", path: h.ws, text: "x" })))).entries()) {
        if (r.status !== 409 || r.json?.code !== "not_owner" || r.json.owner !== "rust" || !r.json.error.includes("The Rust engine does")) wrong.push(`${batch[i]!.join(" ")}: ${r.status} ${r.text.slice(0, 100)}`);
      }
    }
    expect(wrong).toEqual([]);
    // What it still owns works, and reaches some of the files from its side.
    for (const p of ["/api/health", "/api/security", "/api/processes", "/api/repo/context", "/api/audit"]) expect(`${p} ${(await ui(e, "GET", p)).status}`).toBe(`${p} 200`);
    // Without a token the answer is the usual one.
    expect((await ask(e, "POST", "/api/skills/remove", {})).status).toBe(403);
    expect((await ui(e, "POST", "/api/chat", { text: "hello" })).text).toContain('"done"');

    const groupFiles = /lucid-(usage-ledger|code-activity|briefs|skill|personal|cui|kbpack|chatbg|agents)|\/(kg_|kb_|kgw\/|whisper|whistle|trainer|creator|skill-registry\/|gui\.json|commands\/|\.gitignore|vault-env|incidents\/)/;
    expect(changed(before, snapshot(...places(h))).filter((f) => groupFiles.test(f))).toEqual([]);

    // The same start with every group shows what did not happen above.
    const own = newHome(settings);
    mailbox(own);
    fakes(own);
    const all = await boot(own, { owners: without() });
    await until("the mailbox", () => all.out().includes("[creator] mailbox: imported nothing; rejected broken.json"));
    if (process.platform !== "win32") await until("headroom", () => started(own).some((f) => f.startsWith("started-headroom")));
    if (process.platform !== "win32" && !sttBusy) await until("whisper", () => started(own).some((f) => f.startsWith("started-whisper")));
    expect((await ui(all, "GET", "/api/skills")).status).toBe(200);
    expect(e.out()).not.toContain("[creator] mailbox");
    // Headroom is not the work of a group: this engine answers its routes for the Rust one, too.
    expect(started(h).filter((f) => !f.startsWith("started-headroom"))).toEqual([]);
  }, 240_000);

  test("answers a lent route of a group it gave up only to the Rust engine, checks the sender all the same and writes nothing of that group", async () => {
    const h = newHome({ asksageOnly: true }); // the CUI lockdown refuses a cloud speech engine
    seed(h);
    const report = join(h.ws, ".omp", "loops", "1-aaa.report.md"); // a file of the center
    at(report, "# After-Action Report");
    const e = await boot(h, { owners: without("usage", "skills", "reports", "voice") });
    const before = snapshot(...places(h));
    const mark = { [INTERNAL_HEADER]: e.internal };
    const page = { "x-lucid-token": e.ui };
    for (const headers of [page, { ...page, [INTERNAL_HEADER]: token() }, { ...page, [INTERNAL_HEADER]: e.ui }]) {
      expect((await ask(e, "GET", "/api/memory", headers)).json?.code).toBe("not_owner");
      expect((await ask(e, "POST", "/api/usage/limits/report", headers)).json?.code).toBe("not_owner");
    }
    // The mark alone says nothing about who sent it.
    expect((await ask(e, "GET", "/api/memory", mark)).status).toBe(403);
    expect((await ask(e, "POST", "/api/usage/limits/report", { ...mark, "x-lucid-token": token() })).status).toBe(403);
    expect((await ask(e, "GET", "/api/memory", { ...mark, ...page })).json).toMatchObject({ ok: true });
    expect((await ask(e, "POST", "/api/usage/limits/report", { ...mark, ...page })).json).toMatchObject({ ok: true, data: { recorded: false } });
    // Another method than GET and POST of a lent path goes with it.
    expect((await ask(e, "PUT", "/api/memory", { ...mark, ...page })).json).toMatchObject({ ok: true });
    expect((await ask(e, "PUT", "/api/memory", page)).json?.code).toBe("not_owner");
    // Nothing else of these groups, not even the other of GET and POST on the same path.
    for (const [m, p] of [["POST", "/api/memory"], ["GET", "/api/usage"], ["GET", "/api/usage/limits"], ["POST", "/api/skills/remove"], ["PUT", "/api/usage"]] as const) expect(`${m} ${p} ${(await ask(e, m, p, { ...mark, ...page })).json?.code}`).toBe(`${m} ${p} not_owner`);
    expect((await ui(e, "GET", "/api/ratelimits")).status).toBe(200); // it reads and writes a setting
    // The lent requests of the reports and the voice are answered, and leave the files of both groups alone.
    for (const [m, p, body] of [["GET", "/api/compliance/report"], ["POST", "/api/report/archive", { kind: "brief", rel: "seed-evals.md" }], ["POST", "/api/report/restore", { kind: "brief", rel: "old-evals.md" }],
      ["POST", "/api/report/delete", { kind: "brief", rel: "gone-evals.md" }], ["GET", "/api/voices"], ["POST", "/api/tts/speak", { text: "" }], ["POST", "/api/transcribe", {}]] as const) {
      expect(`${p} ${(await ask(e, m, p, page, body)).json?.code}`).toBe(`${p} not_owner`);
      expect(`${p} ${(await ask(e, m, p, { ...mark, ...page }, body)).status}`).toBe(`${p} 200`);
    }
    // The center stays here, so a lent request still does what writes its files.
    const archived = await ask(e, "POST", "/api/report/archive", { ...mark, ...page }, { kind: "aar", rel: ".omp/loops/1-aaa.report.md" });
    expect(archived.json).toMatchObject({ ok: true, data: { archived: true } });
    expect([existsSync(report), existsSync(join(h.ws, ".omp", "loops", "archived", "1-aaa.report.md"))]).toEqual([false, true]);
    const spoken = await ask(e, "POST", "/api/tts/speak", { ...mark, ...page }, { text: "read this" });
    expect(spoken.json).toMatchObject({ ok: true, data: { audioB64: null, blocked: true } });
    expect(readFileSync(join(h.home, ".omp", "lucid-audit.jsonl"), "utf8")).toContain("voice-lockdown-tts");

    expect(changed(before, snapshot(...places(h))).filter((f) => /lucid-(usage-ledger|code-activity|skill|briefs|eval-metrics)|skills\/|report-copies|whisper|whistle/.test(f))).toEqual([]);
  }, 120_000);

  test("does not start with a part it cannot take", async () => {
    const h = newHome();
    expect(await refuses(h, { owners: { ...without(), games: "typescript" } })).toContain('"games"');
    expect(await refuses(h, { owners: { bundled: "typescript" } })).toContain("to no engine");
    expect(await refuses(h, { owners: without("center") })).toContain('"center"');
    expect(await refuses(h, { owners: without("settings") })).toContain("LUCID_SETTINGS_ROLE"); // nobody said who writes them
    const other = (await groupLock(h.data, "usage", 0))!;
    expect(await refuses(h, { owners: without() })).toContain('still holds the group "usage"');
    other.release();
    expect(existsSync(discoveryPath(discoveryDir(h.env, h.home), PORT))).toBe(false);
  }, 120_000);

  test("a second one on the same data folder and port does not start while the first runs, and does right after it is killed", async () => {
    const h = newHome();
    const first = await boot(h, { owners: without("skills") });
    expect(await refuses(h, { owners: without("skills") })).toContain(`on port ${PORT} still runs`);
    first.proc.kill("SIGKILL");
    await first.proc.exited;
    await boot(h, { owners: without("skills") });
  }, 180_000);

  test("without owners in the line it does not start while another engine holds a group of its folder", async () => {
    const h = newHome();
    const other = (await groupLock(h.data, "skills", 0))!;
    const before = snapshot(...places(h));
    expect(await refuses(h, { internalToken: undefined })).toContain('holds the group "skills"');
    // Only the file of its own lock, which it held while it looked.
    expect(changed(before, snapshot(...places(h))).filter((f) => !/\/locks\/alone-\d+\.lock$/.test(f))).toEqual([]);
    other.release();
    // The lock of the program in front is enough.
    const door = (await groupLock(h.data, "front-door-5319", 0))!;
    expect(await refuses(h, { internalToken: undefined })).toContain("another LUCID runs on");
    door.release();
    await boot(h, { internalToken: undefined });
    expect(readdirSync(join(h.data, "locks")).sort()).toContain("alone-0.lock");
    expect(await groupLock(h.data, "alone-0", 0)).toBeNull();
  }, 120_000);

  test("a render ends with its engine, however that ends, and the next engine closes its job", async () => {
    const h = newHome();
    const film = join(h.ws, "film");
    at(join(film, "index.html"), "<p>x</p>");
    const tool = join(h.root, "renderer.ts");
    // The program that writes the file is one that the renderer has started.
    writeFileSync(tool, `const [mode, ...rest] = process.argv.slice(2);
if (mode === "lint") process.exit(0);
const out = rest[rest.indexOf("--output") + 1];
if (mode === "write") { const fs = require("node:fs"); setInterval(() => fs.appendFileSync(rest[0], "frame\\n"), 20); }
else await Bun.spawn([process.execPath, import.meta.path, "write", out], { stdout: "inherit", stderr: "inherit" }).exited;
`);
    const line = { owners: without("skills") };
    let e = await boot(h, line);
    expect((await ui(e, "POST", "/api/creator/endpoint", { endpoint: { id: "hf", providerId: "hyperframes", label: "hf", command: process.execPath, args: [tool], zone: "local" } })).json).toMatchObject({ ok: true });
    for (const how of ["SIGKILL", "SIGTERM"] as const) {
      const started = (await ui(e, "POST", "/api/creator/hyperframes/render", { endpointId: "hf", projectDir: film, quality: "draft" })).json;
      expect(started).toMatchObject({ ok: true });
      const renders = join(h.data, "creator", "hyperframes");
      const size = (): number => existsSync(renders) ? Math.max(0, ...readdirSync(renders, { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".mp4")).map((f) => statSync(join(renders, f)).size)) : 0;
      await until("the first frames", () => size() > 0);
      expect((await ask(e, "POST", BUSY, { [INTERNAL_HEADER]: e.internal })).json).toEqual({ ok: true, data: { busy: "a render is running" } });
      e.proc.kill(how);
      await e.proc.exited;
      await Bun.sleep(500);
      const left = size();
      await Bun.sleep(500);
      expect(size()).toBe(left);
      e = await boot(h, line);
      const jobs = (await ui(e, "GET", "/api/creator/jobs")).json.data.jobs as { id: string; state: string }[];
      expect(jobs.find((j) => j.id === started.data.jobId)).toMatchObject({ state: "failed", error: expect.stringContaining("engine ended") });
      expect((await ask(e, "POST", BUSY, { [INTERNAL_HEADER]: e.internal })).json).toEqual({ ok: true, data: { busy: null } });
      rmSync(renders, { recursive: true });
    }
  }, 180_000);

  test("it names its groups to the program in front and to nobody else", async () => {
    const h = newHome();
    const engineSecret = token(), challenge = randomBytes(32).toString("hex");
    const e = await boot(h, { owners: without("skills"), engineSecret });
    const proven = (await ask(e, "GET", "/api/health", { [CHALLENGE_HEADER]: challenge })).json;
    expect(proven.proof).toBe(engineProof(engineSecret, challenge));
    expect(proven.owns.sort()).toEqual(ALL.filter((g) => g !== "skills").sort());
    expect((await ask(e, "GET", "/api/health", {})).json).not.toHaveProperty("owns");
  }, 120_000);

  test("without owners in the line every group answers and only its own lock is taken", async () => {
    const h = newHome();
    const e = await boot(h, { internalToken: undefined });
    expect((await ui(e, "GET", "/api/skills")).status).toBe(200);
    expect((await ui(e, "GET", "/api/report/repos")).status).toBe(200);
    // Its own, and the controller's two, which are no groups.
    expect(readdirSync(join(h.data, "locks")).sort()).toEqual(["alone-0.lock", "controller-lanes.lock", "controller-pairings.json.lock"]);
    for (const p of [AGENT_RESTART, BUSY, CREDENTIALS_RELOAD, BLOCK_RECORD, CURRENT_SESSION, REPO_CLONE, SECURITY_EVENT, COMMAND_EVENT, HISTORY_LIVE, HISTORY_STEPS, SKILLS_DISCOVER, AGENT_PREPARE, CHAT_PREAMBLE, CHAT_ASK, CHAT_ENDED, CHAT_WROTE, CHAT_LIMIT, CHAT_EVENTS, CHAT_ANSWER, CHAT_HANDOFF, CHAT_HELD, CHAT_NEEDED, CHAT_NOTE, CHAT_FOLDERS, CHAT_FOLDER_GRANTED, CHAT_SYNC, WORKSPACE_CHANGED, MODEL_COMPLETE, SIDE_VIEW, RELAY_HOST, SHARE_STATE, SHARE_TAPS, SHARE_CONTEXT, SHARE_LANE, SHARE_ACT, SHARE_TRANSCRIBE, SHARE_AUDIT]) expect((await ask(e, "POST", p, { [INTERNAL_HEADER]: "undefined" })).status).toBe(404);
  }, 120_000);
});

describe("internal calls", () => {
  test("an engine without the chat says of it what the other one says, and has that start it again", async () => {
    const h = newHome();
    const e = await boot(h, { owners: without("chat") });
    const call = (path: string, body?: unknown): Promise<Reply> => ask(e, "POST", path, { [INTERNAL_HEADER]: e.internal }, body);
    const state = { sessionId: "rust-1", startedAt: 5, task: "fix it", model: "p/m", fullAuto: false, guestGoal: null };
    for (const bad of [{ state }, { state: {}, done: [] }, { state, done: [{ n: 1 }] }]) expect((await call(CHAT_SYNC, bad)).status).toBe(400);
    const open = call(CHAT_SYNC, { state, done: [] });
    await Bun.sleep(100);
    expect((await call(CURRENT_SESSION)).json.data).toEqual({ sessionId: "rust-1", stored: false, ui: "agent", notes: [] });
    expect((await call(HISTORY_LIVE)).json.data).toMatchObject({ sessionId: "rust-1", busy: true });
    expect((await call(BUSY)).json.data).toEqual({ busy: "a turn is running" });
    expect((await ui(e, "GET", "/api/processes")).json.data.processes).toContainEqual(expect.objectContaining({ id: "master-turn", startedAt: 5, detail: "p/m" }));
    expect((await call(AGENT_RESTART)).json).toEqual({ ok: true, data: null });
    const wanted = (await open).json.data;
    expect(wanted).toEqual({ from: expect.any(String), wants: [{ n: 1, kind: "restart" }] });
    expect((await call(AGENT_RESTART, { keep: true })).json).toEqual({ ok: true, data: null }); // the account in use changed
    expect((await call(CHAT_SYNC, { state, done: [{ n: 1, ok: true }] })).json.data.wants).toEqual([{ n: 2, kind: "keep" }]);
    // A file that turn edits is free for the others once it is over, also while the next one runs.
    const lane = (await ui(e, "POST", "/api/fleet/spawn", { cwd: h.ws, name: "beside" })).json.data.lane.id as string;
    const edits = async (target: string): Promise<boolean> => (await ui(e, "GET", `/api/checkout/write?target=${target}&cwd=${encodeURIComponent(h.ws)}&path=a.txt`)).json.data.block;
    expect([await edits("master"), await edits(lane)]).toEqual([false, true]);
    void call(CHAT_SYNC, { state: { ...state, startedAt: 9 }, done: [{ n: 2, ok: true }] }).catch(() => {});
    await Bun.sleep(100);
    expect(await edits(lane)).toBe(false);
    void call(CHAT_SYNC, { state: { ...state, sessionId: null, startedAt: null }, done: [] }).catch(() => {});
    await Bun.sleep(100);
    expect((await call(CURRENT_SESSION)).json.data).toMatchObject({ sessionId: null });
  }, 120_000);

  test("the share of the Rust engine gets its taps, lanes and context here, and has this engine act and audit", async () => {
    const h = newHome({ username: "Hana" });
    // Under a Rust engine that hosts the share: it is not this engine's group.
    const e = await boot(h, { owners: without("share-host", "chat") });
    const call = (path: string, body?: unknown): Promise<Reply> => ask(e, "POST", path, { [INTERNAL_HEADER]: e.internal }, body);
    const ok = async (path: string, body?: unknown): Promise<any> => { const r = await call(path, body); expect(`${path} ${r.status} ${r.json?.ok}`).toBe(`${path} 200 true`); return r.json.data; };
    const refused = async (path: string, bodies: unknown[]): Promise<void> => { for (const body of bodies) expect(`${path} ${JSON.stringify(body).slice(0, 80)} ${(await call(path, body)).status}`).toBe(`${path} ${JSON.stringify(body).slice(0, 80)} 400`); };
    const state = { active: true, allowEdit: true, view: 1, edit: 1, promptWaiting: false };

    await refused(SHARE_STATE, [{}, { ...state, view: "1" }, { ...state, promptWaiting: undefined }]);
    expect(await ok(SHARE_STATE, state)).toBeNull();
    expect(await ok(CHAT_NEEDED)).toEqual({ why: "a guest may drive" });
    await ok(SHARE_STATE, { ...state, allowEdit: false, promptWaiting: true });
    expect(await ok(CHAT_NEEDED)).toEqual({ why: "a guest's prompt waits" });
    await ok(SHARE_STATE, state);

    // A message for the chat of the Rust engine is a turn the guests see.
    await ok(CHAT_ASK, { model: "p/m", asked: { text: "hello guests", from: "Gus" } });
    expect((await ok(SHARE_TAPS, {})).taps).toContainEqual({ kind: "turn", text: "hello guests", from: "Gus" });

    await refused(SHARE_CONTEXT, [{}, { favModels: "p/m" }, { favModels: [1] }]);
    const context = await ok(SHARE_CONTEXT, { favModels: ["p/m"] });
    expect(context.session).toEqual({ sessionId: expect.any(String), title: "LUCID session", model: expect.any(String), hostName: "Hana" });
    expect(context.posture).toEqual({ cui: expect.any(Boolean), lockdown: false });
    expect(Object.keys(context.options).sort()).toEqual(["activeModel", "activeWorkspaceId", "models", "workspaces"]);
    expect(context.workspacePaths[context.options.activeWorkspaceId]).toBeTruthy();

    await refused(SHARE_LANE, [{}, { laneId: "" }, { laneId: 1 }]);
    expect(await ok(SHARE_LANE, { laneId: "none" })).toEqual({ turns: [] });

    await refused(SHARE_ACT, [{}, { action: "interject", target: "master" }, { action: "fleet-answer", laneId: "none", askId: "a", allow: true, scope: "always", guest: "Gus" }]);
    expect(await ok(SHARE_ACT, { action: "fleet-prompt", laneId: "none", text: "go" })).toEqual({ refused: null });
    expect(await ok(SHARE_ACT, { action: "fleet-stop", laneId: "none" })).toEqual({ refused: null });
    expect(await ok(SHARE_ACT, { action: "fleet-answer", laneId: "none", askId: "a", allow: false, guest: "Gus" })).toEqual({ refused: null });
    // The chat is the Rust engine's, so a note for it is handed back there.
    expect(await ok(SHARE_ACT, { action: "interject", target: "master", text: "look here" })).toEqual({ refused: null });
    const synced = await ok(CHAT_SYNC, { state: { sessionId: "rust-1", startedAt: null, task: "", model: "p/m", fullAuto: false, guestGoal: null }, done: [] });
    expect(synced.wants).toContainEqual(expect.objectContaining({ kind: "note", text: "look here", guest: true }));

    await refused(SHARE_TRANSCRIBE, [{}, { data: "", mime: "audio/webm" }, { data: "AAAA", mime: "text/plain" }, { data: "not base64!", mime: "audio/webm" }]);
    // No speech server is there.
    expect(await ok(SHARE_TRANSCRIBE, { data: Buffer.alloc(100_000).toString("base64"), mime: "audio/webm" })).toEqual({ text: "" });

    const audit = (): string => readFileSync(join(h.home, ".omp", "lucid-events.ndjson"), "utf8");
    await refused(SHARE_AUDIT, [{}, { action: 1, meta: {} }, { action: "guest_joined" }, { action: "guest_joined", meta: [] }, { action: "guest_joined", meta: null }]);
    expect(await ok(SHARE_AUDIT, { action: "other", meta: {} })).toEqual({ recorded: false });
    expect(await ok(SHARE_AUDIT, { action: "share_stopped", meta: { transport: "relay", access: "edit", roomId: "room-7", reason: "relay_not_approved", key: "never written" } })).toEqual({ recorded: true });
    expect(audit()).toContain('"collab_share_stopped"');
    expect(audit()).toContain('"relay_not_approved"');
    expect(audit()).not.toContain("never written");

    // The share is over: nothing waits and nothing is needed.
    await ok(CHAT_ASK, { model: "p/m", asked: { text: "unsent" } });
    await ok(SHARE_STATE, { ...state, active: false });
    expect(await ok(CHAT_NEEDED)).toEqual({ why: null });
    await ok(SHARE_STATE, state);
    await ok(CHAT_ASK, { model: "p/m", asked: { text: "sent" } });
    const after = JSON.stringify(await ok(SHARE_TAPS, {}));
    expect(after).toContain('"sent"');
    expect(after).not.toContain('"unsent"');
  }, 120_000);

  test("each one needs its own token, does its work and takes no other method", async () => {
    const h = newHome({ asksageBaseUrl: "http://127.0.0.1:9/one", asksagePersona: "7" });
    // A repository to clone, under an address that git finds on this disk.
    const origin = join(h.root, "origin", "repo.git");
    const git = (...a: string[]): void => { const p = Bun.spawnSync(["git", ...a], { env: h.env }); if (p.exitCode !== 0) throw new Error(p.stderr.toString()); };
    git("init", "-q", "--bare", origin);
    Object.assign(h.env, { GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: `url.${join(h.root, "origin").replaceAll("\\", "/")}/.insteadOf`, GIT_CONFIG_VALUE_0: "https://git.invalid/" });
    // A skill of the project, and a workspace whose skill settings cannot be read.
    const skill = join(h.ws, ".omp", "skills", "mine", "SKILL.md");
    at(skill, "---\nname: mine\ndescription: a skill of this project\n---\nDo it.\n");
    at(join(h.ws, ".omp", "skills", "quiet", "SKILL.md"), "---\nname: quiet\ndescription: a hidden one\nhide: true\n---\nHush.\n");
    const broken = join(h.root, "broken");
    at(join(broken, ".omp", "settings.json"), JSON.stringify({ skills: { customDirectories: [1] } }));
    const e = await boot(h, { owners: without("reports", "skills") });
    const call = (path: string, body?: unknown, key = e.internal): Promise<Reply> => ask(e, "POST", path, { [INTERNAL_HEADER]: key }, body);
    /** A line of the audit or of the telemetry, as far as it is picked by. */
    interface Line { event?: string; event_id?: string; ts?: string; run_id?: string; finding_info?: { types: string[] } }
    const jsonl = (file: string): Line[] => existsSync(join(h.home, ".omp", file)) ? readFileSync(join(h.home, ".omp", file), "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l) as Line) : [];
    const audited = (): Line[] => jsonl("lucid-audit.jsonl").filter((l) => l.finding_info?.types[0]?.startsWith("report_"));
    const commandEvents = (): Line[] => jsonl("lucid-events.ndjson").filter((l) => l.event?.startsWith("command_"));
    const reachout = { type: "report_fetch", tool: "git", reason: "report: git fetch host.invalid (ok)" };
    const created = { event: "command_created", name: "fix", mode: "send" };
    const agents = (): { env: Record<string, string> }[] => readdirSync(h.root).filter((f) => f.startsWith("child-")).map((f) => JSON.parse(readFileSync(join(h.root, f), "utf8")) as { env: Record<string, string> }).filter((c) => c.env.LUCID_INTERJECT_TARGET);
    const chat = async (): Promise<void> => { expect((await ui(e, "POST", "/api/chat", { text: "hello" })).text).toContain('"done"'); };

    expect((await call(CURRENT_SESSION)).json).toEqual({ ok: true, data: { sessionId: null, stored: false, ui: "agent", notes: [] } });
    expect((await call(BUSY)).json).toEqual({ ok: true, data: { busy: null } });
    await chat();
    const session = (await call(CURRENT_SESSION)).json.data.sessionId as string;
    expect(session).toBeTruthy();
    expect((await call(SIDE_VIEW, { view: "session", arg: "" })).json).toEqual({ ok: true, data: { view: session } });
    for (const bad of [{ view: "vault", arg: "" }, { view: "tail", arg: 1 }]) expect((await call(SIDE_VIEW, bad)).status).toBe(400);
    const agentToken = new URL(agents()[0]!.env.LUCID_INTERJECT_URL!).searchParams.get("t")!;
    expect(agentToken).toBeTruthy();

    // Nobody else opens them: nothing below counts as a call.
    const block = { tool: "skill_import", severity: "high", findings: "1", reason: "from the other engine" };
    for (const [path, body] of [[AGENT_RESTART], [CREDENTIALS_RELOAD], [BUSY], [BLOCK_RECORD, block], [CURRENT_SESSION], [REPO_CLONE, { url: "https://git.invalid/repo.git" }], [SECURITY_EVENT, reachout], [COMMAND_EVENT, created], [WORKSPACE_CHANGED], [MODEL_COMPLETE, { system: "s", user: "u" }], [SIDE_VIEW, { view: "session", arg: "" }], [HISTORY_LIVE], [HISTORY_STEPS, { sessionId: "none", userTotal: 0 }], [SKILLS_DISCOVER, { workspace: h.ws }], [RELAY_HOST, { omp: false }], [AGENT_PREPARE, { workspace: h.ws }], [CHAT_PREAMBLE, { session: "s", creator: false }], [CHAT_ENDED, { session: "s", asked: "a", answer: "b", model: "m" }], [CHAT_LIMIT, { error: "x" }], [CHAT_EVENTS, { session: "s" }], [CHAT_ANSWER, { id: "i", allow: false, reason: "" }], [CHAT_HANDOFF, { title: "t", args: {} }], [CHAT_HELD, { sessionId: "none" }], [CHAT_NEEDED], [CHAT_NOTE, { text: "t", guest: false }], [CHAT_FOLDERS, { rx: [], rw: [] }], [CHAT_FOLDER_GRANTED, { path: "C:\\none", mode: "rx", reason: "" }], [CHAT_SYNC, { state: { sessionId: null, startedAt: null, task: "", model: "" }, done: [] }], [SHARE_STATE, { active: true, allowEdit: true, view: 0, edit: 0, promptWaiting: true }], [SHARE_TAPS, {}], [SHARE_CONTEXT, { favModels: [] }], [SHARE_LANE, { laneId: "none" }], [SHARE_ACT, { action: "fleet-stop", laneId: "none" }], [SHARE_TRANSCRIBE, { data: "AAAA", mime: "audio/webm" }], [SHARE_AUDIT, { action: "share_started", meta: {} }]] as [string, unknown?][]) {
      const tries: Record<string, string>[] = [{}, { [INTERNAL_HEADER]: "" }, { [INTERNAL_HEADER]: token() }, { [INTERNAL_HEADER]: e.internal.slice(1) }, { [INTERNAL_HEADER]: e.ui }, { [INTERNAL_HEADER]: agentToken }, { "x-lucid-token": e.ui }, { "x-lucid-token": agentToken }, { "x-lucid-token": e.internal }];
      for (const headers of tries) expect(`${path} ${JSON.stringify(Object.keys(headers))} ${(await ask(e, "POST", path, headers, body)).status}`).toBe(`${path} ${JSON.stringify(Object.keys(headers))} 403`);
      expect((await ask(e, "POST", `${path}?t=${e.internal}`, {}, body)).status).toBe(403);
      expect((await ask(e, "GET", path, { [INTERNAL_HEADER]: e.internal })).status).toBe(405);
      expect((await call(path, [])).status).toBe(400);
    }
    // And its token opens nothing else.
    for (const headers of [{ "x-lucid-token": e.internal }, { [INTERNAL_HEADER]: e.internal }]) expect((await ask(e, "GET", "/api/security", headers as Record<string, string>)).status).toBe(403);
    expect((await call(CURRENT_SESSION)).json.data.sessionId).toBe(session); // it was not restarted
    expect(existsSync(join(h.home, ".omp", "lucid-workspaces"))).toBe(false);
    const quarantined = async (): Promise<any[]> => (await ui(e, "GET", "/api/security")).json.data.live.quarantined;
    expect(await quarantined()).toEqual([]);

    const id = (await call(BLOCK_RECORD, block)).json.data.id as string;
    expect(await quarantined()).toEqual([expect.objectContaining({ id, ...block })]);
    expect(readFileSync(join(h.home, ".omp", "lucid-blocks.jsonl"), "utf8")).toContain(id);
    for (const bad of [{}, { ...block, tool: 1 }, { ...block, reason: "" }, { ...block, sessionId: 1 }]) expect((await call(BLOCK_RECORD, bad)).status).toBe(400);
    expect((await quarantined()).length).toBe(1);

    expect(audited()).toEqual([]);
    for (const bad of [{}, { ...reachout, type: "scanner_block" }, { ...reachout, type: undefined }, { ...reachout, tool: "" }, { ...reachout, tool: 1 }, { ...reachout, tool: "gh" }, { ...reachout, type: "report_pr_list" }, { ...reachout, tool: "x".repeat(60_000) }, { ...reachout, reason: 1 }, { ...reachout, reason: "" }, { ...reachout, reason: "x".repeat(301) }]) expect((await call(SECURITY_EVENT, bad)).status).toBe(400);
    expect(audited()).toEqual([]);
    expect((await call(SECURITY_EVENT, { ...reachout, severity: "critical", category: "scanner" })).json).toEqual({ ok: true, data: null });
    expect((await call(SECURITY_EVENT, { type: "report_pr_list", tool: "gh", reason: "x".repeat(300) })).json).toEqual({ ok: true, data: null });
    expect(audited()).toEqual([reachout, { type: "report_pr_list", tool: "gh", reason: "x".repeat(300) }].map((r) => expect.objectContaining({
      message: r.reason, severity_id: 1, disposition_id: 1, finding_info: expect.objectContaining({ types: [r.type] }),
      observables: [{ name: "tool", type: "Resource", value: r.tool }], unmapped: expect.objectContaining({ category: "egress", decision: "allow" }),
    })));

    const commit = { type: "exec_decision", tool: "git_ai.commit", decision: "block", reason: "required isolation: lane-1" };
    const decisions = (): Line[] => jsonl("lucid-audit.jsonl").filter((l) => (l as { message?: string }).message === commit.reason);
    for (const bad of [{ ...commit, tool: "bash" }, { ...commit, decision: "ask" }, { ...commit, reason: "" }]) expect((await call(SECURITY_EVENT, bad)).status).toBe(400);
    expect(decisions()).toEqual([]);
    expect((await call(SECURITY_EVENT, commit)).json).toEqual({ ok: true, data: null });
    expect(decisions()).toEqual([expect.objectContaining({ unmapped: expect.objectContaining({ category: "exec", decision: "block" }) })]);

    // A folder for good is an approval of the user's.
    const folder = { type: "sandbox_grant", tool: "sandbox_grant_dir", decision: "allow", severity: "medium", reason: "allow · read C:\\a" };
    expect((await call(SECURITY_EVENT, { ...folder, decision: "ask" })).status).toBe(400);
    expect((await call(SECURITY_EVENT, folder)).json).toEqual({ ok: true, data: null });
    expect(jsonl("lucid-audit.jsonl").filter((l) => (l as { message?: string }).message === folder.reason)).toEqual([expect.objectContaining({ unmapped: expect.objectContaining({ category: "approval", decision: "allow" }) })]);

    // The acts of one request of the Rust engine's Security panel: one record, one audit entry per act.
    const dismissed = (): Line[] => jsonl("lucid-audit.jsonl").filter((l) => l.finding_info?.types[0] === "block_dismissed");
    const act = { type: "block_dismissed", severity: "low", tool: "read_untrusted", sessionId: "session-of-a-review" };
    expect((await call(SECURITY_EVENT, { type: "reviews", acts: [act, { ...act, severity: "none" }] })).status).toBe(400);
    expect((await call(SECURITY_EVENT, { type: "reviews", acts: act })).status).toBe(400);
    expect(dismissed()).toEqual([]);
    expect((await call(SECURITY_EVENT, { type: "reviews", acts: Array.from({ length: 1000 }, () => act) })).json).toEqual({ ok: true, data: null });
    expect(dismissed().length).toBe(1000);

    const rejected = { event: "command_rejected", name: "fix", reason: "invalid" };
    for (const bad of [{}, { ...created, event: "skill_activated" }, { ...created, name: 1 }, { ...created, name: "" }, { ...created, name: "Fix" }, { ...created, name: "x".repeat(33) }, { ...created, mode: undefined }, { ...created, mode: "other" }, { event: "command_rejected", name: "fix", mode: "send" }, { ...rejected, name: "x".repeat(60_000) }, { ...rejected, reason: "" }, { ...rejected, reason: "x".repeat(301) }]) expect((await call(COMMAND_EVENT, bad)).status).toBe(400);
    expect(commandEvents()).toEqual([]);
    expect((await call(COMMAND_EVENT, { ...created, body: "never written" })).json).toEqual({ ok: true, data: null });
    expect((await call(COMMAND_EVENT, { event: "command_rejected", name: "", reason: "invalid" })).json).toEqual({ ok: true, data: null });
    expect(commandEvents().map(({ event_id: _, ts: __, run_id: ___, ...rest }) => rest)).toEqual([
      { ...created, session_id: "gui" },
      { event: "command_rejected", name: "", reason: "invalid", session_id: "gui" },
    ]);

    // What the Rust engine's browser relay group cannot know: the launcher command on this engine's bun, and its omp.
    for (const bad of [{}, { omp: "yes" }]) expect((await call(RELAY_HOST, bad)).status).toBe(400);
    expect((await call(RELAY_HOST, { omp: false })).json.data).toEqual({ hostCommand: expect.arrayContaining([expect.stringContaining("lucid_acp.ts")]), ompBin: null });
    expect((await call(RELAY_HOST, { omp: true })).json.data.ompBin).toBeString();

    for (const bad of [{}, { workspace: 1 }, { workspace: "" }, { workspace: "ws" }]) expect((await call(SKILLS_DISCOVER, bad)).status).toBe(400);
    const found = (await call(SKILLS_DISCOVER, { workspace: h.ws })).json;
    expect(found.ok).toBe(true);
    const mine = found.data.skills.find((s: { name: string }) => s.name === "mine");
    expect(mine).toEqual({ name: "mine", description: "a skill of this project", source: expect.stringContaining(":"), filePath: skill, baseDir: dirname(skill), nativeInvocation: "/skill:mine" });
    expect((await call(SKILLS_DISCOVER, { workspace: broken })).json).toEqual({ ok: true, data: { skills: [] } });
    // A new skill must take no name that is in use: hidden ones count, and no answer is not an empty one.
    expect(found.data.skills.map((s: { name: string }) => s.name)).not.toContain("quiet");
    const taken = (await call(SKILLS_DISCOVER, { workspace: h.ws, names: true })).json;
    expect(taken.data.names).toEqual(expect.arrayContaining(["mine", "quiet"]));
    expect((await call(SKILLS_DISCOVER, { workspace: broken, names: true })).status).toBe(500);

    // A main agent of the Rust engine gets the addresses this engine gives its own, and the skills of its workspace.
    for (const bad of [{}, { workspace: 1 }, { workspace: "ws" }]) expect((await call(AGENT_PREPARE, bad)).status).toBe(400);
    const prepared = (await call(AGENT_PREPARE, { workspace: h.ws })).json.data as { skills: string; env: Record<string, string>; mcpServers: unknown[] };
    expect(prepared.mcpServers).toEqual([]);
    expect(JSON.parse(readFileSync(prepared.skills, "utf8"))).toHaveProperty("skills");
    const own = agents()[0]!.env;
    const links = Object.keys(own).filter((k) => /^LUCID_\w+_URL$/.test(k) && own[k]!.includes(agentToken));
    expect(links).toContain("LUCID_CHECKOUT_WRITE_URL");
    expect(Object.fromEntries(Object.entries(prepared.env))).toEqual(Object.fromEntries([...links, "LUCID_IMG2THREEJS"].map((k) => [k, own[k]!])));
    expect(own.LUCID_SECRET_REQUEST_TOKEN).toBeDefined(); // that token is for this engine's agent alone
    expect((await call(AGENT_PREPARE, { workspace: broken })).status).toBe(500);

    // Whether an agent has a session open, and why omp may not end.
    expect((await call(CHAT_HELD, {})).status).toBe(400);
    expect((await call(CHAT_HELD, { sessionId: "none" })).json.data).toEqual({ held: null });
    expect((await call(CHAT_NEEDED)).json.data).toEqual({ why: null });
    for (const bad of [{}, { text: "t" }, { text: 5, guest: false }]) expect((await call(CHAT_NOTE, bad)).status).toBe(400);
    expect((await call(CHAT_NOTE, { text: "for later", guest: false })).json).toEqual({ ok: true, data: null });
    expect((await call(CURRENT_SESSION)).json.data.notes).toEqual([{ text: "for later", guest: false }]);
    // The folders a user gave it, which only a container of Windows is given.
    for (const bad of [{}, { rx: [], rw: [1] }, { rx: "C:\\a", rw: [] }]) expect((await call(CHAT_FOLDERS, bad)).status).toBe(400);
    if (process.platform !== "win32") expect((await call(CHAT_FOLDERS, { rx: ["C:\\a"], rw: [] })).json.data).toEqual({ rx: [], rw: [] });
    for (const bad of [{}, { path: "", mode: "rx", reason: "" }, { path: "C:\\a", mode: "all", reason: "" }, { path: "C:\\a", mode: "rw" }]) expect((await call(CHAT_FOLDER_GRANTED, bad)).status).toBe(400);

    // A call a goal's rules stopped, which its report and the audit get.
    const stopped = { type: "loop_block", why: "risk-dial", decision: "block", tool: "npm", tier: "T3", severity: "high", reason: "over the goal's dial" };
    for (const bad of [{ ...stopped, why: "x" }, { ...stopped, decision: "allow" }, { ...stopped, tier: undefined }]) expect((await call(SECURITY_EVENT, bad)).status).toBe(400);
    expect((await call(SECURITY_EVENT, stopped)).json).toEqual({ ok: true, data: null });
    // A turn of its chat: what stands before the text, and what is kept of it.
    for (const bad of [{}, { session: "", creator: true }, { session: "s" }]) expect((await call(CHAT_PREAMBLE, bad)).status).toBe(400);
    at(join(h.ws, "DESIGN.md"), "Buttons are square.");
    expect((await call(CHAT_PREAMBLE, { session: "s", creator: false })).json.data.preamble).toContain("Buttons are square.");
    // A message of its window, as /api/chat makes it.
    for (const bad of [{}, { model: "p/m" }, { model: "p/m", asked: [] }, { model: 1, asked: {} }]) expect((await call(CHAT_ASK, bad)).status).toBe(400);
    expect((await call(CHAT_ASK, { model: "p/m", asked: { text: " hi " } })).json.data).toEqual({ text: " hi ", shown: " hi ", note: "hi" });
    const watched = (await call(CHAT_ASK, { model: "p/m", asked: { text: "hi", share: { view: 2, edit: 0 } } })).json.data;
    expect(watched).toMatchObject({ text: expect.stringMatching(/^<session-share guests="2">.*<\/session-share>\n\nhi$/), shown: "hi", note: "hi" });
    expect((await call(CHAT_ASK, { model: "p/m", asked: { text: "hi", attachments: Array.from({ length: 999 }, (_, i) => `f${i}`) } })).json.data).toEqual({ refused: expect.stringContaining("999 files") });
    const ran = { startedAt: 1_700_000_000_000, tookMs: 900, firstMs: 200, ok: true, tokensIn: 7 };
    const ended = { session: "rust-1", asked: "what?", answer: "a".repeat(100_000), model: "p/m", ran };
    for (const bad of [{}, { ...ended, answer: 1 }, { ...ended, ran: { ...ran, ok: 1 } }, { ...ended, ran: { ...ran, firstMs: "1" } }, { ...ended, ran: 1 }]) expect((await call(CHAT_ENDED, bad)).status).toBe(400);
    expect((await call(CHAT_ENDED, ended)).json).toEqual({ ok: true, data: null });
    expect((await call(CHAT_ENDED, { ...ended, session: "rust-2", ran: undefined })).json).toEqual({ ok: true, data: null });
    const kept = (file: string): Record<string, unknown>[] => (jsonl(file) as Record<string, unknown>[]).filter((l) => String(l.sessionId ?? l.session_id).startsWith("rust-"));
    expect(kept("lucid-latency.jsonl")).toEqual([expect.objectContaining({ model: "p/m", ts: ran.startedAt, ttftMs: 200, totalMs: 900, ok: true, tokensIn: 7, sessionId: "rust-1" })]);
    expect(kept("lucid-turns.jsonl").length).toBe(4);
    // A file its agent wrote is the main chat's for the others on that checkout.
    for (const bad of [{}, { path: "" }, { path: 1 }]) expect((await call(CHAT_WROTE, bad)).status).toBe(400);
    const tree = join(h.root, "tree");
    git("init", "-q", tree);
    for (const file of ["mine.txt", "other.txt"]) at(join(tree, file), "x");
    expect((await call(CHAT_WROTE, { path: join(tree, "mine.txt") })).json).toEqual({ ok: true, data: null });
    expect((await ask(e, "GET", `/api/checkout/peers?t=${agentToken}&target=x&cwd=${encodeURIComponent(tree)}`, {})).json.data.unowned).toEqual(["other.txt"]);
    expect((await call(CHAT_LIMIT, {})).status).toBe(400);
    expect((await call(CHAT_LIMIT, { error: "You have hit your usage limit" })).json.data).toEqual({ limited: true });
    expect((await call(CHAT_LIMIT, { error: "no route to host" })).json.data).toEqual({ limited: false });
    // What the agent's tools tell this engine goes to the turn there, in its order, and to nobody when none runs.
    for (const bad of [{}, { session: "", got: 0 }, { session: "rust-1" }]) expect((await call(CHAT_EVENTS, bad)).status).toBe(400);
    let got = 0; // what arrived last, so that it does not come again
    const events = async (session: string): Promise<unknown[]> => { const { n, events } = (await call(CHAT_EVENTS, { session, got })).json.data; got = n; return events; };
    const named = (id: string): Promise<{ status: number }> => ui(e, "POST", "/api/tool/meta", { id, name: "own" });
    const turn = events("rust-1");
    await Bun.sleep(100);
    const over = events("rust-1"); // the next question ends the one before
    expect(await turn).toEqual([]);
    await named("c1");
    await ui(e, "POST", "/api/agent/beat", { session: "rust-1" });
    await ui(e, "POST", "/api/agent/beat", { session: "another" });
    const came = [...(await over), ...(await events("rust-1"))];
    expect(came).toEqual([{ type: "tool-meta", id: "c1", name: "own" }, { type: "beat" }]);
    await named("c2");
    const other = events("rust-2");
    await Bun.sleep(100);
    await named("c3");
    expect(await other).toEqual([{ type: "tool-meta", id: "c3", name: "own" }]);
    // A call the agent asks about waits for the answer of that turn, and is a no when the turn is over.
    for (const bad of [{}, { id: "i", allow: 1, reason: "" }]) expect((await call(CHAT_ANSWER, bad)).status).toBe(400);
    expect((await call(CHAT_ANSWER, { id: "none", allow: true, reason: "" })).json.data).toEqual({ taken: false });
    const agent = (path: string, body: object): Promise<{ json: any }> => ask(e, "POST", `${path}?t=its-own`, { [INTERNAL_HEADER]: e.internal, [AGENT_HEADER]: "chat" }, { target: "master", ...body });
    // That header alone, or beside that token on another route, opens nothing.
    for (const [path, headers] of [["/api/agent/web-read?t=its-own", { [AGENT_HEADER]: "chat" }], ["/api/agent/web-read?t=its-own", { [INTERNAL_HEADER]: e.internal }], ["/api/security?t=its-own", { [INTERNAL_HEADER]: e.internal, [AGENT_HEADER]: "chat" }], ["/api/agent/web-read", { [INTERNAL_HEADER]: e.internal, [AGENT_HEADER]: "chat" }]] as [string, Record<string, string>][]) expect(`${path} ${(await ask(e, "POST", path, headers, {})).status}`).toBe(`${path} 403`);
    const next = async (session = "rust-2"): Promise<any> => (await events(session))[0];
    expect((await agent("/api/agent/tool-approval", { tool: "write", input: { path: "a" } })).json.data).toEqual({ allow: true, reason: "" });
    const search = agent("/api/agent/tool-approval", { tool: "web_search", input: { query: "q" } });
    const wanted = await next();
    expect(wanted).toEqual({ type: "decide", id: expect.any(String), tool: "web_search", input: { query: "q" } });
    expect((await call(CHAT_ANSWER, { id: wanted.id, allow: true, reason: "" })).json.data).toEqual({ taken: true });
    expect((await call(CHAT_ANSWER, { id: wanted.id, allow: false, reason: "" })).json.data).toEqual({ taken: false });
    expect((await search).json.data).toEqual({ allow: true, reason: "" });
    const read = agent("/api/agent/web-read", { tool: "read", targets: [{ url: "https://a.example/" }] });
    expect(await next()).toMatchObject({ type: "decide", targets: [{ url: "https://a.example/", direct: false }] });
    const after = events("rust-3");
    expect((await read).json.data).toMatchObject({ allow: false });
    await named("c4");
    await after;
    for (const bad of [{}, { title: 1 }]) expect((await call(CHAT_HANDOFF, bad)).status).toBe(400);
    const draft = { name: "standup", description: "Today", body: "Say what changed", mode: "send" };
    expect((await call(CHAT_HANDOFF, { title: "x", args: { commandJson: JSON.stringify(draft) } })).json.data.events).toEqual([{ type: "slash-command-created", command: expect.objectContaining(draft) }]);
    expect((await call(CHAT_HANDOFF, { title: "x", args: { commandJson: "{", specJson: "{}" } })).json.data.events).toEqual([]);
    // The running plugins' servers come with their environments: more than an ordinary internal body.
    expect((await call(PLUGIN_STATE, { mcp: "no", env: "x".repeat(200_000) })).text).toContain("no servers");
    // Which sessions are held, and the activity recorded beside one.
    expect((await call(HISTORY_LIVE)).json).toEqual({ ok: true, data: { appVersion: APP_VERSION, sessionId: session, busy: false, driven: null, lanes: [] } });
    for (const bad of [{}, { sessionId: 1, userTotal: 0 }, { sessionId: session }]) expect((await call(HISTORY_STEPS, bad)).status).toBe(400);
    expect((await call(HISTORY_STEPS, { sessionId: session, userTotal: 1 })).json).toEqual({ ok: true, data: { steps: expect.any(Array) } });

    // Another program changed one stored value and removed one.
    expect(agents()[0]!.env).toMatchObject({ ASKSAGE_BASE_URL: "http://127.0.0.1:9/one", ASKSAGE_PERSONA: "7" });
    writeFileSync(join(h.data, "gui.json"), JSON.stringify({ workspace: h.ws, asksageBaseUrl: "http://127.0.0.1:9/two" }));
    expect((await call(CREDENTIALS_RELOAD)).json).toEqual({ ok: true, data: null });
    const seen = agents().length;
    expect((await call(AGENT_RESTART)).json).toEqual({ ok: true, data: null });
    expect((await call(CURRENT_SESSION)).json.data.sessionId).toBeNull();
    // A switch of the workspace ends the agent program the same way.
    await chat();
    expect((await call(WORKSPACE_CHANGED)).json).toEqual({ ok: true, data: null });
    expect((await call(CURRENT_SESSION)).json.data.sessionId).toBeNull();
    await chat();
    const fresh = agents().filter((c) => c.env.ASKSAGE_BASE_URL === "http://127.0.0.1:9/two");
    expect(agents().length).toBeGreaterThan(seen);
    expect(fresh.length).toBeGreaterThan(0);
    expect(fresh.map((c) => c.env.ASKSAGE_PERSONA)).toEqual(fresh.map(() => undefined as unknown as string));

    // A completion for the other engine: the model's text, for a prompt far over the usual limit of a call.
    for (const bad of [{}, { system: "s" }, { user: "u" }, { system: 1, user: "u" }]) expect((await call(MODEL_COMPLETE, bad)).status).toBe(400);
    expect((await call(MODEL_COMPLETE, { system: "Answer.", user: "x".repeat(200_000) })).json).toEqual({ ok: true, data: { text: expect.stringMatching(/\S/) } });

    const cloned = (await call(REPO_CLONE, { url: "https://git.invalid/repo.git" })).json;
    expect(cloned.ok).toBe(true);
    expect(existsSync(join(cloned.path, ".git"))).toBe(true);
    expect((await call(REPO_CLONE, { url: "/etc" })).json).toMatchObject({ ok: false });
    expect((await call(REPO_CLONE, {})).status).toBe(400);
    expect((await call("/internal/other")).status).toBe(404);
    const published = discoveryPath(discoveryDir(h.env, h.home), PORT);
    for (const text of [e.out(), e.err(), readFileSync(published, "utf8"), ...agents().map((c) => JSON.stringify(c))]) expect(text).not.toContain(e.internal);
    expect(readDiscovery(published)?.token).toBe(e.ui);
  }, 180_000);
});
