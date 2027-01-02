// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The `windows` part of sandbox.json: what the TypeScript gives a Windows container, asks its executor for and says when
// there is none, for fixed inputs. sandbox_export.ts puts it in; differential_windows.rs reads it. Pure functions only,
// so it is the same on every system.
import * as sb from "../../../harness/runs/sandbox_exec.ts";
import * as mxc from "../../../harness/runs/sandbox_mxc.ts";
import { PROFILE_CAPS } from "../../../harness/runs/profiles.ts";
import { mxcOffer, mxcRoundTripDetail, parseMxcProbe } from "../../../desktop/mxc_runtime.ts";

const HOME = "C:\\Users\\u", REPO = "C:\\Lucid\\resources\\repo", WS = "D:\\work\\ws", OMP = `${HOME}\\.omp`;
const HELPER = `${REPO}\\bin\\lucid-appcontainer.exe`, EXE = "C:\\Lucid\\resources\\mxc\\win32-x64\\wxc-exec.exe";
const proxy = { host: "127.0.0.1", httpPort: 8888, httpProxyUrl: "http://127.0.0.1:8888" };

function contexts() {
  const grants = { grantRx: [REPO, "C:\\Lucid\\resources\\runtimes"], grantRw: [OMP], tmpDir: `${OMP}\\lucid-sandbox-tmp` };
  const env = { LUCID_X: "1", PATH: `${REPO}\\tools\\git-broker;C:\\Windows`, PI_PROXY: "http://user" };
  const start = `${HOME}\\AppData\\Local\\LucidAgentIDE\\omp-start`;
  return [
    { workspace: WS },
    { workspace: WS, startFolder: start, ...grants, env },
    // One folder twice in other capitals, and one that is both: writable wins.
    { workspace: WS, startFolder: start, ...grants, grantRx: [...grants.grantRx, REPO.toUpperCase(), WS.toLowerCase(), OMP], env },
    { workspace: "D:\\a b\\\"q\" é", startFolder: "D:\\a b\\start", ...grants, env: { LUCID_X: "a=b \"c\"\\" } },
  ];
}

function plans() {
  const argv = ["C:\\Lucid\\resources\\runtimes\\bun.exe", `${REPO}\\cli.js`, "acp", "two words", ""];
  const helper = new sb.AppContainerBackend(() => true, HELPER, () => true);
  const out = [];
  for (const ctx of contexts()) {
    for (const profile of ["trusted-local", "container-local"] as const) {
      for (const p of [undefined, proxy]) {
        const caps = PROFILE_CAPS[profile], given = { ...ctx, proxy: p };
        const requests = (["base-container", "appcontainer-bfs", "appcontainer-dacl"] as const).map((tier) => ({ tier, request: mxc.mxcRequest(caps, given, tier) }));
        out.push({ ctx, caps, proxy: p ?? null, argv, helper: helper.wrap(argv, caps, given), requests });
      }
    }
  }
  return out;
}

function grants() {
  const base = { repoRoot: REPO, home: HOME };
  const omps = [
    `${REPO}\\node_modules\\.bin\\omp.exe`, `${HOME}\\.bun\\bin\\omp.exe`, "omp", null, "D:\\OMP\\bin\\omp.exe",
    `${HOME}\\.bun\\install\\global\\node_modules\\@oh-my-pi\\pi-coding-agent\\dist\\cli.js`,
    `${HOME}\\x\\Node_Modules\\a\\node_modules\\b\\cli.MJS`, "D:\\src\\omp\\cli.ts", `${REPO}-other\\bin\\omp.exe`,
  ];
  const shells = [
    null, "C:\\Program Files\\Git\\bin\\bash.exe", `${HOME}\\AppData\\Local\\Programs\\MinGit\\usr\\bin\\sh.exe`, "D:\\msys\\usr\\bin\\zsh.exe",
    "D:\\bin\\bash.exe", `${HOME}\\bash.exe`, `${HOME}\\bin\\bash.exe`, "C:\\Users\\bin\\sh.exe", `${HOME}\\Documents\\bin\\notes.exe`, "bash.exe", "bin\\bash.exe",
    "\\\\srv\\share\\bin\\bash.exe", "\\\\srv\\share\\x\\bin\\bash.exe", "D:/tools/nu/NU.EXE", "D:\\a\\..\\pwsh.exe", "C:\\Users\\U\\bin\\bash.exe",
  ];
  const inputs = [
    ...omps.map((ompBin) => ({ ...base, bunBin: "C:\\Lucid\\resources\\runtimes\\bun.exe", ompBin })),
    ...shells.map((shellPath) => ({ ...base, shellPath })),
    { ...base, bunBin: "bun", gitRoot: "D:\\Git" },
    { ...base, bunBin: `${HOME}\\.bun\\bin\\bun.exe`, ompBin: `${HOME}\\.BUN\\bin\\omp.exe`, gitRoot: `${REPO}\\` },
    { ...base, bunBin: "C:\\Windows\\bun.exe", gitRoot: "C:\\Program Files (x86)\\Git" },
    { ...base, gitRoot: "C:\\Program Files Extra\\Git" },
  ];
  return inputs.map((input) => ({ input, out: sb.appContainerRuntimeGrants(input) }));
}

function shellPaths() {
  const lines = [
    "", "shellPath:", "shellPath: ", "shellPath: C:\\a\\bash.exe", "  shellPath: C:\\a\\bash.exe", "a: 1\r\nshellPath: C:\\a\\bash.exe\r\nb: 2", "shellPath: \"C:\\\\a b\\\\bash.exe\"",
    "shellPath: 'C:\\it''s\\bash.exe'", "shellPath: C:\\a\\bash.exe # mine", "shellPath: C:\\a#b\\bash.exe", "shellPath: # none", "shellPath:\tC:\\a\\sh.exe\t", "shellPath: \"\"",
    "shellPath: C:\\1\nshellPath: C:\\2", "x\nshellPath:\nshellPath: C:\\3", "shellPath: \"C:\\\\a\" # b",
  ];
  return lines.map((yml) => ({ yml, out: sb.parseOmpShellPath(yml) }));
}

function gits() {
  const user = { USERPROFILE: HOME, LOCALAPPDATA: `${HOME}\\AppData\\Local`, ProgramFiles: "C:\\Program Files", "ProgramFiles(x86)": "C:\\Program Files (x86)", ProgramData: "C:\\ProgramData" };
  const pkgs = `${HOME}\\AppData\\Local\\Microsoft\\WinGet\\Packages`, desk = `${HOME}\\AppData\\Local\\GitHubDesktop`;
  const names: Record<string, string[]> = { [pkgs]: ["Other_1", "Git.MinGit_a", "git.mingit_b"], [desk]: ["app-3.9.1", "app-3.10.0", "packages"] };
  const cases: { env: Record<string, string>; there: string[] }[] = [
    { env: {}, there: [] },
    { env: { PATH: "rel\\cmd;;C:\\Windows;D:\\Git\\cmd\\;D:\\G2\\mingw64\\bin;D:\\G3\\bin" }, there: ["D:\\G2", "D:\\G3"] },
    { env: { ...user, PATH: "\\cmd;D:Git\\cmd" }, there: ["C:\\Program Files\\Git"] },
    { env: { ...user, ProgramW6432: "E:\\PF" }, there: ["E:\\PF\\Git", "C:\\Program Files\\Git"] },
    { env: { ...user, SCOOP: "S:\\scoop", ChocolateyInstall: "S:\\choco" }, there: ["S:\\choco\\lib\\mingit\\tools"] },
    { env: { USERPROFILE: HOME, ProgramData: "C:\\ProgramData" }, there: [`${HOME}\\scoop\\apps\\git\\current`] },
    { env: user, there: [`${pkgs}\\Git.MinGit_a`, `${pkgs}\\git.mingit_b`] },
    { env: user, there: [`${desk}\\app-3.9.1\\resources\\app\\git`, `${desk}\\app-3.10.0\\resources\\app\\git`] },
  ];
  return cases.map(({ env, there }) => ({
    env, there, names, candidates: sb.gitRootCandidates(env),
    root: sb.discoverGitRoot(env, { exists: (p) => there.some((t) => p === `${t}\\cmd\\git.exe`), list: (d) => names[d] ?? [] }),
  }));
}

function resolutions() {
  const fails = (exe: string) => { void exe; return false; };
  const host = (works: boolean) => ({ mxc: { exe: EXE, tier: "appcontainer-dacl" as const, probe: works ? () => true : fails, probeDetail: () => "exit 5: no", stageRequest: () => "" } });
  const offer = (warnings: string[], tier: mxc.MxcTier) => {
    const o = mxcOffer({ host: host(true).mxc, probe: { ...parseMxcProbe(JSON.stringify({ tier, warnings }))! }, executors: {} as never }, { needsNetwork: true, loopbackExempted: () => false });
    return "mxc" in o ? { mxc: o.mxc } : { mxcFallback: o.fallback };
  };
  type Given = Pick<sb.ResolveBackendOpts, "mxc" | "mxcFallback">;
  const why = (kind: sb.SandboxFallbackKind): Given => ({ mxcFallback: { kind, detail: `why ${kind}` } });
  const mxcs: Record<string, Given> = {
    none: {}, works: host(true), broken: host(false),
    prep: offer(["run prepare-system-drive", "run prepare-null-device"], "appcontainer-dacl"), loopback: offer([], "appcontainer-dacl"),
    "user-off": why("user-off"), refused: why("mxc-refused"), "no-probe": why("mxc-no-probe"), "not-staged": why("mxc-not-staged"),
  };
  const helpers: Record<string, { works?: boolean; there: boolean; helperFallback?: sb.SandboxFallback }> = {
    missing: { there: false }, broken: { there: true, works: false }, works: { there: true, works: true },
    loopback: { there: false, helperFallback: { kind: "helper-loopback", detail: "why helper-loopback" } },
  };
  const out = [];
  for (const [m, given] of Object.entries(mxcs)) {
    for (const [h, { there, works, helperFallback }] of Object.entries(helpers)) {
      for (const requireIsolation of [false, true]) {
        const r = sb.resolveBackend({ platform: "win32", requireIsolation, ...given, appContainerHelper: HELPER, which: () => there, probe: () => !!works, ...(helperFallback ? { helperFallback } : {}) });
        out.push({ mxc: m, given: given.mxcFallback ?? null, helper: h, helperGiven: helperFallback ?? null, requireIsolation, out: r.ok ? { backend: r.backend.name, disclosed: r.disclosed, fallback: r.fallback ?? [] } : { reason: r.reason } });
      }
    }
  }
  return out;
}

function probes() {
  const answers = [
    "", "{}", "[]", "null", "{\"tier\":\"other\"}", "{\"tier\":\"base-container\"}", "{\"tier\":\"appcontainer-bfs\",\"warnings\":\"prepare-null-device\"}",
    "{\"tier\":\"appcontainer-dacl\",\"warnings\":[1,\"run wxc-host-prep prepare-null-device\",\"x prepare-system-drive y\"]}", "{\"tier\":\"appcontainer-dacl\",\"warnings\":[]}",
  ];
  return answers.map((stdout) => { const p = parseMxcProbe(stdout); return { stdout, out: p && { tier: p.tier, prepNeeded: p.prepNeeded } }; });
}

function verdicts() {
  const results = [
    { exitCode: 0, stdout: "omp 1.0\n", stderr: "" }, { exitCode: 0, stdout: " \n", stderr: "x" }, { exitCode: 1, stdout: "omp", stderr: "" },
    { exitCode: 3221225794, stdout: "", stderr: "a\r\n\r\nb\nc\r\n" }, { exitCode: null, stdout: "", stderr: "only" }, { exitCode: 2, stdout: "", stderr: "x".repeat(400) },
  ];
  return results.map((r) => ({ ...r, out: sb.runtimeProbeVerdict(r) }));
}

export function windowsGolden() {
  const probe = mxc.mxcProbeArgv(EXE, "C:\\Temp\\lucid-mxc-probe");
  const env = { LUCID_A: "1", PI_B: "2", OMP_C: "3", ASKSAGE_D: "4", SCANNER_PYTHON: "p", HOME: "h", GH_TOKEN: "t", LUCIDX: "x", MY_KEY: "k", LUCID_VAULT_REDACT_NAMES: "MY_KEY,,OTHER" };
  const paths = ["", "C:\\Windows", `C:\\Windows;${REPO}\\tools\\git-broker\\`, `c:\\lucid\\RESOURCES\\repo\\tools\\git-broker;C:\\x`];
  const lines = [["a"], ["é\"\\", "b c"], ["x".repeat(32_764)], ["x".repeat(32_765)], ["\\".repeat(16_382)], ["\\".repeat(16_383)]];
  return {
    plans: plans(),
    probeRequest: JSON.parse(Buffer.from(probe[2]!, "base64").toString("utf8")),
    grants: grants(), shellPaths: shellPaths(), gits: gits(), resolutions: resolutions(), probes: probes(), verdicts: verdicts(),
    carried: { env, out: sb.carriedAgentEnv(env) },
    paths: paths.map((path) => ({ path, out: Object.values(sb.prependPathOverlay({ PATH: path }, `${REPO}\\tools\\git-broker`))[0] ?? path })),
    commandLines: lines.map((argv) => { const v = sb.windowsCommandLineVerdict(argv); return { argv, out: v.ok ? null : v.reason }; }),
    roundTrip: mxcRoundTripDetail({ exitCode: 5, stdout: "", stderr: " no\n" }),
  };
}
