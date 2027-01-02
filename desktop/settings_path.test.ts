// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The settings path (docs/parity/settings-path.md): what a change is, what the owner decides, and what a sender shows
// and reports. The owner's side runs in a second process (scripts/settings_path_child.ts), because settings_store.ts
// plays one part per process. Every file is in a temporary folder; the OS key store is a fake.

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { FolderChanges, type FolderRunDeps, type FolderState, type JobLike } from "./agent_folder.ts";
import { withRetry } from "./atomic_file.ts";
import { _setVaultBackendForTest, engineVaultDir, readVault, updateVault, type OsKeyStore } from "./engine_vault.ts";
import type { LocalProviderDef } from "./local_providers.ts";
import {
  applySettings, diffSettings, openChanges, ORDINARY_SETTINGS, SECURITY_SETTINGS, SETTINGS_ELSEWHERE, SETTINGS_MAPS, SETTINGS_OWNER_DOWN, SETTINGS_TOKEN_HEADER, SETTINGS_UNCONFIRMED, settingsOwner,
  type ChangeResult, type SettingsChange, type SettingsEffect,
} from "./settings_path.ts";
import {
  _setSettingsIoForTest, addKeyAccount, addModelsSeen, applyEnv, asksageOnly, configureSettingsPath, flushPendingSettings, load, lastModel, listMcpServers, noteJudgeFailure, providerAccounts, reloadEnv, removeMcpServer, save, setAsksage,
  removeLocalProvider, setCollabP2P, setDeveloperMode, setKey, setLastModel, setMcpServerEnabled, setSessionMode, setThemeId, settingsRoute, settingsSaved, undoSettings, upsertLocalProvider, upsertMcpServer, withSettingsSaved,
  type GuiSettings, type SettingsPathConfig,
} from "./settings_store.ts";

const TOKEN = "t".repeat(64);
const KEY = Buffer.alloc(32, 7);
const CHILD = join(import.meta.dir, "scripts", "settings_path_child.ts");

const cleanup: (() => unknown)[] = [];
afterEach(async () => {
  configureSettingsPath(null);
  while (cleanup.length) await cleanup.pop()!();
  delete process.env.LUCID_GUI_SETTINGS_FILE;
  delete process.env.LUCID_ENGINE_VAULT_DIR;
  _setVaultBackendForTest(null);
});

const store: OsKeyStore = { kind: "dpapi", read: () => Buffer.from(KEY), create: () => true };
function scratch(settings?: object, vault = true): string {
  const dir = mkdtempSync(join(tmpdir(), "lucid-settings-path-"));
  cleanup.push(() => rmSync(dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 50 }));
  const file = join(dir, "gui.json");
  if (settings) writeFileSync(file, JSON.stringify(settings));
  process.env.LUCID_GUI_SETTINGS_FILE = file;
  delete process.env.LUCID_ENGINE_VAULT_DIR;
  _setVaultBackendForTest(vault ? () => store : () => null);
  return file;
}
const onDisk = (file: string): any => JSON.parse(withRetry(() => readFileSync(file, "utf8"))); // Windows refuses a read during a rename

interface Child { port: number; proc: Bun.Subprocess<"pipe", "pipe", "inherit">; line(): Promise<string>; tell(what: string): Promise<string> }
async function child(mode: string, file: string, env: Record<string, string> = {}): Promise<Child> {
  const proc = Bun.spawn([process.execPath, CHILD, mode], { env: { ...process.env, LUCID_GUI_SETTINGS_FILE: file, SP_TOKEN: TOKEN, SP_KEY: KEY.toString("hex"), ...env } as Record<string, string>, stdin: "pipe", stdout: "pipe", stderr: mode === "writer" ? "ignore" : "inherit" });
  cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
  const reader = proc.stdout.getReader();
  const text = new TextDecoder();
  let buf = "";
  const line = async (): Promise<string> => {
    for (let i; (i = buf.indexOf("\n")) < 0;) {
      const { done, value } = await reader.read();
      if (done) throw new Error("the child ended");
      buf += text.decode(value, { stream: true });
    }
    const i = buf.indexOf("\n");
    const l = buf.slice(0, i);
    buf = buf.slice(i + 1);
    return l;
  };
  const c: Child = { port: 0, proc, line, tell: async (what) => { proc.stdin.write(`${what}\n`); proc.stdin.flush(); return line(); } };
  if (mode === "owner") c.port = Number(await line());
  return c;
}
const url = (port: number): string => `http://127.0.0.1:${port}/internal/settings/change`;
const asSender = (port: number, more: Partial<SettingsPathConfig> = {}): void => configureSettingsPath({ role: "sender", url: url(port), token: TOKEN, ...more });
/** A port that refuses connections. */
async function deadPort(): Promise<number> { const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() }); const p = s.port!; await s.stop(true); return p; }
const errorOf = async (p: Promise<unknown>): Promise<string> => p.then(() => "", (e: Error) => e.message);
const answer = async (handler: () => unknown): Promise<any> => (await withSettingsSaved(async () => { await handler(); return Response.json({ ok: true }); })).json();
const secretsIn = (file: string): Readonly<Record<string, string>> => readVault(engineVaultDir(file)).secrets;

/** An owner in this process: the real route over a file written in one go. `answered` may hold the reply back. */
function ownerHere(file: string, answered: (n: number) => Promise<unknown> = async () => {}): { port: number; messages: { id: string; changes: SettingsChange[] }[] } {
  const messages: { id: string; changes: SettingsChange[] }[] = [];
  const route = settingsOwner({ token: TOKEN, after: () => {}, apply: (changes) => {
    const s = onDisk(file);
    const { open, other } = openChanges(s, changes);
    if (other) return { result: "changed", error: "" };
    applySettings(s, open);
    writeFileSync(file, JSON.stringify(s));
    return { result: "done" };
  } });
  const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
    messages.push(await req.clone().json() as { id: string; changes: SettingsChange[] });
    const n = messages.length;
    const reply = await route(req);
    await answered(n);
    return reply;
  } });
  cleanup.push(() => srv.stop(true));
  return { port: srv.port!, messages };
}
const logged = (): string[] => {
  const lines: string[] = [], real = console.error;
  console.error = (...a: unknown[]) => { lines.push(a.join(" ")); };
  cleanup.push(() => { console.error = real; });
  return lines;
};
async function until(what: () => boolean | Promise<boolean>): Promise<void> { for (const end = performance.now() + 20_000; !(await what());) { if (performance.now() > end) throw new Error("it did not happen"); await Bun.sleep(5); } }

test("the document and the code name the same settings and the same effects", () => {
  const doc = readFileSync(join(import.meta.dir, "..", "docs", "parity", "settings-path.md"), "utf8");
  const words = (cell: string): string[] => [...cell.matchAll(/`([^`]+)`/g)].map((m) => m[1]!);
  const security = doc.split("### Security settings")[1]!.split("### Ordinary settings")[0]!;
  const rows = [...security.matchAll(/^\| `(\w+)` \|(.*)\|$/gm)].map((m) => [m[1]!, words(m[2]!)] as const);
  expect(Object.fromEntries(rows)).toEqual(SECURITY_SETTINGS as unknown as Record<string, string[]>);
  expect(new Set(words(doc.split("### Ordinary settings")[1]!.split("\n\n")[1]!))).toEqual(new Set(ORDINARY_SETTINGS));
});

describe("a change", () => {
  test("is one setting: an entry of a map alone, everything else whole", () => {
    const before = { theme: "a", uiPrefs: { x: "1", y: "1" }, embeddings: { baseUrl: "u", vaultRef: "r" }, recentWorkspaces: ["/a"], tourSeen: true };
    const after = { theme: "a", uiPrefs: { x: "2", z: "1" }, embeddings: { baseUrl: "v", vaultRef: "r" }, recentWorkspaces: ["/b", "/a"] };
    expect(diffSettings(before, after)).toEqual([
      { path: ["uiPrefs", "x"], from: "1", to: "2" },
      { path: ["uiPrefs", "y"], from: "1" },
      { path: ["uiPrefs", "z"], to: "1" },
      { path: ["embeddings"], from: before.embeddings, to: after.embeddings },
      { path: ["recentWorkspaces"], from: ["/a"], to: ["/b", "/a"] },
      { path: ["tourSeen"], from: true },
    ]);
  });

  test("applied to the old settings gives the new ones", () => {
    const cases: [object, object][] = [
      [{}, { uiPrefs: { a: "1" } }], [{}, { uiPrefs: {} }], [{ uiPrefs: { a: "1" } }, { uiPrefs: {} }], [{ uiPrefs: { a: "1" } }, {}],
      [{ uiPrefs: {} }, {}], [{ uiPrefs: "damaged" }, { uiPrefs: { a: "1" } }], [{ a: null }, { a: 0 }], [{ a: { b: 1 } }, { a: { b: { c: [null] } } }],
    ];
    for (const [before, after] of cases) {
      const s = structuredClone(before);
      applySettings(s, diffSettings(before, after));
      expect(s).toEqual(after);
    }
    expect(diffSettings({ a: { x: 1, y: 2 } }, { a: { y: 2, x: 1 } })).toEqual([]);
  });

  test("moves a changed map entry to the end, as the setters do", () => {
    const s = { sessionModes: { a: "cui", b: "cui" } };
    applySettings(s, [{ path: ["sessionModes", "a"], from: "cui", to: "search" }]);
    expect(Object.keys(s.sessionModes)).toEqual(["b", "a"]);
  });

  test("every map changes entry by entry", () => {
    for (const map of SETTINGS_MAPS) {
      expect(diffSettings({ [map]: { a: 1, b: 1 } }, { [map]: { a: 1, b: 2 } })).toEqual([{ path: [map, "b"], from: 1, to: 2 }]);
    }
    expect([...SETTINGS_MAPS].sort()).toEqual(["accounts", "activeAccount", "judgeFailures", "sessionModes", "ttsVoices", "uiPrefs", "workspaceSetupAsked"]);
  });

  test("a session set to the same mode again becomes the youngest", () => {
    const file = scratch({ sessionModes: { a: "search", b: "cui" } });
    configureSettingsPath({ role: "owner", token: TOKEN });
    setSessionMode("a", "search");
    expect(Object.keys(onDisk(file).sessionModes)).toEqual(["b", "a"]);
    expect(diffSettings({ sessionModes: { a: "search", b: "cui" } }, { sessionModes: { b: "cui", a: "search" } })).toEqual([{ path: ["sessionModes", "a"], from: "search", to: "search" }]);
  });
});

describe("the owner's route", () => {
  const post = (route: (r: Request) => Promise<Response>, body: unknown, token: string | null = TOKEN): Promise<Response> =>
    route(new Request("http://127.0.0.1:1/internal/settings/change", { method: "POST", headers: token ? { [SETTINGS_TOKEN_HEADER]: token } : {}, body: typeof body === "string" ? body : JSON.stringify(body) }));
  const message = (changes: unknown, more: object = {}): object => ({ v: 1, id: "m1", expires: Date.now() + 60_000, changes, ...more });

  test("the shared examples: message, answer, file", async () => {
    interface Example { name: string; file: object; message?: object; body?: string; expiresIn?: number; status: number; result: string; after: object }
    const examples = JSON.parse(readFileSync(join(import.meta.dir, "..", "docs", "parity", "settings-path-examples.json"), "utf8")) as Example[];
    for (const [i, e] of examples.entries()) {
      const file = scratch(e.file);
      configureSettingsPath({ role: "owner", token: TOKEN });
      const expires = Date.now() + (e.expiresIn ?? 60_000);
      const res = await post(settingsRoute as (r: Request) => Promise<Response>, e.body?.replace("$EXPIRES", String(expires)) ?? { v: 1, id: `e${i}`, expires, ...e.message });
      const reply = await res.json() as { v: number; result: string };
      expect([e.name, res.status, reply.v, reply.result, JSON.stringify(onDisk(file))]).toEqual([e.name, e.status, 1, e.result, JSON.stringify(e.after)]);
    }
  });

  test("refuses a wrong or missing token, and another method", async () => {
    const route = settingsOwner({ token: TOKEN, apply: () => { throw new Error("not reached"); }, after: () => {} });
    for (const t of [null, "", "x".repeat(64)]) expect((await post(route, message([]), t)).status).toBe(403);
    expect((await route(new Request("http://127.0.0.1:1/", { headers: { [SETTINGS_TOKEN_HEADER]: TOKEN } }))).status).toBe(405);
  });

  test("applies a repeated message once, a late one never, and tries a failed or expired one again", async () => {
    const results: (ChangeResult | Error)[] = [new Error("disk full"), { result: "expired", error: "" }, { result: "done" }];
    let applied = 0;
    const route = settingsOwner({ token: TOKEN, apply: () => { const r = results[applied++]!; if (r instanceof Error) throw r; return r; }, after: () => {} });
    expect((await post(route, message([], { expires: Date.now() - 1 }))).status).toBe(410);
    expect(applied).toBe(0);
    const failed = await post(route, message([]));
    expect([failed.status, ((await failed.json()) as { error: string }).error]).toEqual([500, "disk full"]);
    expect((await post(route, message([]))).status).toBe(410);
    expect((await post(route, message([]))).status).toBe(200);
    expect((await post(route, message([], { expires: Date.now() - 1 }))).status).toBe(200);
    expect(applied).toBe(3);
  });

  test("does what the table says after each change, before it answers", async () => {
    const done: SettingsEffect[][] = [];
    const route = settingsOwner({ token: TOKEN, apply: () => ({ result: "done" }), after: async (e) => { await Promise.resolve(); done.push([...e].sort()); } });
    let n = 0;
    const after = async (keys: string[], more: object = {}): Promise<SettingsEffect[] | undefined> => { await post(route, message(keys.map((k) => ({ path: [k], to: 1 })), { id: `t${n++}`, ...more })); return done.pop(); };
    for (const [key, effects] of Object.entries(SECURITY_SETTINGS)) expect([key, await after([key])]).toEqual([key, effects.length ? [...effects].sort() : undefined]);
    for (const key of ORDINARY_SETTINGS) expect(await after([key])).toBeUndefined();
    expect(await after(["futureSetting"])).toEqual(["credentials", "restart"]);
    expect(await after([], { credentials: true })).toEqual(["credentials", "restart"]);
    expect(await after(["asksageBaseUrl", "mcpServers", "theme"])).toEqual(["env", "restart"]);
  });

  test("looks at the time again directly before the new file takes its place", async () => {
    const file = scratch({ asksageOnly: true });
    writeFileSync(`${file}.bak`, "{}");
    const owner = await child("owner", file);
    // Between the two: the sender waits long enough for any machine, and its wait ends once the owner has answered,
    // because its clock is moved past it then. No step depends on how fast anything runs.
    const wait = 600_000;
    const clock = performance.now.bind(performance);
    let passed = 0, lose = false;
    const answers: string[] = [];
    performance.now = () => clock() + passed;
    const between = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 0, async fetch(req) {
      const reply = await fetch(url(owner.port), { method: "POST", headers: { [SETTINGS_TOKEN_HEADER]: TOKEN }, body: await req.text() });
      const said = await reply.clone().json() as { result: string }; // our own route; another shape fails the check below
      answers.push(said.result);
      passed += 2 * wait;
      return lose ? new Response("", { status: 502 }) : reply;
    } });
    cleanup.push(() => { performance.now = clock; return between.stop(true); });
    asSender(between.port!, { waitMs: wait });
    await owner.tell("lapse");
    expect(await answer(() => setAsksage({ only: false }))).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
    expect(onDisk(`${file}.bak`)).toEqual({ asksageOnly: true }); // it got that far: the look before the rename refused
    lose = true; // the same, and the owner's answer never arrives
    await owner.tell("lapse");
    expect(await answer(() => setAsksage({ only: false }))).toEqual({ ok: false, error: SETTINGS_UNCONFIRMED });
    expect(answers).toEqual(["expired", "expired"]);
    expect(onDisk(file)).toEqual({ asksageOnly: true });
    expect(asksageOnly()).toBe(true);
  }, 60_000);
});

describe("a sender", () => {
  test("shows an ordinary setting at once, and leaves the file to the owner", async () => {
    const file = scratch({ theme: "old", unknownToThisVersion: { keep: [1] } });
    const owner = await child("owner", file);
    asSender(owner.port);
    setThemeId("new");
    expect(load().theme).toBe("new");
    expect(onDisk(file).theme).toBe("old");
    await settingsSaved();
    expect(onDisk(file)).toEqual({ theme: "new", unknownToThisVersion: { keep: [1] } });
    expect(load().theme).toBe("new");
  });

  test("shows a security setting only when it is confirmed, in both directions", async () => {
    const file = scratch({ asksageOnly: true });
    const owner = await child("owner", file);
    asSender(owner.port);
    for (const [key, from, to] of [["asksageOnly", true, false], ["asksageOnly", false, true], ["sandboxWindowsMode", undefined, "off"], ["futureSetting", undefined, 1]] as const) {
      const s = load() as Record<string, unknown>;
      s[key] = to;
      save(s);
      expect([key, (load() as Record<string, unknown>)[key]]).toEqual([key, from]);
      await settingsSaved();
      expect([key, (load() as Record<string, unknown>)[key]]).toEqual([key, to]);
    }
  });

  test("a request that changes something waits for the open security setting and builds on what holds", async () => {
    const file = scratch({ asksageOnly: true });
    const hold = Promise.withResolvers<void>();
    const owner = ownerHere(file, () => hold.promise);
    asSender(owner.port);
    const first = answer(() => setAsksage({ only: false }));
    await until(() => owner.messages.length === 1);
    const seen: unknown[] = [];
    const reads = withSettingsSaved(async () => { seen.push(["read", asksageOnly()]); return new Response(); }, false);
    const second = answer(() => { seen.push(["change", asksageOnly()]); setAsksage({ only: true }); });
    await reads;
    expect(seen).toEqual([["read", onDisk(file).asksageOnly]]);
    hold.resolve();
    expect([await first, await second]).toEqual([{ ok: true }, { ok: true }]);
    expect(seen[1]).toEqual(["change", false]);
    expect(onDisk(file).asksageOnly).toBe(true);
  });

  test("sends changes to one setting in order, each built on the one before", async () => {
    const file = scratch({});
    const owner = await child("owner", file);
    asSender(owner.port);
    for (let i = 0; i < 20; i++) { const s = load(); s.recentWorkspaces = [...(s.recentWorkspaces ?? []), `/w${i}`]; save(s); }
    await settingsSaved();
    expect(onDisk(file).recentWorkspaces).toEqual(Array.from({ length: 20 }, (_, i) => `/w${i}`));
  });

  test("whose setting was changed elsewhere is refused, says so, and shows the other value", async () => {
    const file = scratch({ theme: "old", tourSeen: false });
    const owner = await child("owner", file);
    asSender(owner.port);
    const s = load();
    await owner.tell("save theme theirs");
    s.theme = "mine"; s.tourSeen = true;
    expect(await answer(() => save(s))).toEqual({ ok: false, error: SETTINGS_ELSEWHERE });
    expect(load().theme).toBe("theirs");
    expect(onDisk(file)).toEqual({ theme: "theirs", tourSeen: false }); // all of one save, or none
    expect(await answer(() => { const t = load(); t.theme = "mine"; save(t); })).toEqual({ ok: true });
    expect(onDisk(file).theme).toBe("mine");
  });

  test("whose value is there already is done", async () => {
    const file = scratch({ theme: "old" });
    const owner = await child("owner", file);
    asSender(owner.port);
    const s = load();
    await owner.tell("save theme same");
    s.theme = "same"; save(s);
    await settingsSaved();
  });

  test("without an owner: the user's change fails clearly and the old value stays; what waits behind it fails too", async () => {
    const file = scratch({ theme: "old" });
    asSender(await deadPort(), { waitMs: 1000 });
    const start = performance.now();
    const failed = await Promise.all(["a", "b", "c"].map((t) => answer(() => { const s = load(); s.theme = t; save(s); })));
    expect(failed).toEqual(Array(3).fill({ ok: false, error: SETTINGS_OWNER_DOWN }));
    expect(performance.now() - start).toBeLessThan(2900); // not a second each; Windows takes two to refuse a connection
    expect(load().theme).toBe("old");
    expect(onDisk(file)).toEqual({ theme: "old" });
  });

  test("a long queue that moves is no failure", async () => {
    const file = scratch({});
    const { port } = ownerHere(file, () => Bun.sleep(600)); // real time: the wait counts from the owner's last answer
    asSender(port, { waitMs: 1000 });
    for (const key of ["a", "b", "c"]) { const s = load() as Record<string, unknown>; s[key] = 1; save(s); }
    await settingsSaved();
    expect(onDisk(file)).toEqual({ a: 1, b: 1, c: 1 });
  }, 30_000);

  test("listens a little longer than the change is valid", async () => {
    scratch({ theme: "old" });
    const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const { expires } = await req.json() as { expires: number };
      await Bun.sleep(expires - Date.now() + 200); // real time: the answer has to come after it is over
      return Response.json({ v: 1, result: "changed", error: "" }, { status: 409 });
    } });
    cleanup.push(() => srv.stop(true));
    asSender(srv.port!, { waitMs: 200 });
    expect(await answer(() => setThemeId("new"))).toEqual({ ok: false, error: SETTINGS_ELSEWHERE });
  });

  test("a clock that is set back does not prolong the wait", async () => {
    scratch({});
    const real = Date.now;
    cleanup.push(() => { Date.now = real; });
    asSender(await deadPort(), { waitMs: 300 });
    const open = answer(() => setDeveloperMode(true));
    Date.now = () => real() - 3_600_000;
    expect(await Promise.race([open, Bun.sleep(10_000).then(() => "still waiting")])).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
  }, 20_000);

  test("a change made after the reply is logged when it fails", async () => {
    scratch({});
    asSender(await deadPort(), { waitMs: 50 });
    const lines = logged();
    const replied = Promise.withResolvers<void>();
    let late: Promise<unknown> | undefined;
    expect(await answer(() => { late = replied.promise.then(() => setDeveloperMode(true)); })).toEqual({ ok: true });
    replied.resolve();
    await late;
    await until(() => lines.length > 0);
    expect(lines).toEqual([`[settings] ${SETTINGS_OWNER_DOWN}`]);
  });

  test("a handler without a reply does not break the error", async () => {
    scratch({});
    asSender(await deadPort(), { waitMs: 50 });
    const res = await withSettingsSaved(async () => { setDeveloperMode(true); return undefined as unknown as Response; });
    expect(await res.json()).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
  });

  test("reaches an owner that starts later", async () => {
    const file = scratch({});
    const port = await deadPort();
    asSender(port, { waitMs: 20_000 });
    setDeveloperMode(true);
    await child("owner", file, { SP_PORT: String(port) });
    await settingsSaved();
    expect(onDisk(file).developerMode).toBe(true);
  });

  test("a note waits for the owner, newest value only, and never fails a request", async () => {
    const file = scratch({ lastModel: "m0" });
    const port = await deadPort();
    asSender(port, { waitMs: 200 });
    expect(await answer(() => { for (const m of ["m1", "m2", "m3"]) { setLastModel(m); flushPendingSettings(); } addModelsSeen(["x"]); })).toEqual({ ok: true });
    expect(lastModel()).toBe("m3");
    expect(await answer(() => { setDeveloperMode(true); })).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
    expect(load()).toMatchObject({ lastModel: "m3", modelsSeen: ["x"] });
    await child("owner", file, { SP_PORT: String(port) });
    for (const end = Date.now() + 20_000; Date.now() < end && !(onDisk(file).lastModel === "m3" && onDisk(file).modelsSeen);) await Bun.sleep(20);
    expect(onDisk(file)).toEqual({ lastModel: "m3", modelsSeen: ["x"] });
  });

  test("a note that is refused is dropped with a line in the log, and the next one goes out", async () => {
    const file = scratch({ lastModel: "theirs" });
    asSender(ownerHere(file).port);
    const lines = logged();
    const s = load();
    const theirs = onDisk(file); theirs.lastModel = "newer"; writeFileSync(file, JSON.stringify(theirs));
    s.lastModel = "mine"; s.modelsSeen = ["x"]; save(s);
    await until(() => !!onDisk(file).modelsSeen);
    expect(onDisk(file)).toEqual({ lastModel: "newer", modelsSeen: ["x"] });
    expect(lines).toHaveLength(1);
    expect(lines[0]).toContain("a note was not kept (lastModel)");
  });

  test("failures counted on both sides add up", async () => {
    const file = scratch({ judgeFailures: { "local/m": { failures: 1, lastAt: 1, lastError: "a" } } });
    asSender(ownerHere(file).port);
    load(); // the view this side counts from
    const other = onDisk(file); other.judgeFailures["local/m"] = { failures: 2, lastAt: 2, lastError: "theirs" };
    const s = load();
    writeFileSync(file, JSON.stringify(other));
    s.judgeFailures!["local/m"] = { failures: 2, lastAt: 3, lastError: "mine" }; save(s);
    noteJudgeFailure({ label: "local/new", error: "x" }, [], 4);
    await until(() => !!onDisk(file).judgeFailures["local/new"]);
    expect(onDisk(file).judgeFailures["local/m"]).toEqual({ failures: 3, lastAt: 3, lastError: "mine" });
  });

  test("an answer that is lost after the write is no failure; without any answer it says that it does not know", async () => {
    const file = scratch({ theme: "old" });
    const late = Promise.withResolvers<void>();
    let mode: "write and hang up" | "sleep" = "write and hang up";
    const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const msg = await req.json() as { changes: SettingsChange[] };
      if (mode === "sleep") { await late.promise; return new Response(); }
      const s = onDisk(file); applySettings(s, msg.changes); writeFileSync(file, JSON.stringify(s));
      return new Response("", { status: 502 });
    } });
    cleanup.push(() => { late.resolve(); return srv.stop(true); });
    asSender(srv.port!, { waitMs: 200 });
    expect(await answer(() => setThemeId("new"))).toEqual({ ok: true });
    mode = "sleep";
    expect(await answer(() => setThemeId("newer"))).toEqual({ ok: false, error: SETTINGS_UNCONFIRMED });
    expect(load().theme).toBe("new");
  });

  test("puts back what it changed, and nothing that others changed since", async () => {
    const file = scratch({ workspace: "/old", recentWorkspaces: ["/old"], theme: "a" });
    const owner = await child("owner", file);
    asSender(owner.port);
    const before = load();
    const after = Object.assign(load(), { workspace: "/new", reportRepos: ["/new"] });
    save(after);
    await settingsSaved();
    await owner.tell("save theme theirs");
    await owner.tell("save workspace /theirs");
    undoSettings(before, after);
    await settingsSaved();
    expect(onDisk(file)).toEqual({ workspace: "/theirs", recentWorkspaces: ["/old"], theme: "theirs" });
  });

  test("saves only what load() returned; the owner too", async () => {
    const file = scratch({ theme: "a" });
    for (const c of [{ role: "owner", token: TOKEN }, { role: "sender", token: TOKEN, url: url(1) }] satisfies SettingsPathConfig[]) {
      configureSettingsPath(c);
      expect(() => save({ ...load(), theme: "b" })).toThrow("the object load() returned");
    }
    expect(onDisk(file)).toEqual({ theme: "a" });
  });

  test("talks to a loopback address over http, and to nothing else", () => {
    scratch({});
    const take = (u: string) => (): void => configureSettingsPath({ role: "sender", token: TOKEN, url: u });
    for (const good of ["http://127.0.0.1:5319/internal/settings/change", "http://127.8.8.8:1/x", "http://[::1]:5319/x"]) expect(take(good)).not.toThrow();
    for (const bad of ["", "x", "https://127.0.0.1:1/x", "http://localhost:1/x", "http://10.0.0.1:1/x", "http://127.0.0.1.example.com:1/x", "http://127.0.0.1/x", "http://a@127.0.0.1:1/x", "http://127.0.0.1:1/x?y=1", "http://127.0.0.1:1/x#y"]) {
      expect(take(bad)).toThrow("not the address of an owner on this machine");
    }
  });

  test("names the host the owner expects, and uses no proxy", async () => {
    scratch({});
    const hosts: (string | null)[] = [];
    const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch(req) { hosts.push(req.headers.get("host")); return Response.json({ v: 1, result: "done" }); } });
    cleanup.push(() => srv.stop(true));
    const proxy = process.env.HTTP_PROXY;
    process.env.HTTP_PROXY = `http://127.0.0.1:${await deadPort()}`;
    cleanup.push(() => { if (proxy === undefined) delete process.env.HTTP_PROXY; else process.env.HTTP_PROXY = proxy; });
    asSender(srv.port!, { host: "127.0.0.1:5319" });
    setDeveloperMode(true);
    await settingsSaved();
    expect(hosts).toEqual(["127.0.0.1:5319"]);
  });
});

describe("secrets", () => {
  test("go into the vault and never into a message; the owner is told when a key changed", async () => {
    const file = scratch({ mcpServers: [] });
    const owner = await child("owner", file);
    const bodies: string[] = [];
    let told = 0; // answers to "keys changed": the request that changes a key may not wait for this one
    const tap = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const body = await req.text(); bodies.push(body);
      const { promise, resolve } = Promise.withResolvers<Response>();
      const up = request({ host: "127.0.0.1", port: owner.port, path: "/internal/settings/change", method: "POST", headers: { [SETTINGS_TOKEN_HEADER]: TOKEN, "content-type": "application/json" } }, (res) => { let t = ""; res.on("data", (d) => { t += d; }); res.on("end", () => { if (body.includes('"credentials":true')) told++; resolve(new Response(t, { status: res.statusCode })); }); });
      up.end(body);
      return promise;
    } });
    cleanup.push(() => tap.stop(true));
    asSender(tap.port!);
    cleanup.push(() => { delete process.env.SP_TEST_KEY; });

    expect(await answer(() => { setKey("SP_TEST_KEY", "sk-secret-1"); })).toEqual({ ok: true });
    expect(await owner.tell("effects")).toBe("credentials+restart");
    expect(load().keys?.SP_TEST_KEY).toBe("sk-secret-1");
    const mcp = upsertMcpServer({ name: "m", url: "https://m", token: "tok-secret-2" });
    await settingsSaved();
    expect(await owner.tell("effects")).toBe("restart");
    expect(listMcpServers()[0]?.token).toBe("tok-secret-2");
    setMcpServerEnabled(mcp.id, false);
    await settingsSaved();
    const entry = onDisk(file).mcpServers[0];
    expect(entry).toEqual({ id: mcp.id, name: "m", transport: "http", url: "https://m", tokenRef: expect.stringMatching(new RegExp(`^mcp:${mcp.id}@[0-9a-f]{8}$`)), enabled: false });
    expect(secretsIn(file)).toEqual({ "key:SP_TEST_KEY": "sk-secret-1", [entry.tokenRef]: "tok-secret-2" });
    removeMcpServer(mcp.id);
    setKey("SP_TEST_KEY", "");
    await settingsSaved();
    // Outside a request nothing waits for that message. It has to be through before the owner is killed.
    await until(() => told === 2);
    expect(await owner.tell("effects")).toContain("credentials+restart");
    expect(secretsIn(file)).toEqual({});
    expect(bodies.length).toBeGreaterThan(3);
    expect(bodies.filter((b) => /secret-/.test(b))).toEqual([]);
    expect(readFileSync(file, "utf8")).not.toContain("secret-");
  });

  test("an entry and its secret change together: refused, the old pair stays and the new secret goes", async () => {
    const file = scratch({ accounts: { p: [{ id: "k1", name: "a", kind: "key", createdAt: 1 }] } });
    updateVault(engineVaultDir(file), { set: { "account:k1": "acct-old", "turn:credential": "turn-old" }, del: [] });
    const m = upsertMcpServer({ name: "m", url: "https://old", token: "tok-old" }); // written alone: the names from before
    const old = { "account:k1": "acct-old", "turn:credential": "turn-old", [`mcp:${m.id}`]: "tok-old" };
    expect(secretsIn(file)).toEqual(old);
    asSender(await deadPort(), { waitMs: 50 });
    for (const change of [
      () => upsertMcpServer({ id: m.id, name: "m", url: "https://new", token: "tok-new" }),
      () => setCollabP2P({ iceUrls: ["turn:new"], turnCredential: "turn-new" }),
      () => addKeyAccount("p", "b", "acct-new"),
    ]) {
      expect(await answer(change)).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
      expect(secretsIn(file)).toEqual(old);
    }
    expect(listMcpServers().map((e) => [e.url, e.token])).toEqual([["https://old", "tok-old"]]);
    expect([load().collabTurnCredential, load().collabIceUrls, providerAccounts("p")[0]!.key]).toEqual(["turn-old", undefined, "acct-old"]);
  });

  test("a local provider's own key goes only when the owner has confirmed the change", async () => {
    const own = "lpkey_lp_x";
    const def = (vaultRef?: string): LocalProviderDef => ({
      id: "lp_x", name: "X", ompProvider: "lp-x", baseUrl: "https://a.example/v1", api: "openai-completions", authKind: vaultRef ? "bearer" : "none", vaultRef,
      zone: "internal", models: [{ id: "m" }], enabled: true, createdAt: 1, updatedAt: 1,
    });
    const file = scratch({});
    updateVault(engineVaultDir(file), { set: { [own]: "key-a" }, del: [] });
    upsertLocalProvider(def(own));
    asSender(await deadPort(), { waitMs: 50 });
    expect(await answer(() => removeLocalProvider("lp_x"))).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
    expect(await answer(() => upsertLocalProvider(def()))).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
    expect([onDisk(file).localProviders[0].vaultRef, secretsIn(file)]).toEqual([own, { [own]: "key-a" }]);
    asSender(ownerHere(file).port);
    removeLocalProvider("lp_x");
    await settingsSaved();
    await until(() => !(own in secretsIn(file)));
    expect(onDisk(file).localProviders).toEqual([]);
  });

  test("a local provider removed without an answer and written later: its own key goes once the file no longer names it", async () => {
    const own = "lpkey_lp_x";
    const file = scratch({});
    updateVault(engineVaultDir(file), { set: { [own]: "key-a" }, del: [] });
    upsertLocalProvider({ id: "lp_x", name: "X", ompProvider: "lp-x", baseUrl: "https://a.example/v1", api: "openai-completions", authKind: "bearer", vaultRef: own, zone: "internal", models: [{ id: "m" }], enabled: true, createdAt: 1, updatedAt: 1 });
    const late = Promise.withResolvers<void>();
    const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const msg = await req.json() as { changes: SettingsChange[] };
      await late.promise; // never answered; written after the sender gave up
      const s = onDisk(file); applySettings(s, msg.changes); writeFileSync(file, JSON.stringify(s));
      return new Response();
    } });
    cleanup.push(() => { late.resolve(); return srv.stop(true); });
    asSender(srv.port!, { waitMs: 200 });
    expect(await answer(() => removeLocalProvider("lp_x"))).toEqual({ ok: false, error: SETTINGS_UNCONFIRMED });
    expect(secretsIn(file)).toEqual({ [own]: "key-a" });
    late.resolve();
    await until(() => onDisk(file).localProviders.length === 0);
    // Real time: the sender asks the file again only after UNSURE_MS, when the change is over everywhere.
    await until(() => !(own in secretsIn(file)));
  }, 30_000);

  test("an entry and its secret change together: confirmed, the owner removes the old secret", async () => {
    const file = scratch({});
    const m = upsertMcpServer({ name: "m", url: "https://old", token: "tok-old" });
    setCollabP2P({ iceUrls: ["turn:old"], turnCredential: "turn-old" });
    const owner = await child("owner", file);
    asSender(owner.port);
    upsertMcpServer({ id: m.id, name: "m", url: "https://new", token: "tok-new" });
    setCollabP2P({ iceUrls: ["turn:new"], turnCredential: "turn-new" });
    await settingsSaved();
    await owner.tell("effects");
    expect(listMcpServers().map((e) => [e.url, e.token])).toEqual([["https://new", "tok-new"]]);
    expect(load().collabTurnCredential).toBe("turn-new");
    expect(Object.values(secretsIn(file)).sort()).toEqual(["tok-new", "turn-new"]);
    // Taken away: the entry says so, whatever the vault still holds.
    upsertMcpServer({ id: m.id, name: "m", url: "https://newer" });
    setCollabP2P({ turnCredential: "" });
    await settingsSaved();
    await owner.tell("effects");
    updateVault(engineVaultDir(file), { set: { [`mcp:${m.id}`]: "tok-left", "turn:credential": "turn-left" }, del: [] });
    expect([listMcpServers()[0]!.token, load().collabTurnCredential]).toEqual([undefined, undefined]);
    // Alone again, a program works with the names it finds.
    configureSettingsPath(null);
    expect(upsertMcpServer({ id: m.id, name: "m", url: "https://newest", token: "tok-last" }).token).toBe("tok-last");
    setCollabP2P({ turnCredential: "turn-last" });
    expect([listMcpServers()[0]!.token, load().collabTurnCredential]).toEqual(["tok-last", "turn-last"]);
  });

  test("the owner's own save names a new secret too, and keeps the names of others", async () => {
    const file = scratch({});
    const m = upsertMcpServer({ name: "m", url: "https://old", token: "tok-old" });
    configureSettingsPath({ role: "owner", token: TOKEN });
    const held = load();
    upsertMcpServer({ id: m.id, name: "m", url: "https://new", token: "tok-new" });
    const { tokenRef } = onDisk(file).mcpServers[0];
    expect(secretsIn(file)).toEqual({ [tokenRef]: "tok-new" });
    held.theme = "later"; save(held);
    expect(onDisk(file)).toMatchObject({ theme: "later", mcpServers: [{ url: "https://new", tokenRef }] });
    expect(listMcpServers()[0]!.token).toBe("tok-new");
  });

  test("the owner removes an old secret only after the new file is in place", () => {
    const file = scratch({});
    const m = upsertMcpServer({ name: "m", url: "https://old", token: "tok-old" });
    configureSettingsPath({ role: "owner", token: TOKEN });
    cleanup.push(() => _setSettingsIoForTest(null));
    _setSettingsIoForTest({ renameSync: (from, to) => { if (to === file) throw new Error("disk full"); renameSync(from, to); } });
    expect(() => upsertMcpServer({ id: m.id, name: "m", url: "https://new", token: "tok-new" })).toThrow("disk full");
    expect(listMcpServers().map((e) => [e.url, e.token])).toEqual([["https://old", "tok-old"]]);
  });

  test("an entry gets only a secret of its own", () => {
    const file = scratch({ mcpServers: [{ id: "a", name: "a", transport: "http", url: "https://a", tokenRef: "key:SP_TEST_KEY", enabled: true }, { id: "b", name: "b", transport: "http", url: "https://b", tokenRef: "mcp:a@11111111", enabled: true }] });
    updateVault(engineVaultDir(file), { set: { "key:SP_TEST_KEY": "sk", "mcp:a@11111111": "tok-a", "mcp:a": "tok-a0", "mcp:b": "tok-b0" }, del: [] });
    expect(listMcpServers().map((e) => e.token)).toEqual([undefined, undefined]);
  });

  test("a key the file still holds in plain text is the owner's to move first", async () => {
    const file = scratch({ keys: { SP_TEST_KEY: "sk-old-plain" } });
    asSender(await deadPort(), { waitMs: 50 });
    expect(() => setKey("SP_TEST_KEY", "sk-new")).toThrow("the settings file still holds the old one");
    expect(secretsIn(file)).toEqual({});
    expect(process.env.SP_TEST_KEY).toBeUndefined();
  });

  test("a change to an entry keeps the token the owner's file still holds in plain text", async () => {
    const file = scratch({ mcpServers: [{ id: "m1", name: "m", transport: "http", url: "https://m", token: "tok-plain-1", enabled: true }] }, false);
    const owner = await child("owner", file, { SP_KEY: "" });
    asSender(owner.port);
    setMcpServerEnabled("m1", false);
    await settingsSaved();
    expect(onDisk(file).mcpServers[0]).toMatchObject({ token: "tok-plain-1", enabled: false });
    expect(() => setKey("SP_TEST_KEY", "sk")).toThrow("no usable OS vault");
    expect(process.env.SP_TEST_KEY).toBeUndefined();
  });

  test("reloading takes out of the environment what is gone, and only what it put there", async () => {
    scratch({});
    process.env.ASKSAGE_PERSONA = "from the shell";
    cleanup.push(() => { delete process.env.ASKSAGE_PERSONA; delete process.env.ASKSAGE_BASE_URL; });
    setAsksage({ baseUrl: "https://a" });
    const s = load(); delete s.asksageBaseUrl; save(s);
    reloadEnv();
    expect(process.env.ASKSAGE_BASE_URL).toBeUndefined();
    expect(process.env.ASKSAGE_PERSONA).toBe("from the shell");
  });

  test("a name the filter keeps out stays out when the environment is applied again, and in when its key is reloaded", () => {
    scratch({});
    cleanup.push(() => { delete process.env.SP_TEST_KEY; });
    setKey("SP_TEST_KEY", "sk-1");
    delete process.env.SP_TEST_KEY;
    applyEnv((k) => k !== "SP_TEST_KEY");
    cleanup.push(() => applyEnv());
    expect(process.env.SP_TEST_KEY).toBeUndefined();
    reloadEnv();
    expect(process.env.SP_TEST_KEY).toBe("sk-1");
  });

  test("the environment follows a change when it is confirmed", async () => {
    const file = scratch({});
    cleanup.push(() => { delete process.env.ASKSAGE_BASE_URL; });
    asSender(await deadPort(), { waitMs: 50 });
    expect((await answer(() => { setAsksage({ baseUrl: "https://a" }); expect(process.env.ASKSAGE_BASE_URL).toBeUndefined(); })).ok).toBe(false);
    expect(process.env.ASKSAGE_BASE_URL).toBeUndefined();
    asSender(ownerHere(file).port);
    expect(await answer(() => setAsksage({ baseUrl: "https://a" }))).toEqual({ ok: true });
    expect(process.env.ASKSAGE_BASE_URL).toBe("https://a");
  });
});

describe("a folder change", () => {
  test("keeps a job that was added during the wait, and undoes only what it wrote", async () => {
    const root = dirname(scratch({}));
    const from = join(root, "gone"), to = join(root, "to");
    mkdirSync(to);
    const file = process.env.LUCID_GUI_SETTINGS_FILE!;
    writeFileSync(file, JSON.stringify({ workspace: from, theme: "a" }));
    configureSettingsPath({ role: "owner", token: TOKEN });
    interface Job extends JobLike { name: string }
    let jobs: Job[] = [{ name: "one", target: { cwd: from } }];
    let full = false;
    const deps: FolderRunDeps<FolderState, Job> = {
      git: () => "git", lanes: async () => [],
      main: { folder: () => root, busy: () => null, hold: (work) => work(), restart: () => {} },
      settings: { load, save: (s) => save(Object.assign(load(), s)), undo: undoSettings, saved: async () => { jobs = [...jobs, { name: "two", target: { cwd: root } }]; const s = load(); s.theme = "b"; save(s); } },
      jobs: { load: () => jobs, save: (j) => { if (full) throw new Error("disk full"); jobs = j; } },
      sessions: async () => ({ moved: 0, failed: 0 }), ledger: () => 0, journal: { read: () => null, write: () => {} }, audit: () => {},
    };
    const run = (): Promise<unknown> => new FolderChanges().run({ from, to, mode: "point", rewrite: false }, deps);
    await run();
    expect(jobs.map((j) => [j.name, j.target.cwd])).toEqual([["one", to], ["two", root]]);
    expect(onDisk(file)).toEqual({ workspace: to, theme: "b" });
    writeFileSync(file, JSON.stringify({ workspace: from, theme: "a" }));
    jobs = [{ name: "one", target: { cwd: from } }];
    full = true;
    await run();
    expect(onDisk(file)).toEqual({ workspace: from, theme: "b" });
  });
});

describe("a file this process does not own", () => {
  test("damaged or old: read as it is, never repaired, moved or migrated", async () => {
    for (const role of ["sender", "reader"] as const) {
      const file = scratch({ theme: "good", keys: { SP_OLD: "sk-old-plain" } });
      configureSettingsPath(role === "reader" ? { role } : { role, url: url(1), token: TOKEN });
      expect(load().keys?.SP_OLD).toBe("sk-old-plain");
      writeFileSync(file, "{\"theme\":");
      expect(load().theme).toBe("good");
      configureSettingsPath(role === "reader" ? { role } : { role, url: url(1), token: TOKEN });
      writeFileSync(`${file}.bak`, JSON.stringify({ theme: "backup" }));
      expect(load().theme).toBe("backup");
      expect(readFileSync(file, "utf8")).toBe("{\"theme\":");
      expect(readdirSync(join(file, "..")).sort()).toEqual(["gui.json", "gui.json.bak"]);
    }
  });

  test("a reader cannot save", () => {
    const file = scratch({ theme: "a" });
    configureSettingsPath({ role: "reader" });
    expect(() => setDeveloperMode(true)).toThrow("only reads the settings");
    expect(onDisk(file)).toEqual({ theme: "a" });
  });

  test("the owner repairs it and then applies the change", async () => {
    const file = scratch({ theme: "good" });
    writeFileSync(`${file}.bak`, JSON.stringify({ theme: "good" }));
    writeFileSync(file, "{\"theme\":");
    const owner = await child("owner", file);
    asSender(owner.port);
    setDeveloperMode(true);
    await settingsSaved();
    expect(onDisk(file)).toEqual({ theme: "good", developerMode: true });
    expect(readdirSync(join(file, "..")).some((n) => n.startsWith("gui.json.corrupt-"))).toBe(true);
  });

  test("a second write of the same size in the same clock tick is seen", () => {
    const file = scratch({});
    configureSettingsPath({ role: "reader" });
    const tick = new Date();
    for (const theme of ["a", "b"]) {
      writeFileSync(file, JSON.stringify({ theme }));
      utimesSync(file, tick, tick);
      expect(load().theme).toBe(theme);
    }
  });

  test("damaged and without a good copy: a process that may not repair it does not start", async () => {
    const file = scratch({});
    for (const role of ["sender", "reader"] as const) {
      configureSettingsPath(role === "reader" ? { role } : { role, url: url(1), token: TOKEN });
      for (const bad of ["{\"asksageOnly\":true,", "[]", ""]) { writeFileSync(file, bad); expect(() => load()).toThrow("is damaged"); }
    }
    configureSettingsPath(null);
    const code = `await import(${JSON.stringify(new URL("./settings_store.ts", import.meta.url).href)}); console.log("started")`;
    const start = async (more: Record<string, string>): Promise<{ out: string; err: string; code: number }> => {
      const p = Bun.spawn([process.execPath, "-e", code], { env: { ...process.env, ...more } as Record<string, string>, stdout: "pipe", stderr: "pipe" });
      const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
      return { out: out.trim(), err, code: await p.exited };
    };
    const reader = await start({ LUCID_SETTINGS_OWNED: file });
    expect([reader.out, reader.code === 0]).toEqual(["", false]);
    expect(reader.err).toContain("start the part that keeps the settings first");
    expect((await start({ LUCID_SETTINGS_OWNED: `${file}.other` })).out).toBe("started");
    writeFileSync(`${file}.bak`, "{}");
    expect((await start({ LUCID_SETTINGS_OWNED: file })).out).toBe("started");
    expect(readFileSync(file, "utf8")).toBe("");
  }, 60_000);

  test("there, but not readable: an error in every part, never an empty profile", () => {
    const file = scratch();
    mkdirSync(file); // a folder in its place cannot be read, on every system and for every user
    for (const c of [null, { role: "owner", token: TOKEN }, { role: "reader" }, { role: "sender", url: url(1), token: TOKEN }] satisfies (SettingsPathConfig | null)[]) {
      configureSettingsPath(c);
      expect(() => load()).toThrow("exists but cannot be read");
    }
  });
});

test("the owner's own save keeps what arrived since it loaded", async () => {
  const file = scratch({ theme: "old", uiPrefs: { a: "1" } });
  const owner = await child("owner", file);
  asSender(owner.port);
  expect(await owner.tell("hold")).toBe("held");
  setSessionMode("s1", "search"); setDeveloperMode(true);
  await settingsSaved();
  expect(await owner.tell("release theme theirs")).toBe("saved");
  expect(onDisk(file)).toEqual({ theme: "theirs", uiPrefs: { a: "1" }, sessionModes: { s1: "search" }, developerMode: true });
});

test("children of an engine that takes part only read the same file, by any spelling, and keep one of their own", async () => {
  const file = scratch({ theme: "a" });
  const other = join(dirname(file), "own.json");
  const link = `${dirname(file)}-link`;
  symlinkSync(dirname(file), link, "junction");
  cleanup.push(() => rmSync(link, { recursive: true, force: true }));
  for (const same of [file, join(link, "gui.json")]) {
    const c = await child("env", same, { LUCID_SETTINGS_ROLE: "sender", LUCID_SETTINGS_OWNER_URL: url(1), LUCID_SETTINGS_TOKEN: TOKEN, SP_OTHER: other, SP_SAME: file });
    expect(JSON.parse(await c.line())).toMatchObject({ left: ["LUCID_SETTINGS_OWNED"], same: "this part of LUCID only reads the settings", other: "" });
  }
  expect(onDisk(file)).toEqual({ theme: "a" });
  expect(onDisk(other)).toEqual({ developerMode: true });
}, 60_000);

test.skip("a program that is started without an environment of its own does not get the token (waits for the shared hand-over)", async () => {
  const file = scratch({});
  const c = await child("env", file, { LUCID_SETTINGS_ROLE: "sender", LUCID_SETTINGS_OWNER_URL: url(1), LUCID_SETTINGS_TOKEN: TOKEN, SP_OTHER: join(dirname(file), "own.json") });
  expect(JSON.parse(await c.line())).toMatchObject({ inherited: "" });
});

describe("two processes", () => {
  test("neither has a role and both save: none of 600 settings is lost", async () => {
    const file = scratch({ kept: "yes" });
    const [a, b] = [await child("alone", file), await child("alone", file)];
    await Promise.all([a.tell("ready"), b.tell("ready")]); // both are up, so their saves run at the same time
    expect(await Promise.all([a.tell("write a 300"), b.tell("write b 300")])).toEqual(["wrote 300 failed 0", "wrote 300 failed 0"]);
    expect(Object.keys(onDisk(file)).length).toBe(601);
  }, 60_000);

  test("a key and a setting saved from settings that were loaded before the other's", async () => {
    const file = scratch({});
    const mine = load(), theirs = load();
    mine.keys = { OPENAI_API_KEY: "secret-made-up" };
    save(mine);
    theirs.theme = "dark";
    save(theirs);
    expect(load()).toMatchObject({ theme: "dark", keys: { OPENAI_API_KEY: "secret-made-up" } });
    delete mine.keys;
    save(mine);
    expect(load()).toEqual({ theme: "dark" });
  });

  test("while another program holds the file it is read and not written", async () => {
    const file = scratch({ theme: "dark" });
    const holder = Bun.spawn([process.execPath, "-e", `const { groupLockSync } = await import(${JSON.stringify(new URL("./common_lock.ts", import.meta.url).href)}); groupLockSync(${JSON.stringify(dirname(file))}, "settings-file", 1000); console.log("held"); setInterval(() => {}, 1000);`], { stdout: "pipe" });
    cleanup.push(async () => { holder.kill("SIGKILL"); await holder.exited; });
    await holder.stdout.getReader().read();
    const s = load();
    expect(s.theme).toBe("dark");
    s.theme = "light";
    expect(() => save(s)).toThrow("were not saved");
    expect(onDisk(file)).toEqual({ theme: "dark" });
  }, 20_000);

  test("1,000 changes each to different settings: none is lost", async () => {
    const file = scratch({ kept: "yes" });
    const owner = await child("owner", file);
    // This is about lost changes. On a loaded machine one of the thousand can outlast the usual five seconds.
    const a = await child("writer", file, { SP_URL: url(owner.port), SP_NAME: "a", SP_WAIT: "20000" });
    const [mine, theirs] = await Promise.all([owner.tell("write own 1000"), a.tell("write 1000")]);
    expect([mine, theirs]).toEqual(["wrote 1000 failed 0", "wrote 1000 failed 0"]);
    const s = onDisk(file);
    expect(Object.keys(s).length).toBe(2001);
    expect(s.kept).toBe("yes");
    for (let i = 0; i < 1000; i++) expect([s[`own${i}`], s[`a${i}`]]).toEqual([i, i]);
  }, 120_000);

  test("the owner killed again and again: what was confirmed is there, what failed is not, the file is always whole", async () => {
    const file = scratch({ kept: "yes" });
    let owner = await child("owner", file);
    const port = owner.port;
    const w = await child("writer", file, { SP_URL: url(port), SP_NAME: "a", SP_WAIT: "20000" });
    let done = false;
    const writing = w.tell("write 1000").finally(() => { done = true; });
    let kills = 0;
    while (!done && kills < 12) {
      const from = Object.keys(onDisk(file)).length;
      while (!done && Object.keys(onDisk(file)).length < from + 40) await Bun.sleep(1);
      if (done) break;
      owner.proc.kill("SIGKILL");
      await owner.proc.exited;
      kills++;
      expect(onDisk(file).kept).toBe("yes");
      owner = await child("owner", file, { SP_PORT: String(port) });
    }
    expect(await writing).toBe("wrote 1000 failed 0");
    expect(kills).toBeGreaterThan(5);
    const s = onDisk(file);
    for (let i = 0; i < 1000; i++) expect(s[`a${i}`]).toBe(i);
  }, 120_000);

  test("the owner killed for good: every later change fails clearly, nothing half is left", async () => {
    const file = scratch({});
    const owner = await child("owner", file);
    const w = await child("writer", file, { SP_URL: url(owner.port), SP_NAME: "a", SP_WAIT: "300" });
    const writing = w.tell("write 40");
    while (Object.keys(onDisk(file)).length < 10) await Bun.sleep(1);
    owner.proc.kill("SIGKILL");
    const [, wrote, failed] = /^wrote (\d+) failed (\d+)$/.exec(await writing)!.map(Number) as [number, number, number];
    expect(wrote + failed).toBe(40);
    expect(failed).toBeGreaterThan(0);
    expect(Object.keys(onDisk(file)).length).toBe(wrote);
    expect(await w.tell("error")).toBe(SETTINGS_OWNER_DOWN);
    expect(existsSync(`${file}.bak`)).toBe(true);
  }, 120_000);
});
