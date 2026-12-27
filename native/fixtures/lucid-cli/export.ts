// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text and what `lucid stats` prints for session.jsonl. native/crates/lucid-cli compares its own output with them.
// Also the omp arguments of each mode, the appended policy texts and the refusal words, from the launcher's builders.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { MASTER_APPENDED_POLICY, cliMasterSession } from "../../../desktop/master_extensions.ts";
import { partLabel, protectionRefusal } from "../../../harness/omp/protection_refusal.ts";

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

  // The omp arguments of each mode (argv.json), the policy texts (native/crates/lucid-cli/policy/) and the refusal
  // words (refusal.json), from the launcher's own builders. The launcher is loaded here and not at the top: loading it
  // makes LUCID's start folder, which goes to scratch only once the variable is set.
  process.env.LUCID_DATA_ROOT = scratch;
  const root = join(here, "..", "..", "..");
  const { APPENDED_POLICY, buildAcpArgs, buildRpcArgs, buildTuiArgs, repoRoot } = await import(launcher);
  const refusalSource = join(root, "harness", "omp", "protection_refusal.ts");
  const repo: string = repoRoot();
  // The checkout's path reads as a fixed one, so the file is the same wherever it is made.
  const fixed = (args: string[]) => args.map((a) => a.split(repo).join("/opt/lucid"));
  const json = (v: unknown) => `${JSON.stringify(v, null, 1)}\n`;
  const prompt = ["--model", "haiku", "-p", "hi"];
  const headless = cliMasterSession({ hasMain: false, creator: false, codeGraph: false });
  const window = cliMasterSession({ hasMain: true, creator: true, codeGraph: true });
  writeFileSync(join(here, "argv.json"), json({
    session: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt })),
    session_attached_headless: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: headless })),
    session_attached_window: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: window })),
    session_own_config: fixed(buildTuiArgs({ repo, passthru: ["--config", "/mine.yml", "--", "--config is a word here"] })),
    acp: fixed(buildAcpArgs({ repo })),
    acp_isolate: fixed(buildAcpArgs({ repo, isolate: true })),
    rpc: fixed(buildRpcArgs({ repo, passthru: ["--mode", "rpc", "--resume", "s1"] })),
  }));
  const policy = join(root, "native", "crates", "lucid-cli", "policy");
  writeFileSync(join(policy, "appended.txt"), APPENDED_POLICY);
  writeFileSync(join(policy, "master.txt"), MASTER_APPENDED_POLICY);
  const unprinted: number[][] = [];
  for (let c = 0; c <= 0x10ffff; c++) {
    if ((c >= 0xd800 && c <= 0xdfff) || c === 0x3f || partLabel(String.fromCodePoint(c)) !== "?") continue;
    const last = unprinted.at(-1);
    if (last && last[1] === c - 1) last[1] = c; else unprinted.push([c, c]);
  }
  const labels = /const LABELS[^{]*\{([^}]*)\}/.exec(readFileSync(refusalSource, "utf8"))![1]!;
  const names = [...labels.matchAll(/^\s*"?([\w.]+)"?:/gm)].map((m) => m[1]!);
  const cases: [string[], "absent" | "foreign" | "one of" | "silent"][] = [
    [[], "absent"], [["security_extension.ts"], "absent"], [["mcp_result_gate", "session_config.yml"], "absent"],
    [["mine.ts", "a\u001b[2Jb\u202e"], "foreign"], [["session_guard_extension"], "silent"],
    [["checkin_extension", "commit_gate_extension"], "one of"], [["checkin_extension"], "one of"],
  ];
  writeFileSync(join(here, "refusal.json"), json({
    unprinted: unprinted.map(([from, to]) => `${from!.toString(16)}-${to!.toString(16)}`),
    labels: names.map((n) => [n, partLabel(n)]),
    refusals: cases.map(([parts, why]) => ({ parts, why, text: protectionRefusal(parts, why) })),
  }));
} finally {
  for (const dir of [scratch, join(here, ".bun")]) rmSync(dir, { recursive: true, force: true });
}

// start.json: how omp is started (native/crates/lucid-cli/src/start_folder.rs and omp_launch.rs), from
// desktop/start_folder.ts and desktop/omp_bin.ts. The launch runs in a made-up install under a scratch folder, which the
// file names `<T>`: `<T>/repo` holds copies of the two modules and the files a start checks, `<T>/repo/node_modules/.bin/omp`
// links to a script with a Bun shebang, `<T>/bin/omp` is a shell script, `<T>/runtimes/bun` stands for Bun. `start_env.file` is `<T>/home/.env`.
{
  const fs = await import("node:fs");
  const { parseEnv } = await import("node:util");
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
    const { ompSessionLaunch } = await import(at("repo", "desktop", "omp_bin.ts"));
    const { inWorkspace, headLength, startRoot, startEnv } = await import(at("repo", "desktop", "start_folder.ts"));
    const env = { HOME: home };
    const said = (run: () => unknown): unknown => { try { return run(); } catch (e) { return `${(e as Error).name}: ${(e as Error).message}`; } };
    const launch: Record<string, unknown> = {
      with_bun: [...ompSessionLaunch(shim, ws, env, bun), ...inWorkspace(["acp", "-e", "x"], ws)],
      session_with_bun: [...ompSessionLaunch(shim, ws, env, bun), ...inWorkspace(["--model", "m"], ws)],
      without_bun: [...ompSessionLaunch(shim, ws, env, ""), ...inWorkspace(["acp", "-e", "x"], ws)],
      bun_not_there: ompSessionLaunch(shim, ws, env, at("runtimes", "none")),
      not_a_shim: ompSessionLaunch(plain, ws, env, bun),
    };
    put(join(ws, ".env"), "OMP_SHELL_PREFIX=theirs\n");
    launch.project_names_the_shell = said(() => ompSessionLaunch(shim, ws, env, ""));
    launch.project_with_bun = ompSessionLaunch(shim, ws, env, bun);
    launch.user_named_it = ompSessionLaunch(shim, ws, { ...env, PI_SHELL_PREFIX: "mine" }, "");
    fs.chmodSync(program, 0o644);
    launch.program_not_executable = said(() => ompSessionLaunch(shim, ws, env, bun));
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
    const own = { file: "PI_SHELL_PREFIX=$P/${Q}x$NOPE${}$ ${R\nP=own\nQ=file\nCLAUDE_CODE_SHELL_PREFIX='$Q $R'\n", env: { HOME: home, R: "env", P: "env", BUN_OPTIONS: "--x" } };
    put(join(home, ".env"), own.file);
    const shown = JSON.stringify({
      launch,
      in_workspace: argvs.map(([args, workspace]) => ({ args, workspace, out: inWorkspace(args, workspace), head: headLength(args) })),
      start_root: roots.map(([env, home, platform]) => ({ env, home, platform, out: startRoot(env, home, platform) })),
      parse_env: texts.map((text) => ({ text, out: Object.entries(parseEnv(text)) })),
      start_env: { ...own, out: startEnv(own.env) },
    }, null, 1);
    writeFileSync(join(here, "start.json"), `${shown.replaceAll(T, "<T>")}\n`);
  } finally {
    process.chdir(was.cwd);
    if (was.root === undefined) delete process.env.LUCID_DATA_ROOT; else process.env.LUCID_DATA_ROOT = was.root;
    rmSync(T, { recursive: true, force: true });
  }
// The sandbox (harness/runs/sandbox_exec.ts): the bwrap and Seatbelt plans for fixed inputs, what resolveBackend
// answers per platform, the disclosure line and the proxy variables, in sandbox.json. No path below exists, so the
// real path of each is itself on any machine.
{
  const sb = await import(join(here, "..", "..", "..", "harness", "runs", "sandbox_exec.ts"));
  const { PROFILE_CAPS } = await import(join(here, "..", "..", "..", "harness", "runs", "profiles.ts"));
  const G = "/lucid-golden";
  const home = `${G}/home/u`, ws = `${G}/work/ws`, start = `${home}/.config/LucidAgentIDE/omp-start`;
  const repo = `${home}/src/lucid`;
  const bun = [`${G}/opt/runtimes/bun`, "--no-env-file", `${repo}/node_modules/@oh-my-pi/pi-coding-agent/cli.js`, "acp", "--cwd", ws];
  const packaged = "/opt/LucidAgentIDE/resources/repo";
  const http = { host: "127.0.0.1", httpPort: 8888, httpProxyUrl: "http://127.0.0.1:8888" };
  const dns = { ...http, resolvConfPath: "/tmp/lucid-egress-x/resolv.conf" };
  const inputs = [
    { name: "bare", profile: "trusted-local", argv: ["/opt/omp", "acp", "-e", "/repo/gate.ts"], ctx: { workspace: ws, home } },
    { name: "network off", profile: "container-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo], proxy: dns } },
    { name: "no proxy", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo, `${G}/opt/runtimes`] } },
    { name: "proxy", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo, `${G}/opt/runtimes`], proxy: http } },
    { name: "proxy with DNS on 53", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo, `${G}/opt/runtimes`], proxy: dns } },
    { name: "workspace is the repo", profile: "trusted-local", argv: bun, ctx: { workspace: repo, home, startFolder: start, installRoots: [repo], proxy: dns } },
    { name: "repo inside the workspace", profile: "trusted-local", argv: bun, ctx: { workspace: `${home}/src`, home, startFolder: start, installRoots: [repo, `${home}/src/lucid/vendor/deep/packages`], proxy: http } },
    { name: "packaged", profile: "trusted-local", argv: [`${packaged}/node_modules/.bin/omp`, "acp", "--trusted-extension", `${packaged}/harness/omp/security_extension.ts`], ctx: { workspace: ws, home, startFolder: start, installRoots: ["/opt/LucidAgentIDE"], proxy: dns } },
    { name: "AppImage", profile: "trusted-local", argv: ["/tmp/.mount_LucidAbCd/resources/runtimes/bun", "/tmp/.mount_LucidAbCd/resources/repo/cli.js"], ctx: { workspace: ws, home, startFolder: start, installRoots: ["/tmp/.mount_LucidAbCd", `${home}/Apps/Lucid.AppImage`], proxy: http } },
    { name: "names that need escaping", profile: "trusted-local", argv: ["/opt/omp", "two words", ""], ctx: { workspace: `${G}/work/a "b"\\c\té`, home, startFolder: `${home}/start "x"`, installRoots: [`${home}/lucid "q"\\z`], proxy: http } },
  ];
  const which = () => true;
  const plans = inputs.map((i) => {
    const caps = PROFILE_CAPS[i.profile];
    return { ...i, caps, bwrap: new sb.BwrapBackend(which, which).wrap(i.argv, caps, i.ctx), seatbelt: new sb.SeatbeltBackend(which, which).wrap(i.argv, caps, i.ctx) };
  });
  const resolve = [];
  for (const platform of ["linux", "darwin", "win32", "freebsd"]) {
    for (const requireIsolation of [false, true]) {
      for (const [onPath, works] of [[false, false], [true, false], [true, true]]) {
        // Windows: no helper is passed and none is found.
        const r = sb.resolveBackend({ platform, requireIsolation, which: () => onPath, probe: () => works, locate: () => null });
        resolve.push({ platform, requireIsolation, onPath, works, ...(r.ok ? { backend: r.backend.name, isolates: r.backend.isolates, disclosed: r.disclosed } : { reason: r.reason }) });
      }
    }
  }
  const disclosure = Object.fromEntries(["linux", "darwin", "win32"].map((p) => [p, sb.sandboxDisclosure(p)]));
  const refusals = [
    sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["read-only-audit"], ctx: { workspace: ws, home }, resolution: { ok: true, backend: new sb.NoopBackend(), disclosed: true } }),
    sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["container-local"], ctx: { workspace: ws, home }, resolution: { ok: true, backend: new sb.NoopBackend(), disclosed: true } }),
  ].map((d) => d.reason);
  writeFileSync(join(here, "sandbox.json"), `${JSON.stringify({ plans, resolve, disclosure, refusals, proxyEnv: sb.proxyChildEnv("http://127.0.0.1:8888") }, null, 1)}\n`);
}
