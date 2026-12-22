// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for lucid-shell's engine module: runs the TypeScript spec (desktop/*.ts, read-only) on
// fixed inputs and writes inputs + outputs as JSON next to this script. Regenerate with:
//   TZ=UTC bun native/fixtures/lucid-shell/engine/export.ts
// TZ=UTC is required: leftover_reaper parses ps `lstart` as local time; the Rust port runs ps with TZ=UTC0.

import { rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { formatPortIncident, formatSquatter, healthVerdict, ownerProbeSpec, parseOwnerProbe } from "../../../../desktop/port_guard.ts";
import { classifyPortHolder, orphanDialog, reapSpec } from "../../../../desktop/orphan_engine.ts";
import { parentWatchConfig } from "../../../../desktop/parent_watch.ts";
import { discoveryDir, discoveryPath, nonceDir, noncePath, parseDiscovery, parseNonceRecord, resolveNonceGroup } from "../../../../desktop/engine_discovery.ts";
import { engineRecordFromProbe, parseProcessList, planLeftovers, processListSpec, roleOf, strictDescendants, taskkillArgs, type ProcRow } from "../../../../desktop/leftover_reaper.ts";
import { engineDesktopDir, engineExeName, resolveEngineSpawn } from "../../../../desktop/engine_launch.ts";
import { flavorInfo, normalizeBuildFlavor, resolveBuildFlavor } from "../../../../desktop/build_flavor.ts";

if (process.env.TZ !== "UTC") throw new Error("run with TZ=UTC");
const out = (name: string, v: unknown): void => writeFileSync(join(import.meta.dir, name), JSON.stringify(v, null, 2) + "\n");
// JSON has no undefined: absent stays absent, null stays null.
const n = <T>(v: T | undefined): T | null => (v === undefined ? null : v);

// ---- port_guard ----
const healthCases: { nonce: string; ok: boolean; body: string }[] = [
  { nonce: "abc", ok: false, body: `{"ok":true,"nonce":"abc"}` },
  { nonce: "abc", ok: true, body: `{"ok":true,"nonce":"abc"}` },
  { nonce: "abc", ok: true, body: `{"ok":true,"nonce":"zzz"}` },
  { nonce: "abc", ok: true, body: `{"ok":true,"nonce":null}` },
  { nonce: "abc", ok: true, body: `{"ok":true}` },
  { nonce: "abc", ok: true, body: `{"ok":"true","nonce":"abc"}` },
  { nonce: "abc", ok: true, body: `{"ok":false,"nonce":"abc"}` },
  { nonce: "abc", ok: true, body: `{"ok":true,"nonce":7}` },
  { nonce: "abc", ok: true, body: `[{"ok":true,"nonce":"abc"}]` },
  { nonce: "abc", ok: true, body: `null` },
  { nonce: "abc", ok: true, body: `<html>sign in</html>` },
  { nonce: "abc", ok: true, body: `"abc"` },
  { nonce: "", ok: true, body: `{"ok":true,"nonce":""}` },
];
const parse = (t: string): unknown => { try { return JSON.parse(t); } catch { return t; } };
const probeOutputs: { platform: string; stdout: string }[] = [
  { platform: "linux", stdout: " 40409     1 Wed Aug 27 09:14:02 2026 bun server.ts --port 5319\n" },
  { platform: "darwin", stdout: "312 77 Mon Sep  7 08:00:00 2026 /usr/local/bin/node dist/index.js" },
  { platform: "linux", stdout: "  12  3 Mon Sep  7 08:00:00 2026 C:\\x\\lucid-engine.exe  --a b  \nsecond line" },
  { platform: "linux", stdout: "usage: ps [-AaCcEefhjlMmrSTvwXx]" },
  { platform: "linux", stdout: "   \n" },
  { platform: "freebsd", stdout: "1 1 Mon Sep  7 08:00:00 2026 x" },
  { platform: "win32", stdout: '[{"Id":40409,"ProcessName":"bun","StartTime":"\\/Date(1756300000000)\\/","Path":"C:\\\\Users\\\\dev\\\\.bun\\\\bin\\\\bun.exe"},{"Id":1}]' },
  { platform: "win32", stdout: '{"Id":5,"ProcessName":"lucid-engine","StartTime":"2026-08-27T09:14:02+02:00","Path":"C:\\\\a.exe","CommandLine":"\\"C:\\\\a.exe\\" --x","ParentProcessId":4}' },
  { platform: "win32", stdout: '{"Id":5,"StartTime":"/Date(-1000)/","CommandLine":"","Path":""}' },
  { platform: "win32", stdout: '{"Id":5,"StartTime":"","ParentProcessId":"9"}' },
  { platform: "win32", stdout: '{"ProcessName":"bun"}' },
  { platform: "win32", stdout: '{"Id":5.5,"ProcessName":"bun"}' },
  { platform: "win32", stdout: '{"Id":' },
  { platform: "win32", stdout: '[]' },
  { platform: "win32", stdout: '"text"' },
];
const squatters = [null, { pid: 9, name: "bun", startedAt: "Wed Aug 27 09:14:02 2026", command: "bun server.ts" }, { pid: null, name: null, startedAt: null, command: null }];
out("port_guard.json", {
  health: healthCases.map((c) => ({ ...c, verdict: healthVerdict(c.nonce, c.ok, parse(c.body)) })),
  ownerProbeSpec: [["win32", 5319], ["linux", 5319], ["darwin", 1], ["freebsd", 5319]].map(([p, port]) => ({ platform: p, port, spec: ownerProbeSpec(p as string, port as number) })),
  parseOwnerProbe: probeOutputs.map((c) => ({ ...c, info: parseOwnerProbe(c.platform, c.stdout) })),
  formatSquatter: squatters.map((s) => ({ observed: s, lines: formatSquatter(s) })),
  formatPortIncident: squatters.map((s) => {
    const input = { port: 5319, productName: "LucidAgentIDE", appVersion: "1.2.3", platform: "linux", engineDescription: "bun run desktop/dev.ts", verdict: "foreign-wrong-nonce" as const, observed: s };
    return { input, text: formatPortIncident(input) };
  }),
});

// ---- orphan_engine ----
const holders = [
  { observed: null, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "lucid-engine", startedAt: null, command: null }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: " LUCID-ENGINE.EXE ", startedAt: null, command: null }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "bun", startedAt: null, command: "/home/u/.bun/bin/bun run desktop/dev.ts" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "bun.exe", startedAt: null, command: "\"C:\\bun.exe\" run \"desktop\\dev.ts\"" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "x", startedAt: null, command: "C:\\Program Files\\L\\bin\\lucid-engine.exe --flag" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "x", startedAt: null, command: "/opt/l/bin/lucid-engine" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "x", startedAt: null, command: "/opt/l/bin/lucid-engine-helper" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "bun", startedAt: null, command: "bun server.ts" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "bun", startedAt: null, command: "bun run desktop/dev.tsx" }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "lucid-engine", startedAt: null, command: null, parentPid: 50 }, selfPid: 1, alive: [50] },
  { observed: { pid: 7, name: "lucid-engine", startedAt: null, command: null, parentPid: 50 }, selfPid: 1, alive: [] },
  { observed: { pid: 7, name: "lucid-engine", startedAt: null, command: null, parentPid: 1 }, selfPid: 1, alive: [1] },
  { observed: { pid: 1, name: "lucid-engine", startedAt: null, command: null }, selfPid: 1, alive: [] },
  { observed: { pid: null, name: "lucid-engine", startedAt: null, command: null }, selfPid: 1, alive: [] },
  { observed: { pid: 0, name: "lucid-engine", startedAt: null, command: null }, selfPid: 1, alive: [] },
];
out("orphan.json", {
  classify: holders.map((h) => ({ ...h, holder: classifyPortHolder(h.observed, h.selfPid, (p) => h.alive.includes(p)) })),
  reapSpec: [["win32", 42], ["linux", 42], ["darwin", 42]].map(([p, pid]) => ({ platform: p, pid, spec: reapSpec(p as string, pid as number) })),
  dialog: [
    { port: 5319, productName: "LucidAgentIDE", observed: { pid: 7, name: "lucid-engine", startedAt: "Mon Sep  7 08:00:00 2026", command: "/x/lucid-engine" }, evidence: "process name lucid-engine" },
    { port: 5320, productName: "LucidCreator", observed: { pid: 8, name: null, startedAt: null, command: null }, evidence: "command x" },
  ].map((i) => ({ input: i, dialog: orphanDialog(i) })),
});

// ---- parent_watch ----
const pw: [Record<string, string>, number][] = [
  [{}, 99], [{ LUCID_MAIN_PID: "4242" }, 99], [{ LUCID_MAIN_PID: "" }, 99], [{ LUCID_MAIN_PID: "not-a-pid" }, 99],
  [{ LUCID_MAIN_PID: "0" }, 99], [{ LUCID_MAIN_PID: "-7" }, 99], [{ LUCID_MAIN_PID: "12.5" }, 99], [{ LUCID_MAIN_PID: "99" }, 99],
  [{ LUCID_MAIN_PID: " 0x10 " }, 99], [{ LUCID_MAIN_PID: "1e3" }, 99], [{ LUCID_MAIN_PID: "9007199254740993" }, 99],
  [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "250" }, 99], [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "1" }, 99],
  [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "999999" }, 99], [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "250.9" }, 99],
  [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "-5" }, 99], [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "x" }, 99],
  [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "Infinity" }, 99], [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "" }, 99],
];
out("parent_watch.json", pw.map(([env, selfPid]) => ({ env, selfPid, config: parentWatchConfig(env, selfPid) })));

// ---- engine_discovery ----
const rec = { v: 1, pid: 10, port: 5319, nonce: "n1", version: "1.0.0", flavor: "agent", startedAt: "2026-12-01T00:00:00.000Z" };
const raws = [
  JSON.stringify({ ...rec, token: "t1" }), JSON.stringify(rec), JSON.stringify({ ...rec, token: " " }), JSON.stringify({ ...rec, v: 2, token: "t" }),
  JSON.stringify({ ...rec, pid: 1.5, token: "t" }), JSON.stringify({ ...rec, port: 70000, token: "t" }), JSON.stringify({ ...rec, port: 0 }),
  JSON.stringify({ ...rec, nonce: "  " }), JSON.stringify({ ...rec, flavor: 3 }), JSON.stringify({ ...rec, extra: 1 }),
  JSON.stringify({ ...rec, token: 5 }), "[1]", "null", "{", "", JSON.stringify({ ...rec, pid: "10" }),
  `{"v":1,"pid":10,"port":5319,"nonce":"n1","version":"1","flavor":"a","startedAt":"s","v":1}`,
];
const groupFile = "root:x:0:\nwheel:x:10:alex\nlucid:x:1234:a,b\nbad:x:notnum:\n";
const groups = [undefined, "", "  ", "1234", " 42 ", "lucid", "wheel", "nobody", "bad", "-1"];
const tmpGroup = join(import.meta.dir, ".group-tmp");
writeFileSync(tmpGroup, groupFile);
const resolveGroup = (s: string | undefined): { gid: number | null } | { error: string } => {
  try { return { gid: resolveNonceGroup(s, tmpGroup) }; } catch (e) { return { error: (e as Error).message.replace(tmpGroup, "<groupFile>") }; }
};
const envs: Record<string, string>[] = [{}, { LUCID_DATA_ROOT: "/data" }, { LUCID_DATA_ROOT: "/data", LUCID_DISCOVERY_NONCE_DIR: "/shared" }, { LUCID_DISCOVERY_NONCE_DIR: "/shared" }];
out("discovery.json", {
  home: process.env.HOME,
  dirs: envs.map((env) => ({ env, discoveryDir: discoveryDir(env), nonceDir: nonceDir(env), discoveryPath: discoveryPath("/d", 5319), noncePath: noncePath("/d", 5320) })),
  parse: raws.map((raw) => ({ raw, discovery: parseDiscovery(raw), nonceRecord: parseNonceRecord(raw) })),
  groupFile,
  groups: groups.map((spec) => ({ spec: n(spec), result: resolveGroup(spec) })),
});
rmSync(tmpGroup);

// ---- leftover_reaper ----
const T0 = Date.UTC(2026, 8, 3, 10, 4, 5);
const row = (pid: number, ppid: number, name: string, startedAt: number | null, extra: Partial<ProcRow> = {}): ProcRow => ({ pid, ppid, name, exe: null, command: `/opt/${name}`, startedAt, ...extra });
const tables: { name: string; platform: string; selfPid: number; rows: ProcRow[]; prev: { pid: number; startedAt: number; exe: string } | null }[] = [
  { name: "no record", platform: "linux", selfPid: 1, rows: [], prev: null },
  {
    name: "alive ours with tree", platform: "linux", selfPid: 900,
    rows: [row(100, 1, "lucid-engine", T0 + 2000, { command: "/opt/lucid-engine --x" }), row(101, 100, "omp", T0 + 3000), row(102, 101, "python3.12", T0 + 4000),
      row(103, 100, "bun", T0 - 10000), row(104, 103, "whisper-server", T0 + 5000), row(105, 100, "headroom", null), row(3, 100, "helper", T0 + 6000),
      row(900, 1, "electron", T0), row(901, 900, "lucid-engine", T0 + 1)],
    prev: { pid: 100, startedAt: T0, exe: "/opt/lucid-engine" },
  },
  {
    name: "same second child on posix", platform: "linux", selfPid: 900,
    rows: [row(100, 1, "lucid-engine", T0 + 900, { command: "/opt/lucid-engine" }), row(101, 100, "omp", T0 + 100)],
    prev: { pid: 100, startedAt: T0 + 900, exe: "/opt/lucid-engine" },
  },
  {
    name: "image prefix not a token", platform: "linux", selfPid: 900,
    rows: [row(100, 1, "lucid-engine", T0, { command: "/opt/lucid-engine2 --x" })], prev: { pid: 100, startedAt: T0, exe: "/opt/lucid-engine" },
  },
  {
    name: "start outside tolerance", platform: "linux", selfPid: 900,
    rows: [row(100, 1, "lucid-engine", T0 + 5001, { command: "/opt/lucid-engine" }), row(150, 100, "omp", T0 + 6000)], prev: { pid: 100, startedAt: T0, exe: "/opt/lucid-engine" },
  },
  {
    name: "gone with orphans", platform: "win32", selfPid: 900,
    rows: [row(200, 100, "omp.exe", T0 + 10, { exe: "C:\\omp.exe", command: null }), row(201, 200, "bun.exe", T0 + 20, { command: null }),
      row(202, 100, "old.exe", T0 - 1, { command: null }), row(203, 100, "x.exe", null, { command: null })],
    prev: { pid: 100, startedAt: T0, exe: "C:\\Lucid\\lucid-engine.exe" },
  },
  {
    name: "win32 case-insensitive image", platform: "win32", selfPid: 900,
    rows: [row(100, 1, "LUCID-ENGINE.EXE", T0 + 4999, { exe: "c:/lucid/LUCID-ENGINE.exe", command: null }), row(101, 100, "omp.exe", T0 + 4999, { command: null }),
      row(102, 100, "pythonw.exe", T0 + 4998, { command: null })],
    prev: { pid: 100, startedAt: T0, exe: "C:\\Lucid\\lucid-engine.exe" },
  },
  {
    name: "pid reused, orphans before stranger", platform: "win32", selfPid: 900,
    rows: [row(100, 1, "notepad.exe", T0 + 50000, { exe: "C:\\notepad.exe", command: null }), row(300, 100, "omp.exe", T0 + 100, { command: null }),
      row(301, 100, "child-of-stranger.exe", T0 + 60000, { command: null }), row(302, 300, "bun.exe", T0 + 200, { command: null })],
    prev: { pid: 100, startedAt: T0, exe: "C:\\Lucid\\lucid-engine.exe" },
  },
  {
    name: "pid reused by holder without start", platform: "win32", selfPid: 900,
    rows: [row(100, 1, "notepad.exe", null, { command: null }), row(300, 100, "omp.exe", T0 + 100, { command: null })],
    prev: { pid: 100, startedAt: T0, exe: "C:\\Lucid\\lucid-engine.exe" },
  },
  {
    name: "self tree excluded and low pids", platform: "linux", selfPid: 50,
    rows: [row(100, 1, "lucid-engine", T0, { command: "/opt/lucid-engine" }), row(50, 100, "electron", T0 + 1000), row(51, 50, "omp", T0 + 2000), row(4, 100, "sys", T0 + 1000)],
    prev: { pid: 100, startedAt: T0, exe: "/opt/lucid-engine" },
  },
  {
    name: "posix exe column exact", platform: "darwin", selfPid: 900,
    rows: [row(100, 1, "lucid-engine", T0, { exe: "/opt/lucid-engine", command: "/other" })],
    prev: { pid: 100, startedAt: T0, exe: "/opt/lucid-engine" },
  },
];
const psOut = "  4242     1 Wed Sep  3 10:04:05 2026 /opt/Lucid Agent/bin/lucid-engine --x\n" +
  "   12     4 Thu Feb 29 23:59:59 2024 bun\n" +
  "   13     4 Thu Foo 29 23:59:59 2024 bun\n" +
  "   14     4 Thu Feb 31 00:00:00 2024 C:\\a\\b.exe  x\n" +
  "garbage line\n" +
  "   15     4 Mon Jan  1 25:61:61 2024 /x\n";
const winOut = `[{"p":4,"pp":0,"n":"System","x":null,"c":null},{"p":9,"pp":4,"n":"x.exe","x":"","c":${T0},"t":12,"b":0},{"p":"10","pp":1},{"p":11,"pp":1,"n":5,"x":"C:\\\\y.exe","c":-1,"t":-1,"b":7.5},null,3]`;
out("reaper.json", {
  roleOf: ["lucid-engine.exe", "LUCID-ENGINE", "omp", "bun.exe", "whisper-server-cuda", "headroom.exe", "python", "pythonw.exe", "python3", "python3.12", "python3.x", "python312", "node", "lucid-engine.exe.exe"].map((name) => ({ name, role: roleOf(name) })),
  plans: tables.map((t) => ({ ...t, plan: planLeftovers(t.rows, t.prev, { selfPid: t.selfPid, platform: t.platform }), strict: t.rows.length ? strictDescendants(t.rows, t.rows[0]!, t.platform).map((r) => r.pid) : [] })),
  record: [
    { platform: "win32", pid: 5, row: row(5, 1, "e", 1234, { exe: "C:\\e.exe" }), cmd: "C:\\cmd.exe", at: 99 },
    { platform: "win32", pid: 5, row: null, cmd: "C:\\cmd.exe", at: 99 },
    { platform: "linux", pid: 5, row: row(5, 1, "e", null, { exe: "/e" }), cmd: "/bun", at: 99 },
  ].map((c) => ({ ...c, record: engineRecordFromProbe(c.platform, c.pid, c.row, c.cmd, c.at) })),
  listSpec: [["linux", null], ["darwin", 42], ["win32", null], ["win32", 42]].map(([p, pid]) => ({ platform: p, pid, spec: processListSpec(p as string, (pid ?? undefined) as number | undefined) })),
  parse: [{ platform: "linux", stdout: psOut }, { platform: "win32", stdout: winOut }, { platform: "win32", stdout: "{" }, { platform: "linux", stdout: "  " },
    { platform: "win32", stdout: `{"p":1,"pp":0,"n":"a","c":5}` }].map((c) => ({ ...c, rows: parseProcessList(c.platform, c.stdout) })),
  taskkill: taskkillArgs([1, 22, 333]),
});

// ---- engine_launch + build_flavor ----
const exists = (set: string[]) => (p: string): boolean => set.includes(p);
out("launch.json", {
  exeName: ["win32", "linux", "darwin"].map((p) => ({ platform: p, name: engineExeName(p as NodeJS.Platform) })),
  desktopDir: [
    { importMetaDir: "/r/desktop", execPath: "/r/bin/lucid-engine", existing: ["/r/desktop/renderer"] },
    { importMetaDir: "/$bunfs/root", execPath: "/r/bin/lucid-engine", existing: [] },
  ].map((c) => ({ ...c, dir: engineDesktopDir(c.importMetaDir, c.execPath, exists(c.existing)) })),
  spawn: [
    { packaged: true, repoRoot: "/r", bun: "/b/bun", platform: "linux", existing: ["/r/bin/lucid-engine"] },
    { packaged: true, repoRoot: "/r", bun: "/b/bun", platform: "linux", existing: [] },
    { packaged: false, repoRoot: "/r", bun: "/b/bun", platform: "linux", existing: ["/r/bin/lucid-engine"] },
  ].map((c) => ({ ...c, spawn: resolveEngineSpawn({ ...c, platform: c.platform as NodeJS.Platform, exists: exists(c.existing) }) })),
  flavor: [["creator", undefined], [" CREATOR ", undefined], ["creatr", undefined], ["", undefined], [undefined, undefined], ["agent", "creator"], ["creator", "  "], [undefined, " Creator"], [undefined, 7]].map(([env, pkg]) => ({
    env: n(env), pkg: n(pkg), flavor: resolveBuildFlavor(env === undefined ? {} : { LUCID_BUILD_FLAVOR: env as string }, pkg), info: flavorInfo(resolveBuildFlavor(env === undefined ? {} : { LUCID_BUILD_FLAVOR: env as string }, pkg)),
  })),
  normalize: ["creator", "Creator ", "x", ""].map((raw) => ({ raw, flavor: normalizeBuildFlavor(raw) })),
});
