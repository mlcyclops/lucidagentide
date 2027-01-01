// Differential cases for desktop/port_guard.ts. Output: { <fn>: [{ input, output }] }.
// healthVerdict: an absent `body` key is TS undefined. ownerProbeSpec: the win32 cmd is recorded as
// "<powershell>" when it equals powershellExe() for this process's env (the Rust side compares against
// exe_path::powershell_exe with an empty env), so the fixture does not depend on the generating machine.
import { powershellExe } from "../../../../../desktop/exe_path.ts";
import {
  formatPortIncident, formatSquatter, healthVerdict, ownerProbeSpec, parseOwnerProbe, type HealthVerdict, type SquatterInfo,
} from "../../../../../desktop/port_guard.ts";

const N = "a3f1c9e2-per-launch";

export function cases(): unknown {
  const bodies: { nonce: string; httpOk: boolean; body?: unknown }[] = [
    { nonce: N, httpOk: true, body: { ok: true, nonce: N } },
    { nonce: N, httpOk: false },
    { nonce: N, httpOk: false, body: { ok: true, nonce: N } },
    { nonce: N, httpOk: true, body: { ok: true } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: null } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: "someone-elses" } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: 42 } },
    { nonce: N, httpOk: true, body: null },
    { nonce: N, httpOk: true },
    { nonce: N, httpOk: true, body: "ok" },
    { nonce: N, httpOk: true, body: 200 },
    { nonce: N, httpOk: true, body: true },
    { nonce: N, httpOk: true, body: ["ok"] },
    { nonce: N, httpOk: true, body: [] },
    { nonce: N, httpOk: true, body: { nonce: N } },
    { nonce: N, httpOk: true, body: { ok: false, nonce: N } },
    { nonce: N, httpOk: true, body: { ok: "true", nonce: N } },
    { nonce: N, httpOk: true, body: { ok: 1, nonce: N } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: N.toUpperCase() } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: [N] } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: "" } },
    { nonce: "", httpOk: true, body: { ok: true, nonce: "" } },
    { nonce: "nönce-😀", httpOk: true, body: { ok: true, nonce: "nönce-😀", extra: { deep: [1] } } },
    { nonce: N, httpOk: true, body: { ok: true, nonce: false } },
    { nonce: N, httpOk: true, body: {} },
  ];
  const verdicts = bodies.map((input) => ({ input, output: healthVerdict(input.nonce, input.httpOk, input.body) }));

  const squatters: (SquatterInfo | null)[] = [
    { pid: 40409, name: "bun", startedAt: "Wed Aug 27 09:14:02 2026", command: "bun server.ts" },
    { pid: 40409, name: null, startedAt: null, command: null },
    { pid: null, name: null, startedAt: null, command: null },
    null,
    { pid: 0, name: "", startedAt: "", command: "" },
    { pid: 1, name: "lucid-engine", startedAt: "2025-08-27T13:06:40.000Z", command: "C:\\x\\lucid-engine.exe --port 5319", parentPid: 28400 },
    { pid: -1, name: "ünïcode 😀", startedAt: "Mon Sep 7 08:00:00 2026", command: "a\nb" },
    { pid: 2147483647, name: "x", startedAt: null, command: "/usr/bin/x --token=redacted" },
    { pid: null, name: "only-name", startedAt: null, command: null, parentPid: null },
    { pid: 7, name: "tab\tname", startedAt: "t", command: "c" },
  ];
  const squatter = squatters.map((input) => ({ input, output: formatSquatter(input) }));

  const verdictsAll: HealthVerdict[] = ["ours", "foreign-missing-nonce", "foreign-wrong-nonce", "not-ready"];
  const incidents = squatters.map((observed, k) => ({
    port: [5319, 5320, 1, 65535, 0, 8080, 5319, 443, 80, 9111][k]!,
    productName: ["LUCID Agent IDE", "LucidCreator", "", "Lücid ü", "x", "LUCID", "a b", "p", "q", "r"][k]!,
    appVersion: ["1.14.1", "2.0.0-beta.3", "", "0", "9.9.9", "1", "1.2", "3", "4", "5"][k]!,
    platform: ["darwin", "win32", "linux", "", "freebsd", "darwin", "linux", "win32", "aix", "linux"][k]!,
    engineDescription: k % 2 ? "LUCID engine (bin/lucid-engine, creator flavor)" : "LUCID engine (bin/lucid-engine, agent flavor)",
    verdict: verdictsAll[k % 4]!,
    observed,
  }));
  const incident = incidents.map((input) => ({ input, output: formatPortIncident(input) }));

  const ps = powershellExe();
  const probes: [string, number][] = [
    ["win32", 5319], ["win32", 0], ["win32", 65535], ["darwin", 5320], ["linux", 5319], ["linux", 1], ["freebsd", 5319],
    ["aix", 5319], ["", 5319], ["Win32", 5319], ["Linux", 5319], ["darwin", 65535],
  ];
  const probe = probes.map(([platform, port]) => {
    const spec = ownerProbeSpec(platform, port);
    return { input: { platform, port }, output: spec && { cmd: spec.cmd === ps ? "<powershell>" : spec.cmd, args: spec.args } };
  });

  const win = (o: unknown): string => JSON.stringify(o);
  const stdouts: [string, string][] = [
    ["win32", win({ Id: 40409, ProcessName: "bun", StartTime: "2026-08-27T09:14:02.0000000-07:00", Path: "C:\\Users\\dev\\.bun\\bin\\bun.exe" })],
    ["win32", '[{"Id":40409,"ProcessName":"bun","StartTime":"\\/Date(1756300000000)\\/","Path":"C:\\\\bun.exe"},{"Id":999}]'],
    ["win32", win({ Id: 30984, ProcessName: "lucid-engine", StartTime: null, Path: "C:\\x\\lucid-engine.exe", ParentProcessId: 28400 })],
    ["win32", win({ Id: 20552, ProcessName: "bun", StartTime: "/Date(1756300000000)/", Path: "C:\\bun.exe", CommandLine: "C:\\bun.exe server.ts" })],
    ["win32", win({ Id: 1, ProcessName: "bun", StartTime: null, Path: "C:\\bun.exe", CommandLine: "" })],
    ["win32", win({ Id: 1, ProcessName: "bun", StartTime: null, Path: "", CommandLine: null })],
    ["win32", win({ Id: 1, StartTime: "/Date(-1)/" })],
    ["win32", win({ Id: 1, StartTime: "/Date(0)/" })],
    ["win32", win({ Id: 1, StartTime: "/Date(1000000000000000)/" })],
    ["win32", win({ Id: 1, StartTime: "/Date(-62198755200001)/" })],
    ["win32", win({ Id: 1, StartTime: "prefix /Date(86400000)/ suffix" })],
    ["win32", win({ Id: 1, StartTime: "/Date(1756300000000+0200)/" })],
    ["win32", win({ Id: 1, StartTime: "/Date()/" })],
    ["win32", win({ Id: 1, StartTime: "" })],
    ["win32", win({ Id: 1, StartTime: 12345 })],
    ["win32", win({ Id: 1, ProcessName: 5, Path: 7, ParentProcessId: "28400" })],
    ["win32", win({ Id: "40409", ProcessName: "bun" })],
    ["win32", win({ Id: 0, ProcessName: "System Idle" })],
    ["win32", win({ Id: 1e3, ProcessName: "exp" })],
    ["win32", win({ Id: 4, ProcessName: "dup", "ProcessName ": "space" })],
    ["win32", '{"Id":1,"Id":2,"ProcessName":"last-wins"}'],
    ["win32", "[]"],
    ["win32", "[null]"],
    ["win32", "[[{\"Id\":1}]]"],
    ["win32", "null"],
    ["win32", "42"],
    ["win32", "not json at all"],
    ["win32", "\"just a string\""],
    ["win32", '{"ProcessName":"bun"}'],
    ["win32", "  \n" + win({ Id: 9, ProcessName: "ünï 😀" }) + "\r\n"],
    ["win32", ""],
    ["linux", " 40409     1 Wed Aug 27 09:14:02 2026 bun server.ts --port 5319\n"],
    ["darwin", "312 77 Mon Sep  7 08:00:00 2026 /usr/local/bin/node dist/index.js"],
    ["darwin", "312 77 Mon Sep  7 08:00:00 2026 /usr/local/bin/node dist/index.js\n999 1 Tue Sep 8 08:00:00 2026 other"],
    ["linux", "1 0 Thu Jan  1 00:00:00 1970 /sbin/init"],
    ["linux", "5 1 a b c d e f"],
    ["linux", "5 1 a b c d e"],
    ["linux", "5 1 a\tb\tc\td\te\t\tcmd\twith\ttabs"],
    ["linux", "5 1 a b c d e /usr/bin/ x"],
    ["linux", "5 1 a b c d e C:\\tools\\bun.exe run"],
    ["linux", "5 1 a b c d e cmd\r\nnext line"],
    ["linux", "5 1 a b c d e cmd\r"],
    ["linux", "x 1 a b c d e cmd"],
    ["linux", "-5 1 a b c d e cmd"],
    ["linux", "007 010 a b c d e cmd"],
    ["linux", "40409"],
    ["linux", "ps: illegal option -- q"],
    ["linux", "  \n "],
    ["linux", "\n5 1 a b c d e cmd"],
    ["darwin", "5 1 Mon Sep  7 08:00:00 2026 /Applications/Ünï Côde.app/Contents/MacOS/Ünï"],
    ["freebsd", "40409 1 Wed Aug 27 09:14:02 2026 bun server.ts"],
    ["", "40409 1 Wed Aug 27 09:14:02 2026 bun server.ts"],
    ["Linux", "40409 1 Wed Aug 27 09:14:02 2026 bun server.ts"],
  ];
  const parse = stdouts.map(([platform, stdout]) => ({ input: { platform, stdout }, output: parseOwnerProbe(platform, stdout) }));

  return {
    healthVerdict: verdicts,
    formatSquatter: squatter,
    formatPortIncident: incident,
    ownerProbeSpec: probe,
    parseOwnerProbe: parse,
  };
}
