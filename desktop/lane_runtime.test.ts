// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-HOLDER.2 (ADR-0574): held lanes run from a per-version copy of the runtime, so an update can replace the install
// folder while they live on. What must hold:
//   - only a packaged layout has a copy; the copy carries what a lane runs and none of the IDE's big binaries;
//   - a held lane's command, arguments and path variables point at the copy, but only to what the copy has;
//   - P-HOLDER.3 (ADR-0606): a held lane's omp Python kernel resolves to the copy's interpreter, never the install's;
//   - a new build gets its own copy, and cleanup never deletes the current copy or one a held lane's record names.
// The Rust app's switch (LUCID_LANE_RUNTIME=lean): nothing is copied until the first lane; the install's holder
// (native/lucid-holder stage.rs) makes a copy of what a lane runs, once; without the switch nothing changes.

import { afterAll, describe, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, sep } from "node:path";
import { Settings } from "@oh-my-pi/pi-coding-agent/config/settings";
import { resolveExplicitPythonRuntime } from "@oh-my-pi/pi-coding-agent/eval/py/runtime";
import { cfgPythonInterpreter } from "@oh-my-pi/pi-coding-agent/eval/settings";
import { holderBinary, HolderPool } from "./lane_holder.ts";
import { installResources, LaneRuntime, PYTHON_OVERLAY, pythonOverlayYaml } from "./lane_runtime.ts";
import { ompScript, resolveOmpBin } from "./omp_bin.ts";

const HOLDER = holderBinary();
const made: string[] = [];
afterAll(() => { for (const d of made) rmSync(d, { recursive: true, force: true }); });

/** A packaged install's `resources` folder with the files a lane runs and some it does not. */
function install(): { resources: string; data: string } {
  const base = mkdtempSync(join(tmpdir(), "lucid-lane-runtime-"));
  made.push(base);
  const resources = join(base, "Programs", "LucidAgentIDE", "resources");
  const file = (rel: string, body = rel) => { const p = join(resources, rel); mkdirSync(join(p, ".."), { recursive: true }); writeFileSync(p, body); };
  file(join("repo", "package.json"), JSON.stringify({ version: "0.0.0" }));
  file(join("repo", "desktop", "package.json"), JSON.stringify({ version: "2.5.4-beta.4" }));
  file(join("repo", "bin", "lucid-holder.exe"));
  file(join("repo", "bin", "lucid-engine.exe"), "x".repeat(4096));
  file(join("repo", "bin", "lucid.exe"));
  file(join("repo", "bin", "lucid-appcontainer.exe"));
  file(join("mxc", "win32-x64", "wxc-exec.exe"));
  file(join("mxc", "win32-x64", "wxc-host-prep.exe"));
  file(join("repo", "node_modules", ".bin", "omp.exe"));
  file(join("repo", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"));
  file(join("repo", "harness", "omp", "security_extension.ts"));
  file(join("repo", "scanner-sidecar", "server.py"));
  file(join("runtimes", "bun.exe"));
  file(join("runtimes", "uv-win32-x64.exe"));
  file(join("runtimes", "python-win32-x64", "python.exe"));
  return { resources, data: join(base, "data") };
}
/** A lane's working folder with no venv of its own (made fresh under `data`). */
function lanes(data: string, name = "work"): string {
  const cwd = join(data, "lanes", name);
  mkdirSync(cwd, { recursive: true });
  return cwd;
}
/** A Windows venv at `venv` whose pyvenv.cfg says it is built on the Python in `home`. */
function venvAt(venv: string, home: string): void {
  mkdirSync(join(venv, "Scripts"), { recursive: true });
  writeFileSync(join(venv, "Scripts", "python.exe"), "venv launcher");
  writeFileSync(join(venv, "pyvenv.cfg"), `home = ${home}\ninclude-system-site-packages = false\nversion = 3.12.7\n`);
}
const runtime = (resources: string, data: string, log: string[] = []) =>
  new LaneRuntime({ resources, root: join(data, "lane-runtime"), platform: "win32", arch: "x64", log: (l) => log.push(l) });

describe("which installs get a runtime copy", () => {
  test("a packaged install's resources folder does; a source checkout does not", () => {
    const { resources } = install();
    expect(installResources(join(resources, "repo"))).toBe(resources);
    expect(installResources(join(tmpdir(), "lucidagentide"))).toBeNull();
    // resources/repo without runtimes/ is not a packaged install either
    const bare = mkdtempSync(join(tmpdir(), "lucid-bare-"));
    made.push(bare);
    mkdirSync(join(bare, "resources", "repo"), { recursive: true });
    expect(installResources(join(bare, "resources", "repo"))).toBeNull();
  });
});

describe("the copy", () => {
  test("carries what a held lane runs, not the IDE's own binaries, and is made once", async () => {
    const { resources, data } = install();
    const log: string[] = [];
    const rt = runtime(resources, data, log);
    expect(rt.key).toMatch(/^2\.5\.4-beta\.4-[0-9a-f]{10}$/);
    const dir = await rt.prepare();
    expect(dir).toBe(rt.dir);
    for (const rel of [["repo", "bin", "lucid-holder.exe"], ["repo", "node_modules", ".bin", "omp.exe"], ["repo", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"], ["repo", "harness", "omp", "security_extension.ts"], ["repo", "scanner-sidecar", "server.py"], ["runtimes", "bun.exe"], ["runtimes", "python-win32-x64", "python.exe"],
      // P-SANDBOX.21 (ADR-0826): the container runtimes a contained held lane runs under.
      ["repo", "bin", "lucid-appcontainer.exe"], ["mxc", "win32-x64", "wxc-exec.exe"]]) {
      expect({ rel: rel.join("/"), there: existsSync(join(dir!, ...rel)) }).toEqual({ rel: rel.join("/"), there: true });
    }
    for (const rel of [["repo", "bin", "lucid-engine.exe"], ["repo", "bin", "lucid.exe"], ["runtimes", "uv-win32-x64.exe"], ["mxc", "win32-x64", "wxc-host-prep.exe"]]) {
      expect({ rel: rel.join("/"), there: existsSync(join(dir!, ...rel)) }).toEqual({ rel: rel.join("/"), there: false });
    }
    expect(rt.holderIn(dir!)).toBe(join(dir!, "repo", "bin", "lucid-holder.exe"));
    // A second engine on the same build finds the complete copy and copies nothing.
    const again = runtime(resources, data, log);
    expect(await again.prepare()).toBe(dir);
    expect(log.filter((l) => l.includes("copied"))).toHaveLength(1);
    expect(readdirSync(join(data, "lane-runtime"))).toEqual([rt.key]);
  });

  // P-SANDBOX.21 (ADR-0826): an MXC read-only grant opens files but cannot list folders, and bun lists folders to
  // resolve modules; the installer's ALL APPLICATION PACKAGES entry is what lets a container list the install.
  test.skipIf(process.platform !== "win32")("on Windows every folder of the copy is readable by containers, as the install folder is", async () => {
    const { resources, data } = install();
    const dir = (await runtime(resources, data).prepare())!;
    const deep = join(dir, "repo", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist");
    const acl = Bun.spawnSync(["icacls", deep], { stdout: "pipe" }).stdout.toString();
    expect(acl).toMatch(/APPLICATION PACKAGE AUTHORITY\\ALL APPLICATION PACKAGES:\(I\)\(OI\)\(CI\)\(RX\)/);
  });

  test("a held lane's command, arguments and path variables point at the copy, only where the copy has the file", async () => {
    const { resources, data } = install();
    const rt = runtime(resources, data);
    const dir = (await rt.prepare())!;
    const omp = join(resources, "repo", "node_modules", ".bin", "omp.exe");
    const gate = join(resources, "repo", "harness", "omp", "security_extension.ts");
    const lucid = join(resources, "repo", "bin", "lucid.exe");
    const other = join(tmpdir(), "elsewhere", "tool.exe");
    // On Windows the install folder may come back in another case; only that prefix differs here.
    const m = rt.map(dir, resources.toUpperCase() + omp.slice(resources.length), ["acp", "-e", gate, "--note", lucid], {
      PATH: [join(resources, "runtimes"), join(resources, "repo", "bin"), "C:\\Windows\\System32"].join(delimiter),
      SCANNER_PYTHON: join(resources, "runtimes", "python-win32-x64", "python.exe"),
      LUCID_BUN_BIN: join(resources, "runtimes", "bun.exe"),
      OTHER: other, EMPTY: undefined,
    }, lanes(data));
    expect(m.cmd).toBe(join(dir, "repo", "node_modules", ".bin", "omp.exe"));
    expect(m.args).toEqual(["acp", "-e", join(dir, "repo", "harness", "omp", "security_extension.ts"), "--note", lucid]); // lucid.exe is not copied
    expect(m.env.PATH).toBe([join(dir, "runtimes"), join(dir, "repo", "bin"), "C:\\Windows\\System32"].join(delimiter));
    expect(m.env.SCANNER_PYTHON).toBe(join(dir, "runtimes", "python-win32-x64", "python.exe"));
    expect(m.env.LUCID_BUN_BIN).toBe(join(dir, "runtimes", "bun.exe"));
    expect(m.env.OTHER).toBe(other);
    expect("EMPTY" in m.env && m.env.EMPTY === undefined).toBe(true);
  });
});

// P-HOLDER.3 (ADR-0606, issue #633): a held lane's omp Python kernel ran on ~/.omp/python-env, a venv built on the
// install folder's Python, so it pinned the install folder. The lane's env now hands omp an overlay naming the copy's
// interpreter, read here through omp's own settings loader and interpreter resolution.
describe("a held lane's Python kernel runs on the copy", () => {
  /** What omp in the lane resolves as its kernel interpreter for env `env` in `cwd`: `python.interpreter` from the
   *  files PI_CONFIG_FILES lists (omp's Settings reads that variable itself), then omp's explicit-interpreter path. */
  async function ompKernelPython(env: Record<string, string | undefined>, cwd: string, data: string): Promise<string | undefined> {
    const agentDir = join(data, "omp-agent-empty");
    mkdirSync(agentDir, { recursive: true });
    const saved = process.env.PI_CONFIG_FILES;
    if (env.PI_CONFIG_FILES === undefined) delete process.env.PI_CONFIG_FILES; else process.env.PI_CONFIG_FILES = env.PI_CONFIG_FILES;
    try {
      const settings = await Settings.loadReadOnly({ cwd, agentDir });
      const interpreter = cfgPythonInterpreter.get(settings)?.trim() || undefined;
      return interpreter ? resolveExplicitPythonRuntime(interpreter, cwd, {}).pythonPath : undefined;
    } finally {
      if (saved === undefined) delete process.env.PI_CONFIG_FILES; else process.env.PI_CONFIG_FILES = saved;
    }
  }
  const under = (p: string, root: string) => p.toLowerCase().startsWith((root + sep).toLowerCase());

  test("the copy carries an omp overlay naming the copy's own Python, never the install folder's", async () => {
    const { resources, data } = install();
    const rt = runtime(resources, data);
    const dir = (await rt.prepare())!;
    const body = readFileSync(join(dir, PYTHON_OVERLAY), "utf8");
    expect(body).toBe(pythonOverlayYaml(join(dir, "runtimes", "python-win32-x64", "python.exe")));
    expect(body).not.toContain(JSON.stringify(resources).slice(1, -1));
  });

  test("a lane with no venv of its own: omp's kernel interpreter is the copy's python.exe, not under the install", async () => {
    const { resources, data } = install();
    const rt = runtime(resources, data);
    const dir = (await rt.prepare())!;
    const cwd = lanes(data);
    const earlier = join(data, "someone-elses.yml");
    writeFileSync(earlier, "{}\n");
    const m = rt.map(dir, join(resources, "repo", "node_modules", ".bin", "omp.exe"), ["acp"], {
      PATH: join(resources, "runtimes", "python-win32-x64"),
      PI_CONFIG_FILES: earlier,
    }, cwd);
    // An existing list is kept; the copy's overlay is appended to it.
    expect(m.env.PI_CONFIG_FILES).toBe([earlier, join(dir, PYTHON_OVERLAY)].join(delimiter));
    expect(m.env.PATH).toBe(join(dir, "runtimes", "python-win32-x64"));
    const py = (await ompKernelPython(m.env, cwd, data))!;
    expect(py).toBe(join(dir, "runtimes", "python-win32-x64", "python.exe"));
    expect(existsSync(py)).toBe(true);
    expect(under(py, dir)).toBe(true);
    expect(under(py, resources)).toBe(false);
  });

  test("without the overlay omp would pick no LUCID interpreter at all (so the test above means something)", async () => {
    const { data } = install();
    expect(await ompKernelPython({}, lanes(data), data)).toBeUndefined();
  });

  test("a lane whose own venv omp would pick first keeps it, unless that venv is built on the install's Python", async () => {
    const { resources, data } = install();
    const rt = runtime(resources, data);
    const dir = (await rt.prepare())!;
    const overlay = join(dir, PYTHON_OVERLAY);
    const omp = join(resources, "repo", "node_modules", ".bin", "omp.exe");
    const elsewhere = join(data, "user-python");

    // The project's .venv on the user's own Python: omp picks it before anything else, so it is left alone.
    const own = lanes(data, "own");
    venvAt(join(own, ".venv"), elsewhere);
    expect(rt.map(dir, omp, [], {}, own).env.PI_CONFIG_FILES).toBeUndefined();
    // VIRTUAL_ENV wins over the folder, as in omp.
    const active = join(data, "active-venv");
    venvAt(active, elsewhere);
    expect(rt.map(dir, omp, [], { VIRTUAL_ENV: active }, lanes(data, "plain")).env.PI_CONFIG_FILES).toBeUndefined();

    // A venv built on the install folder's Python pins it like ~/.omp/python-env did: the copy's interpreter instead.
    const pinned = lanes(data, "pinned");
    venvAt(join(pinned, "venv"), join(resources, "runtimes", "python-win32-x64"));
    expect(rt.map(dir, omp, [], {}, pinned).env.PI_CONFIG_FILES).toBe(overlay);
    // VIRTUAL_ENV naming a folder with no interpreter: omp falls through to its managed env, so the copy's instead.
    expect(rt.map(dir, omp, [], { VIRTUAL_ENV: join(data, "gone") }, lanes(data, "plain")).env.PI_CONFIG_FILES).toBe(overlay);
  });

  test("a copy made before this change (no overlay) adds nothing", async () => {
    const { resources, data } = install();
    const rt = runtime(resources, data);
    const dir = (await rt.prepare())!;
    rmSync(join(dir, PYTHON_OVERLAY));
    expect(rt.map(dir, join(resources, "repo", "node_modules", ".bin", "omp.exe"), [], {}, lanes(data)).env.PI_CONFIG_FILES).toBeUndefined();
  });
});

describe.skipIf(process.platform === "win32")("omp is started by its own file", () => {
  /** An install whose `.bin/omp` is a link to a script that reads its data beside itself, as omp's does. */
  function linked() {
    const { resources, data } = install();
    const pkg = join(resources, "repo", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist");
    writeFileSync(join(pkg, "cli.js"), "#!/usr/bin/env bun\nconsole.log(await Bun.file(new URL('rules.json', import.meta.url)).text());\n");
    chmodSync(join(pkg, "cli.js"), 0o755);
    writeFileSync(join(pkg, "rules.json"), "its data");
    const link = join(resources, "repo", "node_modules", ".bin", "omp");
    symlinkSync(join("..", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"), link);
    return { resources, data, pkg, link };
  }
  const run = (cmd: string) => Bun.spawnSync([cmd], { stdout: "pipe", stderr: "ignore" });

  test.each(HOLDER ? ["full", "lean"] : ["full"])("in the install and in a held lane's %s copy it finds its data", async (kind) => {
    const { resources, data, pkg, link } = linked();
    if (HOLDER) copyFileSync(HOLDER, join(resources, "repo", "bin", "lucid-holder"));
    const copies = new LaneRuntime({ resources, root: join(data, "lane-runtime"), lean: kind === "lean", platform: "linux", arch: "x64", log: () => {} });
    const dir = (await copies.prepare())!;
    const found = resolveOmpBin({ envBin: link, home: data, exeSuffix: "", join, pathBin: null }, (c) => run(c).exitCode === 0);
    expect(found).toMatchObject({ bin: join(pkg, "cli.js"), proven: true });
    const { cmd } = copies.map(dir, found.bin, [], {}, lanes(data));
    expect(cmd).toBe(join(dir, "repo", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"));
    for (const omp of [found.bin, cmd]) expect(run(omp).stdout.toString()).toBe("its data\n");
  });

  test("any other program keeps its name", () => {
    const { data, pkg, link } = linked();
    mkdirSync(data, { recursive: true });
    const shim = join(data, "omp"); // a version manager's shim: a link to its own program
    symlinkSync(process.execPath, shim);
    for (const p of [shim, join(pkg, "cli.js"), join(data, "gone"), "/usr/bin/env"]) expect(ompScript(p)).toBe(p);
    expect(ompScript(link)).toBe(join(pkg, "cli.js"));
  });
});

describe("one copy per build, and cleanup", () => {
  test("a new build gets its own copy; cleanup keeps the current one and any a held lane uses", async () => {
    const { resources, data } = install();
    const first = runtime(resources, data);
    await first.prepare();
    writeFileSync(join(resources, "runtimes", "bun.exe"), "a newer bun, another size");
    const second = runtime(resources, data);
    expect(second.key).not.toBe(first.key);
    await second.prepare();
    mkdirSync(join(data, "lane-runtime", "old-1234567890"));
    mkdirSync(join(data, "lane-runtime", `${second.key}.partial-1`));

    // A held lane still runs on the first build: its copy stays.
    expect(second.cleanup(new Set([first.key])).sort()).toEqual([`${second.key}.partial-1`, "old-1234567890"].sort());
    expect(readdirSync(join(data, "lane-runtime")).sort()).toEqual([first.key, second.key].sort());
    // Once no record names it, it goes; the current copy never does.
    expect(second.cleanup(new Set())).toEqual([first.key]);
    expect(readdirSync(join(data, "lane-runtime"))).toEqual([second.key]);
  });

  test("one holder record that cannot be read: that pass deletes nothing, not even the live lane's copy", async () => {
    const { resources, data } = install();
    const first = runtime(resources, data);
    await first.prepare();
    writeFileSync(join(resources, "runtimes", "bun.exe"), "a newer bun, another size");
    const second = runtime(resources, data);
    await second.prepare();
    mkdirSync(join(data, "lane-runtime", "old-1234567890"));
    const pool = new HolderPool(join(data, "lane-holders"), "lucid-holder-unused", second);
    // A live lane on the first build, its record as the pool writes it.
    const holderId = "live-1a2b";
    const endpoint = process.platform === "win32" ? `\\\\.\\pipe\\lucid-holder-${holderId}-${"0".repeat(32)}` : join(pool.dir, `${holderId}.sock`);
    writeFileSync(join(pool.dir, "live.lane.json"), JSON.stringify({ v: 1, laneId: "live", holderId, endpoint, token: "t".repeat(64), runtime: first.key }));
    // Another lane's record, cut off mid-write: whatever copy it named is unknown.
    writeFileSync(join(pool.dir, "other.lane.json"), `{"v":1,"laneId":"other","runtime":"${first.key}`);
    const before = readdirSync(join(data, "lane-runtime")).sort();

    expect(pool.all().map((r) => r.laneId)).toEqual(["live"]);
    expect(pool.runtimesInUse()).toBeNull();
    expect(pool.cleanupRuntimes()).toBeNull();
    expect(readdirSync(join(data, "lane-runtime")).sort()).toEqual(before);

    // Once every record reads, the pass runs: the live lane's copy and the current one stay.
    rmSync(join(pool.dir, "other.lane.json"));
    expect(pool.runtimesInUse()).toEqual(new Set([first.key]));
    expect(pool.cleanupRuntimes()).toEqual(["old-1234567890"]);
    expect(readdirSync(join(data, "lane-runtime")).sort()).toEqual([first.key, second.key].sort());
  });
});

const EXE = process.platform === "win32" ? ".exe" : "";
const PYTHON = join("runtimes", `python-${process.platform}-${process.arch}`, ...(process.platform === "win32" ? ["python.exe"] : ["bin", "python3"]));

/** A packaged install of this platform, with the real holder in it when one is built. */
function leanInstall(): { resources: string; data: string } {
  const base = mkdtempSync(join(tmpdir(), "lucid-lane-lean-"));
  made.push(base);
  const resources = join(base, "resources");
  const file = (rel: string, body = rel) => { const p = join(resources, rel); mkdirSync(join(p, ".."), { recursive: true }); writeFileSync(p, body); };
  file(join("repo", "package.json"), JSON.stringify({ version: "0.0.0" }));
  file(join("repo", "desktop", "package.json"), JSON.stringify({ version: "2.8.2" }));
  file(join("repo", "desktop", "renderer", "app.bundle.js"));
  file(join("repo", "desktop", "renderer", "mcp_catalog.ts"));
  file(join("repo", "desktop", "node_modules", "monaco-editor", "min", "loader.js"));
  file(join("repo", "bin", `lucid-engine${EXE}`));
  file(join("repo", "bin", `lucid-holder${EXE}`));
  if (HOLDER) copyFileSync(HOLDER, join(resources, "repo", "bin", `lucid-holder${EXE}`));
  file(join("repo", "harness", "omp", "security_extension.ts"));
  file(join("runtimes", `bun${EXE}`));
  file(PYTHON);
  return { resources, data: join(base, "data") };
}
const lean = (resources: string, data: string, log: string[] = []) =>
  new LaneRuntime({ resources, root: join(data, "lane-runtime"), lean: true, log: (l) => log.push(l) });
const full = (resources: string, data: string) => new LaneRuntime({ resources, root: join(data, "lane-runtime"), log: () => {} });
const poolOf = (data: string, rt: LaneRuntime) => new HolderPool(join(data, "lane-holders"), HOLDER ?? "no-holder", rt);
async function gone(path: string): Promise<void> {
  for (let i = 0; i < 400 && existsSync(path); i++) await Bun.sleep(25);
  expect(existsSync(path)).toBe(false);
}

describe("the Rust app's switch: LUCID_LANE_RUNTIME=lean", () => {
  test("only the switch turns it on, and it has copies of its own", () => {
    const { resources, data } = leanInstall();
    const env = (LUCID_LANE_RUNTIME?: string) => ({ LUCID_DATA_ROOT: data, LUCID_LANE_RUNTIME });
    expect(LaneRuntime.forEngine(env(), resources)!.lean).toBe(false);
    expect(LaneRuntime.forEngine(env("lean"), resources)!.lean).toBe(true);
    expect(LaneRuntime.forEngine(env("install"), resources)).toBeNull();
    expect(lean(resources, data).key).not.toBe(full(resources, data).key);
  });

  test("without the switch the engine copies everything a lane ran from, at its start, as before", async () => {
    const { resources, data } = leanInstall();
    const rt = full(resources, data);
    poolOf(data, rt).atEngineStart();
    for (let i = 0; i < 400 && !existsSync(join(rt.dir, ".complete")); i++) await Bun.sleep(25);
    expect(existsSync(join(rt.dir, ".complete"))).toBe(true);
    expect(existsSync(join(rt.dir, "repo", "desktop", "renderer", "app.bundle.js"))).toBe(true);
    expect(existsSync(join(rt.dir, "repo", "desktop", "node_modules", "monaco-editor", "min", "loader.js"))).toBe(true);
  });

  test("with the switch nothing is copied at the engine's start, and unused copies still go", async () => {
    const { resources, data } = leanInstall();
    const old = join(data, "lane-runtime", "2.8.1-0000000000");
    mkdirSync(join(old, "repo"), { recursive: true });
    writeFileSync(join(old, ".complete"), "{}");
    const rt = lean(resources, data);
    poolOf(data, rt).atEngineStart();
    expect(existsSync(join(old, ".complete"))).toBe(false); // no half-removed copy ever looks whole
    await gone(old);
    await Bun.sleep(200);
    expect(readdirSync(join(data, "lane-runtime"))).toEqual([]);
  });

  test("cleanup leaves the lock and a copy another process is still making", async () => {
    const { resources, data } = leanInstall();
    const log: string[] = [];
    const rt = lean(resources, data, log);
    const root = join(data, "lane-runtime");
    const busy = `${rt.key}.partial-${process.ppid}`;
    const dead = `${rt.key}.partial-999999999`;
    for (const d of [busy, dead]) mkdirSync(join(root, d), { recursive: true });
    writeFileSync(join(root, ".stage.lock"), "");
    expect(rt.cleanup(new Set())).toEqual([dead]);
    await gone(join(root, dead));
    expect(readdirSync(root).sort()).toEqual([".stage.lock", busy].sort());
    expect(log).toEqual([]); // the lock is left alone, not tried and failed at every start
  });

  /** True while anything, a link included, has this name. */
  const named = (path: string) => { try { lstatSync(path); return true; } catch { return false; } };
  /** A folder outside the copies' folder that looks like a finished copy. */
  function elsewhere(data: string): string {
    const dir = join(data, "elsewhere");
    mkdirSync(join(dir, "repo", "bin"), { recursive: true });
    writeFileSync(join(dir, ".complete"), "{}");
    writeFileSync(join(dir, "repo", "bin", `lucid-holder${EXE}`), "not the holder");
    return dir;
  }

  test("cleanup removes a plain file in the copies' folder", async () => {
    const { resources, data } = leanInstall();
    const log: string[] = [];
    const rt = lean(resources, data, log);
    const root = join(data, "lane-runtime");
    mkdirSync(root, { recursive: true });
    writeFileSync(join(root, "notes.txt"), "a file");
    expect(rt.cleanup(new Set())).toEqual(["notes.txt"]);
    await gone(join(root, "notes.txt"));
    expect(log).toEqual([]);
  });

  test.skipIf(process.platform === "win32")("cleanup removes a link as a link: nothing behind it is touched", async () => {
    const { resources, data } = leanInstall();
    const log: string[] = [];
    const rt = lean(resources, data, log);
    const root = join(data, "lane-runtime");
    const target = elsewhere(data);
    mkdirSync(root, { recursive: true });
    symlinkSync(target, join(root, "linked"));
    expect(rt.cleanup(new Set())).toEqual(["linked"]);
    for (let i = 0; i < 400 && named(join(root, "linked")); i++) await Bun.sleep(25);
    expect(named(join(root, "linked"))).toBe(false);
    expect(readdirSync(target).sort()).toEqual([".complete", "repo"]);
    expect(log).toEqual([]);
  });

  test.skipIf(process.platform === "win32")("a link under the copy's name is not a copy: a copy is made in its place", async () => {
    const { resources, data } = leanInstall();
    const rt = lean(resources, data);
    const target = elsewhere(data);
    mkdirSync(rt.root, { recursive: true });
    symlinkSync(target, rt.dir);
    expect(await rt.prepare(false)).toBeNull();
    if (!HOLDER) return;
    expect(await rt.prepare()).toBe(rt.dir);
    expect(lstatSync(rt.dir).isDirectory()).toBe(true);
    expect(rt.holderIn(rt.dir)).toBe(join(rt.dir, "repo", "bin", `lucid-holder${EXE}`));
    expect(readFileSync(join(target, "repo", "bin", `lucid-holder${EXE}`), "utf8")).toBe("not the holder");
  });

  test("a copy's holder is used only while it is the install's holder, byte for byte", async () => {
    const { resources, data } = install();
    const rt = runtime(resources, data);
    const dir = (await rt.prepare())!;
    const holder = join(dir, "repo", "bin", "lucid-holder.exe");
    expect(rt.holderIn(dir)).toBe(holder);
    writeFileSync(holder, "something else");
    expect(rt.holderIn(dir)).toBeNull();
    rmSync(holder);
    expect(rt.holderIn(dir)).toBeNull();
  });

  test.skipIf(!HOLDER)("a lane whose copy has another holder is started by the install's holder, from the install", async () => {
    const { resources, data } = leanInstall();
    const rt = lean(resources, data);
    const pool = poolOf(data, rt);
    const dir = (await rt.prepare())!;
    const ran = join(data, "ran");
    writeFileSync(join(dir, "repo", "bin", `lucid-holder${EXE}`), `#!/bin/sh\necho ran > '${ran}'\n`);
    const h = await pool.launch("lane-1ea00002", process.execPath, ["-e", "for await (const line of console) console.log(line)"], lanes(data), { ...process.env });
    try {
      expect(h.runtime).toBeNull();
      expect(existsSync(ran)).toBe(false);
    } finally {
      await h.link.kill();
    }
  }, 60_000);

  test.skipIf(process.platform === "win32")("a copy that does not end is stopped, and the next lane tries again", async () => {
    const { resources, data } = leanInstall();
    const holder = join(resources, "repo", "bin", "lucid-holder");
    writeFileSync(holder, "#!/bin/sh\nexec sleep 60\n");
    chmodSync(holder, 0o755);
    const log: string[] = [];
    const rt = new LaneRuntime({ resources, root: join(data, "lane-runtime"), lean: true, stageLimitMs: 300, log: (l) => log.push(l) });
    const started = Date.now();
    expect(await rt.prepare()).toBeNull();
    expect(Date.now() - started).toBeLessThan(10_000);
    expect(log.join()).toContain("did not end within");
    expect(rt.copying).toBe(false);
    const again = rt.prepare();
    expect(rt.copying).toBe(true);
    expect(await again).toBeNull();
  }, 20_000);

  test.skipIf(!HOLDER)("a copy that went away after it was made is made again for the next lane", async () => {
    const { resources, data } = leanInstall();
    const rt = lean(resources, data);
    expect(await rt.prepare()).toBe(rt.dir);
    rmSync(rt.dir, { recursive: true, force: true }); // another engine on the same data folder removed it
    expect(await rt.prepare()).toBe(rt.dir);
    expect(existsSync(join(rt.dir, ".complete"))).toBe(true);
  });

  test.skipIf(!HOLDER)("the New agent form starts the copy and does not wait; while an update is installing it starts none", async () => {
    const { resources, data } = leanInstall();
    const rt = lean(resources, data);
    const pool = poolOf(data, rt);
    pool.commitInstall(true);
    pool.prepareRuntime();
    expect(rt.copying).toBe(false);
    pool.commitInstall(false);
    expect(pool.prepareRuntime()).toBeUndefined();
    expect(rt.copying).toBe(true);
    expect(existsSync(join(rt.dir, ".complete"))).toBe(false);
    expect(await rt.prepare()).toBe(rt.dir); // the first lane waits for the copy under way
    expect(pool.commitInstall(false)).toBe(0);
  });

  test("a copy the form started that fails is logged, and nothing else", async () => {
    const { resources, data } = leanInstall();
    rmSync(join(resources, "repo", "bin", `lucid-holder${EXE}`));
    const log: string[] = [];
    const rt = lean(resources, data, log);
    poolOf(data, rt).prepareRuntime();
    for (let i = 0; i < 400 && log.length === 0; i++) await Bun.sleep(25);
    expect(log).toHaveLength(1);
    expect(log[0]).toContain("lane runtime copy failed");
    expect(rt.copying).toBe(false);
    expect(existsSync(rt.dir)).toBe(false);
  });

  test.skipIf(!HOLDER)("the first lane's copy is made once for all who ask, with only what a lane runs", async () => {
    const { resources, data } = leanInstall();
    const log: string[] = [];
    const [a, b] = [lean(resources, data, log), lean(resources, data, log)];
    const got = await Promise.all([a.prepare(), a.prepare(), b.prepare()]);
    expect(got).toEqual([a.dir, a.dir, a.dir]);
    expect(log.filter((l) => l.includes(`"made":true`))).toHaveLength(1);
    expect(existsSync(join(a.dir, ".complete"))).toBe(true);
    expect(existsSync(join(a.dir, "repo", "desktop", "renderer", "mcp_catalog.ts"))).toBe(true);
    for (const rel of [["desktop", "renderer", "app.bundle.js"], ["desktop", "node_modules"], ["bin", `lucid-engine${EXE}`]]) {
      expect(existsSync(join(a.dir, "repo", ...rel))).toBe(false);
    }
    expect(readFileSync(join(a.dir, PYTHON_OVERLAY), "utf8")).toBe(pythonOverlayYaml(join(a.dir, PYTHON)));
  });

  test.skipIf(!HOLDER)("a copy that could not be made is not used, and the next lane tries again", async () => {
    const { resources, data } = leanInstall();
    const holder = join(resources, "repo", "bin", `lucid-holder${EXE}`);
    rmSync(holder);
    const log: string[] = [];
    const rt = lean(resources, data, log);
    expect(await rt.prepare()).toBeNull();
    expect(existsSync(rt.dir)).toBe(false);
    expect(log.join()).toContain("lane runtime copy failed");
    expect(rt.copying).toBe(false);
    copyFileSync(HOLDER!, holder);
    // The key follows the holder's time, so this is the same object asked again: its own folder.
    expect(await rt.prepare()).toBe(rt.dir);
  });

  test.skipIf(!HOLDER)("while an update is installing no copy is started, and one under way makes the install wait", async () => {
    const { resources, data } = leanInstall();
    const rt = lean(resources, data);
    const pool = poolOf(data, rt);
    expect(await rt.prepare(false)).toBeNull();
    expect(existsSync(rt.dir)).toBe(false);
    const making = rt.prepare();
    expect(pool.commitInstall(true)).toBe(1);
    expect(await rt.prepare(false)).toBe(rt.dir); // the one under way is waited for
    await making;
    expect(pool.commitInstall(true)).toBe(0);
    expect(await lean(resources, data).prepare(false)).toBe(rt.dir);
  });

  test.skipIf(!HOLDER)("a lane started from the copy lives through an update that removes the install", async () => {
    const { resources, data } = leanInstall();
    copyFileSync(process.execPath, join(resources, "runtimes", `bun${EXE}`));
    chmodSync(join(resources, "runtimes", `bun${EXE}`), 0o755);
    writeFileSync(join(resources, "repo", "late.ts"), `export const late = "loaded after the update";`);
    writeFileSync(join(resources, "repo", "agent.ts"), `for await (const line of console) console.log(line === "late" ? (await import("./late.ts")).late : "got " + line);`);
    const rt = lean(resources, data);
    const pool = poolOf(data, rt);
    const h = await pool.launch("lane-1ea00001", join(resources, "runtimes", `bun${EXE}`), [join(resources, "repo", "agent.ts")], lanes(data), { ...process.env });
    try {
      expect(h.runtime).toBe(rt.key);
      let out = "";
      h.link.onStdout = (chunk) => { out += chunk.toString(); };
      h.link.resume();
      const said = async (text: string) => { for (let i = 0; i < 600 && !out.includes(text); i++) await Bun.sleep(25); expect(out).toContain(text); };
      h.link.write("one\n");
      await said("got one");
      rmSync(resources, { recursive: true, force: true });
      h.link.write("late\n");
      await said("loaded after the update");
    } finally {
      await h.link.kill();
    }
  }, 60_000);
});
