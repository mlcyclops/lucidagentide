// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/lean_measure.test.ts: the rules of the measurement. They read no /proc, so they run everywhere.

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import {
  addSums, appProcesses, fold, graphicsOf, loadRefusal, type OldFile, oldSide, parseDrmFdinfo, parsePssKb,
  appEnv, duMb, header, limits, parseTicks, readFlags, renderTable, roleOf, shipRule, spread, startTimes, writeParts,
} from "./lean_measure.ts";

test("PSS is the Pss line, not the Pss_Anon or SwapPss next to it", () => {
  expect(parsePssKb("Rss:  900 kB\nPss:                 512 kB\nPss_Anon: 7 kB\nSwapPss: 9 kB\n")).toBe(512);
  expect(parsePssKb("")).toBeNull();
});

test("CPU ticks are its own and its reaped children's, whatever the process is called", () => {
  const fields = ["S", "1", "1", "1", "0", "-1", "0", "0", "0", "0", "0", "10", "20", "30", "40", "20", "0"];
  expect(parseTicks(`77 (a ) name) ${fields.join(" ")}`)).toBe(100);
});

const fdinfo = (gfx: number) =>
  `pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t12\ndrm-engine-capacity-gfx:\t2\ndrm-engine-gfx:\t${gfx} ns\ndrm-engine-compute:\t0 ns\n`;

test("an open graphics device without work counts as software", () => {
  expect(parseDrmFdinfo("pos:\t0\nflags:\t02\n")).toBeNull();
  expect(graphicsOf([parseDrmFdinfo(fdinfo(0))!])).toBe("software");
  expect(graphicsOf([])).toBe("software");
  expect(graphicsOf([parseDrmFdinfo(fdinfo(0))!, parseDrmFdinfo(fdinfo(5))!])).toBe("GPU (amdgpu)");
});

test("every process of the released and the Rust app has a part", () => {
  const electron = "/opt/LucidAgentIDE/lucidagentide-desktop";
  const cases: [string[], string][] = [
    [["/tmp/x/lucid-app"], "lucid-app"],
    [[electron, "--ozone-platform=wayland"], "electron main"],
    [[`${electron} --type=renderer --lang=C`], "electron page"],
    [[`${electron} --type=gpu-process`], "electron gpu"],
    [[`${electron} --type=utility --utility-sub-type=network.mojom.NetworkService`], "electron network"],
    [[`${electron} --type=zygote --no-zygote-sandbox`], "electron zygote"],
    [[`${electron} --type=utility --utility-sub-type=audio.mojom.AudioService`], "electron other"],
    [["/opt/LucidAgentIDE/chrome_crashpad_handler", "--database=x"], "electron other"],
    [["/r/bin/lucid-engine"], "engine"],
    [["/usr/bin/bun", "run", "desktop/dev.ts"], "engine"],
    [["bun", "/r/node_modules/.bin/omp", "acp", "-e", "/r/harness/omp/security_extension.ts"], "omp"],
    [["/usr/lib/oh-my-pi/bin/omp", "__omp_worker_daemon"], "omp"],
    [["/r/whisper/whisper-server", "-m", "m.bin"], "whisper-server"],
    [["/r/python3", "server.py"], "scanner"],
    [["/usr/bin/git", "status"], "other: git"],
  ];
  for (const [argv, role] of cases) expect([argv, roleOf(argv)]).toEqual([argv, role]);
});

test("the app is everything in the namespace but the harness and its helpers, detached processes too", () => {
  const p = (pid: number, ppid: number) => ({ pid, ppid, argv: ["x"] });
  // 1 harness, 2 compositor, 3 its child, 4 app, 5 the app's child, 6 detached (now under 1), 7 child of a
  // process that is gone.
  const all = [p(1, 0), p(2, 1), p(3, 2), p(4, 1), p(5, 4), p(6, 1), p(7, 99)];
  expect(appProcesses(all, 1, [2]).map((x) => x.pid)).toEqual([4, 5, 6, 7]);
});

test("the middle of three runs counts and the spread is kept", () => {
  expect(spread([30, 10, 20])).toEqual({ median: 20, min: 10, max: 30 });
  expect(spread([1, 2, 3, 10]).median).toBe(2.5);
});

test("a run under a load over 48 is refused", () => {
  expect(loadRefusal(48)).toBeNull();
  expect(loadRefusal(48.1)).toContain("over 48");
});

test("a part that one run did not see counts as none in that run", () => {
  const side = fold("new", [
    { graphics: "GPU (amdgpu)", values: { "pss:omp": 100 } },
    { graphics: "GPU (amdgpu)", values: {} },
    { graphics: "GPU (amdgpu)", values: {} },
  ]);
  expect(side.values["pss:omp"]).toEqual({ median: 0, min: 0, max: 100 });
});

test("the window of each side is its Electron processes or lucid-app, and the total is every part", () => {
  const v = addSums({ "pss:electron main": 1, "pss:electron page": 2, "pss:lucid-app": 4, "pss:omp": 8, windowMs: 100 });
  expect([v["pss:window"], v["pss:total"], v["cpu:total"]]).toEqual([7, 15, undefined]);
});

const one = (v: number) => ({ median: v, min: v, max: v });

test("no CPU number is printed for a side drawn in software, or in two ways", () => {
  const gpu = { label: "g", graphics: "GPU (amdgpu)", runs: 3, values: { "cpu:total": one(1.5), "pss:total": one(100) } };
  const soft = { ...gpu, label: "s", graphics: "software", values: { "cpu:total": one(77), "pss:total": one(200) } };
  const table = renderTable(soft, gpu);
  expect(table).toContain("| idle CPU %: total | not printed (software) | 1.5 |");
  expect(table).not.toContain("77");
  expect(renderTable(soft, soft)).toContain("| idle CPU % | not printed (software) | not printed (software) |");
  const mixed = fold("m", [{ graphics: "software", values: { "cpu:total": 3 } }, { graphics: "GPU (amdgpu)", values: { "cpu:total": 4 } }]);
  expect(renderTable(mixed, mixed)).toContain("not printed (mixed");
});

test("a total is a row of its own and no part is listed twice", () => {
  const side = fold("new", [{ graphics: "GPU (amdgpu)", values: addSums({ "pss:lucid-app": 4, "pss:omp": 8, "cpu:omp": 1 }) }]);
  const titles = renderTable(side, side).split("\n").map((l) => l.split("|")[1]?.trim());
  expect(titles.length).toBe(new Set(titles).size);
  expect(titles).toContain("PSS MB: · lucid-app");
  // The window has one row, under its long name; the sum is not listed again as a part.
  expect(titles).not.toContain("PSS MB: window");
});

test("the table shows the spread when the runs differ", () => {
  const side = fold("new", [10, 30, 20].map((n) => ({ graphics: "software", values: { windowMs: n } })));
  expect(renderTable(side, side)).toContain("20 (10 to 30)");
  const close = fold("new", [1.61, 1.62].map((n) => ({ graphics: "software", values: { windowMs: n } })));
  expect(renderTable(close, close)).toContain("| start to first window, ms | 1.6 | 1.6 |");
});

test("the old numbers come with their source, and their parts add up", () => {
  const file = JSON.parse(readFileSync(join(import.meta.dir, "lean_measure_old.json"), "utf8")) as OldFile;
  expect(file.source).not.toBe("");
  const v = file.values;
  const parts = Object.entries(v).filter(([k]) => k.startsWith("pss:electron "));
  expect(parts.reduce((n, [, x]) => n + x, 0)).toBe(v["pss:window"]!);
  // The source rounded its total, 1291 to "about 1,290".
  expect(Math.abs(addSums({ ...v, "pss:total": undefined as unknown as number })["pss:total"]! - v["pss:total"]!)).toBeLessThan(10);
  expect(oldSide(file).values["pss:omp"]).toEqual(one(408));
});

test("of the release's file rules the last one that matches decides", () => {
  const manifest = JSON.parse(readFileSync(join(import.meta.dir, "..", "desktop", "package.json"), "utf8")) as { build: { extraResources: { from: string; filter: string[] }[] } };
  const ships = shipRule(manifest.build.extraResources.find((r) => r.from === "..")!.filter);
  const kept = ["node_modules/.bin/omp", "node_modules/x/i.js", "desktop/a.ts", "desktop/node_modules/monaco-editor/min/vs/a.js", "bin/lucid-engine"];
  const dropped = ["node_modules/.bin/tsc", "node_modules/x/y.d.ts", "desktop/node_modules/a.ts", "scanner-sidecar/.venv/a", "native/a.rs"];
  expect(kept.filter((f) => !ships(f))).toEqual([]);
  expect(dropped.filter((f) => ships(f))).toEqual([]);
});

test("the command line: a package is not built, and one side alone needs a file for its numbers", () => {
  const pkg = readFlags(["--released", "/r/opt/LucidAgentIDE", "--app", "pkg/lucid-app"]);
  expect(pkg.app).toBe(resolve("pkg/lucid-app"));
  expect(pkg.build).toBe(false);
  // The release is measured beside the package, but is not the package's payload.
  expect(pkg.released).toBe(resolve("/r/opt/LucidAgentIDE"));
  expect(pkg.payload).toBeUndefined();

  const plain = readFlags(["--released", "/r"]);
  expect([plain.payload, plain.build, plain.only, plain.runs, plain.rest, plain.idle]).toEqual([resolve("/r"), true, undefined, 3, 105, 60]);
  expect(readFlags(["--payload", "/p", "--released", "/r", "--no-build"])).toMatchObject({ payload: resolve("/p"), build: false });

  expect(readFlags(["--only", "rust", "--app", "/pkg/lucid-app", "--json", "out.json"])).toMatchObject({ only: "rust", json: "out.json" });
  expect(readFlags(["--only", "electron", "--released", "/r", "--json", "o.json"]).build).toBe(false);
  expect(() => readFlags(["--only", "both", "--json", "o.json"])).toThrow("electron or rust");
  expect(() => readFlags(["--only", "electron", "--json", "o.json"])).toThrow("--released");
  expect(() => readFlags(["--only", "rust"])).toThrow("--json");
  expect(() => readFlags(["--app", "/pkg/lucid-app", "--payload", "/p"])).toThrow("--payload does not apply");
  expect(() => readFlags(["--runs", "0"])).toThrow("positive");
});

test("a package is started with nothing named for it and no bun on PATH; Electron gets this script's bun", () => {
  const env = appEnv({ bunDir: null, env: {} }, "/h", "/h/rt", "/tool/bun/bin");
  expect(Object.keys(env).sort()).toEqual(["HOME", "LANG", "PATH", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME"]);
  expect(env.PATH).toBe("/usr/local/bin:/usr/bin:/bin");
  expect(appEnv({ bunDir: "", env: {} }, "/h", "/h/rt", "/tool/bun/bin").PATH).toBe("/tool/bun/bin:/usr/local/bin:/usr/bin:/bin");
});

test("the closing sentences say what was measured: a package's folder, or the script's layout", () => {
  const pkg = limits({ packageDir: "/pkg", payload: false, sized: false, appMb: 40, parity: "p" }).join("\n");
  expect(pkg).toContain("the package in /pkg, started as it is");
  expect(pkg).toContain("that of this folder");
  expect(pkg).not.toContain("layout");
  expect(pkg).not.toContain("No Rust package");
  const layout = limits({ payload: true, sized: true, appMb: 40, parity: "p" }).join("\n");
  expect(layout).toContain("No Rust package was measured");
  expect(layout).toContain("a packaged layout made by this script with the release's runtimes");
  expect(layout).toContain("that of this layout");
  expect(limits({ payload: false, sized: false, appMb: 40, parity: "p" }).join("\n")).toContain("cannot be compared");
});

test("the rows after one chat turn stand beside the rows at rest", () => {
  const side = fold("s", [{ graphics: "software", values: { processes: 3, turnPssMB: 690.4, turnProcesses: 5, unpackedMB: 562 } }]);
  const table = renderTable(oldSide({ label: "o", source: "s", date: "d", host: "h", graphics: "software", values: {} }), side);
  expect(table).toContain("| processes at rest, count | - | 3 |");
  expect(table).toContain("| after one chat turn and 60 s of rest: PSS total, MB | - | 690 |");
  expect(table).toContain("| after one chat turn and 60 s of rest: processes, count | - | 5 |");
});

test("engine ready is taken from the start, also while the window is not there yet", async () => {
  const started = performance.now();
  let windowAt = 0;
  setTimeout(() => (windowAt = performance.now()), 400);
  const t = await startTimes(started, () => windowAt, async () => (performance.now() - started > 50 ? "up" : null));
  expect(t.engine).toBe("up");
  expect(t.windowMs).toBeGreaterThanOrEqual(390);
  expect(t.readyMs).toBeLessThan(300);
});

test.skipIf(process.platform === "win32")("the size of several folders is all of them, not the first", () => {
  const base = mkdtempSync(join(tmpdir(), "lean-du-"));
  try {
    for (const d of ["a", "b"]) {
      mkdirSync(join(base, d));
      writeFileSync(join(base, d, "f"), Buffer.alloc(2 * 1024 * 1024, 1));
    }
    const one = duMb(join(base, "a"));
    expect(duMb(join(base, "a"), join(base, "b"))).toBeCloseTo(2 * one, 1);
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
});

test("the script's layout carries a list of parts, so the app takes it for a package and not a broken one", () => {
  const resources = mkdtempSync(join(tmpdir(), "lean-parts-"));
  try {
    mkdirSync(join(resources, "repo", "desktop"), { recursive: true });
    writeFileSync(join(resources, "repo", "desktop", "dev.ts"), "engine");
    writeParts(resources, { "repo/desktop/dev.ts": "the engine", "repo/scanner-sidecar/server.py": "the scanner" });
    const list = JSON.parse(readFileSync(join(resources, "parts.json"), "utf8"));
    expect(list).toEqual({
      needs: { "repo/desktop/dev.ts": { what: "the engine", size: 6, sha256: new Bun.CryptoHasher("sha256").update("engine").digest("hex") } },
    });
  } finally {
    rmSync(resources, { recursive: true, force: true });
  }
});

test("without a run of the released app the report says that the old numbers are from the file", () => {
  const old: OldFile = { label: "o", source: "v1 on frmwrk", date: "2026-11-01", host: "frmwrk", graphics: "software", values: {} };
  const base = { tool: false, commit: "c", date: "d", host: "h", runs: 3, rest: 105, idle: 60, old, graphics: ["software", "software"] as [string, string] };
  const fromFile = header({ ...base, measuredOld: false }).join("\n");
  expect(fromFile).toContain("3 run(s) of the Rust app");
  expect(fromFile).toContain("Old numbers: v1 on frmwrk (2026-11-01, frmwrk), not measured in this run.");
  expect(header({ ...base, measuredOld: true })[0]).toContain("3 run(s) per side");
});

test("the first chat goes out once the engine answers, without waiting for the window", async () => {
  const started = performance.now();
  let windowAt = 0;
  setTimeout(() => (windowAt = performance.now()), 400);
  const t = await startTimes(started, () => windowAt, async () => "up", () => {}, async (engine) => ({ engine, windowSeen: windowAt }));
  expect(t.after).toEqual({ engine: "up", windowSeen: 0 });
  expect(t.windowMs).toBeGreaterThanOrEqual(390);
});
