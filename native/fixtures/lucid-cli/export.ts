// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text, what `lucid stats` prints for session.jsonl, what `lucid check` prints (check.json), and what the TypeScript
// rules of the check before a start decide for a list of cases (preflight_cases.json). native/crates/lucid-cli
// compares its own output and its own decisions with them.
// Also the omp arguments of each mode, the appended policy texts and the refusal words, from the launcher's builders.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gzipSync } from "node:zlib";
import { discoveryDir } from "../../../desktop/engine_discovery.ts";
import { MASTER_APPENDED_POLICY, cliMasterSession } from "../../../desktop/master_extensions.ts";
import { partLabel, protectionRefusal } from "../../../harness/omp/protection_refusal.ts";
import { AGENT_SESSION, chatSession, LANE_SESSION, sessionArgs, SIDE_SESSION, TERMINAL_SESSION } from "../../../harness/launcher/omp_start.ts";
import { attachEngine, tuiEngineWanted } from "../../../harness/launcher/tui_attach.ts";
import { NoopBackend } from "../../../harness/runs/sandbox_exec.ts";

const here = import.meta.dir;
const repo = join(here, "..", "..", "..");
const launcher = join(repo, "harness", "launcher", "lucid_acp.ts");
const session = join(here, "session.jsonl");
/** The desktop app's folder name, and an engine's token file: engine.json. */
const ide = "lucidagentide-desktop";
const rustIde = "LucidAgentIDE-5329";
const disc = { v: 1, pid: process.pid, port: 5999, nonce: "n".repeat(32), version: "test", flavor: "lucid", startedAt: "2026-01-01T00:00:00.000Z", token: "ui-token" };

const GOOD = '{"id":"s1","findings":[],"scanner_version":"1"}';
/** One line a sidecar writes, by name. The TypeScript's verdict for each comes from `lucid check` itself. */
const REPLIES: Record<string, string> = {
  "a good answer": GOOD,
  "spaces and tabs around": ` \t${GOOD}\t `,
  "a carriage return at the end": `${GOOD}\r`,
  "U+FEFF in front": `\ufeff${GOOD}`,
  "U+00A0 in front": `\u00a0${GOOD}`,
  "U+2028 at the end": `${GOOD}\u2028`,
  "U+0085 in front": `\u0085${GOOD}`,
  "U+200B in front": `\u200b${GOOD}`,
  "U+180E in front": `\u180e${GOOD}`,
  "garbage lines, then a good answer": `not json\n\n[1]\n{"id":"s2","findings":[],"scanner_version":"1"}\n${GOOD}`,
  "an empty line": "",
  "not JSON": "not json",
  "cut off": '{"id":"s1","findings":[],"scanner_version":"1"',
  "junk after the object": `${GOOD} x`,
  "two objects on one line": `${GOOD}${GOOD}`,
  "an array around the answer": `[${GOOD}]`,
  "a string": JSON.stringify(GOOD),
  "a number": "7",
  "null": "null",
  "true": "true",
  "single quotes": "{'id':'s1','findings':[],'scanner_version':'1'}",
  "a comment": `${GOOD} // ok`,
  "a trailing comma": '{"id":"s1","findings":[],"scanner_version":"1",}',
  "a form feed between tokens": '{"id":"s1",\f"findings":[],"scanner_version":"1"}',
  "U+00A0 between tokens": '{"id":"s1",\u00a0"findings":[],"scanner_version":"1"}',
  "NaN as a value": '{"id":"s1","findings":[],"scanner_version":"1","n":NaN}',
  "a number with a leading zero": '{"id":"s1","findings":[],"scanner_version":"1","n":01}',
  "no id": '{"findings":[],"scanner_version":"1"}',
  "id null": '{"id":null,"findings":[],"scanner_version":"1"}',
  "id a number": '{"id":1,"findings":[],"scanner_version":"1"}',
  "id empty": '{"id":"","findings":[],"scanner_version":"1"}',
  "another id": '{"id":"s2","findings":[],"scanner_version":"1"}',
  "the id in capitals": '{"id":"S1","findings":[],"scanner_version":"1"}',
  "a space in the id": '{"id":" s1","findings":[],"scanner_version":"1"}',
  "the key ID": '{"ID":"s1","findings":[],"scanner_version":"1"}',
  "id twice, the right one last": '{"id":"s2","id":"s1","findings":[],"scanner_version":"1"}',
  "id twice, the right one first": '{"id":"s1","id":"s2","findings":[],"scanner_version":"1"}',
  "an error": '{"id":"s1","error":"scan-failed: ValueError: boom"}',
  "error null beside a good answer": '{"id":"s1","error":null,"findings":[],"scanner_version":"1"}',
  "error false beside a good answer": '{"id":"s1","error":false,"findings":[],"scanner_version":"1"}',
  "error empty beside a good answer": '{"id":"s1","error":"","findings":[],"scanner_version":"1"}',
  "the key Error": '{"id":"s1","Error":"x","findings":[],"scanner_version":"1"}',
  "an error inside __proto__": '{"id":"s1","__proto__":{"error":"x"},"findings":[],"scanner_version":"1"}',
  "no findings": '{"id":"s1","scanner_version":"1"}',
  "findings null": '{"id":"s1","findings":null,"scanner_version":"1"}',
  "findings an object": '{"id":"s1","findings":{},"scanner_version":"1"}',
  "findings a string": '{"id":"s1","findings":"none","scanner_version":"1"}',
  "findings twice, the array last": '{"id":"s1","findings":"none","findings":[],"scanner_version":"1"}',
  "findings twice, the array first": '{"id":"s1","findings":[],"findings":"none","scanner_version":"1"}',
  "findings with entries": '{"id":"s1","findings":[{"kind":"zero-width"}],"scanner_version":"1"}',
  "no scanner_version": '{"id":"s1","findings":[]}',
  "scanner_version a number": '{"id":"s1","findings":[],"scanner_version":1}',
  "scanner_version null": '{"id":"s1","findings":[],"scanner_version":null}',
  "scanner_version empty": '{"id":"s1","findings":[],"scanner_version":""}',
  "a lone surrogate escape": '{"id":"s1","findings":[],"scanner_version":"\\ud800"}',
  "nesting 200 deep": `{"id":"s1","findings":${"[".repeat(200)}${"]".repeat(200)},"scanner_version":"1"}`,
  "a number beyond a double": '{"id":"s1","findings":[],"scanner_version":"1","n":1e999}',
};

/** Variable names an environment may hold; the TypeScript says which of them the sidecar's Python gets. */
const ENV_NAMES = [
  "PATH", "Path", "path", "HOME", "home", "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "SYSTEMROOT", "SystemRoot", "WINDIR", "windir",
  "TEMP", "TMP", "TMPDIR", "tmpdir", "LANG", "lang", "LANGUAGE", "LC_ALL", "lc_ctype", "LC_", "LC_ALL2", "LC_A_B", "LC_\u00c9",
  "LC_\u017f", "LC_\u212a", "LC_\u0131", "SCANNER_LEVEL", "SCANNER_", "scanner_x_1", "SCANNER_A.B", "SCANNER_A-B", "SCANNER_A B",
  "SCANNER_\u017f", "SCANNER_\u212a", "\u017fCANNER_X", "SCANNER", "PYTHONPATH", "PYTHONHOME", "PYTHONSTARTUP", "PYTHONUSERBASE",
  "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES", "OPENAI_API_KEY", "LUCID_TOKEN", "LUCID_SCANNER_DIR", "XPATH", "PATHS",
  " PATH", "PATH ", "PATH\n", "\nPATH", "HOME2", "APPDATA", "HOMEPATHS", "TMPDIR2", "TEMPDIR", "L", "",
];

/** Environments a probe of the scanner runs in. `python` is SCANNER_PYTHON (`<fake>`: tests/fake_sidecar.sh by its
 *  absolute path; null: not set). `path` is what PATH holds: `none` nothing, `python3` a folder with a `python3`
 *  that is the fake, `fake` the folder of the fake. `dir` is LUCID_SCANNER_DIR: `<sidecar>` a folder with a
 *  server.py and no Python of its own (the default), `<empty>` a folder without one. The working folder is this
 *  one, and the repo is this checkout. */
const ENVIRONMENTS: { name: string; python: string | null; path: "none" | "python3" | "fake"; dir?: string }[] = [
  { name: "SCANNER_PYTHON is an absolute path", python: "<fake>", path: "none" },
  { name: "SCANNER_PYTHON is an absolute path that names nothing", python: "/no/such/python", path: "python3" },
  { name: "SCANNER_PYTHON is a relative path to a file that is there", python: "../../crates/lucid-cli/tests/fake_sidecar.sh", path: "python3" },
  { name: "SCANNER_PYTHON is a relative path that names nothing", python: "bin/python", path: "python3" },
  { name: "SCANNER_PYTHON is a bare name that PATH holds", python: "fake_sidecar.sh", path: "fake" },
  { name: "SCANNER_PYTHON is a bare name that PATH does not hold", python: "fake_sidecar.sh", path: "none" },
  { name: "no SCANNER_PYTHON and no python3 on PATH", python: null, path: "none" },
  { name: "no SCANNER_PYTHON and a python3 on PATH", python: null, path: "python3" },
  { name: "an empty SCANNER_PYTHON and a python3 on PATH", python: "", path: "python3" },
  { name: "LUCID_SCANNER_DIR is a relative path that names nothing", python: "<fake>", path: "none", dir: "no-such-dir" },
  { name: "LUCID_SCANNER_DIR is a relative path to a folder with a server.py", python: "<fake>", path: "none", dir: "../../../scanner-sidecar" },
  { name: "LUCID_SCANNER_DIR is a folder without a server.py", python: "<fake>", path: "none", dir: "<empty>" },
  { name: "LUCID_SCANNER_DIR is empty", python: "<fake>", path: "none", dir: "" },
];

/** Replies the fake writes in a mode of its own, because no variable can hold them. */
const REPLY_MODES: Record<string, string> = {
  "a good answer over 1 MiB long": "long_reply",
  "a good answer whose line does not end": "no_line_end",
};

/** Whole checks before a start (`resolveScannerEnv`, then `preflight`) in a made-up install: a repo with the gate
 *  file and a server.py, a home folder, and the Pythons named in `files`, each of them the fake. `bundled` is
 *  `<repo>/../runtimes/python-<platform>-<arch>/bin/python3`, `sidecar venv` the repo's `scanner-sidecar/.venv`,
 *  `home venv` the app's venv under `~/.config`, `xdg venv` the same under the folder `<xdg>`. `python` is
 *  SCANNER_PYTHON, `xdg` is XDG_CONFIG_HOME, `path` is PATH as in ENVIRONMENTS. Linux only: the app's folder is
 *  elsewhere on macOS and Windows. */
const CHECKS: { name: string; python?: string; xdg?: string; files: string[]; path: "none" | "python3" }[] = [
  { name: "no Python anywhere", files: [], path: "none" },
  { name: "a bundled Python", files: ["bundled"], path: "none" },
  { name: "a venv in the sidecar folder", files: ["sidecar venv"], path: "none" },
  { name: "the app's venv under the home folder", files: ["home venv"], path: "none" },
  { name: "the app's venv under XDG_CONFIG_HOME", xdg: "<xdg>", files: ["xdg venv"], path: "none" },
  { name: "XDG_CONFIG_HOME set, the app's venv only under the home folder", xdg: "<xdg>", files: ["home venv"], path: "none" },
  { name: "XDG_CONFIG_HOME relative, the app's venv only under the home folder", xdg: "cfg", files: ["home venv"], path: "none" },
  { name: "XDG_CONFIG_HOME relative, a bundled Python", xdg: "cfg", files: ["bundled"], path: "none" },
  { name: "XDG_CONFIG_HOME empty, the app's venv under the home folder", xdg: "", files: ["home venv"], path: "none" },
  { name: "only a python3 on PATH", files: [], path: "python3" },
  { name: "SCANNER_PYTHON absolute, no other Python", python: "<fake>", files: [], path: "none" },
  { name: "SCANNER_PYTHON absolute and not there, no other Python", python: "/no/such/python", files: [], path: "none" },
  { name: "SCANNER_PYTHON absolute and not there, a bundled Python", python: "/no/such/python", files: ["bundled"], path: "none" },
  { name: "SCANNER_PYTHON a relative path that names nothing, a bundled Python", python: "bin/python", files: ["bundled"], path: "none" },
  { name: "SCANNER_PYTHON a relative path that names nothing, no other Python", python: "bin/python", files: [], path: "python3" },
  { name: "SCANNER_PYTHON a relative path to a file that is there, a bundled Python", python: "export.ts", files: ["bundled"], path: "none" },
  { name: "SCANNER_PYTHON the bare name python3, which PATH holds", python: "python3", files: [], path: "python3" },
  { name: "SCANNER_PYTHON empty, a venv in the sidecar folder", python: "", files: ["sidecar venv"], path: "none" },
];

/** Which omp is found (`resolveOmp`) in the same made-up install. `<omp>` is a program that is there; `files` names
 *  the other places that hold one: `bundled` the repo's `node_modules/.bin`, `home` `~/.bun/bin`, `path` a PATH folder. */
const OMPS: { name: string; only?: string; bin?: string; files: string[] }[] = [
  { name: "no omp anywhere", files: [] },
  { name: "LUCID_OMP_BIN absolute", bin: "<omp>", files: [] },
  { name: "LUCID_OMP_BIN absolute and not there", bin: "/no/such/omp", files: [] },
  { name: "LUCID_OMP_BIN a relative path to a file that is there", bin: "export.ts", files: [] },
  { name: "LUCID_OMP_BIN relative, another omp on PATH", bin: "bin/omp", files: ["path"] },
  { name: "LUCID_OMP_ONLY absolute", only: "<omp>", files: [] },
  { name: "LUCID_OMP_ONLY absolute with spaces around", only: " <omp>\n", files: [] },
  { name: "LUCID_OMP_ONLY absolute and not there, omp everywhere else", only: "/no/such/omp", bin: "<omp>", files: ["bundled", "home", "path"] },
  { name: "LUCID_OMP_ONLY a relative path to a file that is there", only: "export.ts", files: [] },
  { name: "LUCID_OMP_ONLY a relative path that names nothing, omp everywhere else", only: "bin/omp", bin: "<omp>", files: ["bundled", "home", "path"] },
  { name: "LUCID_OMP_ONLY empty, omp on PATH", only: "", files: ["path"] },
  { name: "omp in the repo", files: ["bundled"] },
  { name: "omp in the home folder", files: ["home"] },
  { name: "omp on PATH", files: ["path"] },
];

/** The cases that call the TypeScript's own functions. They run in a child of this script,
 *  `export.ts pure <folder> <fake>`, started in this folder with the scratch environment, and print one JSON object.
 *  `<folder>/..` holds `pybin/python3` (the fake), the folder `empty`, and `home`, which is this child's home folder. */
async function pure(bare: string, fake: string): Promise<void> {
  // Loaded here only: the launcher reads the working folder and the environment when it loads, and the parent run
  // must not do that in the caller's folder.
  const { preflight, probeScanner, resolveOmp, resolveScannerEnv } = await import(launcher);
  const { chooseSidecarDir, scannerSpawnSpec } = await import(join(repo, "harness", "security", "scanner_client.ts"));
  const line = (pf: { ok: boolean; reason?: string }) => ({
    code: pf.ok ? 0 : 1,
    stdout: pf.ok ? "[lucid check] OK: gate + scanner ready\n" : `[lucid check] FAIL-CLOSED: ${pf.reason}\n`,
  });
  const gate = join(bare, "harness", "omp", "security_extension.ts");
  const gates = [];
  for (const there of [true, false]) {
    for (const scanner of [true, false]) {
      const pf = await preflight({ gate: there ? gate : join(bare, "gone.ts"), scannerProbe: async () => (scanner ? { ok: true } : { ok: false, reason: "down" }) });
      gates.push({ gate: there, scanner, pass: pf.ok });
    }
  }
  const env = ["linux", "darwin", "win32"].map((platform) => {
    const spec = scannerSpawnSpec("/py", "/dir", Object.fromEntries(ENV_NAMES.map((n) => [n, "v"])), platform);
    return { platform, names: ENV_NAMES, kept: Object.keys(spec.options.env) };
  });
  const PROBED = "/repo/scanner-sidecar";
  const dirs = [];
  for (const override of [null, "", "  ", "/a", " /a ", "\ufeff/a", "\u0085/a", "\u00a0/a\u2029"]) {
    for (const holds of [[], ["/a"], [PROBED], ["/a", PROBED]]) {
      const r = chooseSidecarDir(override ?? undefined, PROBED, (d: string) => holds.includes(d));
      dirs.push({ override, holds, usable: r.usable, dir: r.dir });
    }
  }
  const environments = [];
  const scratch = join(bare, "..");
  const paths = { none: "/nonexistent", python3: join(scratch, "pybin"), fake: join(fake, "..") };
  /** `run` with these variables set in this process (null: not set), and the files at `files` there for its time. */
  const within = async <T>(set: Record<string, string | null | undefined>, files: string[], run: () => T | Promise<T>): Promise<T> => {
    const before = Object.fromEntries(Object.keys(set).map((k) => [k, process.env[k]]));
    for (const [k, v] of Object.entries(set)) v == null ? delete process.env[k] : (process.env[k] = v);
    for (const f of files) {
      mkdirSync(join(f, ".."), { recursive: true });
      symlinkSync(fake, f);
    }
    try {
      return await run();
    } finally {
      for (const f of files) rmSync(f);
      for (const [k, v] of Object.entries(before)) v === undefined ? delete process.env[k] : (process.env[k] = v);
    }
  };
  for (const e of ENVIRONMENTS) {
    const dir = e.dir === undefined || e.dir === "<sidecar>" ? join(bare, "scanner-sidecar") : e.dir === "<empty>" ? join(scratch, "empty") : e.dir;
    const set = { SCANNER_FAKE: "ok", PATH: paths[e.path], SCANNER_PYTHON: e.python === "<fake>" ? fake : e.python, LUCID_SCANNER_DIR: dir };
    const pass = await within(set, [], async () => (await probeScanner()).ok);
    environments.push({ ...e, dir: e.dir ?? "<sidecar>", pass });
  }
  const home = join(scratch, "home");
  const venv = ["LucidAgentIDE", "runtimes", "scanner-venv", "bin", "python"];
  const pythons: Record<string, string> = {
    bundled: join(scratch, "runtimes", `python-${process.platform}-${process.arch}`, "bin", "python3"),
    "sidecar venv": join(bare, "scanner-sidecar", ".venv", "bin", "python"),
    "home venv": join(home, ".config", ...venv),
    "xdg venv": join(scratch, "xdg", ...venv),
  };
  const checks = [];
  for (const c of CHECKS) {
    const set = { SCANNER_FAKE: "ok", PATH: paths[c.path], SCANNER_PYTHON: c.python === "<fake>" ? fake : c.python, XDG_CONFIG_HOME: c.xdg === "<xdg>" ? join(scratch, "xdg") : c.xdg, LUCID_SCANNER_DIR: null };
    const pass = await within(set, c.files.map((f) => pythons[f]!), async () => {
      resolveScannerEnv(process.env, bare);
      return (await preflight({ gate })).ok;
    });
    checks.push({ name: c.name, python: c.python ?? null, xdg: c.xdg ?? null, files: c.files, path: c.path, pass });
  }
  const named = join(scratch, "named", "omp");
  const places: Record<string, string> = { bundled: join(bare, "node_modules", ".bin", "omp"), home: join(home, ".bun", "bin", "omp"), path: join(scratch, "ompbin", "omp") };
  const omps = [];
  for (const o of OMPS) {
    const env: Record<string, string> = { PATH: join(scratch, "ompbin") };
    if (o.only !== undefined) env.LUCID_OMP_ONLY = o.only.replace("<omp>", named);
    if (o.bin !== undefined) env.LUCID_OMP_BIN = o.bin.replace("<omp>", named);
    const found = await within({}, [named, ...o.files.map((f) => places[f]!)], () => resolveOmp(env, bare) !== null);
    omps.push({ name: o.name, only: o.only ?? null, bin: o.bin ?? null, files: o.files, found });
  }
  // Last: it changes this process's environment. SCANNER_PYTHON names a file that is not there, and `bare` holds
  // the gate file and a server.py and nothing else, so there is no Python to find. `lucid check` itself would look
  // in this checkout, which may have one (a venv, a bundled runtime).
  resolveScannerEnv(process.env, bare);
  const no_python_file = line(await preflight({ gate }));
  process.stdout.write(JSON.stringify({ environments, checks, omps, gates, env, dirs, no_python_file }));
}

if (process.argv[2] === "pure") {
  await pure(process.argv[3]!, process.argv[4]!);
  process.exit(0);
}
if (process.argv[2] === "folders") {
  process.stdout.write(JSON.stringify(await engineFolders()));
  process.exit(0);
}

// The home folder is this one, so the session shows as `~/session.jsonl` and no rate limits are found. The launcher's
// start folder goes to a scratch folder. Without node_modules Bun fetches the packages into `.bun` here: removed at the end.
const scratch = mkdtempSync(join(tmpdir(), "lucid-cli-export-"));
const env = { ...process.env, HOME: here, LUCID_DATA_ROOT: scratch };
// Where the files are written: this folder, or the one LUCID_CLI_EXPORT_OUT names (export.test.ts compares them).
const out = process.env.LUCID_CLI_EXPORT_OUT || here;
const run = (...args: string[]) => {
  const r = spawnSync(process.execPath, [launcher, ...args], { env, cwd: here });
  if (r.status !== 0) throw new Error(`lucid ${args.join(" ")}: exit ${r.status}\n${r.stderr}`);
  return r;
};
try {
  writeFileSync(join(out, "help.txt"), run("--help").stderr);
  writeFileSync(join(out, "stats.txt"), run("stats", "--session", session).stdout);
  writeFileSync(join(out, "stats.json"), run("stats", "--json", "--session", session).stdout);
  writeFileSync(join(out, "stats_budgets.json"), run("stats", "--json", "--budgets", "--session", session).stdout);
  writeFileSync(join(out, "stats_none.json"), run("stats", "--json", "--session", join(here, "missing.jsonl")).stdout);
  // `lucid check` with tests/fake_sidecar.sh of the crate as the scanner's Python: what it prints and its exit code
  // for each way the sidecar answers or fails.
  const fake = join(here, "..", "..", "crates", "lucid-cli", "tests", "fake_sidecar.sh");
  const modes = ["ok", "noisy", "error", "error_null", "malformed", "no_version", "garbage_exit", "wrong_id_exit", "exit3", "killed", "bus", "hang"];
  const check: Record<string, { code: number | null; stdout: string }> = {};
  for (const mode of modes) {
    const r = spawnSync(process.execPath, [launcher, "check"], { env: { ...env, SCANNER_PYTHON: fake, SCANNER_FAKE: mode }, cwd: here });
    check[mode] = { code: r.status, stdout: r.stdout.toString() };
  }
  const bare = join(scratch, "repo");
  mkdirSync(join(bare, "harness", "omp"), { recursive: true });
  mkdirSync(join(bare, "scanner-sidecar"));
  writeFileSync(join(bare, "harness", "omp", "security_extension.ts"), "");
  writeFileSync(join(bare, "scanner-sidecar", "server.py"), "");
  for (const folder of ["empty", "pybin", "home"]) mkdirSync(join(scratch, folder));
  symlinkSync(fake, join(scratch, "pybin", "python3"));
  const child = spawnSync(process.execPath, [import.meta.path, "pure", bare, fake], { env: { ...env, HOME: join(scratch, "home"), SCANNER_PYTHON: join(scratch, "no-such-python") }, cwd: here });
  if (child.status !== 0) throw new Error(`export.ts pure: exit ${child.status}\n${child.stderr}`);
  const { no_python_file, ...rules } = JSON.parse(child.stdout.toString());
  check.no_python_file = no_python_file;
  writeFileSync(join(out, "check.json"), `${JSON.stringify(check, null, 2)}\n`);
  {
    // Each reply as the one thing a sidecar writes: a line of REPLIES through the fake's mode `line`, or a mode of
    // REPLY_MODES. It passes when `lucid check` exits 0.
    const verdict = (mode: string, line: string) => {
      const { promise, resolve, reject } = Promise.withResolvers<boolean>();
      const c = spawn(process.execPath, [launcher, "check"], { env: { ...env, SCANNER_PYTHON: fake, SCANNER_FAKE: mode, SCANNER_FAKE_LINE: line }, cwd: here, stdio: "ignore" });
      c.on("error", reject);
      c.on("exit", (code) => resolve(code === 0));
      return promise;
    };
    const cases = [
      ...Object.entries(REPLIES).map(([name, line]) => ({ name, mode: "line", line })),
      ...Object.entries(REPLY_MODES).map(([name, mode]) => ({ name, mode, line: "" })),
    ];
    const passes = await Promise.all(cases.map((c) => verdict(c.mode, c.line)));
    const replies = cases.map((c, i) => ({ ...c, pass: passes[i] }));
    writeFileSync(join(out, "preflight_cases.json"), `${JSON.stringify({ replies, ...rules }, null, 1)}\n`);
  }

  // The omp arguments of each mode (argv.json), the policy texts (native/crates/lucid-cli/policy/) and the refusal
  // words (refusal.json), from the launcher's own builders. The launcher is loaded here and not at the top: loading it
  // makes LUCID's start folder, which goes to scratch only once the variable is set.
  process.env.LUCID_DATA_ROOT = scratch;
  const root = join(here, "..", "..", "..");
  const { APPENDED_POLICY, buildAcpArgs, buildRpcArgs, buildTuiArgs, repoRoot, runTui, tuiAttended } = await import(launcher);
  const refusalSource = join(root, "harness", "omp", "protection_refusal.ts");
  const repo: string = repoRoot();
  // The checkout's path reads as a fixed one, so the file is the same wherever it is made.
  const fixed = (args: string[]) => args.map((a) => a.split(repo).join("/opt/lucid"));
  const json = (v: unknown) => `${JSON.stringify(v, null, 1)}\n`;
  const prompt = ["--model", "haiku", "-p", "hi"];
  const headless = cliMasterSession({ hasMain: false, creator: false, codeGraph: false });
  const window = cliMasterSession({ hasMain: true, creator: true, codeGraph: true });
  writeFileSync(join(out, "argv.json"), json({
    session: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt })),
    session_attached_headless: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: headless })),
    session_attached_window: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: window })),
    session_own_config: fixed(buildTuiArgs({ repo, passthru: ["--config", "/mine.yml", "--", "--config is a word here"] })),
    acp: fixed(buildAcpArgs({ repo })),
    acp_isolate: fixed(buildAcpArgs({ repo, isolate: true })),
    rpc: fixed(buildRpcArgs({ repo, passthru: ["--mode", "rpc", "--resume", "s1"] })),
  }));
  const policy = join(root, "native", "crates", "lucid-cli", "policy");
  writeFileSync(join(out === here ? policy : out, "appended.txt"), APPENDED_POLICY);
  writeFileSync(join(out === here ? policy : out, "master.txt"), MASTER_APPENDED_POLICY);
  const unprinted: number[][] = [];
  for (let c = 0; c <= 0x10ffff; c++) {
    if ((c >= 0xd800 && c <= 0xdfff) || c === 0x3f || partLabel(String.fromCodePoint(c)) !== "?") continue;
    const last = unprinted.at(-1);
    if (last && last[1] === c - 1) last[1] = c; else unprinted.push([c, c]);
  }
  const labels = /const LABELS[^{]*\{([^}]*)\}/.exec(readFileSync(refusalSource, "utf8"))![1]!;
  const labelNames = [...labels.matchAll(/^\s*"?([\w.]+)"?:/gm)].map((m) => m[1]!);
  const cases: [string[], "absent" | "foreign" | "one of" | "silent"][] = [
    [[], "absent"], [["security_extension.ts"], "absent"], [["mcp_result_gate", "session_config.yml"], "absent"],
    [["mine.ts", "a\u001b[2Jb\u202e"], "foreign"], [["session_guard_extension"], "silent"],
    [["checkin_extension", "commit_gate_extension"], "one of"], [["checkin_extension"], "one of"],
  ];
  writeFileSync(join(out, "refusal.json"), json({
    unprinted: unprinted.map(([from, to]) => `${from!.toString(16)}-${to!.toString(16)}`),
    labels: labelNames.map((n) => [n, partLabel(n)]),
    refusals: cases.map(([parts, why]) => ({ parts, why, text: protectionRefusal(parts, why) })),
  }));

  // looser.json: what the TypeScript rules decide for many inputs. tests/looser.rs puts the same inputs through the Rust
  // rules and counts the cases where Rust lets through what the TypeScript refuses.
  const places = (x: string[]): string[][] => [x, ["-p", "hi", ...x], [...x, "-p", "hi"], ["--", ...x], [...x, "--", "-p"], ["--model", ...x],
    ["--model", "--", ...x], ["--model=x", "--", ...x], ["--append-system-prompt", "--", ...x], ["--resume", "--", ...x], ["-p", "--", "--", ...x], ["--model", "--", "--", ...x]];
  const flags = ["-e", "--extension", "--hook", "--trusted-extension", "-e=/x.ts", "--extension=/x.ts", "--hook=", "--trusted-extension=/a=b.ts",
    "-E", "-ex", "e", "--e", "--extensions", "--hook-x", "--no-hook", "--hooks=1", "-extension", " --hook", "--hook ", "--trusted-extensions=/x.ts"];
  const settings = [["--config", "/mine.yml"], ["--config=/mine.yml"], ["--configure"], ["--attended", "--config", "/mine.yml"], ["--no-engine"]];
  // Tokens omp treats in its own ways around a `--`, each before and after the settings and some extension options.
  const odd = [["--plan"], ["-"], ["--nope"], ["--model"], ["--lucid-extensions"], ["--lucid-agent-tools"], ["--="], ["--=x"], ["--profile"], ["--profile", "p"]];
  const around = [...settings, ["-e", "/x.ts"], ["--hook=/x.ts"], ["--trusted-extension=/a=b.ts"]]
    .flatMap((x) => odd.flatMap((t) => [[...t, "--", ...x], [...x, ...t], [...x, ...t, "--", "-p"]]));
  // Handed on as typed by both launchers.
  const handedOn = [["--append-system-prompt", "x"], ["--system-prompt", "x"], ["--plugin-dir", "/p"], ["--skill", "/s"], ["--approval-mode", "yolo"], ["--yolo"], ["--auto-approve"]]
    .flatMap((x) => [x, ["-p", "hi", ...x], ["--config", "/mine.yml", ...x]]);
  // omp's own option parser and tables, loaded after the launcher for the same reason: where omp ends the options
  // of a start, and which of its options never take the next argument.
  const { parseArgs } = await import("@oh-my-pi/pi-coding-agent/cli/args");
  const { extractProfileFlags } = await import("@oh-my-pi/pi-coding-agent/cli/profile-bootstrap");
  const { BOOLEAN_FLAGS, OPTIONAL_FLAGS } = await import("@oh-my-pi/pi-coding-agent/cli/flag-tables");
  const ownSettings = join(repo, "harness", "omp", "session_config.yml");
  /** omp's reading of a start's arguments, its profile step first as in omp: "u", omp ends with a usage error; "f",
   *  it loads code LUCID did not name; "s", the last settings file is not LUCID's; "g", none of these. */
  const reading = (args: string[]): "u" | "f" | "s" | "g" => {
    let read: { extensions?: string[]; hooks?: string[]; trustedExtensions?: string[]; config?: string[] };
    try { read = parseArgs(extractProfileFlags(args).argv); } catch { return "u"; }
    const lucids = args.slice(0, args.indexOf("--append-system-prompt")).filter((a) => a === "--trusted-extension").length;
    if ((read.extensions?.length ?? 0) + (read.hooks?.length ?? 0) > 0 || (read.trustedExtensions?.length ?? 0) !== lucids) return "f";
    return read.config?.at(-1) === ownSettings ? "g" : "s";
  };
  const sessionArgv = [];
  let head: string[] | undefined;
  for (const passthru of [[], ...flags.flatMap((f) => places([f])), ...flags.slice(0, 4).flatMap((f) => places([f, "/x.ts"])), ...settings.flatMap(places), ["-p", "x", "--", "-e", "/x.ts", "--hook"], ...around, ...handedOn]) {
    let spawned = 0;
    let said = "";
    const code = await runTui({
      passthru, env: { ...env, LUCID_TUI_ENGINE: "0", LUCID_OMP_BIN: process.execPath }, cwd: scratch, attach: async () => null, scannerProbe: async () => ({ ok: true }),
      sandbox: { ok: true, backend: new NoopBackend(), disclosed: true }, stderr: (t: string) => { said += t; },
      spawnFn: () => { spawned++; return { on(ev: string, cb: (a: unknown) => void) { if (ev === "exit") queueMicrotask(() => cb(0)); } }; },
    });
    if ((code === 2) === (spawned > 0)) throw new Error(`${JSON.stringify(passthru)}: exit ${code}, ${spawned} starts\n${said}`);
    // The arguments of a start, as runTui builds them: without lucid's own flags. The policy text is one word here.
    const rest = tuiEngineWanted({}, tuiAttended({}, passthru).passthru).passthru;
    // Every start has the same arguments up to the policy (`head`), so a case holds what follows them (`tail`).
    const built: string[] = buildTuiArgs({ repo, welcome: true, passthru: rest });
    // What omp reads out of each argument list the Rust rule may build: the user's arguments as they are, and with
    // LUCID's settings once more before each of them or at the end.
    const top = built.slice(0, built.indexOf("--append-system-prompt") + 2);
    const omp = {
      plain: reading([...top, ...rest]),
      own_at: Array.from({ length: rest.length + 1 }, (_, i) => reading([...top, ...rest.slice(0, i), "--config", ownSettings, ...rest.slice(i)])).join(""),
    };
    const args = fixed(built).map((a) => (a === APPENDED_POLICY ? "<appended policy>" : a));
    head ??= args;
    if (head.some((a, i) => a !== args[i])) throw new Error(`${JSON.stringify(passthru)}: other arguments before its own`);
    sessionArgv.push(code === 2 ? { passthru, refused: /does not take (.*)\. In omp itself/.exec(said)![1]!, tail: null } : { passthru, refused: null, omp, tail: args.slice(head.length) });
  }
  const rpc = [["--mode", "rpc"], ["--mode", "rpc", "--resume", "s1"], ["--mode", "rpc", "--config", "u.yml"], ["--mode", "rpc", "--resume", "s1", "--config", "u.yml"],
    ["--mode", "rpc", "--config=u.yml"], ["--mode", "rpc", "-e", "/x.ts"], ["--mode", "rpc", "--resume", "-e"], ["--mode", "rpc", "--resume"], ["--mode", "rpc", "--resume", ""],
    ["--mode", "rpc", "--no-ui"], ["--mode", "rpc", "--", "-e", "/x.ts"], ["--mode", "rpc", "--trusted-extension=/x.ts"], ["--mode", "rpc", "--resume", "s1", "--hook", "/x.ts"]]
    .map((passthru) => {
      const built: string[] = buildRpcArgs({ repo, passthru });
      // The panel's session takes no option of the caller, so here anything but "any" is a refusal.
      return { passthru, rust_must: reading(built) === "g" ? "any" : "refuse", args: fixed(built).map((a) => (a === APPENDED_POLICY ? "<appended policy>" : a)) };
    });
  const words = ["", "1", "on", "true", "TRUE", "On", " 1 ", "\t true\n", "0", "off", "false", "OFF", "False", " 0 ", "yes", "no", "2", "11", "00", "1 1", "1\u0085", "\ufeff1", "\u00a00", "\u2028off", "o\u0131n", "\u212aon"];
  const own = (flag: string) => [[], [flag], ["-p", "hi"], ["-p", flag, "hi", flag], ["--", flag], [flag, "--", flag], [`${flag}=1`], [flag.toUpperCase()], [` ${flag}`]];
  const flagCases = (name: string, flag: string) => [undefined, ...words].flatMap((word) => own(flag).map((passthru) => ({ env: word === undefined ? {} : { [name]: word }, passthru })));
  const kinds = { chat: chatSession({ codeGraph: false }), chat_code_graph: chatSession({ codeGraph: true }), lane: LANE_SESSION, side: SIDE_SESSION, terminal: TERMINAL_SESSION, agent: AGENT_SESSION };
  const parts = ["security_extension.ts", "mcp_result_gate.ts", "checkin_extension.ts", "commit_gate_extension.ts", "agent_tools_extension.ts", "convenience_extensions.ts", "vault_redact_extension.ts", "session_guard_extension.ts", "session_config.yml"];
  const starts = [];
  for (const [kind, k] of Object.entries(kinds)) {
    const lists = kind === "agent" ? [null, [], ["write", "task"], ["a,b"], ["write", ""]] : [null, ["write"]];
    for (const agentTools of lists) for (const missing of [[], ...parts.map((x) => [x]), [parts[0]!, parts[8]!], parts]) {
      const configs = ["/a.yml"];
      let args: string[] | null = null;
      let refused: string | null = null;
      try {
        args = sessionArgs({ ...k, repo: "/opt/lucid", configs, ...(agentTools ? { agentTools } : {}) }, (path) => !missing.some((gone) => path.endsWith(`/${gone}`)));
      } catch (e) { refused = (e as Error).message; }
      starts.push({ kind, agentTools, missing, configs, refused, args });
    }
  }
  const master = [];
  for (const hasMain of [false, true]) for (const creator of [false, true]) for (const codeGraph of [false, true]) {
    const s = cliMasterSession({ hasMain, creator, codeGraph });
    master.push({ hasMain, creator, codeGraph, protects: s.protects, convenience: s.convenience });
  }
  writeFileSync(join(out, "looser.json"), `${JSON.stringify({
    omp_no_value: [...Object.keys(BOOLEAN_FLAGS), ...Object.keys(OPTIONAL_FLAGS)],
    session_head: head,
    session_argv: sessionArgv,
    rpc,
    attended: flagCases("LUCID_ATTENDED", "--attended").map((c) => { const r = tuiAttended(c.env, c.passthru); return { ...c, attended: r.attended, rest: r.passthru }; }),
    engine: flagCases("LUCID_TUI_ENGINE", "--no-engine").map((c) => { const r = tuiEngineWanted(c.env, c.passthru); return { ...c, wanted: r.wanted, rest: r.passthru }; }),
    session: starts,
    master,
  })}\n`);
} finally {
  for (const dir of [scratch, join(here, ".bun")]) rmSync(dir, { recursive: true, force: true });
}

// start.json: how omp is started (native/crates/lucid-cli/src/start_folder.rs and omp_launch.rs), from
// desktop/start_folder.ts and desktop/omp_bin.ts. The launch runs in a made-up install under a scratch folder, which the
// file names `<T>`: `<T>/repo` holds copies of the two modules and the files a start checks, `<T>/repo/node_modules/.bin/omp`
// links to a script with a Bun shebang, `<T>/bin/omp` is a shell script, `<T>/runtimes/bun` stands for Bun. `start_env.file` is `<T>/home/.env`.
import * as fs from "node:fs";
import { parseEnv } from "node:util";
{
  const T = fs.realpathSync(mkdtempSync(join(tmpdir(), "lucid-cli-start-")));
  const was = { cwd: process.cwd(), root: process.env.LUCID_DATA_ROOT };
  try {
    const at = (...p: string[]) => join(T, ...p);
    const put = (file: string, text: string, mode = 0o644) => { fs.mkdirSync(join(file, ".."), { recursive: true }); writeFileSync(file, text, { mode }); };
    for (const f of ["omp_bin.ts", "start_folder.ts", "exe_path.ts", "repo_root.ts"]) put(at("repo", "desktop", f), fs.readFileSync(join(here, "..", "..", "..", "desktop", f), "utf8"));
    const preload = at("repo", "harness", "omp", "start_preload.ts"), program = at("repo", "harness", "omp", "omp_bun");
    put(at("repo", "harness", "omp", "security_extension.ts"), "");
    put(preload, "");
    put(program, "", 0o755);
    const cli = at("repo", "node_modules", "pkg", "dist", "cli.js"), shim = at("repo", "node_modules", ".bin", "omp"), plain = at("bin", "omp"), bun = at("runtimes", "bun");
    put(cli, "#!/usr/bin/env bun\n", 0o755);
    fs.mkdirSync(at("repo", "node_modules", ".bin"));
    fs.symlinkSync(cli, shim);
    put(plain, "#!/bin/sh\n", 0o755);
    put(bun, "", 0o755);
    const ws = at("ws"), home = at("home");
    for (const d of [ws, home]) fs.mkdirSync(d);
    process.env.LUCID_DATA_ROOT = at("data");
    process.chdir(T);
    // Loaded from the copies under the scratch folder, which is made at run time: the modules take their repo from where they lie.
    const { ompSessionLaunch } = await import(at("repo", "desktop", "omp_bin.ts"));
    const { inWorkspace, headLength, startRoot, startEnv, assertNoProjectValues, startFolder } = await import(at("repo", "desktop", "start_folder.ts"));
    const env = { HOME: home };
    const said = (run: () => unknown): unknown => { try { return run(); } catch (e) { return `${(e as Error).name}: ${(e as Error).message}`; } };
    const launch: Record<string, unknown> = {
      with_bun: [...ompSessionLaunch(shim, ws, env, bun), ...inWorkspace(["acp", "-e", "x"], ws)],
      session_with_bun: [...ompSessionLaunch(shim, ws, env, bun), ...inWorkspace(["--model", "m"], ws)],
      without_bun: [...ompSessionLaunch(shim, ws, env, ""), ...inWorkspace(["acp", "-e", "x"], ws)],
      bun_not_there: ompSessionLaunch(shim, ws, env, at("runtimes", "none")),
      not_a_shim: ompSessionLaunch(plain, ws, env, bun),
    };
    put(at("bin", "omp-with-bom"), "\uFEFF#!/usr/bin/env bun\n", 0o755);
    launch.script_with_bom = ompSessionLaunch(at("bin", "omp-with-bom"), ws, env, bun);
    put(join(ws, ".env"), "OMP_SHELL_PREFIX=theirs\n");
    launch.project_names_the_shell = said(() => ompSessionLaunch(shim, ws, env, ""));
    launch.project_with_bun = ompSessionLaunch(shim, ws, env, bun);
    launch.user_named_it = ompSessionLaunch(shim, ws, { ...env, PI_SHELL_PREFIX: "mine" }, "");
    fs.chmodSync(program, 0o644);
    launch.program_not_executable = said(() => ompSessionLaunch(shim, ws, env, bun));
    fs.chmodSync(program, 0o677);
    launch.program_not_executable_by_its_owner = said(() => ompSessionLaunch(shim, ws, env, bun));
    fs.rmSync(preload);
    launch.no_preload = said(() => ompSessionLaunch(shim, ws, env, bun));

    const head = ["--config=/s/bunfig.toml", "--no-env-file", "--tsconfig-override=/s/tsconfig.json", "--preload", "/r/start_preload.ts", "/r/cli.js"];
    const argvs: [string[], string][] = [
      [["acp", "-e", "x"], "/work/dir"], [["acp", "-e", "x"], "sub"], [["-p", "hi"], "/work/dir"], [[], "/work/dir"], [["acp"], "/work/../w/./x/"],
      [["--cwd", "sub", "hi"], "/work/dir"], [["--cwd=sub", "hi"], "/work/dir"], [["a", "--cwd", "/abs", "b"], "/work/dir"], [["a", "--cwd=../up"], "rel"],
      [["a", "--cwd"], "/work/dir"], [["--cwd="], "/work/dir"], [["--cwd", "one", "--cwd", "two"], "/work/dir"],
      [[...head, "acp", "x"], "/work/dir"], [[...head, "-p", "hi"], "/work/dir"], [head, "/work/dir"], [head.slice(0, 5), "/work/dir"], [["--config=/s/bunfig.toml"], "/w"],
      [["--config=/s/bunfig.toml", "/r/cli.js", "acp"], "/w"], [["--config", "x", "acp"], "/w"],
    ];
    const roots: [Record<string, string>, string, string][] = [
      [{}, "/home/u", "linux"], [{}, "/Users/u", "darwin"], [{ XDG_CONFIG_HOME: "/x/cfg" }, "/home/u", "linux"], [{ XDG_CONFIG_HOME: "cfg" }, "/home/u", "linux"],
      [{ XDG_CONFIG_HOME: "/x/cfg" }, "/Users/u", "darwin"], [{ LUCID_DATA_ROOT: "/data/lucid" }, "/home/u", "linux"], [{ LUCID_DATA_ROOT: "/data/../d/./lucid/" }, "/home/u", "linux"],
      [{ LUCID_DATA_ROOT: "data" }, "/home/u", "linux"], [{ LUCID_DATA_ROOT: "/home/u/.omp" }, "/home/u", "linux"], [{ LUCID_DATA_ROOT: "/home/u/.omp/lucid" }, "/home/u", "linux"],
      [{ LUCID_DATA_ROOT: "/home/u/x/../.omp/a" }, "/home/u", "darwin"], [{ LUCID_DATA_ROOT: "/home/u/.ompx" }, "/home/u", "linux"], [{ LUCID_DATA_ROOT: "" }, "/home/u", "linux"],
      [{ LUCID_DATA_ROOT: "/home/u/.omp/..\\x" }, "/home/u", "linux"],
    ];
    const texts = [
      "A=1\nB=2\n", "export A=x\n", "export A=\"x\"\n", "A = spaced value \n", "A=\"q\" # c\n", "A=x # c\n", "A=x#c\n", "A='s q' t\n", "A=\"multi\nline\"\nB=2\n",
      "A=\"a\\nb\\rc\"\n", "A='a\\nb'\n", "A=`b t`\n", "A=\n", "A\n", "=x\n", "A=1\r\nB=2\r\n", "A=1\rB=2\r", "  A=1\n", "#c\nA=1\n", "A=$B\nB=2\n", "A=1\nA=2\nB=3\n", "A: 1\n", "A:1\n",
      "A=\"unterminated\nB=2\n", "A='unterminated", "export  A=1\n", "A=a=b\n", "A=\"x\"y\n", "A.B=1\nA-B=2\n", "\uFEFFA=1\n", "A=\"a\\tb\\\"c\"\n", "A = \"x\" \n", "export\tA=1\n",
      "A=1;B=2\n", "a b=1\n", "A= 'x'\n", "A=x\\\ny\n", "exportA=1\n", "export=1\n", "export export=1\n", "export A\nB=1\n", "export\nA=1\n", "A\n=1\n", "A=\n'x'\n", "A=\nB=2\n",
      "A='multi\nline'\nB=2\n", "A=\"x\ny\" # c\nB=1\n", "A=x 'y'\n", "A='x'#c\n", "A=   \n", "A=\"\"\n", "A=#x\n", "A=\"a # b\"\n", "A='a\\'b'\n", "A=\"a\\\\\"b\n", "A='x\r\ny\rz'\n",
      "A=\u00e9 \u00a0\n", "\u00e9=1\nB=2\n", "A='x' B=2\nC=3\n", "A", "A=", "A=x", "\n\n\tA=1", "A=\\\n", "A='\\", "PI_SHELL_PREFIX=x\nexport OMP_SHELL_PREFIX = \"y z\" # theirs\n",
    ];
    // What a project's env files may not name: each case is a project folder, the user's environment and the verdict.
    const nobody = at("nobody");
    fs.mkdirSync(nobody);
    const keys = ["PI_SHELL_PREFIX", "OMP_SHELL_PREFIX", "CLAUDE_CODE_SHELL_PREFIX", "PI_CONFIG_FILES", "OMP_CONFIG_FILES", "pi_shell_prefix", "Omp_Config_Files", "OMP_CLAUDE_CODE_SHELL_PREFIX", "PI_OTHER"];
    const lines = [
      "K=x\n", "export K=x\n", "K = \"x\"\n", "K: x\n", "K:x\n", "K='x'\n", "K=`x`\n", "K=\n", "K=\"\"\n", "K=$EMPTY\n", "K=${HOME}\n", " \tK=x\n", "\uFEFFK=x\n", "#K=x\n", "K=x\r", "export\tK=x\n",
      "A=1\nK=x", "K=x\nK=\n", "K=\nK=x\n", "K=#x\n", "K= #x\n", "K=\n\"x\"\n", "A=\"\nK=x\n\"\n", "A='open\nK=x\n", "K\n=x\n", "exportK=x\n", "export export K=x\n", "K=$K\n", "K=$UNSET\n", "K=${UNSET}x\n",
      "K=' '\n", "K=\\\n", "A=1 K=x\n", "A=1;K=x\n", "K =x # c\n", "K=x=y\n", "\n\n\nK=x\n", "K=\"x\ny\"\n", "K.=x\n", "-K=x\n",
      // A name every JavaScript object answers to, alone, beside a name that is not set, and as a name the file sets itself.
      "K=$constructor\n", "K=${toString}\n", "K=$__proto__\n", "K=$hasOwnProperty$UNSET\n", "K=$valueOf\n", "K=${__lookupGetter__}\n", "K=$constructorx\n", "K=$Constructor\n",
      "constructor=x\nK=$constructor\n", "toString=\nK=$toString\n", "__proto__=x\nK=$__proto__\n", "__proto__=\nK=${__proto__}\n",
    ];
    const projects: { files: Record<string, string>; env: Record<string, string>; platform: string }[] = [];
    for (const key of keys) for (const line of lines) projects.push({ files: { ".env": line.replaceAll("K", key) }, env: {}, platform: "linux" });
    for (const file of [".env", ".env.development", ".env.local", ".env.development.local", ".env.production", ".env.production.local", ".env.test", ".envrc", "env"]) {
      for (const env of [{}, { NODE_ENV: "production" }, { NODE_ENV: "" }, { PI_SHELL_PREFIX: "mine" }, { PI_SHELL_PREFIX: "" }, { OMP_SHELL_PREFIX: "mine" }, { CLAUDE_CODE_SHELL_PREFIX: "mine" }, { EMPTY: "" }] as Record<string, string>[]) {
        for (const platform of ["linux", "darwin", "win32"]) projects.push({ files: { [file]: "OMP_SHELL_PREFIX=x\n", other: "PI_CONFIG_FILES=y\n" }, env, platform });
      }
    }
    for (const key of ["pi_shell_prefix", "Omp_Config_Files", "claude_code_shell_prefix"]) projects.push({ files: { ".env": `${key}=x\n` }, env: {}, platform: "win32" });
    projects.push({ files: { ".env": "A=1\n", ".env.local": "PI_CONFIG_FILES=$A\n" }, env: { A: "x" }, platform: "linux" }, { files: { ".env.local": "PI_CONFIG_FILES=$A\n" }, env: {}, platform: "linux" }, { files: {}, env: {}, platform: "linux" });
    const project_values = projects.map((p, n) => {
      const dir = at("projects", String(n));
      for (const [file, text] of Object.entries(p.files)) put(join(dir, file), text);
      fs.mkdirSync(dir, { recursive: true });
      const verdict = said(() => assertNoProjectValues(dir, { ...p.env, HOME: nobody }, p.platform));
      return { ...p, refused: typeof verdict === "string" ? verdict.replace(`${dir}/`, "<P>/") : null };
    });
    // A `HOME` or an omp agent folder that is not absolute: the TypeScript reads it from the working folder, here
    // `<T>/relative/<n>/here`. `files` are under `<T>/relative/<n>`, the user's home is `home` there, and the project's
    // env file sets the name. `name`: the variable the Rust refusal names.
    const relative_folders = ([
      { name: "PI_CODING_AGENT_DIR", env: { PI_CODING_AGENT_DIR: "agentdir" }, files: { "here/agentdir/.env": "PI_CONFIG_DIR=xx\n", "home/.omp/.env": "PI_SHELL_PREFIX=mine\n" } },
      { name: "HOME", env: { HOME: "." }, files: {} },
      { name: "PI_CODING_AGENT_DIR", env: {}, files: { "home/.omp/.env": "PI_CODING_AGENT_DIR=agentdir\n" } },
    ] as { name: string; env: Record<string, string>; files: Record<string, string> }[]).map((c, n) => {
      const base = at("relative", String(n)), project = join(base, "project");
      for (const [file, text] of Object.entries(c.files)) put(join(base, file), text);
      put(join(project, ".env"), "PI_SHELL_PREFIX=theirs\n");
      fs.mkdirSync(join(base, "here"), { recursive: true });
      process.chdir(join(base, "here"));
      const verdict = said(() => assertNoProjectValues(project, { HOME: join(base, "home"), ...c.env }, "linux"));
      process.chdir(T);
      return { ...c, refused: typeof verdict === "string" ? verdict.replace(`${project}/`, "<P>/") : null };
    });
    // What may stand where the start folder goes: each case is a data root with something at `omp-start`, and whether
    // startFolder keeps it ("kept"), puts a new one there ("made") or starts nothing ("refused"). Modes are decimal.
    type Entry = { name: string; kind: "file" | "link" | "dir" | "second_name"; text?: string; mode?: number };
    type Found = { kind: "dir" | "file" | "link" | "dangling"; mode?: number; entries?: Entry[] };
    type Folder = { root: "dir" | "file" | "none"; root_mode?: number; parent_mode?: number; found?: Found };
    const good: Entry[] = [{ name: "bunfig.toml", kind: "file", text: "", mode: 0o600 }, { name: "tsconfig.json", kind: "file", text: "{}\n", mode: 0o600 }];
    const but = (i: number, e: Partial<Entry>): Entry[] => good.map((g, n) => (n === i ? { ...g, ...e } : g));
    const dir = (entries: Entry[], mode = 0o700): Folder => ({ root: "dir", found: { kind: "dir", mode, entries } });
    const folders: Folder[] = [
      { root: "none" }, { root: "file" }, { root: "dir" }, dir(good), dir(good, 0o755), dir(good, 0o750), dir(good, 0o770), dir(good, 0o777), dir(good, 0o701), dir(good, 0o500), dir(good, 0o1700),
      dir([]), dir([good[0]!]), dir([good[1]!]), dir([...good, { name: ".env", kind: "file", text: "A=1\n", mode: 0o600 }]), dir([...good, { name: "x", kind: "dir" }]),
      dir([...good, { name: "bunfig.toml.bak", kind: "file", text: "", mode: 0o600 }]), dir([good[0]!, { name: "tsconfig.JSON", kind: "file", text: "{}\n", mode: 0o600 }]),
      dir(but(0, { text: 'preload = ["./x.ts"]\n' })), dir(but(0, { text: "\n" })), dir(but(0, { text: " " })), dir(but(1, { text: "{}" })), dir(but(1, { text: "{ }\n" })), dir(but(1, { text: "{}\r\n" })),
      dir(but(1, { text: '{"compilerOptions":{"paths":{"a":["b"]}}}\n' })), dir(but(1, { text: "" })), dir(but(1, { text: "{}\n\n" })), dir(but(1, { text: "[]\n" })),
      dir(but(0, { mode: 0o644 })), dir(but(0, { mode: 0o664 })), dir(but(0, { mode: 0o646 })), dir(but(0, { mode: 0o666 })), dir(but(0, { mode: 0o400 })), dir(but(0, { mode: 0o700 })), dir(but(1, { mode: 0o620 })), dir(but(1, { mode: 0o602 })), dir(but(1, { mode: 0o444 })),
      dir(but(0, { kind: "link" })), dir(but(1, { kind: "link" })), dir(but(0, { kind: "second_name" })), dir(but(1, { kind: "second_name" })), dir(but(0, { kind: "dir" })), dir(but(1, { kind: "dir" })),
      { root: "dir", found: { kind: "file" } }, { root: "dir", found: { kind: "link" } }, { root: "dir", found: { kind: "dangling" } },
      ...[0o700, 0o755, 0o775, 0o777, 0o757, 0o770, 0o1777, 0o720, 0o702].flatMap((root_mode): Folder[] => [{ root: "dir", root_mode }, { ...dir(good), root_mode }, { ...dir(good, 0o755), root_mode }]),
      // The folder above the data root: `parent_mode` is its mode.
      ...[0o755, 0o775, 0o777, 0o1777, 0o1775, 0o702].flatMap((parent_mode): Folder[] => [{ root: "dir", parent_mode }, { ...dir(good), parent_mode }, { root: "none", parent_mode }]),
    ];
    const inode = (p: string): number | null => { try { return fs.lstatSync(p).ino; } catch { return null; } };
    const start_folders = folders.map((f, n) => {
      const base = at("folders", String(n)), root = join(base, "root"), found = join(root, "omp-start");
      const fill = (to: string, entries: Entry[]): void => {
        for (const e of entries) {
          const path = join(to, e.name), aside = join(base, `aside-${e.name}`);
          if (e.kind === "dir") fs.mkdirSync(path);
          else if (e.kind === "link") { writeFileSync(aside, e.text ?? ""); fs.symlinkSync(aside, path); }
          else { writeFileSync(path, e.text ?? ""); fs.chmodSync(path, e.mode ?? 0o600); if (e.kind === "second_name") fs.linkSync(path, aside); }
        }
      };
      fs.mkdirSync(base, { recursive: true });
      if (f.root === "file") writeFileSync(root, "a file");
      if (f.root === "dir") fs.mkdirSync(root);
      if (f.found?.kind === "dir") { fs.mkdirSync(found); fill(found, f.found.entries ?? []); fs.chmodSync(found, f.found.mode ?? 0o700); }
      if (f.found?.kind === "file") writeFileSync(found, "a file");
      if (f.found?.kind === "link") { const theirs = join(base, "theirs"); fs.mkdirSync(theirs, { mode: 0o700 }); fill(theirs, good); fs.chmodSync(theirs, 0o700); fs.symlinkSync(theirs, found); }
      if (f.found?.kind === "dangling") fs.symlinkSync(join(base, "nothing"), found);
      if (f.root_mode !== undefined) fs.chmodSync(root, f.root_mode);
      if (f.parent_mode !== undefined) fs.chmodSync(base, f.parent_mode);
      const before = inode(found);
      const verdict = said(() => startFolder(root));
      const result = String(verdict).startsWith("StartFolderError: ") ? "refused" : before !== null && inode(found) === before ? "kept" : "made";
      for (const p of [base, root, found]) { try { if (fs.lstatSync(p).isDirectory()) fs.chmodSync(p, 0o700); } catch { /* not there */ } } // so that the scratch folder can be removed
      return { ...f, result };
    });
    // What a name that every JavaScript object answers to is filled with, in the user's own env file `<T>/names/.env`.
    const names = at("names");
    const filled_names = [...Object.getOwnPropertyNames(Object.prototype).sort(), "length", "prototype", "name", "UNSET"].map((name) => {
      put(join(names, ".env"), `PI_SHELL_PREFIX=<$${name}>\nPI_CONFIG_FILES=\${${name}}\n`);
      const out = startEnv({ HOME: names, toString: "env", UNSET_ELSEWHERE: "1" });
      return { name, prefix: out.PI_SHELL_PREFIX ?? null, files: out.PI_CONFIG_FILES ?? null };
    });
    const own = { file: "PI_SHELL_PREFIX=$P/${Q}x$NOPE${}$ ${R\nP=own\nQ=file\nCLAUDE_CODE_SHELL_PREFIX='$Q $R'\n", env: { HOME: home, R: "env", P: "env", BUN_OPTIONS: "--x" } };
    put(join(home, ".env"), own.file);
    const shown = JSON.stringify({
      launch,
      in_workspace: argvs.map(([args, workspace]) => ({ args, workspace, out: inWorkspace(args, workspace), head: headLength(args) })),
      start_root: roots.map(([env, home, platform]) => ({ env, home, platform, out: startRoot(env, home, platform) })),
      parse_env: texts.map((text) => ({ text, out: Object.entries(parseEnv(text)) })),
      start_env: { ...own, out: startEnv(own.env) },
      project_values,
      start_folders,
      filled_names,
      relative_folders,
    }, null, 1);
    writeFileSync(join(out, "start.json"), `${shown.replaceAll(T, "<T>")}\n`);
  } finally {
    process.chdir(was.cwd);
    if (was.root === undefined) delete process.env.LUCID_DATA_ROOT; else process.env.LUCID_DATA_ROOT = was.root;
    rmSync(T, { recursive: true, force: true });
  }
}

// The sandbox (harness/runs/sandbox_exec.ts): sandbox.json, built by sandbox_export.ts.
{
  const { sandboxGolden } = await import(join(here, "sandbox_export.ts"));
  writeFileSync(join(out, "sandbox.json"), await sandboxGolden());
}

// env_bytes.json: the text Bun shows for a variable that holds these bytes between `/x` and `/o`. A shell sets it,
// because a spawn from here takes text only.
{
  const cases = [
    "c080", "e282", "eda080", "f09f98", "f888808080", "ff", "80", "c3", "c378", "e08080", "f4908080", "edb080",
    "eda0bdedb880", "f0808080", "c1bf", "e278", "f09f9878", "efbfbd", "f580", "feff", "e282e282ac",
  ];
  const rows = cases.map((bytes) => {
    const set = `V=$'/x${bytes.replace(/../g, "\\x$&")}/o' exec "$0" -e 'process.stdout.write(process.env.V)'`;
    const r = spawnSync("/bin/bash", ["-c", set, process.execPath]);
    if (r.status !== 0) throw new Error(`env_bytes ${bytes}: exit ${r.status}\n${r.stderr}`);
    return { bytes: `2f78${bytes}2f6f`, text: r.stdout.toString() };
  });
  writeFileSync(join(out, "env_bytes.json"), `${JSON.stringify(rows, null, 2)}\n`);
}

// engine.json: what the engine attach, `job wake` and the data root lookup of the TypeScript give for fixed inputs
// (harness/launcher/tui_attach.ts, job_cli.ts, herd_cli.ts). No engine runs: `fetch` is a function here.
{
  const { JOB_HELP, parseJobArgv, runJobCli, wakeDataRoot, wakeDiscoveryDirs } = await import("../../../harness/launcher/job_cli.ts");
  const { herdDataRoot } = await import("../../../harness/launcher/data_root.ts");
  type Json = Record<string, unknown>;

  const jobArgv = [
    ["wake", "job_a"], ["wake", "job_a", "--trigger", "os-task"], ["wake", "j", "--trigger", "a", "--trigger", "-b"],
    [], ["wake"], ["wake", ""], ["wake", "-x"], ["list", "job_a"], ["wake", "j", "--trigger"], ["wake", "j", "extra"],
  ].map((argv) => ({ argv, parsed: parseJobArgv(argv) }));

  const roots = [
    { env: {}, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: {}, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { XDG_CONFIG_HOME: "/x" }, platform: "linux", home: "/home/u", present: [`/x/${ide}`, `/x/${ide}-5400`, "/x/LucidCreator-7"], names: ["LucidCreator-7", `${ide}-5400`, `${ide}-old`, `${ide}-12`, ide] },
    { env: { LUCID_DATA_ROOT: "/d" }, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: {}, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`, `/home/u/.config/${rustIde}`, `/home/u/.config/${rustIde}/old-data-copied`], names: [ide, rustIde, "LucidAgentIDE-old"] },
    { env: {}, platform: "darwin", home: "/Users/u", present: [`/Users/u/Library/Application Support/${ide}`, `/Users/u/Library/Application Support/${rustIde}`], names: [ide, rustIde] },
    { env: { LUCID_DATA_ROOT: "/home/u/.omp/" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "/Users/U/.OMP" }, platform: "darwin", home: "/Users/u", present: [`/Users/u/Library/Application Support/${ide}`], names: [ide, "LucidCreator"] },
    { env: { LUCID_DATA_ROOT: "/home/u/.omp///" }, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { LUCID_DATA_ROOT: "/home/u\\.omp" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "/home/U/.omp" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { LUCID_DATA_ROOT: "/home/u/.omp/sub" }, platform: "linux", home: "/home/u", present: [], names: [] },
    { env: { APPDATA: "C:/Users/u/AppData/Roaming", LUCID_DATA_ROOT: "c:/users/u/.omp" }, platform: "win32", home: "C:/Users/u", present: [`C:/Users/u/AppData/Roaming/${ide}`], names: [ide] },
    { env: { XDG_CONFIG_HOME: "/home/u" }, platform: "linux", home: "/home/u", present: [], names: [".omp"] },
    { env: { XDG_CONFIG_HOME: "cfg" }, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { XDG_CONFIG_HOME: "cfg" }, platform: "linux", home: "/home/u", present: [`cfg/${ide}`], names: [ide] },
    { env: { LUCID_DATA_ROOT: "data" }, platform: "linux", home: "/home/u", present: [`/home/u/.config/${ide}`], names: [ide] },
    { env: { APPDATA: "roaming" }, platform: "win32", home: "C:/Users/u", present: [`C:/Users/u/AppData/Roaming/${ide}`], names: [ide] },
    { env: {}, platform: "linux", home: "home/u", present: [`home/u/.config/${ide}`], names: [ide] },
  ].map((c) => {
    const exists = (p: string) => (c.present as string[]).includes(p);
    return {
      ...c,
      root: herdDataRoot(c.env, c.platform, c.home, exists),
      dirs: wakeDiscoveryDirs(c.env, c.platform, c.home, exists, () => c.names),
      engineRoot: wakeDataRoot(c.env, c.platform, c.home, exists),
    };
  });

  const vars = { LUCID_LANE_CHANNEL: "ab".repeat(32), LUCID_INTERJECT_TARGET: "cli-abc123" };
  const caps = (browser: boolean) => ({ browser, secretIntake: browser, creator: false, codeGraphAgent: true });
  const attach = [];
  for (const [name, status, reply] of [
    ["headless", 200, { clientId: "cli-abc123", env: vars, capabilities: caps(false) }],
    ["window", 200, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
    ["refused", 403, { ok: false }],
    ["stopping", 503, { ok: false, error: "engine is stopping" }],
    ["no route", 404, { ok: false }],
    ["a variable that is not LUCID's", 200, { clientId: "cli-abc123", env: { ...vars, PATH: "/evil" }, capabilities: caps(false) }],
    ["a variable that is not text", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_N: 1 }, capabilities: caps(false) }],
    ["no client id", 200, { clientId: "", env: vars, capabilities: caps(false) }],
    ["no capabilities", 200, { clientId: "cli-abc123", env: vars }],
    ["variables as a list", 200, { clientId: "cli-abc123", env: ["LUCID_A"], capabilities: caps(false) }],
    ["not an object", 200, null],
    ["a list", 200, [{ clientId: "cli-abc123", env: vars, capabilities: caps(false) }]],
    ["wrapped in data", 200, { ok: true, data: { clientId: "cli-abc123", env: vars, capabilities: caps(false) } }],
    ["no variables", 200, { clientId: "cli-abc123", capabilities: caps(false) }],
    ["variables null", 200, { clientId: "cli-abc123", env: null, capabilities: caps(false) }],
    ["an empty set of variables", 200, { clientId: "cli-abc123", env: {}, capabilities: caps(false) }],
    ["a variable in lower case", 200, { clientId: "cli-abc123", env: { lucid_a: "a" }, capabilities: caps(false) }],
    ["a variable with a space before it", 200, { clientId: "cli-abc123", env: { " LUCID_A": "a" }, capabilities: caps(false) }],
    ["the scanner's folder", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_SCANNER_DIR: "/x" }, capabilities: caps(false) }],
    ["a variable the route drops", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_GIT_URL: "http://127.0.0.1:1/x" }, capabilities: caps(false) }],
    ["the web read address of an older engine", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_WEB_READ_URL: "http://127.0.0.1:1/x" }, capabilities: caps(false) }],
    ["a variable named by the prefix alone", 200, { clientId: "cli-abc123", env: { LUCID_: "a" }, capabilities: caps(false) }],
    ["a variable without the underscore", 200, { clientId: "cli-abc123", env: { LUCIDX: "a" }, capabilities: caps(false) }],
    ["the loader's variable", 200, { clientId: "cli-abc123", env: { ...vars, LD_PRELOAD: "/x.so" }, capabilities: caps(false) }],
    ["Bun's options", 200, { clientId: "cli-abc123", env: { BUN_OPTIONS: "--preload /x.ts" }, capabilities: caps(false) }],
    ["a variable that is null", 200, { clientId: "cli-abc123", env: { LUCID_A: null }, capabilities: caps(false) }],
    ["a variable that is true", 200, { clientId: "cli-abc123", env: { LUCID_A: true }, capabilities: caps(false) }],
    ["a variable that is an object", 200, { clientId: "cli-abc123", env: { LUCID_A: { b: "c" } }, capabilities: caps(false) }],
    ["an empty variable", 200, { clientId: "cli-abc123", env: { LUCID_DEV_URL: "" }, capabilities: caps(false) }],
    ["a client id that is a number", 200, { clientId: 7, env: vars, capabilities: caps(false) }],
    ["capabilities null", 200, { clientId: "cli-abc123", env: vars, capabilities: null }],
    ["capabilities as text", 200, { clientId: "cli-abc123", env: vars, capabilities: "browser" }],
    ["capabilities as a list", 200, { clientId: "cli-abc123", env: vars, capabilities: [] }],
    ["the web read address beside capabilities as a list", 200, { clientId: "cli-abc123", env: { ...vars, LUCID_WEB_READ_URL: "http://127.0.0.1:1/x" }, capabilities: [] }],
    ["a window that is not true", 200, { clientId: "cli-abc123", env: vars, capabilities: { browser: "true", secretIntake: 1 } }],
    ["no capability named", 200, { clientId: "cli-abc123", env: vars, capabilities: {} }],
    ["created", 201, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
    ["a well-formed reply with a refusing status", 409, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
    ["a well-formed reply with a server error", 500, { clientId: "cli-abc123", env: vars, capabilities: caps(true) }],
  ] as const) {
    let stderr = "";
    const r = await attachEngine({
      env: { HOME: scratch }, pid: 4242, stderr: (s) => { stderr += s; }, find: async () => disc as never, spawnEngine: async () => null,
      fetchFn: (async () => new Response(JSON.stringify(reply), { status })) as unknown as typeof fetch,
    });
    attach.push({ name, status, reply, stderr, attached: r ? { env: r.env, notices: r.notices, secretNotice: r.secretNotice } : null });
  }
  let none = "";
  await attachEngine({ env: { HOME: scratch, LUCID_DATA_ROOT: scratch }, pid: 4242, stderr: (s) => { none += s; }, find: async () => null, spawnEngine: async () => null });
  attach.push({ name: "no engine", status: 0, reply: null, stderr: none, attached: null });

  const job = [];
  for (const c of [
    { name: "woken by a running engine", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: true, data: { fireAt: 5 } }, polls: [] as Json[] },
    { name: "refused", argv: ["wake", "job a/b", "--trigger", "os-task"], engine: true, started: true, nonce: undefined, wake: { ok: false, refused: "not-armed" }, polls: [] as Json[] },
    { name: "no engine", argv: ["wake", "job_a"], engine: false, started: false, nonce: "N", wake: {}, polls: [] as Json[] },
    { name: "a started engine stays up while another job runs or waits", argv: ["wake", "job_a"], engine: true, started: true, nonce: "N", wake: { ok: true, data: { fireAt: 0 } }, polls: [
      { running: ["job_b"], jobs: [{ id: "job_a", maxMinutes: 30, lastOutcome: "ok" }, { id: "job_b", maxMinutes: 30 }] },
      { running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "waiting" }] },
      { running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "ok" }] },
    ] },
    { name: "a window attached to the started engine", argv: ["wake", "job_a"], engine: true, started: true, nonce: "N", wake: { ok: true }, polls: [{ running: ["job_a"], uiAttached: true }] },
    { name: "an answer without ok", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { data: { fireAt: 1 } }, polls: [] as Json[] },
    { name: "ok that is null", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: null }, polls: [] as Json[] },
    { name: "ok that is zero", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: 0 }, polls: [] as Json[] },
    { name: "ok that is empty text", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: "" }, polls: [] as Json[] },
    { name: "ok that is false with a reason", argv: ["wake", "job_a"], engine: true, started: false, nonce: "N", wake: { ok: false, refused: "outside-window" }, polls: [] as Json[] },
    { name: "an empty answer", argv: ["wake", "job_a"], engine: true, started: true, nonce: "N", wake: {}, polls: [] as Json[] },
  ]) {
    const out: string[] = [];
    const calls: { method: string; path: string; body: string; client: string | null }[] = [];
    let polled = 0, stopped = false;
    const code = await runJobCli(c.argv, {}, {
      attach: async () => (c.engine ? { engine: { port: 1, token: "t" }, stop: c.started ? async () => { stopped = true; } : null } : null),
      nonce: () => c.nonce,
      fetch: (async (url: string, init: RequestInit = {}) => {
        calls.push({ method: init.method ?? "GET", path: new URL(url).pathname, body: String(init.body ?? ""), client: new Headers(init.headers).get("x-lucid-client") });
        return Response.json(url.endsWith("/wake") ? c.wake : { ok: true, data: c.polls[Math.min(polled++, c.polls.length - 1)] });
      }) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: (l) => { out.push(l); },
    });
    job.push({ ...c, code, out, calls, stopped });
  }
  // Replies byte for byte (each character one byte) from a socket on 127.0.0.1, read by the `fetch` of this Bun: whether
  // the health check proves the engine, the attach is taken and the job counts as woken.
  const { verifyDiscovery } = await import("../../../desktop/engine_discovery.ts");
  const body = JSON.stringify({ ok: true, nonce: disc.nonce, clientId: "cli-abc123", env: {}, capabilities: {} });
  const length = `Content-Length: ${body.length}\r\n`;
  const reply = (headers = length, status = "HTTP/1.1 200 OK", rest = body) => `${status}\r\n${headers}\r\n${rest}`;
  const served = async <T>(bytes: string, ask: (port: number) => Promise<T>, woke = bytes, turns: readonly string[] = [bytes]): Promise<T> => {
    let looks = 0;
    const server = createServer((socket) => {
      socket.on("error", () => {});
      socket.once("data", (asked) => {
        const text = asked.toString("latin1").startsWith("POST") ? woke : turns[looks++ % turns.length];
        socket.end(Buffer.from(text, "latin1"));
      });
    });
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    try {
      return await ask((server.address() as { port: number }).port);
    } finally {
      server.close();
    }
  };
  const extra = (line: string) => reply(`${line}\r\n${length}`);
  const padded = (value: string, of = body) => `${of.slice(0, -1)},"x":${value}}`;
  // Stored, not compressed, and no system named: the same bytes from every zlib.
  const gzipped = (text: string) => {
    const bytes = gzipSync(text, { level: 0 });
    bytes[9] = 0xff;
    return `HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: ${bytes.length}\r\n\r\n${bytes.toString("latin1")}`;
  };
  const status = (line: string) => reply(length, line);
  const chunked = (text: string) => reply("Transfer-Encoding: chunked\r\n", undefined, `${text.length.toString(16)}\r\n${text}\r\n0\r\n\r\n`);
  const bareLf = (bytes: string) => bytes.replace(/\r\n/g, "\n").replace("\n\n", "\r\n\r\n");
  const addressed = body.replace(`"env":{}`, `"env":{"LUCID_WEB_READ_URL":"http://127.0.0.1:1/x"}`);
  const raw = [];
  for (const [name, bytes] of [
    ["a plain reply", reply()],
    ["no length", reply("")],
    ["HTTP/1.0", status("HTTP/1.0 200 OK")],
    ["no reason", status("HTTP/1.1 200")],
    ["an identity encoding", extra("Content-Encoding: identity")],
    ["bytes after the length", `${reply()}junk`],
    ["status HTTP/1.x", status("HTTP/1.x 200 OK")],
    ["status 0200", status("HTTP/1.1 0200 OK")],
    ["status +200", status("HTTP/1.1 +200 OK")],
    ["status 2000", status("HTTP/1.1 2000 OK")],
    ["status 101", status("HTTP/1.1 101 Switching Protocols")],
    ["status 199", status("HTTP/1.1 199 X")],
    ["a control byte in the reason", status("HTTP/1.1 200 O\x01K")],
    ["status 204", status("HTTP/1.1 204 No Content")],
    ["status 204 without a length", reply("", "HTTP/1.1 204 No Content")],
    ["status 205", status("HTTP/1.1 205 Reset Content")],
    ["status 304", status("HTTP/1.1 304 Not Modified")],
    ["a redirect to itself", reply(`Location: /\r\n${length}`, "HTTP/1.1 302 Found")],
    ["a gzip encoding over a plain body", extra("Content-Encoding: gzip")],
    ["a br encoding over a plain body", extra("Content-Encoding: br")],
    ["a deflate encoding over a plain body", extra("Content-Encoding: deflate")],
    ["a zstd encoding over a plain body", extra("Content-Encoding: zstd")],
    ["a header without a colon", extra("nocolon")],
    ["a space in a header name", extra("a b: c")],
    ["an empty header name", extra(": c")],
    ["a NUL in a header name", extra("a\0: c")],
    ["a NUL in a header value", extra("a: c\0d")],
    ["a folded header", extra("a: b\r\n c")],
    ["a lone CR in a header", extra("a: b\rc")],
    ["two lengths that differ", extra("Content-Length: 1")],
    ["a length with a plus", reply(`Content-Length: +${body.length}\r\n`)],
    ["a body cut short", reply(`Content-Length: ${body.length + 1}\r\n`)],
    ["a length given twice", extra(length.trimEnd())],
    ["a redirect without a Location", status("HTTP/1.1 302 Found")],
    ["status 300", status("HTTP/1.1 300 Multiple Choices")],
    ["status HTTP/1.2", status("HTTP/1.2 200 OK")],
    ["two spaces before the status", status("HTTP/1.1  200 OK")],
    ["lines that end in LF alone", bareLf(reply())],
    ["a 100 before the reply", `HTTP/1.1 100 Continue\r\n\r\n${reply()}`],
    ["a chunked reply", chunked(body)],
    ["a transfer encoding that is identity", extra("Transfer-Encoding: identity")],
    ["an unknown content encoding", extra("Content-Encoding: compress")],
    ["more than 100 headers", reply(`${"x: y\r\n".repeat(100)}${length}`)],
    ["a head over 16 KiB", extra(`x: ${"y".repeat(17000)}`)],
    ["a body that is not UTF-8", reply("", undefined, body.replace("{}", `{"LUCID_DEV_URL":"\xff"}`))],
    ["a gzip reply", gzipped(body)],
    ["an identity encoding given twice", extra("Content-Encoding: identity, identity")],
    ["an empty content encoding", extra("Content-Encoding:")],
    ["a lone surrogate escape", reply("", undefined, padded(`"\\ud800"`))],
    ["a number past a double", reply("", undefined, padded("1e999"))],
    ["nesting past 128", reply("", undefined, padded(`${"[".repeat(200)}${"]".repeat(200)}`))],
    ["a reply over 64 KiB", reply("", undefined, padded(`"${"y".repeat(65536)}"`))],
    ["the web read address in a chunked reply", chunked(addressed)],
    ["the web read address in a reply with lines that end in LF alone", bareLf(reply(`Content-Length: ${addressed.length}\r\n`, undefined, addressed))],
  ] as const) {
    const health = await served(bytes, (port) => verifyDiscovery({ port, nonce: disc.nonce }));
    const attached = await served(bytes, async (port) =>
      null !== await attachEngine({ env: { HOME: scratch }, pid: 4242, stderr: () => {}, find: async () => ({ ...disc, port }) as never, spawnEngine: async () => null }));
    const woken = await served(bytes, async (port) => {
      try {
        return 0 === await runJobCli(["wake", "job_a"], {}, {
          attach: async () => ({ engine: { port, token: "t" }, stop: null }),
          nonce: () => "N", sleep: async () => {}, now: () => 0, out: () => {},
        });
      } catch {
        return false; // the error leaves the command
      }
    });
    raw.push({ name, reply: bytes, health, attached, woken });
  }

  // The watch of a started engine: every look at the job list gets `replies` in turn (one reply repeated when
  // `replies` holds one). `looks` is how many are taken before the command ends or, at 500, is still watching;
  // `left` is an engine it does not stop.
  const start = 1_800_000_000_000;
  const listed = (data: unknown) => JSON.stringify({ ok: true, data });
  const ui = listed({ uiAttached: true });
  const busy = listed({ running: ["job_a"], jobs: [{ id: "job_a", maxMinutes: 30 }] });
  const wrong = { running: 5 };
  const answer = (text: string, line = "HTTP/1.1 200 OK", headers = "") => reply(`${headers}Content-Length: ${text.length}\r\n`, line, text);
  const looked = (data: unknown) => answer(listed(data));
  const watched: [string, string | [string, string], unknown?][] = [];
  for (const code of [301, 302, 303, 307, 308]) {
    for (const [what, text] of [["a window", ui], ["a running job", busy]] as const) {
      watched.push([`${code} to itself, ${what}`, answer(text, `HTTP/1.1 ${code} X`, "Location: /api/jobs\r\n")]);
    }
  }
  watched.push(
    ["301 without a Location, a window", answer(ui, "HTTP/1.1 301 X")],
    ["302 without a Location, a running job", answer(busy, "HTTP/1.1 302 X")],
    ["302 without a Location, running a number", answer(listed(wrong), "HTTP/1.1 302 X")],
  );
  for (const [name, data] of [
    ["running a number", wrong], ["running zero", { running: 0 }], ["running an object", { running: {} }],
    ["running true", { running: true }], ["running false", { running: false }], ["jobs a text", { jobs: "x" }],
    ["jobs an empty text", { jobs: "" }], ["jobs an object", { jobs: {} }], ["jobs a number", { jobs: 7 }],
    ["jobs false", { jobs: false }], ["jobs holding null", { jobs: [null] }],
    ["jobs holding null beside a running job", { running: ["job_a"], jobs: [{ id: "job_a" }, null] }],
    ["running a number and jobs a text", { running: 5, jobs: "x" }],
    ["a window beside running a number", { uiAttached: true, running: 5 }],
    ["both null", { running: null, jobs: null }], ["running an empty text", { running: "" }],
    ["jobs holding no objects", { jobs: [5, "x", [], true] }], ["data a number", 5], ["data a text", "x"],
    ["running a text", { running: "job_a" }], ["running holding a number", { running: [5] }],
    ["running holding null", { running: [null] }],
    ["a job id that is a number", { jobs: [{ id: 5, lastOutcome: "waiting" }] }],
    ["a cap that is a text", { running: ["job_a"], jobs: [{ id: "job_a", maxMinutes: "30" }] }],
    // A value of the wrong type anywhere the watch reads: this program takes it as unreadable at once, the
    // TypeScript at the look on which it throws.
    ["a running entry that is null", { running: [null], jobs: [] }],
    ["a jobs entry that is a number", { jobs: [5] }],
    ["a jobs entry that is a text", { jobs: ["x"] }],
  ] as const) watched.push([name, looked(data)]);
  // Rows whose looks give more than one reply in turn.
  for (const [name, turns] of [
    ["a running entry that is null, then jobs a number", [looked({ running: [null], jobs: [] }), looked({ jobs: 5 })]],
    ["a jobs entry that is a number, then a window", [looked({ jobs: [5] }), looked({ uiAttached: true })]],
    ["a jobs entry that is a text, then busy", [looked({ jobs: ["x"] }), looked({ running: ["job_a"], jobs: [{ id: "job_a" }] })]],
    ["a job id that is a number, then jobs false", [looked({ jobs: [{ id: 5, lastOutcome: "waiting" }] }), looked({ jobs: false })]],
    ["a job without an id, then one without", [looked({ jobs: [{}] }), looked({ jobs: [{}] })]],
    ["a waiting job without an id, then jobs a number", [looked({ jobs: [{ lastOutcome: "waiting" }] }), looked({ jobs: 5 })]],
    ["a waiting job whose id is null, then jobs a number", [looked({ jobs: [{ id: null, lastOutcome: "waiting" }] }), looked({ jobs: 5 })]],
  ] as const) watched.push([name, turns]);
  for (const [name, fireAt] of [["false", false], ["true", true], ["an empty text", ""], ["a text", "soon"], ["an object", {}], ["null", null]] as const) {
    watched.push([`a fireAt that is ${name}`, answer(busy), fireAt]);
  }
  const broken = listed(wrong);
  watched.push(
    ["running a number beside a lone surrogate", answer(padded(`"\\ud800"`, broken))],
    ["running a number beside a number past a double", answer(padded("1e999", broken))],
    ["running a number beside nesting past 128", answer(padded(`${"[".repeat(200)}${"]".repeat(200)}`, broken))],
    ["running a number beside a byte that is not UTF-8", answer(padded(`"\xff"`, broken))],
    ["running a number in a chunked reply", reply("Transfer-Encoding: chunked\r\n", undefined, `${broken.length.toString(16)}\r\n${broken}\r\n0\r\n\r\n`)],
    ["running a number in a gzip reply", gzipped(broken)],
    ["a window in a gzip reply", gzipped(ui)],
    ["a window beside a number past a double", answer(padded("1e999", ui))],
    ["a window beside a lone surrogate", answer(padded(`"\\ud800"`, ui))],
    ["not JSON", answer("{")],
    ["no reply", ""],
  );
  const watch = [];
  for (const [name, replies, fireAt = start] of watched) {
    const wake = { ok: true, data: { fireAt } };
    let sleeps = 0, stopped = false, code = 0;
    const turns = Array.isArray(replies) ? replies : [replies];
    await served(turns[0], async (port) => {
      try {
        code = await runJobCli(["wake", "job_a"], {}, {
          attach: async () => ({ engine: { port, token: "t" }, stop: async () => { stopped = true; } }),
          nonce: () => "N", out: () => {}, now: () => start + sleeps * 5000,
          sleep: async () => { if (sleeps === 500) throw new Error("still watching"); sleeps++; },
        });
      } catch (e) {
        // A command still watching has not ended; any other error leaves it, which is exit code 1.
        if ((e as Error).message === "still watching") stopped = false;
        else code = 1;
      }
    }, answer(JSON.stringify(wake)), turns);
    watch.push({ name, wake, replies: turns, code, looks: sleeps, left: !stopped });
  }

  // One engine that answers each path of the attach route in its own way. The TypeScript asks the earlier one only.
  const taken = { status: 200, reply: { clientId: "cli-abc123", env: { ...vars, LUCID_WEB_READ_URL: "http://127.0.0.1:1/x" }, capabilities: caps(false) } };
  const no = (status: number, text = "no") => ({ status, reply: text });
  const paths = [];
  for (const [name, current, earlier] of [
    ["403, then an attach", no(403), taken],
    ["400, then an attach", no(400), taken],
    ["500, then an attach", no(500), taken],
    ["204, then an attach", no(204, ""), taken],
    ["a redirect, then an attach", no(302), taken],
    ["a page, then an attach", no(200, "<html></html>"), taken],
    ["an empty object, then an attach", no(200, "{}"), taken],
    ["no reply, then an attach", null, taken],
    ["404, then an attach", no(404), taken],
    ["403 on both", no(403), no(403)],
    ["403, then 404", no(403), no(404)],
    ["an empty object, then 403", no(200, "{}"), no(403)],
  ] as const) {
    const r = await attachEngine({
      env: { HOME: scratch }, pid: 4242, stderr: () => {}, find: async () => disc as never, spawnEngine: async () => null,
      fetchFn: (async () => new Response(typeof earlier.reply === "string" ? earlier.reply || null : JSON.stringify(earlier.reply), { status: earlier.status })) as unknown as typeof fetch,
    });
    paths.push({ name, current, earlier, attached: r ? r.env : null });
  }

  // findEngine reads the token folders under the home folder of its process, and Bun keeps the one it started with: the
  // cases with engines in data folders run in a process of their own, with a scratch home folder.
  const home = mkdtempSync(join(tmpdir(), "lucid-cli-export-engines-"));
  const child = spawnSync(process.execPath, [import.meta.path, "folders"], { env: { ...process.env, HOME: home }, cwd: here });
  rmSync(home, { recursive: true, force: true });
  if (child.status !== 0) throw new Error(`export.ts folders: exit ${child.status}\n${child.stderr}`);
  const folders = JSON.parse(child.stdout.toString());

  writeFileSync(join(out, "engine.json"), `${JSON.stringify({ jobHelp: JOB_HELP, jobArgv, roots, attach, job, raw, watch, paths, folders }, null, 2)}\n`);
}

// Engines in data folders, the newer file of a folder first: which one the TypeScript's search and attach end at.
// Each engine names its folder in the session's variables. The token folders are the ones under HOME.
async function engineFolders(): Promise<unknown[]> {
  const home = process.env.HOME!;
  // Not a static import: the hub loads the launcher, which makes LUCID's start folder (see argv.json below).
  const { findEngine } = await import("../../../harness/launcher/hub_tui.ts");
  const ended = Bun.spawn(["true"]);
  await ended.exited;
  const folders = [];
  for (const [n, [name, row]] of ([
    ["an unseen engine before a visible one", [["unseen"], ["live"]]],
    ["a visible engine before an unseen one", [["live"], ["unseen"]]],
    ["an unseen engine newer than a visible one", [["unseen", "live"]]],
    ["a visible engine newer than an unseen one", [["live", "unseen"]]],
    ["no engine, then a visible one", [[], ["live"]]],
    ["a visible engine that refuses, before another", [["refusing"], ["live"]]],
    ["a process number past 32 bits", [["wide pid"], ["live"]]],
    ["a process number past 32 bits after the engine", [["live"], ["wide pid"]]],
    ["a number past a double in the file", [["big number", "live"]]],
    ["nesting past 128 in the file", [["deep", "live"]]],
    ["a file over 64 KiB", [["long", "live"]]],
    ["a file of another version", [["another version"], ["live"]]],
    ["a gone process whose port redirects", [["redirects"], ["live"]]],
    ["a gone process whose redirect leads to the nonce", [["redirects to the nonce"], ["live"]]],
    ["a gone process whose reply ends in a reset", [["reset"], ["live"]]],
    ["a gone process whose port greets as ssh", [["banner"], ["live"]]],
    ["a reused process number whose port greets as ssh", [["reused banner"], ["live"]]],
    ["a gone process whose port sends a page in gzip", [["gzip page"], ["live"]]],
    ["a gone process whose port sends braces that are no JSON", [["braces reply"], ["live"]]],
    ["a reused process number whose port redirects", [["reused redirects"], ["live"]]],
    ["a reused process number whose redirect leads to the nonce", [["reused redirect to nonce"], ["live"]]],
    ["a gone process whose port redirects to itself slowly", [["slow redirects"], ["live"]]],
    ["braces in the file", [["braces file"], ["live"]]],
    ["a start time that is no ISO time", [["undated", "live"]]],
  ] as const).entries()) {
    const servers: { close: () => void }[] = [];
    const dirs = [];
    for (const [folder, files] of row.entries()) {
      const dir = join(home, `folders-${n}`, String(folder));
      mkdirSync(dir, { recursive: true });
      dirs.push(dir);
      const tokens = discoveryDir({ LUCID_DATA_ROOT: dir });
      mkdirSync(tokens, { recursive: true, mode: 0o700 });
      for (const [at, kind] of files.entries()) {
        const health = JSON.stringify({ ok: true, nonce: disc.nonce });
        const server = createServer((socket) => {
          socket.on("error", () => {});
          socket.once("data", (asked) => {
            const [method, path] = asked.toString("latin1").split(" ");
            const send = (status: string, text: string, headers = "") => socket.end(`HTTP/1.1 ${status}\r\n${headers}Connection: close\r\nContent-Length: ${text.length}\r\n\r\n${text}`);
            if (method === "POST") {
              if (kind === "refusing") return send("403 X", "no");
              const from = kind === "undated" ? `folder ${folder}, undated` : `folder ${folder}`;
              return send("200 OK", JSON.stringify({ clientId: "cli-abc123", env: { LUCID_WEB_READ_URL: from }, capabilities: {} }));
            }
            if (kind.endsWith("banner")) return void socket.end("SSH-2.0-OpenSSH_9.9\r\n");
            if (kind === "gzip page") {
              const page = gzipSync("<html></html>");
              return void socket.end(Buffer.concat([Buffer.from(`HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: ${page.length}\r\n\r\n`), page]));
            }
            if (kind === "braces reply") return send("200 OK", "{x}");
            if (kind === "slow redirects") return void setTimeout(() => send("302 Found", "", "Location: /api/health\r\n"), 1500);
            if (kind === "reused redirects") return path === "/login" ? send("200 OK", "<html></html>") : send("302 Found", "", "Location: /login\r\n");
            if (kind === "reused redirect to nonce" && path !== "/at") return send("302 Found", "", "Location: /at\r\n");
            if (kind === "redirects") return path === "/login" ? send("200 OK", "<html></html>") : send("302 Found", "", "Location: /login\r\n");
            if (kind === "redirects to the nonce" && path !== "/at") return send("302 Found", "", "Location: /at\r\n");
            if (kind === "reset") {
              socket.write(`HTTP/1.1 200 OK\r\n\r\n${health}`);
              return void setTimeout(() => socket.resetAndDestroy(), 100);
            }
            return send("200 OK", health);
          });
        });
        await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
        servers.push(server);
        const port = (server.address() as { port: number }).port;
        const gone = ["unseen", "redirects", "redirects to the nonce", "reset", "banner", "gzip page", "braces reply", "slow redirects"].includes(kind);
        const file = JSON.stringify({ ...disc, port, pid: gone ? ended.pid : process.pid, startedAt: kind === "undated" ? "~" : `2026-01-0${9 - at}T00:00:00.000Z` });
        const more: Record<string, string> = { "big number": "1e999", deep: `${"[".repeat(200)}${"]".repeat(200)}`, long: `"${"y".repeat(65536)}"` };
        const extra = more[kind];
        writeFileSync(join(tokens, `engine-discovery-${port}.json`),
          kind === "braces file" ? "{x}"
            : extra ? `${file.slice(0, -1)},"x":${extra}}`
            : kind === "wide pid" ? file.replace(`"pid":${process.pid}`, `"pid":4294967297`)
            : kind === "another version" ? file.replace(`"v":1`, `"v":2`) : file, { mode: 0o600 });
      }
    }
    // The wake folders of this environment are the data root, then the app's: the search gets this row's in turn.
    const app = join(home, "folders-config");
    mkdirSync(join(app, ide), { recursive: true });
    let looked = 0;
    const r = await attachEngine({
      env: { HOME: home, LUCID_DATA_ROOT: home, XDG_CONFIG_HOME: app }, pid: 4242, stderr: () => {}, spawnEngine: async () => null,
      find: async () => (looked < dirs.length ? findEngine({ LUCID_DATA_ROOT: dirs[looked++] }) : null),
    });
    for (const server of servers) server.close();
    folders.push({ name, folders: row, attached: r ? r.env : null });
  }

  return folders;
}
