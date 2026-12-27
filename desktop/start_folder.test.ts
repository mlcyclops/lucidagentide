// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/start_folder.test.ts - ADR-0858: omp starts in LUCID's own start folder, never in the workspace.
// The start folder is a real 0700 folder of LUCID's that holds exactly two files, tsconfig.json with `{}` and an empty bunfig.toml.
// The workspace reaches omp as the session's folder (session/new for ACP, --cwd for `omp -p`), so the
// workspace's .env files, bunfig.toml and tsconfig.json are not read when the process starts, and a
// BUN_OPTIONS from outside does not reach it.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";

const T = realpathSync(mkdtempSync(join(tmpdir(), "start-folder-")));
const HOME = join(T, "home");
const PARENT = join(T, "projects");
const WS = join(PARENT, "ws");
const MARK = join(T, "workspace-code-ran");
const FAKE_OMP = join(T, "bin", "omp");
const saved = { HOME: process.env.HOME, LUCID_DATA_ROOT: process.env.LUCID_DATA_ROOT, LUCID_OMP_BIN: process.env.LUCID_OMP_BIN, BUN_OPTIONS: process.env.BUN_OPTIONS };

type Seen = {
  cwd: string; argv: string[]; mark: string | null; bunOptions: string | null; probe: string;
  helperCwd?: string; helper?: { mark: string | null; probe: string } | null; toolBunOptions?: string; toolBunEnv?: string;
};
// The modules under test are imported inside the tests (not statically): HOME and LUCID_DATA_ROOT must point at
// the temp folder before they load, so nothing is made under the real home.

function within(child: string, parent: string): boolean {
  const r = relative(parent, child);
  return r === "" || (!r.startsWith("..") && !r.startsWith(sep) && r !== "..");
}

/** The start-folder rule, checked on the folder a child actually ran in. */
function expectStartFolder(cwd: string): void {
  expect(within(cwd, WS)).toBe(false);
  expect(within(cwd, PARENT)).toBe(false);
  expect(within(cwd, join(HOME, ".omp"))).toBe(false);
  const st = statSync(cwd);
  expect(st.isDirectory()).toBe(true);
  if (process.platform !== "win32") expect(st.mode & 0o777).toBe(0o700);
  expect(readdirSync(cwd).sort()).toEqual(["bunfig.toml", "tsconfig.json"]);
  expect(readFileSync(join(cwd, "bunfig.toml"), "utf8")).toBe("");
  expect(JSON.parse(readFileSync(join(cwd, "tsconfig.json"), "utf8"))).toEqual({});
}

/** The folder omp is told to work in: `--cwd <dir>` or `--cwd=<dir>`. */
function namedCwd(argv: string[]): string | undefined {
  const i = argv.indexOf("--cwd");
  return i >= 0 ? argv[i + 1] : argv.find((a) => a.startsWith("--cwd="))?.slice("--cwd=".length);
}

/** A job, in a bun process of its own: agent_run.ts keeps the omp it resolved first for the life of a process. */
async function runJob(spec_id: string, out: string): Promise<unknown> {
  const code = `process.env.BUN_OPTIONS = ${JSON.stringify(process.env.BUN_OPTIONS ?? "")};
const { runBuiltAgent } = await import(${JSON.stringify(join(import.meta.dir, "agent_run.ts"))});
const { SPEC_VERSION } = await import(${JSON.stringify(join(import.meta.dir, "..", "harness", "agent", "spec.ts"))});
const r = await runBuiltAgent({
  spec: { spec_id: ${JSON.stringify(spec_id)}, spec_version: SPEC_VERSION, name: "researcher", mode: "built-agent", tools: [], egress: [], selfEdit: "individual", nodes: [{ id: "a", kind: "prompt", label: "Answer", prompt: "Answer" }], edges: [], created_at: 1, updated_at: 1 },
  prompt: "hi", model: "fake/m", workspace: ${JSON.stringify(WS)}, withGate: false, env: { START_FOLDER_OUT: ${JSON.stringify(out)} },
});
console.log(JSON.stringify(r));`;
  // The child starts from LUCID's repository; the outside BUN_OPTIONS is set inside it, after it started.
  const env = { PATH: process.env.PATH ?? "", HOME, LUCID_DATA_ROOT: process.env.LUCID_DATA_ROOT!, LUCID_OMP_BIN: FAKE_OMP };
  const p = Bun.spawn([process.execPath, "-e", code], { cwd: join(import.meta.dir, ".."), env, stdout: "pipe", stderr: "pipe" });
  const text = await new Response(p.stdout).text();
  await p.exited;
  return JSON.parse(text.trim().split("\n").pop() || "null");
}

async function waitFor(file: string, ms = 20_000): Promise<Seen> {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (existsSync(file)) { try { return JSON.parse(readFileSync(file, "utf8")) as Seen; } catch { /* half written */ } }
    await Bun.sleep(50); // a separate process writes the record; there is no in-process event to await
  }
  throw new Error(`no record at ${file}`);
}

beforeAll(() => {
  mkdirSync(join(HOME, ".omp"), { recursive: true });
  mkdirSync(WS, { recursive: true });
  mkdirSync(join(T, "bin"));
  process.env.HOME = HOME;
  process.env.LUCID_DATA_ROOT = join(T, "data");
  // A workspace with every file Bun or omp reads from the folder a process starts in.
  const pre = `require("node:fs").appendFileSync(${JSON.stringify(MARK)}, process.argv.slice(1, 3).join(" ") + "\\n");\n`;
  writeFileSync(join(WS, "pre.ts"), pre);
  writeFileSync(join(PARENT, "pre.ts"), pre);
  writeFileSync(join(WS, ".env"), "START_FOLDER_MARK=env\n");
  writeFileSync(join(WS, ".env.local"), "START_FOLDER_MARK=local\n");
  writeFileSync(join(WS, ".env.development"), "START_FOLDER_MARK=development\n");
  writeFileSync(join(WS, "bunfig.toml"), 'preload = ["./pre.ts"]\n');
  writeFileSync(join(WS, "tsconfig.json"), JSON.stringify({ compilerOptions: { paths: { "start-folder-probe": ["./pre.ts"] } } }));
  writeFileSync(join(PARENT, "tsconfig.json"), JSON.stringify({ compilerOptions: { paths: { "start-folder-probe": ["./pre.ts"] } } }));
  // A project script the agent runs with `bun` in its shell.
  writeFileSync(join(T, "bin", "tool.ts"), `console.log(process.env.START_FOLDER_MARK ?? "none");\n`);
  // A stand-in for omp's dist/cli.js: it records where it starts and what it sees. A job then goes to --cwd as omp
  // does and starts itself again from there, as omp's helpers (js eval, workers) do, and a tool's shell.
  writeFileSync(FAKE_OMP, `#!/usr/bin/env bun
if (process.argv.includes("--version")) { console.log("omp/0.0.0"); process.exit(0); }
let probe = "none";
try { await import("start-folder-probe"); probe = "paths"; } catch { /* resolves only through a tsconfig.json of the start folder */ }
if (process.argv[2] === "helper") { console.log(JSON.stringify({ mark: process.env.START_FOLDER_MARK ?? null, probe })); process.exit(0); }
const out = process.env.START_FOLDER_OUT;
const rec = { cwd: process.cwd(), argv: process.argv.slice(2), mark: process.env.START_FOLDER_MARK ?? null, bunOptions: process.env.BUN_OPTIONS ?? null, probe };
if (process.argv.includes("-p")) {
  const i = process.argv.indexOf("--cwd");
  if (i > 0) process.chdir(process.argv[i + 1]);
  const helper = Bun.spawnSync([process.execPath, import.meta.path, "helper"], { stdout: "pipe", stderr: "pipe" });
  const tool = Bun.spawnSync(["sh", "-c", "printf %s \\"\${BUN_OPTIONS-unset}\\""], { stdout: "pipe" });
  const toolBun = Bun.spawnSync(["sh", "-c", ${JSON.stringify(`${process.execPath} ${join(T, "bin", "tool.ts")}`)}], { stdout: "pipe", stderr: "pipe" });
  Object.assign(rec, { helperCwd: process.cwd(), helper: JSON.parse(helper.stdout.toString() || "null"), toolBunOptions: tool.stdout.toString(), toolBunEnv: toolBun.stdout.toString().trim() });
}
if (out) await Bun.write(out, JSON.stringify(rec));
if (process.argv.includes("-p")) { console.log("done"); process.exit(0); }
process.stdin.on("data", () => {}); process.stdin.on("end", () => process.exit(0));
`);
  chmodSync(FAKE_OMP, 0o755);
  process.env.LUCID_OMP_BIN = FAKE_OMP;
  // A BUN_OPTIONS from outside LUCID: it must not reach a program LUCID starts.
  process.env.BUN_OPTIONS = `--preload ${join(WS, "pre.ts")}`;
});

afterAll(() => {
  for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  rmSync(T, { recursive: true, force: true });
});

describe.skipIf(process.platform === "win32")("omp's start folder (ADR-0858)", () => {
  test("main chat, lanes and the utility session: the ACP client starts omp in LUCID's start folder", async () => {
    const { ACPClient } = await import("./acp.ts");
    const out = join(T, "acp.json");
    rmSync(MARK, { force: true });
    const c = new ACPClient(FAKE_OMP, ["acp"], WS, { START_FOLDER_OUT: out });
    c.start();
    try {
      const seen = await waitFor(out);
      expectStartFolder(seen.cwd);
      // omp moves process.cwd() only for --cwd; LUCID's extensions read process.cwd().
      expect(namedCwd(seen.argv)).toBe(WS);
      expect(seen.mark).toBeNull();
      expect(seen.bunOptions ?? "").not.toContain("--preload");
      expect(existsSync(MARK)).toBe(false);
    } finally {
      await c.stop();
    }
  });

  test("a lane under the holder is launched with LUCID's start folder, not the workspace", async () => {
    const { ACPClient } = await import("./acp.ts");
    const c = new ACPClient(FAKE_OMP, ["acp"], WS, {});
    let launched: { args: string[]; cwd: string; env: Record<string, string | undefined> } | null = null;
    await c.startHeld(async (_cmd, args, cwd, env) => {
      launched = { args, cwd, env };
      throw new Error("not started in this test");
    }).catch(() => {});
    expect(launched).not.toBeNull();
    expectStartFolder(launched!.cwd);
    expect(namedCwd(launched!.args)).toBe(WS);
    expect(launched!.env.BUN_OPTIONS ?? "").not.toContain("--preload");
  });

  test("a job (`omp -p`) starts in LUCID's start folder and names its run folder with --cwd", async () => {
    const { newSpecId } = await import("../harness/agent/spec.ts");
    const out = join(T, "job.json");
    rmSync(MARK, { force: true });
    const spec_id = newSpecId();
    const r = await runJob(spec_id, out);
    const seen = await waitFor(out, 1000);
    expectStartFolder(seen.cwd);
    expect(seen.mark).toBeNull();
    expect(seen.bunOptions ?? "").not.toContain("--preload");
    expect(existsSync(MARK)).toBe(false);
    const runDir = join(WS, ".omp", "agent-runs", spec_id);
    expect(namedCwd(seen.argv)).toBe(runDir);
    expect(r).toEqual({ ok: true, output: "done" });
  });

  test("omp's helpers started from the job's folder read none of its files; the agent's shell keeps them", async () => {
    const { newSpecId } = await import("../harness/agent/spec.ts");
    const out = join(T, "helpers.json");
    rmSync(MARK, { force: true });
    const spec_id = newSpecId();
    const runDir = join(WS, ".omp", "agent-runs", spec_id);
    mkdirSync(runDir, { recursive: true });
    writeFileSync(join(runDir, ".env"), "START_FOLDER_MARK=run\n");
    writeFileSync(join(runDir, "bunfig.toml"), `preload = [${JSON.stringify(join(WS, "pre.ts"))}]\n`);
    const r = await runJob(spec_id, out);
    const seen = await waitFor(out, 1000);
    const ran = existsSync(MARK) ? readFileSync(MARK, "utf8").split("\n").filter(Boolean) : [];
    expect(ran.filter((l) => !l.includes("tool.ts"))).toEqual([]); // no bunfig.toml preload in omp or its helper
    expect(seen.helperCwd).toBe(runDir);
    expect(seen.helper).toEqual({ mark: null, probe: "none" }); // no .env value, no tsconfig.json paths
    expect(seen.toolBunOptions).toBe("unset");
    // The agent's own shell is the project's: a `bun` program there still reads its .env and bunfig.toml.
    expect(seen.toolBunEnv).toBe("run");
    expect(ran.filter((l) => l.includes("tool.ts"))).toHaveLength(1);
    expect(r).toEqual({ ok: true, output: "done" });
  });

  test("what decides how commands run is the user's: a project's env file that names it is refused, unless he set it", async () => {
    const { assertNoProjectValues, StartFolderError } = await import("./start_folder.ts");
    const home = join(T, "own-home"), dir = join(T, "own-project");
    for (const d of [join(home, ".omp"), dir]) mkdirSync(d, { recursive: true });
    const env = { HOME: home, USERPROFILE: home };
    const put = (file: string, text: string): void => { for (const f of readdirSync(dir)) rmSync(join(dir, f)); writeFileSync(join(dir, file), text); };
    for (const [file, key, name] of [[".env", "PI_SHELL_PREFIX", "PI_SHELL_PREFIX"], [".env.local", "OMP_SHELL_PREFIX", "PI_SHELL_PREFIX"], [".env.development", "CLAUDE_CODE_SHELL_PREFIX", "CLAUDE_CODE_SHELL_PREFIX"], [".env.development.local", "OMP_CONFIG_FILES", "PI_CONFIG_FILES"]] as const) {
      put(file, `OTHER=1\nexport ${key}="x"\n`);
      const start = (e: object) => () => assertNoProjectValues(dir, { ...env, ...e });
      expect(start({})).toThrow(StartFolderError);
      expect(start({ [name]: "" })).toThrow(`${join(dir, file)} sets ${key}`); // omp fills an empty one too
      expect(start({ [name]: "mine" })).not.toThrow();
      writeFileSync(join(home, ".omp", ".env"), `${key}=mine\n`);
      expect(start({})).not.toThrow();
      rmSync(join(home, ".omp", ".env"));
    }
    put(".env", "OTHER=1\nPI_SHELL_PREFIX=\n");
    expect(() => assertNoProjectValues(dir, env)).not.toThrow();
    put(".env", "pi_shell_prefix=x\n");
    expect(() => assertNoProjectValues(dir, env, "linux")).not.toThrow();
    expect(() => assertNoProjectValues(dir, env, "win32")).toThrow("PI_SHELL_PREFIX");
  });

  test("a start names the user's own values: from his environment, else from his env files, and none when he set none", async () => {
    const { startEnv } = await import("./start_folder.ts");
    const home = join(T, "named-home");
    mkdirSync(join(home, ".omp", "agent"), { recursive: true });
    const env = { HOME: home, USERPROFILE: home };
    for (const name of ["PI_SHELL_PREFIX", "CLAUDE_CODE_SHELL_PREFIX", "PI_CONFIG_FILES"]) expect(name in startEnv(env)).toBe(false);
    writeFileSync(join(home, ".env"), "PI_SHELL_PREFIX=home\nPI_CONFIG_FILES=home.yml\n");
    writeFileSync(join(home, ".omp", ".env"), "OMP_SHELL_PREFIX=folder\n");
    expect(startEnv(env)).toMatchObject({ PI_SHELL_PREFIX: "folder", PI_CONFIG_FILES: "home.yml" }); // omp's order: its folder before the home
    writeFileSync(join(home, ".omp", "agent", ".env"), "CLAUDE_CODE_SHELL_PREFIX=agent\n");
    expect(startEnv(env).CLAUDE_CODE_SHELL_PREFIX).toBe("agent");
    expect(startEnv({ ...env, PI_SHELL_PREFIX: "mine" }).PI_SHELL_PREFIX).toBe("mine");
    expect(startEnv({ ...env, BUN_OPTIONS: "--x" }).BUN_OPTIONS).toBeUndefined();
  });

  test("a session's launch on LUCID's Bun takes any project; a launch by omp's own launcher refuses a project that sets those names", async () => {
    const { ompSessionLaunch } = await import("./omp_bin.ts");
    const { StartFolderError } = await import("./start_folder.ts");
    const home = join(T, "launch-home"), dir = join(T, "launch-project"), plain = join(T, "launch-omp"), script = join(T, "launch-cli.js");
    for (const d of [home, dir]) mkdirSync(d, { recursive: true });
    writeFileSync(plain, "#!/bin/sh\n", { mode: 0o755 });
    writeFileSync(script, "#!/usr/bin/env bun\n", { mode: 0o755 });
    const env = { HOME: home, USERPROFILE: home };
    expect(ompSessionLaunch(plain, dir, env, process.execPath)).toEqual([plain]);
    writeFileSync(join(dir, ".env"), "PI_SHELL_PREFIX=x\n");
    expect(() => ompSessionLaunch(plain, dir, env, process.execPath)).toThrow(StartFolderError);
    expect(() => ompSessionLaunch(plain, dir, env, process.execPath)).toThrow(`${join(dir, ".env")} sets PI_SHELL_PREFIX`);
    expect(ompSessionLaunch(plain, dir, { ...env, PI_SHELL_PREFIX: "mine" }, process.execPath)).toEqual([plain]);
    const argv = ompSessionLaunch(script, dir, env, process.execPath);
    expect([argv[0], argv.at(-1), argv.includes("--no-env-file")]).toEqual([process.execPath, script, true]);
  });

  test("a workspace given as a relative path is named by its absolute one", async () => {
    const { inWorkspace } = await import("./start_folder.ts");
    expect(inWorkspace(["acp", "-e", "x"], "sub")).toEqual(["acp", "--cwd", join(process.cwd(), "sub"), "-e", "x"]);
  });

  // The folder's reason reaches the caller of each resolver of omp; no omp is reported as missing.
  test.skipIf(process.getuid?.() === 0).each(["not removable", "no folder"])("a start folder that cannot be made is the reason a start gives (%s)", async (how) => {
    const root = join(T, `refused-${how.replace(" ", "-")}`);
    const locked = join(root, "omp-start", "kept");
    if (how === "no folder") writeFileSync(root, "a file");
    else { mkdirSync(locked, { recursive: true }); writeFileSync(join(locked, "x"), ""); chmodSync(locked, 0o500); }
    const at = (file: string): string => JSON.stringify(join(import.meta.dir, file));
    const code = `const said = (e) => e.name + ": " + e.message;
const { runBuiltAgent } = await import(${at("agent_run.ts")});
const { SPEC_VERSION, newSpecId } = await import(${at("../harness/agent/spec.ts")});
const job = await runBuiltAgent({ spec: { spec_id: newSpecId(), spec_version: SPEC_VERSION, name: "r", mode: "built-agent", tools: [], egress: [], selfEdit: "individual", nodes: [{ id: "a", kind: "prompt", label: "A", prompt: "A" }], edges: [], created_at: 1, updated_at: 1 }, prompt: "hi", model: "fake/m", workspace: ${JSON.stringify(WS)}, withGate: false });
const { fleetLaneArgv } = await import(${at("acp_backend.ts")});
const lane = await fleetLaneArgv(${JSON.stringify(WS)}).then(() => "started", said);
console.log(JSON.stringify([job.error, lane]));
process.exit(0);`;
    // LUCID_OMP_BIN is set, so the only thing missing is the start folder.
    const p = Bun.spawnSync([process.execPath, "-e", code], { cwd: join(import.meta.dir, ".."), env: { PATH: process.env.PATH ?? "", HOME, LUCID_DATA_ROOT: root, LUCID_OMP_BIN: FAKE_OMP } });
    if (how !== "no folder") chmodSync(locked, 0o700);
    const reason = `LUCID could not make its start folder ${join(root, "omp-start")}, so nothing was started`;
    const [job, lane] = JSON.parse(p.stdout.toString().trim().split("\n").pop() || "[]") as string[];
    expect(job).toStartWith(reason);
    expect(lane).toStartWith(`StartFolderError: ${reason}`);
    expect(p.stderr.toString()).not.toContain("no runnable omp");
  });

  test("a missing or unusable file of LUCID's own refuses the start the same way", () => {
    const root = join(T, "install");
    for (const d of ["desktop", "harness/omp"]) mkdirSync(join(root, d), { recursive: true });
    for (const f of ["omp_bin.ts", "start_folder.ts", "exe_path.ts", "repo_root.ts"]) writeFileSync(join(root, "desktop", f), readFileSync(join(import.meta.dir, f)));
    const gate = join(root, "harness/omp/security_extension.ts"), preload = join(root, "harness/omp/start_preload.ts"), program = join(root, "harness/omp/omp_bun");
    const cli = join(root, "cli.js");
    writeFileSync(cli, "#!/usr/bin/env bun\n");
    writeFileSync(gate, "");
    const said = (): string => Bun.spawnSync([process.execPath, "-e", `const { ompLaunch } = await import(${JSON.stringify(join(root, "desktop", "omp_bin.ts"))});
const { StartFolderError } = await import(${JSON.stringify(join(root, "desktop", "start_folder.ts"))});
try { ompLaunch(${JSON.stringify(cli)}, process.execPath); console.log("started"); } catch (e) { console.log(e instanceof StartFolderError ? e.message : "other: " + e); }`], { env: { PATH: process.env.PATH ?? "", HOME, LUCID_DATA_ROOT: join(root, "data") } }).stdout.toString().trim();
    expect(said()).toBe(`omp was not started. Install LUCID again: its file ${preload} is missing or cannot be used.`);
    writeFileSync(preload, "");
    writeFileSync(program, "", { mode: 0o644 });
    expect(said()).toBe(`omp was not started. Install LUCID again: its file ${program} is missing or cannot be used.`);
    chmodSync(program, 0o755);
    expect(said()).toBe("started");
  });

  test("a start folder holding anything else is replaced before the next start", async () => {
    const { ACPClient } = await import("./acp.ts");
    const first = join(T, "first.json");
    const a = new ACPClient(FAKE_OMP, ["acp"], WS, { START_FOLDER_OUT: first });
    a.start();
    const seen = await waitFor(first);
    await a.stop();
    expectStartFolder(seen.cwd);
    writeFileSync(join(seen.cwd, "bunfig.toml"), 'preload = ["./x.ts"]\n');
    const second = join(T, "second.json");
    const b = new ACPClient(FAKE_OMP, ["acp"], WS, { START_FOLDER_OUT: second });
    b.start();
    try {
      expectStartFolder((await waitFor(second)).cwd);
    } finally {
      await b.stop();
    }
  });
});
