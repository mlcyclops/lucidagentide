// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The settings path (docs/parity/settings-path.md): what a change is, what the owner decides, and what a sender shows
// and reports. The owner's side runs in a second process (scripts/settings_path_child.ts), because settings_store.ts
// plays one part per process. Every file is in a temporary folder; the OS key store is a fake.

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { _setVaultBackendForTest, readVault, type OsKeyStore } from "./engine_vault.ts";
import { applySettings, diffSettings, SETTINGS_ELSEWHERE, SETTINGS_OWNER_DOWN, SETTINGS_TOKEN_HEADER, settingsOwner, type ChangeResult, type SettingsChange } from "./settings_path.ts";
import {
  addModelsSeen, configureSettingsPath, flushPendingSettings, load, lastModel, listMcpServers, reloadEnv, removeMcpServer, restoreSettings, save, setAsksage, setDeveloperMode, setKey, setLastModel,
  setMcpServerEnabled, setSessionMode, setUiPref, settingsSaved, upsertMcpServer, withSettingsSaved, type GuiSettings, type SettingsPathConfig,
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
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, "gui.json");
  if (settings) writeFileSync(file, JSON.stringify(settings));
  process.env.LUCID_GUI_SETTINGS_FILE = file;
  delete process.env.LUCID_ENGINE_VAULT_DIR;
  _setVaultBackendForTest(vault ? () => store : () => null);
  return file;
}
const onDisk = (file: string): any => JSON.parse(readFileSync(file, "utf8"));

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
const answer = async (handler: () => void): Promise<any> => (await withSettingsSaved(async () => { handler(); return Response.json({ ok: true }); })).json();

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
});

describe("the owner's route", () => {
  const post = (route: (r: Request) => Promise<Response>, body: unknown, token: string | null = TOKEN): Promise<Response> =>
    route(new Request("http://127.0.0.1:1/internal/settings/change", { method: "POST", headers: token ? { [SETTINGS_TOKEN_HEADER]: token } : {}, body: typeof body === "string" ? body : JSON.stringify(body) }));
  const message = (changes: unknown, more: object = {}): object => ({ v: 1, id: "m1", expires: Date.now() + 60_000, changes, ...more });

  test("refuses a wrong or missing token, and what is no message", async () => {
    let applied = 0;
    const route = settingsOwner({ token: TOKEN, apply: () => { applied++; return { result: "done" }; }, credentials: () => {} });
    for (const t of [null, "", "x".repeat(64)]) expect((await post(route, message([]), t)).status).toBe(403);
    for (const bad of ["{", "null", message([], { v: 2 }), message([], { id: "" }), message([], { expires: "soon" }), message({}), message([{}]), message([{ path: [] }]), message([{ path: ["a", "b"] }]), message([{ path: ["uiPrefs", "a", "b"] }]), message([{ path: ["uiPrefs", "__proto__"] }])]) {
      expect((await post(route, bad)).status).toBe(400);
    }
    expect(applied).toBe(0);
  });

  test("applies a repeated message once, a late one never, and tries a failed one again", async () => {
    const results: (ChangeResult | Error)[] = [new Error("disk full"), { result: "done" }];
    let applied = 0;
    const route = settingsOwner({ token: TOKEN, apply: () => { const r = results[applied++]!; if (r instanceof Error) throw r; return r; }, credentials: () => {} });
    expect((await post(route, message([], { expires: Date.now() - 1 }))).status).toBe(410);
    expect(applied).toBe(0);
    const failed = await post(route, message([]));
    expect([failed.status, ((await failed.json()) as { error: string }).error]).toEqual([500, "disk full"]);
    expect((await post(route, message([]))).status).toBe(200);
    expect((await post(route, message([], { expires: Date.now() - 1 }))).status).toBe(200);
    expect(applied).toBe(2);
  });

  test("reloads credentials before it answers, only when they changed", async () => {
    let reloaded = 0;
    const route = settingsOwner({ token: TOKEN, apply: () => ({ result: "done" }), credentials: async () => { await Bun.sleep(1); reloaded++; } });
    const send = async (id: string, path: string[], more: object = {}): Promise<number> => { await post(route, message(path.length ? [{ path, to: 1 }] : [], { id, ...more })); return reloaded; };
    expect(await send("a", ["theme"])).toBe(0);
    expect(await send("b", ["asksageBaseUrl"])).toBe(1);
    expect(await send("c", ["embeddings"])).toBe(2);
    expect(await send("d", [], { credentials: true })).toBe(3);
  });
});

describe("a sender", () => {
  test("shows its change at once, leaves the file to the owner, and is done when it is on disk", async () => {
    const file = scratch({ theme: "old", unknownToThisVersion: { keep: [1] } });
    const owner = await child("owner", file);
    asSender(owner.port);
    setDeveloperMode(true);
    expect(load().developerMode).toBe(true);
    expect(onDisk(file).developerMode).toBeUndefined();
    await settingsSaved();
    expect(onDisk(file)).toEqual({ theme: "old", unknownToThisVersion: { keep: [1] }, developerMode: true });
    expect(load().developerMode).toBe(true);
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
    asSender(await deadPort(), { waitMs: 200 });
    const start = Date.now();
    const failed = await Promise.all(["a", "b", "c"].map((t) => answer(() => { const s = load(); s.theme = t; save(s); })));
    expect(failed).toEqual(Array(3).fill({ ok: false, error: SETTINGS_OWNER_DOWN }));
    expect(Date.now() - start).toBeLessThan(600); // not 200 ms each
    expect(load().theme).toBe("old");
    expect(onDisk(file)).toEqual({ theme: "old" });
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

  test("an answer that is lost after the write is no failure, an owner that answers too late writes nothing", async () => {
    const file = scratch({ theme: "old" });
    let late = Promise.withResolvers<void>();
    let mode: "write and hang up" | "sleep" = "write and hang up";
    const seen: { expires: number }[] = [];
    const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const msg = await req.json() as { expires: number; changes: SettingsChange[] };
      seen.push(msg);
      if (mode === "sleep") { await late.promise; return Response.json({ v: 1, result: "expired", error: "late" }, { status: 410 }); }
      const s = onDisk(file); applySettings(s, msg.changes); writeFileSync(file, JSON.stringify(s));
      return new Response("", { status: 502 });
    } });
    cleanup.push(() => { late.resolve(); return srv.stop(true); });
    asSender(srv.port!, { waitMs: 200 });
    expect(await answer(() => { const s = load(); s.theme = "new"; save(s); })).toEqual({ ok: true });
    mode = "sleep";
    expect(await answer(() => { const s = load(); s.theme = "newer"; save(s); })).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
    expect(seen.at(-1)!.expires).toBeLessThan(Date.now());
    expect(load().theme).toBe("new");
  });

  test("puts back what it saved", async () => {
    const file = scratch({ workspace: "/old", recentWorkspaces: ["/old"] });
    const owner = await child("owner", file);
    asSender(owner.port);
    const before = load();
    save({ ...before, workspace: "/new" });
    await settingsSaved();
    expect(onDisk(file).workspace).toBe("/new");
    restoreSettings(before);
    await settingsSaved();
    expect(onDisk(file)).toEqual({ workspace: "/old", recentWorkspaces: ["/old"] });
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
  test("go into the vault and never into a message; the owner is told, also when nothing else changed", async () => {
    const file = scratch({ mcpServers: [] });
    const owner = await child("owner", file);
    const bodies: string[] = [];
    const tap = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const body = await req.text(); bodies.push(body);
      const { promise, resolve } = Promise.withResolvers<Response>();
      const up = request({ host: "127.0.0.1", port: owner.port, path: "/internal/settings/change", method: "POST", headers: { [SETTINGS_TOKEN_HEADER]: TOKEN, "content-type": "application/json" } }, (res) => { let t = ""; res.on("data", (d) => { t += d; }); res.on("end", () => resolve(new Response(t, { status: res.statusCode }))); });
      up.end(body);
      return promise;
    } });
    cleanup.push(() => tap.stop(true));
    asSender(tap.port!);
    const vault = join(file, "..", "lucid-engine-vault");
    cleanup.push(() => { delete process.env.SP_TEST_KEY; });

    expect(await answer(() => { setKey("SP_TEST_KEY", "sk-secret-1"); })).toEqual({ ok: true });
    expect(await owner.tell("reloads")).toBe("1");
    expect(load().keys?.SP_TEST_KEY).toBe("sk-secret-1");
    const mcp = upsertMcpServer({ name: "m", url: "https://m", token: "tok-secret-2" });
    await settingsSaved();
    expect(listMcpServers()[0]?.token).toBe("tok-secret-2");
    setMcpServerEnabled(mcp.id, false);
    await settingsSaved();
    expect(readVault(vault).secrets).toEqual({ "key:SP_TEST_KEY": "sk-secret-1", [`mcp:${mcp.id}`]: "tok-secret-2" });
    expect(onDisk(file).mcpServers).toEqual([{ id: mcp.id, name: "m", transport: "http", url: "https://m", enabled: false }]);
    removeMcpServer(mcp.id);
    setKey("SP_TEST_KEY", "");
    await settingsSaved();
    expect(readVault(vault).secrets).toEqual({});
    expect(bodies.length).toBeGreaterThan(3);
    expect(bodies.filter((b) => /secret-/.test(b))).toEqual([]);
    expect(readFileSync(file, "utf8")).not.toContain("secret-");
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

  test("a message that carries one is refused", async () => {
    const file = scratch({});
    const owner = await child("owner", file);
    for (const c of [{ path: ["keys"], to: { A: "x" } }, { path: ["mcpServers"], to: [{ id: "a", token: "x" }] }, { path: ["accounts", "p"], to: [{ id: "a", key: "x" }] }, { path: ["collabTurnCredential"], to: "x" }]) {
      const res = await fetch(url(owner.port), { method: "POST", headers: { [SETTINGS_TOKEN_HEADER]: TOKEN }, body: JSON.stringify({ v: 1, id: JSON.stringify(c).slice(0, 60), expires: Date.now() + 60_000, changes: [c] }) });
      expect(res.status).toBe(400);
    }
    expect(onDisk(file)).toEqual({});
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

  test("a change that was not saved is taken out of the environment again", async () => {
    scratch({});
    asSender(await deadPort(), { waitMs: 100 });
    cleanup.push(() => { delete process.env.ASKSAGE_BASE_URL; });
    expect((await answer(() => { setAsksage({ baseUrl: "https://a" }); })).ok).toBe(false);
    expect(process.env.ASKSAGE_BASE_URL).toBeUndefined();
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

test("children of an engine that takes part only read the same file, and keep one of their own", async () => {
  const file = scratch({ theme: "a" });
  const other = join(file, "..", "own.json");
  const c = await child("env", file, { LUCID_SETTINGS_ROLE: "sender", LUCID_SETTINGS_OWNER_URL: url(1), LUCID_SETTINGS_TOKEN: TOKEN, SP_OTHER: other });
  expect(JSON.parse(await c.line())).toEqual({ left: ["LUCID_SETTINGS_OWNED"], same: "this part of LUCID only reads the settings", other: "" });
  expect(onDisk(file)).toEqual({ theme: "a" });
  expect(onDisk(other)).toEqual({ developerMode: true });
});

describe("two processes", () => {
  test("1,000 changes each to different settings: none is lost", async () => {
    const file = scratch({ kept: "yes" });
    const owner = await child("owner", file);
    const a = await child("writer", file, { SP_URL: url(owner.port), SP_NAME: "a" });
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
