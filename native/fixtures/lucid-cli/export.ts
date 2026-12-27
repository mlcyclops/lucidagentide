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
  // What the TypeScript decides for every platform, policy, host state, profile and proxy state: the backend, then
  // the start or the refusal. The Rust decides the same cases, and none of its answers may be looser. On Windows
  // `onPath` is a lucid-appcontainer helper in an absolute folder of PATH.
  const helper = "C:\\tools\\lucid-appcontainer.exe";
  // Folders: the workspace outside the home folder with LUCID's folder inside it, and the workspace inside the home
  // folder with LUCID's folder outside. Programs: one outside the home folder, one inside it, and none.
  const folders = [
    { workspace: ws, home, startFolder: start, installRoots: [repo] },
    { workspace: `${home}/proj`, home, startFolder: start, installRoots: [`${G}/opt/lucid`] },
  ];
  const inHome = [`${home}/.bun/bin/omp`, "acp", "--cwd", ws];
  const decisions = [];
  for (const platform of ["linux", "darwin", "win32", "freebsd"]) {
    for (const requireIsolation of [false, true]) {
      for (const [onPath, works] of [[false, false], [true, false], [true, true]]) {
        const resolution = sb.resolveBackend({ platform, requireIsolation, which: () => onPath, probe: () => works, locate: () => (onPath ? helper : null) });
        for (const profile of ["trusted-local", "container-local", "read-only-audit"]) {
          for (const [proxyName, proxy] of [["none", undefined], ["http", http], ["dns", dns]] as const) {
            for (const argv of profile === "trusted-local" && proxyName === "none" ? [bun, inHome, []] : [bun, inHome]) {
              for (const ctx of folders) {
                const d = sb.wrapForProfile({ argv, caps: PROFILE_CAPS[profile], ctx: { ...ctx, proxy }, resolution });
                decisions.push({ platform, requireIsolation, onPath, works, profile, caps: PROFILE_CAPS[profile], ctx, proxy: proxy ?? null, argv, backend: resolution.ok ? resolution.backend.name : null, decision: d });
              }
            }
          }
        }
      }
    }
  }
  const disclosure = Object.fromEntries(["linux", "darwin", "win32"].map((p) => [p, sb.sandboxDisclosure(p)]));
  const refusals = [
    sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["read-only-audit"], ctx: { workspace: ws, home }, resolution: { ok: true, backend: new sb.NoopBackend(), disclosed: true } }),
    sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["container-local"], ctx: { workspace: ws, home }, resolution: { ok: true, backend: new sb.NoopBackend(), disclosed: true } }),
  ].map((d) => d.reason);
  // One case of `decisions` per line.
  const rest = JSON.stringify({ plans, disclosure, refusals, proxyEnv: sb.proxyChildEnv("http://127.0.0.1:8888") }, null, 1);
  writeFileSync(join(here, "sandbox.json"), `${rest.slice(0, -2)},\n "decisions": [\n${decisions.map((d) => JSON.stringify(d)).join(",\n")}\n ]\n}\n`);
}
