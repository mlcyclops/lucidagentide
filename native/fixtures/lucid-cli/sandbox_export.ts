// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What sandbox.json holds, built from the TypeScript sandbox (harness/runs/sandbox_exec.ts): the bwrap and Seatbelt
// plans for fixed inputs, the cases of the differential test, the plans for a folder layout with links, the decisions
// for homes with env files and links, the disclosure lines, the refusals and the proxy variables. export.ts writes it;
// sandbox_export.test.ts checks that the file is what this builds today.
import { existsSync, mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const here = import.meta.dir;

/** The variables the plans follow. The file is built without them, whatever the caller has set. */
const DAEMON_VARS = ["OMP_DAEMON_DIR", "PI_DAEMON_DIR", "OMP_DAEMON_TCP", "PI_CONFIG_DIR", "OMP_CONFIG_DIR", "PI_CODING_AGENT_DIR", "XDG_STATE_HOME"];

export async function sandboxGolden(): Promise<string> {
  const saved = DAEMON_VARS.map((n) => [n, process.env[n]] as const);
  for (const n of DAEMON_VARS) delete process.env[n];
  try {
    return await build();
  } finally {
    for (const [n, v] of saved) if (v !== undefined) process.env[n] = v;
  }
}

async function build(): Promise<string> {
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
    { name: "no proxy", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo, `${G}/opt/runtimes`], daemonDir: `${home}/.omp/run/contained/1-a` } },
    { name: "proxy", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo, `${G}/opt/runtimes`], proxy: http, daemonDir: `${home}/.omp/run/contained/1-a` } },
    { name: "proxy with DNS on 53", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo, `${G}/opt/runtimes`], proxy: dns } },
    { name: "workspace is the repo", profile: "trusted-local", argv: bun, ctx: { workspace: repo, home, startFolder: start, installRoots: [repo], proxy: dns } },
    { name: "repo inside the workspace", profile: "trusted-local", argv: bun, ctx: { workspace: `${home}/src`, home, startFolder: start, installRoots: [repo, `${home}/src/lucid/vendor/deep/packages`], proxy: http } },
    { name: "packaged", profile: "trusted-local", argv: [`${packaged}/node_modules/.bin/omp`, "acp", "--trusted-extension", `${packaged}/harness/omp/security_extension.ts`], ctx: { workspace: ws, home, startFolder: start, installRoots: ["/opt/LucidAgentIDE"], proxy: dns } },
    { name: "AppImage", profile: "trusted-local", argv: ["/tmp/.mount_LucidAbCd/resources/runtimes/bun", "/tmp/.mount_LucidAbCd/resources/repo/cli.js"], ctx: { workspace: ws, home, startFolder: start, installRoots: ["/tmp/.mount_LucidAbCd", `${home}/Apps/Lucid.AppImage`], proxy: http } },
    { name: "names that need escaping", profile: "trusted-local", argv: ["/opt/omp", "two words", ""], ctx: { workspace: `${G}/work/a "b"\\c\té`, home, startFolder: `${home}/start "x"`, installRoots: [`${home}/lucid "q"\\z`], proxy: http } },
    // `env`: the variables set while this one is built. The state folder is not there, so it is no root of omp's.
    { name: "daemon folders by variables", profile: "trusted-local", argv: bun, ctx: { workspace: ws, home, startFolder: start, installRoots: [repo], proxy: http }, env: { PI_CONFIG_DIR: ".pi", XDG_STATE_HOME: `${G}/state` } },
  ];
  const which = () => true;
  // `i` with the plans of both backends, built while its `env` is set.
  const planned = <T extends { argv: string[]; ctx: object; env?: Record<string, string> }>(i: T, caps: unknown) => {
    Object.assign(process.env, i.env);
    try {
      return { ...i, caps, bwrap: new sb.BwrapBackend(which, which).wrap(i.argv, caps, i.ctx), seatbelt: new sb.SeatbeltBackend(which, which).wrap(i.argv, caps, i.ctx) };
    } finally {
      for (const n of Object.keys(i.env ?? {})) delete process.env[n];
    }
  };
  const plans = inputs.map((i) => planned(i, PROFILE_CAPS[i.profile]));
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
  // Host states: the sandbox program missing, there and not working, there and working. The others are states in
  // which the TypeScript finds the program and it works, and only the Rust sees more: on Linux and macOS a program
  // that is only in a relative folder of PATH or only in the home folder, and one of the user's own ahead of a
  // system one that does not work; on Linux also no `true` program, and a `true` of the user's own ahead of the
  // system's. `works` is what the first program on PATH does.
  const own = ["relative", "in home", "own first, trusted broken"];
  const more: Record<string, string[]> = { linux: ["no true", ...own, "own true first"], darwin: own };
  const hosts = (platform: string): [string, boolean, boolean][] => [
    ["missing", false, false],
    ["broken", true, false],
    ["working", true, true],
    ...(more[platform] ?? []).map((host): [string, boolean, boolean] => [host, true, true]),
  ];
  const decisions = [];
  for (const platform of ["linux", "darwin", "win32", "freebsd"]) {
    for (const requireIsolation of [false, true]) {
      for (const [host, onPath, works] of hosts(platform)) {
        const resolution = sb.resolveBackend({ platform, requireIsolation, which: () => onPath, probe: () => works, locate: () => (onPath ? helper : null) });
        for (const profile of ["trusted-local", "container-local", "read-only-audit"]) {
          for (const [proxyName, proxy] of [["none", undefined], ["http", http], ["dns", dns]] as const) {
            for (const argv of profile === "trusted-local" && proxyName === "none" ? [bun, inHome, []] : [bun, inHome]) {
              for (const ctx of folders) {
                const d = sb.wrapForProfile({ argv, caps: PROFILE_CAPS[profile], ctx: { ...ctx, proxy }, resolution });
                decisions.push({ platform, requireIsolation, host, onPath, works, profile, caps: PROFILE_CAPS[profile], ctx, proxy: proxy ?? null, argv, backend: resolution.ok ? resolution.backend.name : null, decision: d });
              }
            }
          }
        }
      }
    }
  }
  // A home folder under /tmp, which the plan replaces with an empty one: a program inside it, and one in a folder
  // beside it whose name goes on with a backslash, which is another folder's name and not a part of the home folder.
  // Seatbelt replaces nothing and names real paths, and /tmp is a link on macOS: there the home folder is one whose path
  // is the same on every host.
  for (const [platform, tmpHome] of [["linux", "/tmp/lucid-golden/home/u"], ["darwin", `${G}/tmp/home/u`]] as const) {
    const tmpCtx = { workspace: ws, home: tmpHome, startFolder: `${tmpHome}/start`, installRoots: [repo] };
    const resolution = sb.resolveBackend({ platform, requireIsolation: false, which: () => true, probe: () => true, locate: () => null });
    for (const argv of [[`${tmpHome}/.bun/bin/omp`, "acp"], [`${tmpHome}\\x/bin/omp`, "acp"]]) {
      const caps = PROFILE_CAPS["trusted-local"];
      const d = sb.wrapForProfile({ argv, caps, ctx: { ...tmpCtx, proxy: undefined }, resolution });
      decisions.push({ platform, requireIsolation: false, host: "working", onPath: true, works: true, profile: "trusted-local", caps, ctx: tmpCtx, proxy: null, argv, backend: resolution.ok ? resolution.backend.name : null, decision: d });
    }
  }
  // What the environment tells omp about its daemon, on the two backends that keep a session from the user's: each
  // value with and without a folder of the session's own. `env` is set while the case is decided.
  const run = `${home}/.omp/run`;
  const envs: Record<string, string>[] = [
    {},
    ...["daemon", "daemon/x", "daemons/x", "contained/x", "collab-hosts"].map((n) => ({ OMP_DAEMON_DIR: `${run}/${n}` })),
    { OMP_DAEMON_DIR: `${home}/d` },
    { OMP_DAEMON_DIR: "relative" },
    { PI_CONFIG_DIR: ".pi" },
    { PI_CONFIG_DIR: "../out" },
    { PI_DAEMON_DIR: `${home}/d` },
  ];
  for (const platform of ["linux", "darwin"]) {
    const resolution = sb.resolveBackend({ platform, requireIsolation: false, which: () => true, probe: () => true, locate: () => null });
    for (const [proxyName, proxy] of [["none", undefined], ["http", http]] as const) {
      for (const daemonDir of [undefined, `${run}/contained/1-a`]) {
        for (const env of envs) {
          const caps = PROFILE_CAPS["trusted-local"], ctx = { ...folders[0], daemonDir };
          Object.assign(process.env, env);
          try {
            const d = sb.wrapForProfile({ argv: bun, caps, ctx: { ...ctx, proxy }, resolution });
            decisions.push({ platform, requireIsolation: false, host: "working", onPath: true, works: true, profile: "trusted-local", caps, ctx, proxy: proxyName === "none" ? null : proxy, env, argv: bun, backend: resolution.ok ? resolution.backend.name : null, decision: d });
          } finally {
            for (const n of Object.keys(env)) delete process.env[n];
          }
        }
      }
    }
  }
  const disclosure = Object.fromEntries(["linux", "darwin", "win32"].map((p) => [p, sb.sandboxDisclosure(p)]));
  const refusals = [
    sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["read-only-audit"], ctx: { workspace: ws, home }, resolution: { ok: true, backend: new sb.NoopBackend(), disclosed: true } }),
    sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["container-local"], ctx: { workspace: ws, home }, resolution: { ok: true, backend: new sb.NoopBackend(), disclosed: true } }),
  ].map((d) => d.reason) as unknown[];
  // A variable that puts omp's daemon elsewhere, under an isolating backend: `env` is set while it is decided.
  const elsewhere = { ctx: { workspace: ws, home }, env: { OMP_DAEMON_DIR: `${G}/srv/d` } };
  Object.assign(process.env, elsewhere.env);
  try {
    refusals.push({ ...elsewhere, reason: sb.wrapForProfile({ argv: ["/opt/omp"], caps: PROFILE_CAPS["trusted-local"], ctx: elsewhere.ctx, resolution: { ok: true, backend: new sb.BwrapBackend(which, which), disclosed: false } }).reason });
  } finally {
    delete process.env.OMP_DAEMON_DIR;
  }
  // A layout with links, which is made on disk so the real paths differ from the names: the home folder is a link,
  // the program is a link to a file elsewhere in the home folder, LUCID's folder is named by a link too, and one
  // workspace lies inside the home folder by its real path. The folder is fixed, so the Rust test makes the same
  // one; it holds only empty folders, links and an empty file, and is left in place. Linux only: elsewhere /tmp
  // has another real path.
  const L = "/tmp/lucid-cli-sandbox-links";
  for (const dir of ["disk/u/src/lucid", "disk/u/tools", "disk/u/proj", "disk/u/.bun/bin", "disk/u/start", "ws"]) mkdirSync(join(L, dir), { recursive: true });
  if (!existsSync(join(L, "disk/u/tools/omp"))) writeFileSync(join(L, "disk/u/tools/omp"), "");
  for (const [to, at] of [["disk/u", "home"], ["disk/u/src/lucid", "lucid"], ["../../tools/omp", "disk/u/.bun/bin/omp"], ["disk", "disk-link"]]) {
    try { symlinkSync(to, join(L, at)); } catch (e) { if ((e as { code?: string }).code !== "EEXIST") throw e; }
  }
  const linkedHome = `${L}/home`;
  const linked = [];
  for (const workspace of [`${L}/ws`, `${L}/disk/u/proj`, `${linkedHome}/proj`]) {
    for (const installRoots of [[`${L}/lucid`], [`${linkedHome}/src/lucid`], [`${L}/disk/u/src/lucid`]]) {
      for (const argv of [[`${linkedHome}/.bun/bin/omp`, "acp"], [`${L}/disk/u/tools/omp`, "acp"], ["/opt/omp", "acp"]]) {
        const ctx = { workspace, home: linkedHome, startFolder: `${linkedHome}/start`, installRoots };
        linked.push(planned({ ctx, argv }, PROFILE_CAPS["trusted-local"]));
      }
    }
  }
  // The home folder by its real path, and a path of the start through a link to the folder above it, which the plan
  // then mounts: the home folder is seen there too.
  const second = `${L}/disk/u`;
  linked.push(planned({ name: "a path through a second name", ctx: { workspace: `${L}/ws`, home: second, startFolder: `${second}/start`, installRoots: [`${second}/src/lucid`] }, argv: ["/opt/omp", `${L}/disk-link/notes.md`] }, PROFILE_CAPS["trusted-local"]));
  // Homes whose env files and links decide, for both backends. Made on disk like the layout above, and left in place.
  const F = `${L}/files`;
  const homes = ["root", "told", "state", "daemons-link", "omp-link", "fold"].map((n) => `${F}/${n}`);
  for (const dir of ["lucid", "state/omp", "away", "root", "told/.omp", "state/.omp/profiles/work/agent", "daemons-link/.omp/run", "omp-link", "omp-there", "fold/.omp/run/daemon/sub"]) mkdirSync(join(F, dir), { recursive: true });
  for (const [at, text] of [
    ["root/.env", "PI_CONFIG_DIR=.pi\n"],
    ["told/.omp/.env", `OMP_DAEMON_DIR=${F}/told/.omp/run/contained/x\n`],
    ["state/.omp/profiles/work/agent/.env", `XDG_STATE_HOME=${F}/state\n`],
    ["fold/.env", `OMP_DAEMON_DIR=${F}/fold/link/../x\n`],
  ]) writeFileSync(join(F, at!), text!);
  for (const [to, at] of [["../../../away", "daemons-link/.omp/run/daemons"], ["../omp-there", "omp-link/.omp"], [".omp/run/daemon/sub", "fold/link"]]) {
    try { symlinkSync(to!, join(F, at!)); } catch (e) { if ((e as { code?: string }).code !== "EEXIST") throw e; }
  }
  const files = [];
  for (const h of homes) {
    for (const platform of ["linux", "darwin"]) {
      const resolution = sb.resolveBackend({ platform, requireIsolation: false, which: () => true, probe: () => true, locate: () => null });
      const caps = PROFILE_CAPS["trusted-local"], ctx = { workspace: `${L}/ws`, home: h, startFolder: `${h}/start`, installRoots: [`${F}/lucid`] };
      const argv = ["/opt/omp", "acp"];
      files.push({ platform, caps, ctx, proxy: http, argv, decision: sb.wrapForProfile({ argv, caps, ctx: { ...ctx, proxy: http }, resolution }) });
    }
  }
  // One case of `decisions`, of `linked` and of `files` per line.
  const lines = (name: string, items: unknown[]) => ` "${name}": [\n${items.map((d) => JSON.stringify(d)).join(",\n")}\n ]`;
  const rest = JSON.stringify({ plans, disclosure, refusals, proxyEnv: sb.proxyChildEnv("http://127.0.0.1:8888") }, null, 1);
  return `${rest.slice(0, -2)},\n${lines("decisions", decisions)},\n${lines("linked", linked)},\n${lines("files", files)}\n}\n`;
}
