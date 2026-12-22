// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for lucid-shell::os. Run: bun native/fixtures/lucid-shell/os/gen.ts (from the repo root).
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { externalHttpUrl, pluginSelfNavigation } from "../../../../desktop/navigation_policy.ts";
import { pluginOrigin } from "../../../../desktop/plugins/ports.ts";
import { adminBounds, adminNavigation } from "../../../../desktop/admin_window.ts";
import { assessPreviousRun } from "../../../../desktop/run_ledger.ts";
import { decideGpuAction, formatExitCode, gpuDeathLogLine, relaunchArgs } from "../../../../desktop/gpu_watchdog.ts";
import { crashDumpDirFor, nextMainPids, planDumpPrune } from "../../../../desktop/crash_dumps.ts";
import { attentionText, parseAttentionPrefs, wantsOsNotification } from "../../../../desktop/attention.ts";

const out = (name: string, v: unknown) => writeFileSync(join(import.meta.dir, name), JSON.stringify(v, null, 1) + "\n");

const urls = [
  "https://aistudio.google.com/apikey", "http://example.com", "HTTPS://Example.COM/A?b=1#c", "HtTp://x.y", "https://example.com:443/",
  "http://example.com:80/x", "http://example.com:8080", "https://user:pw@example.com/", "https://user@example.com/", "https://:pw@example.com/",
  "javascript:alert(1)", "JavaScript:alert(1)", "file:///etc/passwd", "FILE:///c:/x", "data:text/html,<b>x", "lucid://auth?t=1", "mailto:a@b.co",
  "https://example.com/\u0000", "https://example.com/ x", " https://example.com", "https://example.com\t", "https:\\\\example.com", "https://ex\\ample.com",
  "   ", "", "https://", "https:///x", "http:example.com", "https:example.com", "https:/example.com", "https://[::1]/", "http://[::1]:5319/x",
  "http://[2001:db8::1]:8080/", "http://localhost:5319/", "http://127.0.0.1:5319/api", "http://localhost:47200/home", "http://127.0.0.1:47899/",
  "http://127.0.0.1:47900/", "http://localhost:47199/", "http://LOCALHOST:47200/", "https://localhost:47200/", "http://localhost/", "http://0x7f.1:47200/",
  "http://127.1:47200/", "https://bücher.example/ü", "https://xn--bcher-kva.example/", "https://example.com/%zz", "https://example.com/a/../b",
  "https://example.com:65536/", "https://example.com:0/", "http://a b.com/", "https://example.com/\u007f", "https://example.com/\u00a0",
  "ftp://example.com/", "ws://example.com/", "http://%41.com/", "https://example.com?q=a b", "https://exa mple.com", "https://example.com#frag",
  "http://localhost:47200", "http://localhost:047200/", "http://localhost:+47200/", "http://1.2.3.4:47200/", "https://[::ffff:127.0.0.1]/",
];
const APP = new URL("http://127.0.0.1:5319/");
const PANEL = "http://localhost:47200";
out("urls.json", urls.map((u) => {
  const ext = externalHttpUrl(u);
  return { input: u, external: ext, plugin_origin: pluginOrigin(u), admin: adminNavigation(PANEL, u),
    open_outside_app: ext !== null && new URL(ext).origin !== APP.origin };
}));
const pairs: [string, string][] = [
  ["http://localhost:47200/home", "http://localhost:47200/settings"], ["http://localhost:47200/home", "https://example.com/"],
  ["http://localhost:5319/preview", "http://localhost:5319/preview/next"], ["http://localhost:47200/", "http://127.0.0.1:47200/"],
  ["http://localhost:47200/", "http://localhost:47201/"], ["", "http://localhost:47200/"], ["http://127.0.0.1:47899/a", "http://127.0.0.1:47899/b?c"],
  ["about:blank", "about:blank"], ["http://localhost:47200/", "HTTP://LOCALHOST:47200/x"],
];
out("self_nav.json", pairs.map(([from, to]) => ({ from, to, allowed: pluginSelfNavigation(from, to) })));

const screens = [{ x: 0, y: 0, width: 1920, height: 1080 }, { x: 1920, y: -200, width: 1280, height: 1024 }];
const boundsTexts = [null, "", "nope", "[]", "null", "{}", '{"width":1000,"height":700}', '{"width":719,"height":700}', '{"width":720,"height":480}',
  '{"width":20001,"height":700}', '{"width":20000,"height":20000}', '{"width":1000.5,"height":700}', '{"width":"1000","height":700}',
  '{"x":10,"y":20,"width":1000,"height":700}', '{"x":-961,"y":0,"width":1000,"height":700}', '{"x":-959,"y":0,"width":1000,"height":700}',
  '{"x":1880,"y":0,"width":1000,"height":700}', '{"x":1879,"y":0,"width":1000,"height":700}', '{"x":0,"y":1040,"width":1000,"height":700}',
  '{"x":0,"y":1039,"width":1000,"height":700}', '{"x":0,"y":-1,"width":1000,"height":700}', '{"x":2000,"y":-200,"width":1000,"height":700}',
  '{"x":5000,"y":5000,"width":1000,"height":700}', '{"x":10,"width":1000,"height":700}', '{"x":10.5,"y":3,"width":1000,"height":700}',
  '{"x":1e2,"y":0,"width":1e3,"height":7e2}', '{"width":1000,"height":700,"width":800}'];
out("admin_bounds.json", { screens, cases: boundsTexts.map((text) => ({ text, bounds: adminBounds(text, screens) })) });

const led = (o: Record<string, unknown>) => JSON.stringify({ version: 1, mainPid: 10, mainStartedAt: 1700000000000, port: 5319, appVersion: "1.2.3", engine: null, clean: false, ...o });
const ledgers = [null, "", "garbage", "null", "[]", led({}), led({ clean: true }), led({ mainPid: 99 }), led({ version: 2 }), led({ mainPid: 0 }),
  led({ mainPid: 1.5 }), led({ mainStartedAt: 0 }), led({ clean: "false" }), led({ port: 0 }), led({ port: 65536 }), led({ port: 65535 }),
  led({ port: 80.5 }), led({ appVersion: 7 }), led({ appVersion: undefined }), led({ engine: { pid: 5, startedAt: 1.5, exe: "/bin/x" } }),
  led({ engine: { pid: 5, startedAt: 1, exe: "" } }), led({ engine: { pid: -5, startedAt: 1, exe: "x" } }), led({ engine: "x" }), led({ engine: [] }),
  led({ engine: undefined }), led({ engine: { pid: 5, startedAt: 2, exe: "e", extra: 1 } })];
out("ledger.json", ledgers.map((text) => ({ text, self_pid: 99, previous: assessPreviousRun(text, 99) })));

const gpuDetails = [{ type: "GPU", reason: "crashed", exitCode: -1073741790 }, { type: "GPU", reason: "launch-failed" }, { type: "GPU", reason: "abnormal-exit", exitCode: 1 },
  { type: "GPU", reason: "killed" }, { type: "GPU", reason: "clean-exit", exitCode: 0 }, { type: "Utility", reason: "crashed" }, {}, { type: "GPU" }, { type: "GPU", reason: "crashed", exitCode: 70000 }];
const gpu = [];
for (const d of gpuDetails) for (const deathsBefore of [0, 1, 5]) for (const windowRendered of [false, true]) for (const sandboxOff of [false, true]) {
  const r = decideGpuAction(d, { deathsBefore, windowRendered, sandboxOff });
  gpu.push({ details: d, deaths_before: deathsBefore, window_rendered: windowRendered, sandbox_off: sandboxOff, ...r,
    log: r.action === "ignore" ? null : gpuDeathLogLine(d, r.deaths, r.action, "2026-01-02T03:04:05.000Z") });
}
const codes = [0, 1, 65535, 65536, -1, -1073741790, 3221225506, 1.5];
out("gpu.json", { decisions: gpu, exit_codes: codes.map((c) => ({ code: c, text: formatExitCode(c) })),
  relaunch: [[], ["a"], ["--disable-gpu-sandbox"], ["x", "--disable-gpu-sandbox", "y"]].map((argv) => ({ argv, out: relaunchArgs(argv) })) });

const dirCases: [string | undefined, string, string | undefined][] = [["/home/a/.config/LUCID", "linux", undefined], ["/home/a/.config/LUCID/", "linux", undefined],
  ["/home/a/../b/./LUCID", "darwin", undefined], ["rel/LUCID", "linux", undefined], [undefined, "linux", undefined], ["", "linux", undefined],
  ["C:\\Users\\a\\AppData\\Roaming\\LUCID-5320", "win32", "C:\\Users\\a\\AppData\\Local"], ["C:\\x\\LUCID", "win32", undefined],
  ["C:\\x\\LUCID", "win32", "relative"], ["/home/a/LUCID", "win32", "C:\\L"], ["\\\\srv\\share\\LUCID", "win32", "D:\\Local\\"]];
const now = 2_000_000_000_000, day = 86_400_000;
const prune = [
  { files: [], opts: {} },
  { files: [1, 2, 3, 4, 5, 6, 7].map((i) => ({ path: `/d/${i}.dmp`, mtimeMs: now - i * 1000 })), opts: {} },
  { files: [1, 2, 3, 4, 5, 6, 7].map((i) => ({ path: `/d/${i}.DMP`, mtimeMs: now - i * 1000, main: i === 7 })), opts: {} },
  { files: [{ path: "/d/a.dmp", mtimeMs: now - 15 * day, main: true }, { path: "/d/b.dmp", mtimeMs: now - day }, { path: "/d/main-pids", mtimeMs: 0 }], opts: {} },
  { files: [{ path: "/d/a.dmp", mtimeMs: now }, { path: "/d/b.dmp", mtimeMs: now }], opts: { keep: 0 } },
  { files: [{ path: "/d/a.dmp", mtimeMs: now - 10 }, { path: "/d/b.dmp", mtimeMs: now - 20 }], opts: { keep: -3, maxAgeMs: 15 } },
].map((c) => ({ ...c, deleted: planDumpPrune(c.files, { ...c.opts, now }) }));
const pidsCases: [string, number][] = [["", 5], ["1\n2\n", 3], ["  7 x 8\n\n-1 9 ", 10], [Array.from({ length: 60 }, (_, i) => String(i)).join("\n"), 99]];
out("crash.json", {
  now, dirs: dirCases.map(([u, p, l]) => ({ user_data: u ?? null, platform: p, local_app_data: l ?? null, dir: crashDumpDirFor(u, p, l) })),
  prune, main_pids: pidsCases.map(([prev, pid]) => ({ prev, pid, next: nextMainPids(prev, pid) })),
});

const prefsRaw: unknown[] = [null, undefined, "", "{bad", "[]", "{}", '{"enabled":false}', { sound: true }, { enabled: 1, sound: "yes" }, { kinds: [] },
  { kinds: { done: false, stuck: 0, failed: true } }, '{"enabled":true,"sound":true,"kinds":{"needs-approval":false}}', 42, true];
const kinds = ["needs-approval", "needs-input", "stuck", "done", "failed"];
const wants = [];
for (const kind of kinds) for (const notify of [true, false]) for (const focused of [false, true]) for (const viewing of [null, "L1", "L2"]) {
  const ev = { lane_id: "L1", lane_name: "A", kind: kind as never, at: 1, notify };
  for (const p of [parseAttentionPrefs(null), parseAttentionPrefs({ enabled: false }), parseAttentionPrefs({ kinds: { [kind]: false } })])
    wants.push({ kind, notify, focused, viewing, prefs: p, wants: wantsOsNotification(ev, p, { focused, viewingLaneId: viewing }) });
}
out("attention.json", {
  prefs: prefsRaw.map((raw) => ({ raw: raw === undefined ? null : raw, prefs: parseAttentionPrefs(raw) })),
  text: kinds.flatMap((kind) => ["An agent", "Bob", 'q"t'].map((name) => ({ kind, name, ...attentionText({ lane_id: "x", lane_name: name, kind: kind as never, at: 0, notify: true }) }))),
  wants,
});
