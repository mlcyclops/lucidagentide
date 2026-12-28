// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text, what `lucid stats` prints for session.jsonl, what `lucid check` prints (check.json), and what the TypeScript
// rules of the check before a start decide for a list of cases (preflight_cases.json). native/crates/lucid-cli
// compares its own output and its own decisions with them.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;
const repo = join(here, "..", "..", "..");
const launcher = join(repo, "harness", "launcher", "lucid_acp.ts");
const session = join(here, "session.jsonl");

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
} finally {
  for (const dir of [scratch, join(here, ".bun")]) rmSync(dir, { recursive: true, force: true });
}
