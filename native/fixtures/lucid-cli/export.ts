// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text and what `lucid stats` prints for session.jsonl. native/crates/lucid-cli compares its own output with them.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;
const launcher = join(here, "..", "..", "..", "harness", "launcher", "lucid_acp.ts");
const session = join(here, "session.jsonl");
// The home folder is this one, so the session shows as `~/session.jsonl` and no rate limits are found. The launcher's
// start folder goes to a scratch folder. Without node_modules Bun fetches the packages into `.bun` here: removed at the end.
const scratch = mkdtempSync(join(tmpdir(), "lucid-cli-export-"));
const env = { ...process.env, HOME: here, LUCID_DATA_ROOT: scratch };
const run = (...args: string[]) => {
  const r = spawnSync(process.execPath, [launcher, ...args], { env, cwd: here });
  if (r.status !== 0) throw new Error(`lucid ${args.join(" ")}: exit ${r.status}\n${r.stderr}`);
  return r;
};
try {
  writeFileSync(join(here, "help.txt"), run("--help").stderr);
  writeFileSync(join(here, "stats.txt"), run("stats", "--session", session).stdout);
  writeFileSync(join(here, "stats.json"), run("stats", "--json", "--session", session).stdout);
  writeFileSync(join(here, "stats_budgets.json"), run("stats", "--json", "--budgets", "--session", session).stdout);
  writeFileSync(join(here, "stats_none.json"), run("stats", "--json", "--session", join(here, "missing.jsonl")).stdout);
  // `lucid check` with tests/fake_sidecar.sh of the crate as the scanner's Python: what it prints and its exit code
  // for each way the sidecar answers or fails. `no_python_file` names a file that is not there.
  const fake = join(here, "..", "..", "crates", "lucid-cli", "tests", "fake_sidecar.sh");
  const modes = ["ok", "noisy", "error", "error_null", "malformed", "no_version", "garbage_exit", "wrong_id_exit", "exit3", "killed", "hang"];
  const check: Record<string, { code: number | null; stdout: string }> = {};
  for (const mode of [...modes, "no_python_file"]) {
    const python = mode === "no_python_file" ? join(here, "no-such-python") : fake;
    const r = spawnSync(process.execPath, [launcher, "check"], { env: { ...env, SCANNER_PYTHON: python, SCANNER_FAKE: mode }, cwd: here });
    check[mode] = { code: r.status, stdout: r.stdout.toString() };
  }
  writeFileSync(join(here, "check.json"), `${JSON.stringify(check, null, 2)}\n`);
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
    writeFileSync(join(here, "start.json"), `${shown.replaceAll(T, "<T>")}\n`);
  } finally {
    process.chdir(was.cwd);
    if (was.root === undefined) delete process.env.LUCID_DATA_ROOT; else process.env.LUCID_DATA_ROOT = was.root;
    rmSync(T, { recursive: true, force: true });
  }
}
