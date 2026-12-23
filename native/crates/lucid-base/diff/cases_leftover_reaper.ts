// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/leftover_reaper.ts, one record per line in their own fixture:
//   bun native/crates/lucid-base/diff/cases_leftover_reaper.ts
// TZ is forced to UTC0, the zone the Rust port asks ps for.

import * as lr from "../../../../desktop/leftover_reaper.ts";

// Both are read when a case runs, not at import.
process.env.TZ = "UTC";
delete process.env.SystemRoot;

// A lone surrogate becomes U+FFFD, as in the Rust port: serde_json cannot read one.
const json = (x: unknown) => JSON.parse(JSON.stringify(x === undefined ? null : x, (_, v) => (typeof v === "string" ? v.toWellFormed() : v)));
const rec = (i: unknown, o: unknown) => ({ in: json(i), out: json(o) });

type Row = { pid: number; ppid: number; name: string; exe: string | null; command: string | null; startedAt: number | null };
const row = (pid: number, ppid: number, name: string, exe: string | null, command: string | null, startedAt: number | null): Row => ({ pid, ppid, name, exe, command, startedAt });

// A small deterministic generator: many tables over few pids, so parents, holders and cycles collide.
let seed = 187;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;
const T0 = 1_790_000_000_000;
const pidPool = [0, 4, 5, 100, 101, 102, 103, 7000, 7001];
const exes = ["C:\\a\\lucid-engine.exe", "c:/A/LUCID-ENGINE.EXE", "C:\\x\\bun.exe", "/opt/lucid engine", null, ""];
const commands = ["/opt/lucid engine", "/opt/lucid engine --x", "/opt/lucid engine-old", "bun omp", null];
const times = [null, T0 - 10_000, T0 - 4000, T0, T0 + 999, T0 + 1000, T0 + 5000, T0 + 5001, T0 + 20_000];
const plans = [];
for (let i = 0; i < 250; i++) {
  const rows = Array.from({ length: next(7) }, () => row(pick(pidPool), pick(pidPool), pick(["lucid-engine.exe", "omp", "Python3.12.exe", "x"]), pick(exes), pick(commands), pick(times)));
  const prev = next(10) === 0 ? null : { pid: pick([100, 101, 7000]), startedAt: T0 + pick([0, 400, 999]), exe: pick(["C:\\a\\lucid-engine.exe", "/opt/lucid engine"]) };
  const o = { selfPid: pick([7000, 9999]), platform: pick(["win32", "linux", "darwin"]), toleranceMs: pick([undefined, 0, 100_000]) };
  const plan = lr.planLeftovers(rows, prev, o);
  plans.push(rec({ rows, prev, ...o, toleranceMs: o.toleranceMs ?? null }, { engineVerdict: plan.engineVerdict, targets: plan.targets.map((t: any) => ({ pid: t.pid, role: t.role, why: t.why })), strict: rows[0] ? lr.strictDescendants(rows, rows[0], o.platform).map((r: Row) => r.pid) : [] }));
}

const win = [
  "", "  ", "not json", "5", "null", "[]", "{}", "[1,null,\"s\",[]]",
  `{"p":100,"pp":50,"n":"lucid-engine.exe","x":"C:\\\\a\\\\lucid-engine.exe","c":${T0},"t":12,"b":0}`,
  `[{"p":4,"pp":0,"n":"System","x":null,"c":null},{"p":9,"pp":4,"n":5,"x":"","c":-1,"t":-1,"b":"3"},{"p":"9","pp":4},{"p":9}]`,
  "\uFEFF{\"p\":7,\"pp\":1,\"c\":0}\r\n",
  `[{"p":8,"pp":1,"n":"a\\ud800b"},{"p":9,"pp":1,"n":"\\udc00\\ud83d\\ude00"},{"p":10,"pp":1,"n":"\\\\ud800"},{"p":11,"pp":1,"n":"\\ud800\\ud800\\udc00"}]`,
];
const ps = [
  "", "\n\n", "junk", "  PID TTY",
  "  4242     1 Wed Sep  3 10:04:05 2026 /opt/Lucid Agent/bin/lucid-engine --x\n",
  "1 0 Thu Jan 1 0:0:0 1970 /sbin/init\n2 0 Thu FEB 29 23:59:59 2024 [kthreadd]\n3 2 x Foo 1 1:2:3 2026 C:\\bin\\x.exe a  b   \n4 2 x Mar 32 25:61:61 2026 roll",
  "5 1 Wed Sep 3 10:04:05 26 short-year", "6 1 Wed Sep 3 10:04 2026 no-seconds", "7 1 Wed Sep 3 10:04:05 2026 ", "8 1 Wed Dec 31 23:59:59 1999 /a/b/", "9 1 Wed Mar 1 00:00:00 2100 \u00a0x\u00a0y", "10 1 Wed Jan 15 12:00:00 2000 a\rb\n11 1 Wed Jan 15 12:00:00 2000 c",
];
const names = ["lucid-engine.exe", "LUCID-ENGINE", "omp", "OMP.EXE", "bun", "bunx", "whisper-server-cuda.exe", "headroom.exe", "python", "pythonw.exe", "python3", "python3.12", "python3.", "python2", "pythonx", "python3.1a", "", "x.exe.exe"];
const probeRow = row(5, 1, "bun.exe", "C:\\b\\bun.exe", "bun omp", T0);
const probes = ["win32", "linux"].flatMap((platform) => [null, probeRow, { ...probeRow, exe: null, startedAt: null }, { ...probeRow, exe: "" }].map((r) => ({ platform, row: r })));

const sections: Record<string, unknown[]> = {
  plan_leftovers: plans,
  parse_win: win.map((s) => rec(s, lr.parseProcessList("win32", s))),
  parse_ps: ps.map((s) => rec(s, lr.parseProcessList("linux", s))),
  role_of: names.map((n) => rec(n, lr.roleOf(n))),
  record: probes.map((p) => rec(p, lr.engineRecordFromProbe(p.platform, 5, p.row, "spawned cmd", 123.5))),
  list_spec: ["win32", "linux", "darwin"].flatMap((platform) => [undefined, 1, 4242].map((pid) => rec({ platform, pid: pid ?? null }, (({ cmd, args }) => ({ cmd, args }))(lr.processListSpec(platform, pid))))),
  taskkill_args: [[], [1], [100, 101, 4294967295]].map((p) => rec(p, lr.taskkillArgs(p))),
};
const body = Object.entries(sections).map(([k, records]) => `${JSON.stringify(k)}: [\n${records.map((r) => JSON.stringify(r)).join(",\n")}\n]`);
await Bun.write(new URL("../tests/fixtures/diff_leftover_reaper.json", import.meta.url).pathname, `{\n${body.join(",\n")}\n}\n`);
