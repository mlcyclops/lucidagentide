// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_exec.ts — P-SANDBOX.1 (ADR-0157): the portable runtime-sandbox seam.
//
// Every execution control before this increment acted on TEXT at the tool boundary, BEFORE a
// process was spawned (argv classifier ADR-0066, egress verdicts ADR-0062/0106/0108, the scanner
// keystone). Once a process was running, LUCID had zero runtime containment — and
// harness/runs/profiles.ts DECLARED `canNetwork`/`canExec` per profile that nothing enforced.
// This seam makes those declared caps real at the omp spawn:
//
//   - `BwrapBackend` (Linux): wrap the spawn in bubblewrap — workspace bound rw, system paths ro,
//     `--unshare-net` when the profile denies network (total deny: a DNS-TXT exfil fails at the
//     syscall). The whole omp process TREE inherits the namespace, so bash/eval/python/pip children
//     are contained without per-command work.
//   - `NoopBackend` (platforms without a backend, v1 = macOS/Windows, or Linux without bwrap): a
//     DISCLOSED, audited passthrough — runs as today (argv gate + in-process scanner gate still
//     fully apply) and the caller emits the loud `sandboxDisclosure()` line. Enterprise-managed
//     policy (`security.exec.requireIsolation`, ADR-0068 tighten-only) flips this to fail-closed:
//     no isolating backend ⇒ refuse, never a silent unisolated run.
//
// FAIL-CLOSED RULES (invariant #3, enforced by `wrapForProfile`):
//   - managed require-isolation with no isolating backend  ⇒ refuse to spawn.
//   - caps.canExec === false (read-only-audit / quarantine) ⇒ refuse to spawn an exec-capable omp.
//   - caps.canNetwork === false on a NON-isolating backend  ⇒ refuse — a "network-off" profile that
//     cannot actually cut the network never silently runs networked.
//
// v1 scope note: bwrap here contains the NETWORK + process boundary (the ADR-0157 threat). The
// FILESYSTEM story stays with omp `--isolate` (ADR-0028: worktree / fuse-overlay / ProjFS), which is
// why $HOME is bound rw (omp session state, config, credentials live there). The mediated egress
// proxy for `canNetwork:true` profiles is wired in P-SANDBOX.2 (ADR-0166) via `ctx.proxy` — when a
// running proxy endpoint is supplied, `wrap` steers the child's DNS + HTTP(S) through it instead of
// unsharing the net. macOS Seatbelt is P-SANDBOX.4 (SeatbeltBackend, ADR-0168); Windows AppContainer is
// P-SANDBOX.6 (AppContainerBackend, ADR-0172) — the SEAM + flag contract for the first-party
// `lucid-appcontainer` helper land here; the native helper itself + Linux slirp raw-socket forwarding are
// follow-ups. Pure + hermetic: `which` is injectable and `ctx.proxy` is a plain path/URL record.

import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, statSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve, sep, win32 as win32Path } from "node:path";
import type { ProfileCaps } from "./profiles.ts";
import { isFullyQualified, programPath, system32Exe, type IsExec } from "../../desktop/exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { engineFilesDir, makeEngineFilesDir } from "../../desktop/engine_discovery.ts"; // ADR-R014
import { envFile, userEnvFiles } from "../../desktop/start_folder.ts";
// P-MXC.1 (ADR-0441): the MXC backend lives in its own file and imports only TYPES (plus proxyChildEnv)
// from here, so this value import is the single direction the cycle runs at module init.
import { MxcBackend, type MxcHost } from "./sandbox_mxc.ts";

/** Presence probe for a binary on PATH. Injectable so tests never depend on the host. */
export type WhichFn = (bin: string) => boolean;

const defaultWhich: WhichFn = (bin) => Bun.which(bin) != null;

/** FUNCTIONAL probe: presence on PATH is not capability. Injectable so tests never depend on the
 *  host kernel. See `defaultProbe` for why this exists at all. */
export type ProbeFn = (bin: string) => boolean;

/** Cache the functional probe per binary: resolveBackend runs at every omp spawn and the probe
 *  costs a process. Host capability does not change within a run. */
const probeCache = new Map<string, boolean>();

/** Does `bwrap` actually WORK here, not merely exist?
 *
 *  Ubuntu/Debian 24.04+ ship bubblewrap on PATH but restrict unprivileged user namespaces via
 *  AppArmor (`kernel.apparmor_restrict_unprivileged_userns=1`). bwrap then fails at startup with
 *  "setting up uid map: Permission denied" — AFTER we've committed to it as the backend. A
 *  presence-only probe therefore selected a backend that killed every wrapped child: `omp acp`
 *  never came up, the ACP session never opened, `configOptions` stayed empty and the picker fell
 *  back to its hardcoded Anthropic list — OpenAI/xAI models silently absent on a correctly
 *  OAuth'd box. Run the smallest real sandbox to find out, once. */
const defaultProbe: ProbeFn = (bin) => {
  const cached = probeCache.get(bin);
  if (cached !== undefined) return cached;
  let ok = false;
  try {
    ok = Bun.spawnSync({ cmd: [bin, "--ro-bind", "/", "/", "true"], stdout: "ignore", stderr: "ignore", stdin: "ignore" }).exitCode === 0;
  } catch {
    ok = false; // binary vanished between which() and here, or is not executable
  }
  probeCache.set(bin, ok);
  return ok;
};

/** Does `sandbox-exec` actually WORK here, not merely exist?
 *
 *  sandbox-exec ships on every macOS, so a presence-only check always selects Seatbelt. But a
 *  LUCID that is itself running under a sandbox (a sandboxed parent process: CI runners, MDM
 *  wrappers, a LUCID dev build launched from inside another agent's gated shell) cannot NEST a
 *  Seatbelt profile: the wrapped child dies instantly with "sandbox_apply: Operation not
 *  permitted" (exit 71). That is the exact bwrap failure mode above wearing macOS clothes:
 *  `omp acp` never comes up, the ACP session never opens, configOptions stays empty and the
 *  model picker sits blank on a correctly-authed box. Run the smallest real profile once to
 *  find out; cached per run (host capability does not change within a run). */
const seatbeltDefaultProbe: ProbeFn = (bin) => {
  const cached = probeCache.get(bin);
  if (cached !== undefined) return cached;
  let ok = false;
  try {
    ok = Bun.spawnSync({ cmd: [bin, "-p", "(version 1)(allow default)", "/usr/bin/true"], stdout: "ignore", stderr: "ignore", stdin: "ignore" }).exitCode === 0;
  } catch {
    ok = false; // binary vanished between which() and here, or is not executable
  }
  probeCache.set(bin, ok);
  return ok;
};

/** Does `lucid-appcontainer` actually WORK here, not merely exist?
 *
 *  Same doctrine as bwrap/Seatbelt above: presence is not capability. The helper can exist yet be
 *  unable to contain — `CreateAppContainerProfile` denied (mandatory-profile policy), a blocked
 *  DLL load, or a filesystem-ACL grant refused on this host. The helper is FAIL-CLOSED (a child
 *  it cannot contain never runs), so committing to it without a probe reproduces the exact
 *  bwrap-on-Ubuntu-24.04 failure: every wrapped spawn dies and the session never opens. Run the
 *  smallest real container once inside a throwaway workspace, cached per run.
 *
 *  P-SANDBOX.9 (ADR-0386): the probe is a STDIO ROUND TRIP, not `cmd /c exit 0`. The omp child speaks
 *  ACP over stdin/stdout, and a helper that never wired its std handles into the container still exits
 *  0 on `exit 0`: that is how beta.7 lit the green pill and then every turn died with "agent process
 *  exited (code 1)" and no stderr. A contained child must ECHO a marker back through our pipe. A helper
 *  that cannot (a stale build, a host that refuses the handle list) is not committed to. */
export const APPCONTAINER_PROBE_MARKER = "lucid-appcontainer-stdio-ok";
export function appContainerProbeArgv(bin: string, workspace: string): string[] {
  return [bin, "--workspace", workspace, "--deny-network", "--", "cmd", "/c", `echo ${APPCONTAINER_PROBE_MARKER}`];
}
/** PURE: did the probe run AND carry the child's stdout back to us? */
export function appContainerProbePassed(r: { exitCode: number | null; stdout: string }): boolean {
  return r.exitCode === 0 && r.stdout.includes(APPCONTAINER_PROBE_MARKER);
}
const appContainerDefaultProbe: ProbeFn = (bin) => {
  const cached = probeCache.get(bin);
  if (cached !== undefined) return cached;
  let ok = false;
  try {
    const r = Bun.spawnSync({ cmd: appContainerProbeArgv(bin, tmpdir()), stdout: "pipe", stderr: "ignore", stdin: "ignore" });
    ok = appContainerProbePassed({ exitCode: r.exitCode, stdout: r.stdout.toString() });
  } catch {
    ok = false; // binary vanished between which() and here, or is not executable
  }
  probeCache.set(bin, ok);
  return ok;
};

/** The stable AppContainer moniker every LUCID-contained child runs under (mirrors the helper's
 *  APPCONTAINER_NAME — one name so ACL grants, WFP state and the loopback exemption all attribute
 *  to the same SID). */
export const APPCONTAINER_MONIKER = "LucidAgentIDE.Sandbox.v1";

/** PURE: does a `CheckNetIsolation LoopbackExempt -s` listing exempt our AppContainer?
 *  AppContainers are denied loopback BY DEFAULT, and mediated (network-on) profiles reach the egress
 *  proxy ONLY over loopback — so without this exemption an isolated network-on child has no route to
 *  ANYTHING (provider APIs included). Listing needs no elevation; REGISTERING does
 *  (`lucid-appcontainer --register-loopback`, ADR-0174, one-time per host). Matching is
 *  case-insensitive: CheckNetIsolation prints monikers lowercased. */
export function listingExemptsMoniker(listing: string, moniker: string = APPCONTAINER_MONIKER): boolean {
  return listing.toLowerCase().includes(moniker.toLowerCase());
}

let loopbackExemptCache: boolean | undefined;

/** Is the exemption registered on THIS host? Cached per run (a WFP config change mid-run is not a
 *  supported flow — restart the app after `--register-loopback`). Never throws: an unreadable
 *  listing means "not exempt", which degrades to the disclosed passthrough, never to a dead child. */
/** P-SANDBOX.12 (ADR-0390): forget the cached answer after LUCID itself (un)registers the exemption. */
export function resetLoopbackExemptCache(): void {
  loopbackExemptCache = undefined;
}

export function loopbackExempted(): boolean {
  if (loopbackExemptCache !== undefined) return loopbackExemptCache;
  let ok = false;
  try {
    const r = Bun.spawnSync({ cmd: [system32Exe("CheckNetIsolation.exe"), "LoopbackExempt", "-s"], stdin: "ignore", stderr: "ignore" });
    ok = r.exitCode === 0 && listingExemptsMoniker(r.stdout.toString());
  } catch {
    ok = false;
  }
  loopbackExemptCache = ok;
  return ok;
}

export interface SandboxCtx {
  /** The workspace the agent works in — bound read-write inside the sandbox. */
  workspace: string;
  /** P-SEC.STARTFOLDER1 (ADR-0858): the folder the contained program starts in (desktop/start_folder.ts), readable and
   *  not writable inside the sandbox. Absent: it starts in the workspace. */
  startFolder?: string;
  /** $HOME override (tests); defaults to os.homedir(). */
  home?: string;
  /** P-SANDBOX.2 (ADR-0166): the running loopback egress proxy for `canNetwork:true` profiles. When
   *  present, the sandbox steers the child's DNS + HTTP(S) egress THROUGH it (mediated) instead of
   *  granting raw network: a generated resolv.conf is bound over /etc/resolv.conf and HTTP(S)_PROXY is
   *  set. When ABSENT on a network-capable profile, `wrap` falls back to `--unshare-net` (network-off) —
   *  no mediator ⇒ no network, never raw unmediated egress (fail-closed, invariant #3). Only meaningful
   *  on an isolating backend; the passthrough discloses and ignores it. */
  proxy?: SandboxProxy;
  /** LUCID's own folders (installFolders below): the contained child can read all of them and write none, except
   *  a workspace that is one or lies inside one. bwrap and Seatbelt; the Windows backends have `grantRx`. */
  installRoots?: readonly string[];
  /** The folder of this session's own omp daemon (`prepareOmpDaemon`). Seatbelt only: bwrap gives every session an
   *  empty one. Absent on macOS: the contained omp has no daemon. */
  daemonDir?: string;
  /** ADR-R014: the folder of the engines' token files, which no contained session reaches. Set by wrapForProfile,
   *  which makes it first; bwrap and Seatbelt cover it. */
  engineFiles?: string;
  /** P-SANDBOX.9 (ADR-0386): extra dirs the contained child must READ+EXECUTE (the app's own repo tree,
   *  the bun runtime the omp shim launches). Only the AppContainer backend consumes these: an
   *  AppContainer can read NOTHING its SID was not granted, unlike bwrap/Seatbelt's read-only host view. */
  grantRx?: string[];
  /** P-SANDBOX.9: extra dirs the contained child must READ+WRITE (omp's own state dir, ~/.omp). */
  grantRw?: string[];
  /** P-SANDBOX.9: TEMP/TMP for the contained child. The user's %TEMP% is not granted to the container,
   *  so bun and omp need a temp dir inside a granted rw tree. AppContainer only. */
  tmpDir?: string;
  /** P-SANDBOX.20 (ADR-0825): variables the contained child needs set, over what its backend gives it: the
   *  engine's PATH with the git broker shim first, and omp's daemon directory (`OMP_DAEMON_DIR`). The helper's
   *  child inherits the engine's environment and gets these on top; an MXC container starts from the user's
   *  default environment instead, whose PATH names no bun the container can read (omp's `omp.exe` shim then
   *  exits 255, "bun is not installed in %PATH%"), so MXC carries them in its request. AppContainer only. */
  env?: Record<string, string>;
}

/** The subset of the egress proxy's endpoint the sandbox needs to steer a child at it. Mirrors
 *  `EgressProxyEndpoint` (harness/runs/egress_proxy.ts) without importing it — the seam stays pure. */
export interface SandboxProxy {
  host: string;
  httpPort: number;
  /** `http://host:httpPort` — set as HTTP(S)_PROXY so libcurl/requests/pip tunnel through the proxy. */
  httpProxyUrl: string;
  /** Absolute path to the generated resolv.conf the proxy wrote at start(), bound read-only over
   *  /etc/resolv.conf to steer the child's stub resolver at us. OMITTED when the proxy could not claim a
   *  privileged :53 — DNS then stays with the host resolver and we mediate HTTP(S) only, with full
   *  in-namespace DNS steering completed in P-SANDBOX.4. When present, DNS is mediated too. */
  resolvConfPath?: string;
}

/** PURE: the env that steers a contained child's egress at the mediating proxy. P-SANDBOX.9 (ADR-0386):
 *  HTTP(S)_PROXY alone is NOT enough for omp. omp 18 installs its process-wide proxied `fetch` (and the
 *  per-provider inference transport) from PI_PROXY / PI_PROXY_<PROVIDER> only, and never consults
 *  HTTP(S)_PROXY there. Under bwrap/Seatbelt that was invisible (a direct dial still had a route); under
 *  a capability-less AppContainer a direct dial is kernel-dropped, so the chat died with a green pill.
 *  ALL_PROXY covers the remaining clients that read only that. Loopback always bypasses the proxy. */
export function proxyChildEnv(httpProxyUrl: string): Record<string, string> {
  const env: Record<string, string> = {};
  env.HTTP_PROXY = env.HTTPS_PROXY = env.http_proxy = env.https_proxy = httpProxyUrl;
  env.PI_PROXY = env.ALL_PROXY = env.all_proxy = httpProxyUrl;
  env.NO_PROXY = env.no_proxy = "localhost,127.0.0.1,::1";
  return env;
}

/** PURE: the dirs a contained omp needs beyond its workspace, for the AppContainer backend (P-SANDBOX.9,
 *  ADR-0386). An AppContainer child can read NOTHING its SID was not granted, and the helper only granted
 *  the workspace plus the directory of the exe it launches (`node_modules\.bin`). The omp shim there then
 *  needs the bun runtime it execs, the `@oh-my-pi` package and our `-e` extensions (the repo tree), and
 *  omp + our extensions keep ALL their state under ~/.omp (sessions, agent.db, auth, audit logs).
 *    rx: the repo root; the bun runtime's dir; an omp installed OUTSIDE the repo (the managed
 *        `bun add -g` tree or ~/.bun) by its install root, two levels above `bin\omp.exe`.
 *    rw: ~/.omp. tmp: ~/.omp/lucid-sandbox-tmp (the user's %TEMP% is not granted).
 *  Windows paths via path.win32, so the rule is testable on any host. Deduped case-insensitively. */
/** PURE: the `shellPath` the user pinned in omp's config.yml, or null. P-SANDBOX.11 (ADR-0389): omp
 *  THROWS when an explicit shellPath does not exist ("Custom shell path not found"), and inside the
 *  AppContainer an ungranted path does not exist, so the first contained turn died on the user's own
 *  `...\AppData\Local\Programs\MinGit\usr\bin\sh.exe`. A top-level scalar only; quotes stripped. */
export function parseOmpShellPath(yml: string): string | null {
  const m = /^shellPath:[ \t]*(.+?)[ \t]*$/m.exec(yml);
  if (!m) return null;
  let v = m[1]!;
  if (/^".*"$/.test(v)) v = v.slice(1, -1).replace(/\\\\/g, "\\"); // YAML double quotes escape backslashes
  else if (/^'.*'$/.test(v)) v = v.slice(1, -1).replace(/''/g, "'");
  else v = v.replace(/\s+#.*$/, ""); // a plain scalar may carry a trailing comment
  v = v.trim();
  return v && !v.startsWith("#") ? v : null;
}

/** The shell omp's settings under `home` name, by its real place: null when no such file is there, or when it lies in
 *  `workspace` or `~/.omp`, which a session is given anyway. Runs in the engine, outside every container. */
export function pinnedShell(home: string, workspace: string): string | null {
  const omp = join(home, ".omp");
  try {
    const named = parseOmpShellPath(readFileSync(join(omp, "agent", "config.yml"), "utf8"));
    if (!named || !win32Path.isAbsolute(named)) return null;
    const shell = realpathSync.native(named);
    if (!statSync(shell).isFile() || [workspace, omp].some((d) => windowsOverlap(shell, placeBy(realpathSync.native, d)))) return null;
    return shell;
  } catch { return null; } // no settings or no such file: omp looks for a shell itself
}

/** PURE: the install root of a shell exe, so its sibling tools (MinGit's git.exe, coreutils) come with
 *  it: strip a trailing `bin`, then a trailing `usr` (`<root>\usr\bin\sh.exe`, `<root>\bin\bash.exe`). */
export function shellInstallRoot(shell: string): string {
  const w = win32Path;
  let d = w.dirname(shell);
  if (w.basename(d).toLowerCase() === "bin") d = w.dirname(d);
  if (w.basename(d).toLowerCase() === "usr") d = w.dirname(d);
  return d;
}

const KNOWN_SHELLS: Record<string, true> = {
  "bash.exe": true, "sh.exe": true, "zsh.exe": true, "fish.exe": true, "dash.exe": true,
  "pwsh.exe": true, "powershell.exe": true, "nu.exe": true, "cmd.exe": true,
};

/** PURE (ADR-0837): the install root to grant read for omp's pinned shellPath, or null. omp's config.yml sits in
 *  ~/.omp, which the contained agent can write, so the path is a request, not a decision: only a known shell
 *  executable is granted, and only by an install root that is not a drive root, the home folder or a folder that
 *  holds it. Otherwise an agent could name `<any folder>\bin\<exe>` and read that folder at the next launch. */
export function shellGrantRoot(shellPath: string | null | undefined, home: string): string | null {
  const w = win32Path;
  if (!shellPath || !w.isAbsolute(shellPath) || !Object.hasOwn(KNOWN_SHELLS, w.basename(shellPath).toLowerCase())) return null;
  const root = shellInstallRoot(shellPath);
  const key = (p: string) => w.normalize(p).replace(/\\+$/, "").toLowerCase();
  const r = key(root), h = key(home);
  if (/^[a-z]:$/.test(r) || /^\\\\[^\\]+\\[^\\]+$/.test(r)) return null; // a drive or share root
  if (r === h || h.startsWith(`${r}\\`)) return null; // home, or a folder that holds it
  return root;
}

/** PURE: the install ROOTS where git commonly lives on Windows, in lookup order. P-SANDBOX.16 (ADR-0397):
 *  a git the host never put on PATH (MinGit, a per-user install, scoop, GitHub Desktop's embedded copy)
 *  was invisible to the agent, and inside the AppContainer an ungranted one does not exist at all. The
 *  host PATH comes first (the user's own choice wins), then the vendor defaults. Every root's launcher is
 *  `<root>\cmd\git.exe`. A `*` segment is a version dir the caller expands, newest first. */
export function gitRootCandidates(env: Record<string, string | undefined>): string[] {
  const w = win32Path;
  const out: string[] = [];
  for (const dir of (env.PATH ?? env.Path ?? "").split(";")) {
    if (!dir || !isFullyQualified(dir, "win32")) continue;
    // `<root>\cmd`, `<root>\bin`, `<root>\mingw64\bin` are the three dirs git's installers put on PATH.
    let d = w.normalize(dir).replace(/\\+$/, "");
    const leaf = w.basename(d).toLowerCase();
    if (leaf !== "cmd" && leaf !== "bin") continue;
    d = w.dirname(d);
    if (w.basename(d).toLowerCase() === "mingw64") d = w.dirname(d);
    out.push(d);
  }
  const pf = env.ProgramW6432 ?? env.ProgramFiles;
  if (pf) out.push(w.join(pf, "Git"));
  if (env["ProgramFiles(x86)"]) out.push(w.join(env["ProgramFiles(x86)"]!, "Git"));
  const local = env.LOCALAPPDATA ?? (env.USERPROFILE ? w.join(env.USERPROFILE, "AppData", "Local") : "");
  if (local) out.push(w.join(local, "Programs", "Git"), w.join(local, "Programs", "MinGit"));
  const scoop = env.SCOOP ?? (env.USERPROFILE ? w.join(env.USERPROFILE, "scoop") : "");
  if (scoop) out.push(w.join(scoop, "apps", "git", "current"), w.join(scoop, "apps", "mingit", "current"));
  const choco = env.ChocolateyInstall ?? (env.ProgramData ? w.join(env.ProgramData, "chocolatey") : "");
  if (choco) out.push(w.join(choco, "lib", "git.portable", "tools"), w.join(choco, "lib", "mingit", "tools"));
  if (local) {
    out.push(w.join(local, "Microsoft", "WinGet", "Packages", "Git.MinGit_*"));
    out.push(w.join(local, "GitHubDesktop", "app-*", "resources", "app", "git"));
  }
  return out;
}

/** The first candidate root that really holds `cmd\git.exe`, or null. `io` is injectable (like `which`)
 *  so the lookup order and wildcard expansion are testable on any host. */
export function discoverGitRoot(
  env: Record<string, string | undefined>,
  io: { exists(p: string): boolean; list(dir: string): string[] } = { exists: existsSync, list: (d) => readdirSync(d) },
): string | null {
  const w = win32Path;
  const newestFirst = (a: string, b: string) => b.localeCompare(a, undefined, { numeric: true });
  for (const cand of gitRootCandidates(env)) {
    let roots = [cand];
    const star = cand.split("\\").findIndex((seg) => seg.includes("*"));
    if (star >= 0) {
      const segs = cand.split("\\");
      const parent = segs.slice(0, star).join("\\");
      const prefix = segs[star]!.slice(0, segs[star]!.indexOf("*"));
      let names: string[] = [];
      try { names = io.list(parent); } catch { /* vendor dir absent */ }
      roots = names.filter((n) => n.toLowerCase().startsWith(prefix.toLowerCase())).sort(newestFirst).map((n) => w.join(parent, n, ...segs.slice(star + 1)));
    }
    const hit = roots.find((r) => io.exists(w.join(r, "cmd", "git.exe")));
    if (hit) return hit;
  }
  return null;
}

/** The discovered git's launcher dir (`<root>\cmd`, holding git.exe), or null when no git is installed. */
export function gitCmdDir(env: Record<string, string | undefined> = process.env): string | null {
  const root = discoverGitRoot(env);
  return root ? win32Path.join(root, "cmd") : null;
}

let gitExeCache: string | undefined;
/** The host git executable for the ENGINE's own git calls: on Windows the git gitCmdDir discovers (MinGit,
 *  scoop, GitHub Desktop's copy - none of which put themselves on PATH), else PATH's `git`. Every engine
 *  spawn of git goes through this rather than a bare "git": the installed app's PATH commonly has no git,
 *  and a bare spawn then throws ENOENT. The engine's own PATH is deliberately left alone, because the
 *  contained agent inherits it behind its git broker shim (P-SANDBOX.17) and a real git.exe there would let
 *  a PATHEXT-less lookup (libuv searches .com/.exe only) step past the broker's git.cmd.
 *  P-SEC.SPAWNPATH1 (ADR-0833): always an ABSOLUTE path, never a bare "git" (Windows would run a git.exe the
 *  agent planted in the spawn's working folder). On Windows a git with no Git for Windows layout around it (msys2's
 *  `usr\bin\git.exe`, cygwin's `bin\git.exe`: no sibling `cmd\git.exe`) is then taken from PATH's absolute entries.
 *  No git found throws; a later install is picked up because only a found path is cached. */
export function gitExe(): string {
  if (gitExeCache !== undefined) return gitExeCache;
  const found = hostGitPath(process.env, process.platform);
  if (!found) throw new Error(`no git is installed on this machine (LUCID looked in the folders on PATH${process.platform === "win32" ? " and in the usual Git for Windows, MinGit, scoop, Chocolatey, winget and GitHub Desktop locations" : ""}; it never runs a git from the working folder)`);
  gitExeCache = found;
  return found;
}

/** gitExe's lookup, uncached: the discovered Git for Windows launcher, else git from PATH's absolute entries, else
 *  null. `isExec` is injectable so the PATH fallback is testable on any host. */
export function hostGitPath(env: Record<string, string | undefined>, platform: string, isExec?: IsExec): string | null {
  const dir = platform === "win32" ? gitCmdDir(env) : null;
  return dir ? win32Path.join(dir, "git.exe") : programPath("git", env, platform, isExec);
}

/** PURE: the PATH overlay that puts `dir` first (a discovered git's `cmd` dir, or the contained agent's git
 *  broker shim, P-SANDBOX.17), keyed by the env's OWN spelling of PATH (Windows env names are
 *  case-insensitive, so a second `PATH` beside `Path` is ambiguous at spawn). Empty when there is no dir or
 *  it is already on PATH. */
export function prependPathOverlay(env: Record<string, string | undefined>, dir: string | null): Record<string, string> {
  if (!dir) return {};
  const key = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  const cur = env[key] ?? "";
  const norm = (p: string) => win32Path.normalize(p).replace(/\\+$/, "").toLowerCase();
  if (cur.split(";").some((p) => p && norm(p) === norm(dir))) return {};
  return { [key]: cur ? `${dir};${cur}` : dir };
}

/** PURE: already readable by every AppContainer ("ALL APPLICATION PACKAGES" on the OS dirs), and not
 *  ours to re-ACL: a standard user cannot write their DACLs, so granting there would fail closed. */
function osReadable(p: string): boolean {
  const n = p.replace(/\//g, "\\").toLowerCase();
  return /^[a-z]:\\windows(\\|$)/.test(n) || /^[a-z]:\\program files( \(x86\))?(\\|$)/.test(n);
}

/** PURE (P-SANDBOX.21, ADR-0826): the part of an agent's environment the engine put there: its own namespaces
 *  (`LUCID_*`: the engine's URLs, tokens and lane channel; `PI_*` and `OMP_*`: omp's settings; `ASKSAGE_*`: the AskSage
 *  tenant, datasets, query model and persona Settings sets, amendment 3) and the vault credentials it applied or
 *  overlaid (named by LUCID_VAULT_REDACT_NAMES). An MXC container starts from the user's default environment, which has
 *  none of these, so they ride in its request; the rest is the user's own environment, which the container already has.
 *  Without ASKSAGE_BASE_URL a contained session on a non-default tenant called the default endpoint.
 *  SCANNER_PYTHON (the bundled interpreter ensureRuntimes resolves) rides too: without it the contained
 *  security gate spawned a bare `python`, found none on the user's PATH, and blocked every tool call
 *  fail-closed ("security scanner unavailable"). */
export function carriedAgentEnv(env: Readonly<Record<string, string | undefined>>): Record<string, string> {
  const vault = new Set((env.LUCID_VAULT_REDACT_NAMES ?? "").split(",").filter(Boolean));
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(env)) if (v !== undefined && (/^(LUCID|PI|OMP|ASKSAGE)_/.test(k) || k === "SCANNER_PYTHON" || vault.has(k))) out[k] = v;
  return out;
}

/** Windows refuses to start a process whose command line is longer than this many characters. */
export const WINDOWS_COMMAND_LINE_MAX = 32_767;

/** PURE (P-SANDBOX.21, ADR-0826): an upper bound on the Windows command line `argv` becomes (each argument
 *  quoted and space-separated, each quote and backslash escaped). The agent's own argv (its extensions, overlays and
 *  appended policy) can push a spawn whose probe passed (`--version`) past the limit; the MXC request no longer rides
 *  argv (amendment 2). */
export function windowsCommandLineLength(argv: readonly string[]): number {
  let n = 0;
  for (const a of argv) n += a.length + (a.match(/["\\]/g)?.length ?? 0) + 3;
  return n;
}

/** PURE (P-SANDBOX.21, ADR-0826): the command-line half of the contained runtime check. The `--version` probe is
 *  short, so it cannot show that the real spawn would not fit; a spawn over the limit fails the check by name. */
export function windowsCommandLineVerdict(argv: readonly string[]): { ok: true } | { ok: false; reason: string } {
  const length = windowsCommandLineLength(argv);
  return length > WINDOWS_COMMAND_LINE_MAX ? { ok: false, reason: `the contained command line would be ${length} characters, over the Windows limit of ${WINDOWS_COMMAND_LINE_MAX}` } : { ok: true };
}

/** The main session's sandbox posture as sandbox_status records it (null: the main session has not resolved one yet). */
export interface MainSandboxPosture { isolated: boolean; disclosed: boolean; execBlocked: string | null }

/** PURE (P-SANDBOX.21, ADR-0826 amendment 3): what a fleet lane does when the sandbox resolved an isolating runtime: it
 *  follows the main session's actual posture. When the main session runs as the disclosed passthrough (its own runtime
 *  check failed), the lane runs as that passthrough too; with no runtime or the Off switch both already do, before this
 *  is asked. Otherwise (the main session is contained, its exec is blocked, or it has not started yet) the lane is
 *  contained, and refused by name when its own check fails. Managed policy that requires isolation never lets a lane
 *  run the passthrough. */
export function lanePosture(main: MainSandboxPosture | null, requireIsolation: boolean): "contain" | "passthrough" {
  return !requireIsolation && main !== null && !main.isolated && main.disclosed && main.execBlocked === null ? "passthrough" : "contain";
}

/** PURE (P-SANDBOX.21, ADR-0826 amendments 2 and 3): why a fleet lane is refused when it must be contained (lanePosture)
 *  but its agent cannot start inside the container (`reason`: the failed runtime check, the command-line limit
 *  included). A lane runs outside the sandbox only when the main session itself does, so the Security panel's posture
 *  stays true of every agent running; the refusal says what to do instead. */
export function laneContainmentRefusal(laneId: string, runtime: "mxc" | "appcontainer", reason: string, requireIsolation: boolean): string {
  const where = runtime === "mxc" ? "the MXC container" : "the AppContainer";
  if (requireIsolation) return `agent "${laneId}" was not started: managed policy requires runtime isolation, but it could not start inside ${where}: ${reason}`;
  return `agent "${laneId}" was not started: it could not start inside ${where} (${reason}), and LUCID runs an agent outside the sandbox only when the main session itself runs outside it. Fix that cause and start the agent again, or turn the Windows sandbox off in the Security panel to run every agent uncontained, disclosed.`;
}

/** What the contained agent runtime is granted (P-SANDBOX.9, ADR-0386): see `SandboxCtx`. */
export interface AppContainerRuntimeGrants {
  grantRx: string[];
  grantRw: string[];
  tmpDir: string;
}

export function appContainerRuntimeGrants(i: { repoRoot: string; home: string; bunBin?: string | null; ompBin?: string | null; shellPath?: string | null; gitRoot?: string | null }): AppContainerRuntimeGrants {
  const w = win32Path;
  const under = (child: string, parent: string) => {
    const rel = w.relative(parent, child);
    return !!rel && !rel.startsWith("..") && !w.isAbsolute(rel);
  };
  const rx = [i.repoRoot];
  if (i.bunBin && w.isAbsolute(i.bunBin)) rx.push(w.dirname(i.bunBin));
  // omp's install root: a launcher (`<root>\bin\omp.exe`) two levels up; a script Bun runs directly (ADR-0838,
  // `...\node_modules\@oh-my-pi\pi-coding-agent\dist\cli.js`) by the node_modules folder that holds its dependencies.
  if (i.ompBin && w.isAbsolute(i.ompBin) && !under(i.ompBin, i.repoRoot)) {
    const nm = i.ompBin.toLowerCase().indexOf("\\node_modules\\");
    rx.push(nm > 0 && /\.(c|m)?js$/i.test(i.ompBin) ? i.ompBin.slice(0, nm + "\\node_modules".length) : w.dirname(w.dirname(i.ompBin)));
  }
  // P-SANDBOX.11 (ADR-0389): the shell the user pinned in omp's config, by its install root (ADR-0837: only a
  // known shell, never by a root that is a drive, home or a folder holding it; see shellGrantRoot).
  const shellRoot = shellGrantRoot(i.shellPath, i.home);
  if (shellRoot) rx.push(shellRoot);
  // P-SANDBOX.16 (ADR-0397): the discovered git install (discoverGitRoot), so the agent can exec it.
  if (i.gitRoot && w.isAbsolute(i.gitRoot)) rx.push(i.gitRoot);
  const seen = new Set<string>();
  const grantRx = rx.filter((d) => {
    if (osReadable(d)) return false;
    const k = w.normalize(d).replace(/\\+$/, "").toLowerCase();
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
  const ompHome = w.join(i.home, ".omp");
  return { grantRx, grantRw: [ompHome], tmpDir: w.join(ompHome, "lucid-sandbox-tmp") };
}

/** PURE: did the REAL agent runtime start inside the container? P-SANDBOX.10 (ADR-0387). The stdio
 *  probe (P-SANDBOX.9) proves the helper wires a pipe; it does not prove that omp's bun can boot under
 *  the grants. beta.7+.9 lit the pill and then every turn died with bun's `CouldntReadCurrentDirectory`
 *  (bun walks every ancestor of its cwd at startup and treats an unopenable one as fatal,
 *  oven-sh/bun#28220). So before committing a session to the AppContainer, the engine runs
 *  `<omp> --version` through the SAME wrap (flags, grants, env, workspace) and requires a clean exit
 *  with output. Anything else keeps the disclosed passthrough, with the reason, so chat stays up. */
export function runtimeProbeVerdict(r: { exitCode: number | null; stdout: string; stderr: string; timedOut?: boolean }): { ok: true } | { ok: false; reason: string } {
  const tail = (t: string) => t.trim().split(/\r?\n/).filter(Boolean).slice(-2).join(" | ").slice(0, 300);
  if (r.timedOut) return { ok: false, reason: "the contained agent runtime did not answer --version in time" };
  if (r.exitCode !== 0) return { ok: false, reason: `the contained agent runtime exited ${r.exitCode ?? "abnormally"}${tail(r.stderr) ? `: ${tail(r.stderr)}` : ""}` };
  if (!r.stdout.trim()) return { ok: false, reason: "the contained agent runtime printed no version (stdio not carried)" };
  return { ok: true };
}

/** A concrete spawn plan: what to ACTUALLY exec. `env` entries are ADDED to the child env. */
export interface SandboxPlan {
  cmd: string;
  args: string[];
  env: Record<string, string>;
}

export interface SandboxBackend {
  /** P-MXC.1 (ADR-0441): `mxc` is the Microsoft eXecution Container executor (sandbox_mxc.ts). */
  readonly name: "bwrap" | "seatbelt" | "appcontainer" | "mxc" | "noop";
  /** true ⇒ this backend provides REAL OS-level containment (namespaces), not a passthrough. */
  readonly isolates: boolean;
  available(): boolean;
  /** Wrap `argv` (cmd + args) for `caps`. Callers MUST route through `wrapForProfile`, which owns
   *  the fail-closed refusals — `wrap` itself only builds the plan for an enforceable request. */
  wrap(argv: string[], caps: ProfileCaps, ctx: SandboxCtx): SandboxPlan;
}

/** The host tree an absolute exec path needs visible inside bwrap.
 *  A packaged Linux install lives at `/opt/LucidAgentIDE/resources/...`. The stock mounts are only
 *  `/usr` `/lib` `/bin` `/etc`, `$HOME`, and the workspace, so `execvp` of the bundled omp reports
 *  "No such file or directory" for a file that exists on the host. Bind the install root (the parent
 *  of `resources`) so the shim, its node_modules target, and `resources/runtimes/bun` are all visible.
 *  Otherwise bind the path's directory. `/` is never a bind. */
export function bwrapExecRoot(absPath: string): string | null {
  const n = absPath.replace(/\\/g, "/").replace(/\/+$/, "");
  if (!n.startsWith("/")) return null;
  const marker = "/resources/";
  const i = n.indexOf(marker);
  if (i > 0) return n.slice(0, i);
  const slash = n.lastIndexOf("/");
  if (slash <= 0) return null;
  return n.slice(0, slash);
}

/** True when `p` is `root` or a child of it. A mount of `/` covers everything. */
export function pathCovered(p: string, mounted: readonly string[]): boolean {
  const n = p.replace(/\\/g, "/").replace(/\/+$/, "") || "/";
  return mounted.some((m) => {
    const root = m.replace(/\\/g, "/").replace(/\/+$/, "") || "/";
    if (root === "/") return true;
    return n === root || n.startsWith(root + "/");
  });
}

const realOr = (p: string): string => { try { return realpathSync(p); } catch { return p; } };

/** The folders LUCID runs from, for `SandboxCtx.installRoots`: `copy`, a lane runtime copy, whole; for an
 *  installed app the whole app (`<app>/resources/repo`; on macOS its `Contents` folder), with the AppImage file it runs
 *  from; else `repoRoot`, and the bundled runtimes when `bunBin` is in the folder beside it. And the real place of a
 *  linked node_modules, which a linked checkout or a test copy has. */
export function installFolders(repoRoot: string, bunBin: string | undefined, copy?: string, env: Readonly<Record<string, string | undefined>> = process.env): string[] {
  const beside = dirname(repoRoot), app = dirname(beside);
  // Never a folder that holds the user's home folder.
  const installed = basename(repoRoot) === "repo" && basename(beside).toLowerCase() === "resources" && existsSync(join(beside, "runtimes")) && !pathCovered(realOr(homedir()), [realOr(app)]);
  const roots = [copy ?? (installed ? app : repoRoot)];
  if (!copy && !installed && bunBin && dirname(dirname(bunBin)) === beside) roots.push(dirname(bunBin));
  if (env.APPIMAGE && env.APPDIR && pathCovered(repoRoot, [env.APPDIR]) && existsSync(env.APPIMAGE)) roots.push(env.APPIMAGE);
  for (const p of [repoRoot, join(repoRoot, "node_modules"), join(repoRoot, "desktop", "node_modules")]) {
    let real: string;
    try { real = realpathSync(p); } catch { continue; } // desktop/node_modules is optional
    if (!pathCovered(real, roots)) roots.push(real);
  }
  return roots;
}

/** Where `root` can be reached through the mount of `folder`, or null: a linked home or workspace has a path of its own
 *  to it. `folder` itself is not an answer. */
function pathThrough(folder: string, root: string): string | null {
  const rel = relative(realPlace(folder), realPlace(root));
  return !rel || rel.split(/[\\/]/)[0] === ".." || isAbsolute(rel) ? null : join(folder, rel);
}

/** The folders between `folder` and `path`, the outer one first. */
function between(folder: string, path: string): string[] {
  const parts = relative(folder, path).split(/[\\/]/).slice(0, -1);
  return parts.map((_, i) => join(folder, ...parts.slice(0, i + 1)));
}

/** The real path of `p` as `real` tells it; for one that does not exist, the real place of its parent joined with its
 *  name, and for a link to nothing the place it names. */
function placeBy(real: (p: string) => string, p: string, links = 40): string {
  try { return real(p); } catch {
    const up = dirname(p);
    if (up === p) return p;
    const parent = placeBy(real, up, links);
    let to: string | undefined;
    try { to = readlinkSync(p); } catch { /* no link */ }
    return to !== undefined && links > 0 ? placeBy(real, resolve(parent, to), links - 1) : join(parent, basename(p));
  }
}

/** Where `p` really is, by placeBy. */
export function realPlace(p: string): string {
  return placeBy(realpathSync, p);
}

/** True when `path` is `root` or lies inside it, by path parts. */
function inside(path: string, root: string): boolean {
  return relative(root, path).split(sep)[0] !== "..";
}

/** The names the folder `folder` has in the bwrap plan `args`, by its binds of a path on itself: its place below each
 *  that shows it, and each that lies inside it, one spelling for each. A folder no bind shows has none. */
export function mountNames(args: readonly string[], folder: string): string[] {
  const real = realPlace(folder), names = new Set<string>();
  for (let i = 0; i + 2 < args.length; i++) {
    const m = args[i + 1]!;
    if (!/^--(ro-)?bind(-try)?$/.test(args[i]!) || args[i + 2] !== m) continue;
    const shown = realPlace(m); // as `real`: a path that is not on disk may still lie below a link
    if (inside(real, shown)) names.add(resolve(m, relative(shown, real)));
    else if (inside(shown, real)) names.add(resolve(m));
  }
  return [...names];
}

/** The folders of omp's profiles below its folder `root`, by name. */
function ompProfiles(root: string): string[] {
  let names: string[] = [];
  try { names = readdirSync(join(root, "profiles")); } catch { /* no profiles */ }
  return names.sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b))).map((n) => join(root, "profiles", n)).filter((p) => {
    try { return statSync(p).isDirectory(); } catch { return false; } // a link to nothing
  });
}

/** Every value `env`, the user's env files and those of each omp folder of his and its profiles give the variables `names`: all of them
 *  count, not the first one, since each omp of the user's may have another. In one source the names are in order. */
function ompValues(home: string, env: Readonly<Record<string, string | undefined>>): (...names: string[]) => string[] {
  const first = [env, ...userEnvFiles(env, home)];
  const roots = new Set([join(home, ".omp"), ...first.flatMap((s) => [s.PI_CONFIG_DIR, s.OMP_CONFIG_DIR].flatMap((v) => (v ? join(home, v) : [])))]);
  const files = [...roots].flatMap((r) => [r, ...ompProfiles(r)]).flatMap((d) => [join(d, "agent"), d]).map((d) => envFile(join(d, ".env"), env));
  return (...names) => [...first, ...files].flatMap((s) => names.flatMap((n) => s[n] || []));
}

/** The one list of folders a sandbox keeps a session from, per backend: the covers, the parents kept in place, what
 *  prepareOmpDaemon makes and both refusals read it. These are the folders omp finds its daemons through (named
 *  services, language servers, tool servers, browser, shared sessions): under each of its folders in the home folder and
 *  its state folders, with those of each profile. Seatbelt: the `run/daemons` ones aside, and the folder that holds every
 *  session's own. */
export function ompDaemonFolders(backend: "bwrap" | "seatbelt", home: string, env: Readonly<Record<string, string | undefined>> = process.env): string[] {
  const values = ompValues(home, env);
  // A state folder is one omp takes once it exists; a mount on a folder below it would make it.
  const roots = new Set([
    join(home, ".omp"),
    ...values("PI_CONFIG_DIR", "OMP_CONFIG_DIR").map((v) => join(home, v)),
    ...[...values("XDG_STATE_HOME").filter((v) => isAbsolute(v)).map((v) => join(v, "omp")), join(home, ".local", "state", "omp")].filter((d) => existsSync(d)),
  ]);
  const all = [...roots].flatMap((root) => [join(root, "run", "daemon"), join(root, "run", "daemons"), join(root, "run", "collab-hosts"), ...ompProfiles(root).map((p) => join(p, "run", "daemons"))]);
  if (backend === "bwrap") return all;
  return [...all.filter((d) => !d.endsWith("/run/daemons")), join(home, ".omp", "run", "contained")];
}

/** Whether the daemon folder `d` ends in a folder of its own name, and not through a link on another one: a cover, and
 *  a folder made, would lie there. */
function inItsPlace(d: string): boolean {
  return realPlace(d).endsWith(join(sep, "run", basename(d)));
}

/** The first folder OMP_DAEMON_DIR or PI_DAEMON_DIR names that the sandbox does not keep the session from: one that
 *  is relative, or lies in no folder of the backend's list. Null: none. */
export function ompDaemonElsewhere(backend: "bwrap" | "seatbelt", home: string, env: Readonly<Record<string, string | undefined>> = process.env): string | null {
  const told = ompValues(home, env)("OMP_DAEMON_DIR", "PI_DAEMON_DIR");
  if (told.length === 0) return null;
  const kept = ompDaemonFolders(backend, home, env).map((p) => realPlace(p));
  return told.find((v) => !isAbsolute(v) || !kept.some((f) => inside(realPlace(v), f))) ?? null;
}

const STALE_DAEMON_FOLDER_MS = 7 * 86_400_000;

/** Has the process `pid` ended? One that cannot be signalled has not. */
function processEnded(pid: number): boolean {
  try { process.kill(pid, 0); return false; } catch (e) { return (e as NodeJS.ErrnoException).code === "ESRCH"; }
}

/** What the launcher does on disk before an isolating backend wraps omp. Makes the daemon folders the sandbox hides, so
 *  that each is there to mount over or to deny (on Linux the plan also binds the folders above them, and a bind needs
 *  its source). Linux returns undefined. macOS makes and returns a folder for this session's own daemon, and removes
 *  those of starts that ended over a week ago; undefined when it cannot. */
export function prepareOmpDaemon(home: string, platform: string = process.platform, env: Readonly<Record<string, string | undefined>> = process.env): string | undefined {
  if (platform !== "linux" && platform !== "darwin") return undefined;
  for (const d of ompDaemonFolders(platform === "darwin" ? "seatbelt" : "bwrap", home, env)) {
    if (!inItsPlace(d)) continue;
    try { mkdirSync(d, { recursive: true, mode: 0o700 }); } catch { /* a folder the plan needs and lacks stops the start */ }
  }
  if (platform === "linux") return undefined;
  const contained = join(home, ".omp", "run", "contained");
  if (!inItsPlace(contained)) return undefined; // the start is refused: nothing is made or removed through the link
  try {
    mkdirSync(contained, { recursive: true, mode: 0o700 });
    for (const name of readdirSync(contained)) {
      const pid = /^(\d+)-/.exec(name)?.[1];
      if (!pid || !processEnded(Number(pid))) continue;
      try {
        const old = join(contained, name);
        if (Date.now() - lstatSync(old).mtimeMs > STALE_DAEMON_FOLDER_MS) rmSync(old, { recursive: true, force: true });
      } catch { /* left for a later start */ }
    }
    return realpathSync(mkdtempSync(join(contained, `${process.pid}-`)));
  } catch {
    return undefined;
  }
}

/** Linux, after prepareOmpDaemon: the first folder in the home folder that the bwrap plan binds, for a folder of its
 *  list to be mounted below it, and that is not there. */
export function ompFolderUnmade(home: string, env: Readonly<Record<string, string | undefined>> = process.env): string | undefined {
  const d = ompDaemonFolders("bwrap", home, env).find((f) => inside(f, home) && inItsPlace(f) && !existsSync(dirname(f)));
  return d === undefined ? undefined : dirname(d);
}

interface OwnFolders { roots: string[]; above: string[] }
/** The paths of LUCID's own folders that stay read-only, in two steps: after the home folder, which may hold them, and
 *  again after the workspace, for one that lies inside it. A workspace inside one of them, or the same, stays writable.
 *  `above`: the folders on the way there, and on the way to each of `extra`, which stay writable and keep their place
 *  and name. */
function readOnlyRoots(ctx: SandboxCtx, home: string, extra: readonly string[] = []): { afterHome: OwnFolders; afterWorkspace: OwnFolders } {
  const roots = ctx.installRoots ?? [];
  const through = (folder: string, paths: readonly string[] = roots): string[] => [...new Set(paths.map((r) => pathThrough(folder, r)).filter((p) => p !== null))];
  const others = extra.map((p) => realPlace(p));
  const above = (folder: string): string[] => [...new Set([...through(folder), ...through(folder, others)].flatMap((p) => between(folder, p)))];
  // A name that is a link inside the home folder is seen there already, and leads to the real folder.
  const named = roots.filter((r) => realOr(r) === r || !pathCovered(r, [home]));
  return {
    afterHome: { roots: [...new Set([...named, ...roots.map(realOr), ...through(home)])], above: above(home) },
    afterWorkspace: { roots: through(ctx.workspace), above: above(ctx.workspace) },
  };
}
const bwrapOwn = (o: OwnFolders): string[] => [...o.above.flatMap((p) => ["--bind", p, p]), ...o.roots.flatMap((p) => ["--ro-bind", p, p])];

/** Extra `--ro-bind-try` pairs for absolute paths the stock mount plan cannot see. One bind per
 *  install root. A path already under a mounted prefix is skipped. `--ro-bind-try` so a stale path
 *  does not abort the sandbox; a path that exists on the host is mounted. Each path is taken as text in one spelling,
 *  so what is mounted is what the covers are named by: the kernel follows a link before a `..`, the text does not. */
export function bwrapHostBinds(paths: readonly string[], mounted: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const p of paths.map((path) => join(path.replace(/\\/g, "/")))) {
    if (pathCovered(p, mounted)) continue;
    const root = bwrapExecRoot(p);
    if (!root || seen.has(root) || pathCovered(root, mounted)) continue;
    seen.add(root);
    out.push("--ro-bind-try", root, root);
  }
  return out;
}

/** Linux bubblewrap backend. Mount plan per ADR-0157: workspace rw, system paths ro(-try so a
 *  missing path never aborts), fresh proc/dev/tmp, die-with-parent, and the enforcement bit
 *  `--unshare-net` when the profile denies network (total deny; DNS included), and an empty folder over each of omp's
 *  daemon folders, so the contained omp runs a daemon of its own inside the sandbox.
 *  The packaged install root is bound too: `/opt` is not one of the stock mounts, and that is why a
 *  Mint deb died at `bwrap: execvp /opt/LucidAgentIDE/.../omp: No such file or directory`. */
export class BwrapBackend implements SandboxBackend {
  readonly name = "bwrap" as const;
  readonly isolates = true;
  constructor(private readonly which: WhichFn = defaultWhich, private readonly probe: ProbeFn = defaultProbe) {}
  /** Presence AND capability: a bwrap that cannot unshare a user namespace is not a backend. */
  available(): boolean {
    return this.which("bwrap") && this.probe("bwrap");
  }
  wrap(argv: string[], caps: ProfileCaps, ctx: SandboxCtx): SandboxPlan {
    const home = ctx.home ?? homedir();
    const mounted = ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc", home, ctx.workspace];
    const daemons = ompDaemonFolders("bwrap", home);
    const engine = ctx.engineFiles;
    const own = readOnlyRoots(ctx, home, engine ? [...daemons, engine] : daemons);
    // The literal argv plus argv[0]'s real path, so a symlink whose target sits outside the install
    // root is still mounted. A missing host path is not an error: the literal bind still applies.
    const hostPaths = [...argv];
    const bin = argv[0];
    if (bin && bin.startsWith("/")) {
      try { hostPaths.push(realpathSync(bin)); } catch { /* not on this host */ }
    }
    const args = [
      "--die-with-parent",
      // A user namespace of its own where one can be made: a process outside it is not the session's to look into.
      "--unshare-user-try",
      "--proc", "/proc",
      "--dev", "/dev",
      "--tmpfs", "/tmp",
      // An AppImage runs from a folder in /tmp. A folder of the new /tmp could be renamed, a mount cannot.
      ...[...new Set(own.afterHome.roots.flatMap((p) => /^\/tmp\/[^/]+/.exec(p) ?? []))].flatMap((p) => ["--ro-bind", p, p]),
      "--ro-bind-try", "/usr", "/usr",
      "--ro-bind-try", "/lib", "/lib",
      "--ro-bind-try", "/lib64", "/lib64",
      "--ro-bind-try", "/bin", "/bin",
      "--ro-bind-try", "/sbin", "/sbin",
      "--ro-bind-try", "/etc", "/etc",
      // Install root BEFORE the rw binds, so a workspace inside the install stays writable
      // (bwrap last-writer-wins). --ro-bind-try: a missing path must not abort the sandbox.
      ...bwrapHostBinds(hostPaths, mounted),
      // omp session state / config / credentials; fs containment is omp --isolate's job (ADR-0028).
      "--bind-try", home, home,
      // LUCID's own folders (readOnlyRoots). Not -try: without them there is no session.
      ...bwrapOwn(own.afterHome),
      "--bind", ctx.workspace, ctx.workspace,
      ...bwrapOwn(own.afterWorkspace),
      ...(ctx.startFolder ? ["--ro-bind", ctx.startFolder, ctx.startFolder, "--chdir", ctx.startFolder] : []),
    ];
    // Both are set, so omp takes neither from an env file: the folder is one the plan hides, and a blank is no address.
    const env: Record<string, string> = { OMP_DAEMON_DIR: join(home, ".omp", "run", "daemon"), OMP_DAEMON_TCP: " " };
    // P-SANDBOX.2 (ADR-0166): three network states for the wrap —
    //   (a) canNetwork:false           → --unshare-net (total deny; the DNS-TXT exfil dies at the syscall).
    //   (b) canNetwork:true + proxy     → MEDIATED: bind the generated resolv.conf over /etc/resolv.conf so
    //       the child's stub resolver targets the proxy, and set HTTP(S)_PROXY so pip/requests/curl tunnel
    //       through it. Every DNS/CONNECT is then decided by egressDecisionDetailed (the agent's own brain).
    //   (c) canNetwork:true + NO proxy  → fail-closed to --unshare-net: no mediator ⇒ no network, never raw
    //       unmediated egress (invariant #3). The live wiring only omits the proxy when it could not start.
    if (!caps.canNetwork) {
      args.push("--unshare-net");
    } else if (ctx.proxy) {
      // Loopback + our own hosts bypass the HTTP proxy so the proxy's own upstream isn't self-tunnelled.
      Object.assign(env, proxyChildEnv(ctx.proxy.httpProxyUrl));
      // Steer the stub resolver at us too WHEN we hold a privileged :53 (resolvConfPath present). The bind
      // is last-writer-wins over the /etc mount above (bwrap applies binds in order).
      if (ctx.proxy.resolvConfPath) args.push("--ro-bind", ctx.proxy.resolvConfPath, "/etc/resolv.conf");
    } else {
      args.push("--unshare-net");
    }
    // After every other mount, so none uncovers them. The engines' token files: an empty folder nothing is made in. A
    // name inside another one is under that one's cover.
    const covers = engine ? mountNames(args, engine) : [];
    for (const n of covers) if (!covers.some((o) => o !== n && inside(n, o))) args.push("--tmpfs", n, "--remount-ro", n);
    for (const n of new Set(daemons.flatMap((d) => mountNames(args, d)))) args.push("--tmpfs", n);
    // The last mount option: the root holds the folders bwrap makes on the way to each mount, and they keep their names.
    args.push("--remount-ro", "/", "--", ...argv);
    return { cmd: "bwrap", args, env };
  }
}

/** PURE: build the macOS Seatbelt (`sandbox-exec`) profile for `caps`/`ctx`. Mirrors the BwrapBackend
 *  network posture, but Seatbelt lets us do something bwrap can't cheaply: confine egress to LOOPBACK
 *  ONLY, so a raw-IP socket that ignores HTTP_PROXY is DENIED by the kernel (bwrap merely drops it via
 *  --unshare-net; the slirp funnel is still Linux follow-up work). FS stays permissive — filesystem
 *  containment remains omp `--isolate`'s job (ADR-0028), exactly as the bwrap plan binds $HOME rw. omp's daemon
 *  folders are denied, except the session's own (`ctx.daemonDir`).
 *
 *  Three network states, matching BwrapBackend:
 *   (a) canNetwork:false          → deny ALL network + deny mDNSResponder mach-lookup (DNS truly cut).
 *   (b) canNetwork:true + proxy    → deny outbound EXCEPT loopback (the proxy), set HTTP(S)_PROXY. Every
 *       TCP/HTTP reach-out is forced through the proxy or denied. (Residual: getaddrinfo still resolves
 *       via mDNSResponder, so a DNS-TXT *name* lookup can leak until a resolver interception lands — the
 *       macOS analogue of Linux's privileged-:53 item; recorded in ADR-0168.)
 *   (c) canNetwork:true + NO proxy → same total deny as (a): no mediator ⇒ no network (fail-closed). */
export function seatbeltProfile(caps: ProfileCaps, ctx: SandboxCtx): string {
  const lines = ["(version 1)", "(allow default)"];
  const mediated = caps.canNetwork && !!ctx.proxy;
  if (mediated) {
    // Confine egress to loopback so the ONLY route out is the proxy the harness runs.
    lines.push("(deny network-outbound)", '(allow network-outbound (remote ip "localhost:*"))', "(allow network-outbound (remote unix-socket))");
  } else {
    // network-off, or network-capable but unmediated (fail-closed): cut network AND DNS.
    lines.push("(deny network*)", '(deny mach-lookup (global-name "com.apple.mDNSResponder"))');
  }
  // The later rule wins, as the later mount does in the bwrap plan. Seatbelt sees real paths only.
  const deny = (p: string): string => `(deny file-write* (subpath ${JSON.stringify(p)}))`;
  const home = ctx.home ?? homedir();
  const own = readOnlyRoots(ctx, home);
  const keep = (p: string): string => `(deny file-write-unlink (literal ${JSON.stringify(p)}))`;
  const rules = (o: OwnFolders): Set<string> => new Set([...o.above.map((p) => keep(realOr(p))), ...o.roots.map((p) => deny(realOr(p)))]);
  if (own.afterHome.roots.length > 0) lines.push(...rules(own.afterHome), `(allow file-write* (subpath ${JSON.stringify(realOr(ctx.workspace))}))`, ...rules(own.afterWorkspace));
  if (ctx.startFolder) lines.push(`(deny file-write* (subpath ${JSON.stringify(ctx.startFolder)}))`);
  const folders = ompDaemonFolders("seatbelt", home);
  const denied = [...new Set(folders.flatMap((f) => [f, realPlace(f)]))];
  for (const n of denied) lines.push(`(deny file* (subpath ${JSON.stringify(n)}))`, `(deny network-outbound (subpath ${JSON.stringify(n)}))`);
  if (ctx.daemonDir) {
    const mine = realPlace(ctx.daemonDir);
    lines.push(`(allow file-read* (literal ${JSON.stringify(dirname(mine))}))`, `(allow file* (subpath ${JSON.stringify(mine)}))`);
    if (mediated) lines.push(`(allow network-outbound (subpath ${JSON.stringify(mine)}))`);
  }
  // No folder on the way to a denied one can be renamed, which would give it a name no rule has.
  const keepWayTo = (paths: readonly string[]): void => {
    const ancestors = new Set<string>();
    for (const n of paths) for (let up = dirname(n); up !== dirname(up); up = dirname(up)) ancestors.add(up);
    for (const up of ancestors) lines.push(keep(up));
  };
  keepWayTo(denied);
  // The engines' token files (ADR-R014), after every other rule.
  if (ctx.engineFiles) {
    const engine = [...new Set([ctx.engineFiles, realPlace(ctx.engineFiles)])];
    for (const n of engine) lines.push(`(deny file* (subpath ${JSON.stringify(n)}))`);
    keepWayTo(engine);
  }
  return lines.join("\n");
}

/** macOS Seatbelt backend (P-SANDBOX.4, ADR-0168): wrap the spawn in `sandbox-exec -p <profile>`. Real
 *  OS-level containment (the App Sandbox / TrustedBSD MAC layer), so `isolates` is true and a network-off
 *  profile genuinely cuts the network on macOS. `available()` = `sandbox-exec` on PATH (present on every
 *  supported macOS) AND functionally able to apply a profile (a sandboxed parent cannot nest Seatbelt,
 *  see seatbeltDefaultProbe). Pure: `which`/`probe` injectable, profile is a pure function of caps/ctx. */
export class SeatbeltBackend implements SandboxBackend {
  readonly name = "seatbelt" as const;
  readonly isolates = true;
  constructor(private readonly which: WhichFn = defaultWhich, private readonly probe: ProbeFn = seatbeltDefaultProbe) {}
  /** Presence AND capability - a sandbox-exec that cannot apply a profile is not a backend. */
  available(): boolean {
    return this.which("sandbox-exec") && this.probe("sandbox-exec");
  }
  wrap(argv: string[], caps: ProfileCaps, ctx: SandboxCtx): SandboxPlan {
    // As in the bwrap plan; without a folder of its own the one named is denied.
    const env: Record<string, string> = { OMP_DAEMON_DIR: ctx.daemonDir ? realPlace(ctx.daemonDir) : join(ctx.home ?? homedir(), ".omp", "run", "daemon"), OMP_DAEMON_TCP: " " };
    if (caps.canNetwork && ctx.proxy) {
      Object.assign(env, proxyChildEnv(ctx.proxy.httpProxyUrl));
    }
    // `sandbox-exec -p <profile> <cmd> <args...>` — the wrapped argv is preserved verbatim as the tail.
    return { cmd: "sandbox-exec", args: ["-p", seatbeltProfile(caps, ctx), ...argv], env };
  }
}

/** PURE: the flag list for the first-party `lucid-appcontainer` helper (P-SANDBOX.6, ADR-0172). Windows
 *  has NO argv-wrapper for AppContainer (unlike bwrap / sandbox-exec) - it requires a native
 *  `CreateProcess` with `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`, which does not fit the seam's
 *  `wrap → {cmd,args,env}` contract. So we introduce a THIN first-party native helper that DOES fit the
 *  contract (`lucid-appcontainer <flags> -- <argv>`): it spawns the child inside a low-capability
 *  AppContainer + a per-child WFP egress rule. This function is the flags half - the SAME three network
 *  states as bwrap / Seatbelt - and is unit-tested here; the native helper that consumes them is the
 *  P-SANDBOX.7 follow-up (ADR-0172 phasing). Until it ships, `available()` is false ⇒ disclosed passthrough. */
export function appContainerArgs(caps: ProfileCaps, ctx: SandboxCtx): string[] {
  const args = ["--workspace", ctx.workspace]; // bound read-write inside the container (fs stays omp --isolate's job)
  if (ctx.startFolder) args.push("--start-folder", ctx.startFolder, "--grant-rx", ctx.startFolder);
  if (ctx.home) args.push("--home", ctx.home);
  for (const d of ctx.grantRx ?? []) args.push("--grant-rx", d);
  for (const d of ctx.grantRw ?? []) args.push("--grant-rw", d);
  if (ctx.tmpDir) args.push("--grant-rw", ctx.tmpDir);
  if (!caps.canNetwork) {
    args.push("--deny-network"); // total deny (WFP blocks all outbound for the container SID)
  } else if (ctx.proxy) {
    // Mediated: only loopback (the proxy) is permitted out; everything else is WFP-denied, so a raw-IP
    // socket ignoring HTTP_PROXY is blocked (the same loopback-confinement Seatbelt achieves on macOS).
    args.push("--loopback-only");
  } else {
    args.push("--deny-network"); // fail-closed: no mediator ⇒ no network (invariant #3)
  }
  return args;
}

/** Where a program named by bare name lives: an absolute path from PATH's absolute entries, or null. Injectable. */
export type LocateFn = (bin: string) => string | null;
const defaultLocate: LocateFn = (bin) => programPath(bin);

/** Windows AppContainer backend (P-SANDBOX.6, ADR-0172) via the first-party `lucid-appcontainer` helper.
 *  Real OS-level containment (AppContainer SID + workspace/tool-dir ACL grants + capability-less network).
 *  `isolates` is true; `helper` is either the bare name (the dev loop after `make build-appcontainer`) or the
 *  ABSOLUTE packaged path (`<repo>/bin/lucid-appcontainer.exe`, shipped by P-SANDBOX.7 inside the `repo`
 *  extraResources; the caller resolves it via repo_root, ADR-0356). P-SEC.SPAWNPATH1 (ADR-0833): a bare name is
 *  resolved ONCE, here, to an absolute path from PATH's absolute entries (appContainerHelperPath), and that path
 *  is what the probe runs and the plan spawns; the project is the spawn's working folder, so a bare name there
 *  would run a planted `lucid-appcontainer.exe` uncontained in place of the sandbox. Unresolved = unavailable.
 *  `available()` = presence AND a functional probe (the smallest real container), same
 *  presence-is-not-capability doctrine as bwrap/Seatbelt. Pure: `which`/`probe`/`locate` injectable. */
export class AppContainerBackend implements SandboxBackend {
  readonly name = "appcontainer" as const;
  readonly isolates = true;
  /** The helper by absolute path, or null when it is not installed. */
  readonly exe: string | null;
  constructor(
    private readonly which: WhichFn = defaultWhich,
    helper = "lucid-appcontainer",
    private readonly probe: ProbeFn = appContainerDefaultProbe,
    locate: LocateFn = defaultLocate,
  ) {
    this.exe = appContainerHelperPath(helper, locate);
  }
  available(): boolean {
    return this.exe !== null && this.which(this.exe) && this.probe(this.exe);
  }
  wrap(argv: string[], caps: ProfileCaps, ctx: SandboxCtx): SandboxPlan {
    // Fail closed: never a plan that names the helper by a bare or relative name.
    if (this.exe === null) throw new Error("the lucid-appcontainer helper is not installed (it is never run from the working folder)");
    const env: Record<string, string> = {};
    if (caps.canNetwork && ctx.proxy) {
      Object.assign(env, proxyChildEnv(ctx.proxy.httpProxyUrl));
    }
    if (ctx.tmpDir) env.TEMP = env.TMP = ctx.tmpDir;
    if (ctx.env) Object.assign(env, ctx.env); // P-SANDBOX.20 (ADR-0825)
    // `lucid-appcontainer <flags> -- <cmd> <args...>` — the wrapped argv is preserved verbatim after `--`.
    return { cmd: this.exe, args: [...appContainerArgs(caps, ctx), "--", ...argv], env };
  }
}

/** P-SEC.SPAWNPATH1 (ADR-0833): the helper as a path that does not depend on the working folder. A fully qualified
 *  path is kept; a bare name is located on PATH's absolute entries; anything else (a relative path with a folder,
 *  a drive-less `\bin\x.exe`) and a locate answer that is not fully qualified are null (unavailable). */
export function appContainerHelperPath(helper: string, locate: LocateFn = defaultLocate): string | null {
  if (isFullyQualified(helper, "win32")) return helper;
  if (/[\\/:]/.test(helper)) return null;
  const found = locate(helper);
  return found && isFullyQualified(found, "win32") ? found : null;
}

/** The disclosed passthrough: identical spawn, zero containment. Callers MUST surface
 *  `sandboxDisclosure()` when this backend runs (the "loud signal" of ADR-0157). */
export class NoopBackend implements SandboxBackend {
  readonly name = "noop" as const;
  readonly isolates = false;
  available(): boolean {
    return true;
  }
  wrap(argv: string[]): SandboxPlan {
    return { cmd: argv[0]!, args: argv.slice(1), env: {} };
  }
}

/** The loud "you are not runtime-isolated" line — one set of bytes shared by every caller so the
 *  audit trail is greppable (mirrors the ext_parity discipline for the gate's block line). */
export function sandboxDisclosure(platform: NodeJS.Platform = process.platform): string {
  return (
    `[sandbox] exec is NOT runtime-isolated on this platform (${platform}) - no sandbox backend available. ` +
    `The argv gate + in-process scanner gate still apply (ADR-0157 P-SANDBOX.1; Linux bwrap + macOS Seatbelt lead; Windows needs a WORKING container runtime - the MXC executor (ADR-0441) or the lucid-appcontainer helper - and neither is staged here, or both failed their containment probe).`
  );
}

/** P-SANDBOX.WIN1: why Windows exec fell back to the disclosed passthrough, as a stable kind (the panel's
 *  headline keys off it) and the concrete detail (what was measured). Only what was actually observed;
 *  an empty list means the cause is unknown and the generic disclosure stands. */
export type SandboxFallbackKind =
  | "user-off"
  | "mxc-prep-pending"
  | "mxc-loopback"
  | "runtime-probe"
  | "mxc-round-trip"
  | "mxc-refused"
  | "mxc-no-probe"
  | "helper-loopback"
  | "helper-probe"
  | "mxc-not-staged"
  | "helper-missing";
export interface SandboxFallback { kind: SandboxFallbackKind; detail: string }

/** The headline order: the first entry is the ONE actionable cause. A staged runtime that only needs a
 *  host step outranks a runtime that is absent, and a present-but-failing one outranks absence. */
const FALLBACK_RANK: readonly SandboxFallbackKind[] = ["user-off", "mxc-prep-pending", "mxc-loopback", "runtime-probe", "mxc-round-trip", "mxc-refused", "mxc-no-probe", "helper-loopback", "helper-probe", "mxc-not-staged", "helper-missing"];

/** PURE: the fallbacks in headline order (stable for equal kinds). */
export function rankSandboxFallbacks(list: readonly SandboxFallback[]): SandboxFallback[] {
  return [...list].sort((a, b) => FALLBACK_RANK.indexOf(a.kind) - FALLBACK_RANK.indexOf(b.kind));
}

export type BackendResolution =
  | {
      ok: true;
      backend: SandboxBackend;
      /** true ⇒ passthrough in use; the caller MUST emit `sandboxDisclosure()`. */
      disclosed: boolean;
      /** P-SANDBOX.WIN1: on a disclosed Windows passthrough, why each container runtime was not used,
       *  headline first. Absent when isolated or off Windows. */
      fallback?: SandboxFallback[];
    }
  | { ok: false; reason: string };

export interface ResolveBackendOpts {
  platform?: NodeJS.Platform;
  /** Enterprise-managed `security.exec.requireIsolation` (ADR-0068, tighten-only). When true, an
   *  unavailable isolating backend is a REFUSAL, never a disclosed passthrough. */
  requireIsolation?: boolean;
  which?: WhichFn;
  probe?: ProbeFn;
  /** P-SANDBOX.7: absolute path to the packaged `lucid-appcontainer.exe` when the caller has one
   *  (desktop resolves `<repo>/bin/lucid-appcontainer.exe` via repo_root and passes it ONLY when it
   *  exists on disk). Absent ⇒ `lucid-appcontainer` located on PATH's absolute entries (the dev loop),
   *  resolved once to the absolute path the probe and the plan both use; not found ⇒ unavailable. */
  appContainerHelper?: string;
  /** P-SEC.SPAWNPATH1 (ADR-0833): how a bare helper name is located (tests); default programPath. */
  locate?: LocateFn;
  /** P-MXC.1 (ADR-0441): the verified MXC executor on this host, when the caller has one (desktop resolves
   *  the staged `wxc-exec.exe`, checks its hash against the pin and reads its tier with `--probe`; it
   *  passes this ONLY when all three held and the network precondition for the profile is met). Tried
   *  BEFORE the first-party helper; its round-trip probe decides, like every other backend's. */
  mxc?: MxcHost;
  /** P-SANDBOX.WIN1: why the caller did NOT pass `mxc` (not staged, refused, no --probe answer, host prep
   *  pending, loopback missing, user off). Carried into the disclosed resolution's `fallback`. */
  mxcFallback?: SandboxFallback;
  /** P-SANDBOX.WIN1: why the caller did NOT pass the bundled helper (its loopback exemption is missing).
   *  Absent ⇒ the helper's reason is derived here from `which` + the probe. */
  helperFallback?: SandboxFallback;
}

/** PURE: why each Windows runtime was passed over, headline first. Called only once both were tried. */
function windowsFallbacks(opts: ResolveBackendOpts, helperPresent: string | null): SandboxFallback[] {
  const out: SandboxFallback[] = [];
  if (opts.mxc) {
    const detail = opts.mxc.probeDetail?.(opts.mxc.exe);
    out.push({ kind: "mxc-round-trip", detail: `MXC round trip failed: ${detail || "the smallest container did not echo its marker back"}` });
  } else if (opts.mxcFallback) out.push(opts.mxcFallback);
  if (opts.helperFallback) out.push(opts.helperFallback);
  else {
    out.push(helperPresent
      ? { kind: "helper-probe", detail: `lucid-appcontainer helper failed its containment probe (${helperPresent})` }
      : { kind: "helper-missing", detail: "lucid-appcontainer helper not built (`make build-appcontainer`)" });
  }
  return rankSandboxFallbacks(out);
}

/** Pick the backend for this platform. PURE given its inputs (platform/which/probe injectable). */
export function resolveBackend(opts: ResolveBackendOpts = {}): BackendResolution {
  const platform = opts.platform ?? process.platform;
  const which = opts.which ?? defaultWhich;
  const probe = opts.probe ?? defaultProbe;
  if (platform === "win32" && opts.mxc) {
    const mxc = new MxcBackend(opts.mxc);
    if (mxc.available()) return { ok: true, backend: mxc, disclosed: false };
  }
  if (platform === "linux") {
    const bwrap = new BwrapBackend(which, probe);
    if (bwrap.available()) return { ok: true, backend: bwrap, disclosed: false };
  }
  if (platform === "darwin") {
    // P-SANDBOX.4 (ADR-0168): macOS gets real containment via Seatbelt (sandbox-exec ships with macOS).
    // Presence AND capability: a sandboxed parent (CI runner, MDM wrapper, a dev build launched from
    // another agent's gated shell) cannot nest a profile - sandbox_apply fails and the wrapped child
    // dies at spawn, which is the bwrap-on-Ubuntu-24.04 silent-kill bug on macOS (see seatbeltDefaultProbe).
    const seatbelt = new SeatbeltBackend(which, opts.probe ?? seatbeltDefaultProbe);
    if (seatbelt.available()) return { ok: true, backend: seatbelt, disclosed: false };
  }
  // P-SEC.SPAWNPATH1 (ADR-0833): the helper by absolute path, resolved once; present = resolved AND on disk.
  let helperPresent: string | null = null;
  if (platform === "win32") {
    // P-SANDBOX.6/.7 (ADR-0172/0173): Windows gets containment via the first-party `lucid-appcontainer`
    // helper: the packaged absolute path when the caller resolved one, else PATH's absolute entries (dev
    // loop). The functional probe keeps a present-but-incapable helper from being committed to (bwrap doctrine).
    const ac = new AppContainerBackend(which, opts.appContainerHelper ?? "lucid-appcontainer", opts.probe ?? appContainerDefaultProbe, opts.locate ?? defaultLocate);
    if (ac.available()) return { ok: true, backend: ac, disclosed: false };
    helperPresent = ac.exe !== null && which(ac.exe) ? ac.exe : null;
  }
  const fallback = platform === "win32" ? windowsFallbacks(opts, helperPresent) : undefined;
  // P-SANDBOX.WIN1: a staged MXC that is held back (prep pending, loopback, round trip, refused) is the
  // actionable cause under managed policy too; otherwise the helper sentences below stand unchanged.
  const headline = fallback?.[0];
  const mxcCause = headline?.kind.startsWith("mxc-") ? headline : undefined;
  if (opts.requireIsolation && mxcCause && mxcCause.kind !== "mxc-not-staged") {
    return { ok: false, reason: `managed policy requires runtime isolation, but ${mxcCause.detail}` };
  }
  if (opts.requireIsolation) {
    return {
      ok: false,
      reason:
        platform === "linux"
          ? which("bwrap")
            ? "managed policy requires runtime isolation, but bwrap cannot create a user namespace on this host - Ubuntu/Debian 24.04+ block unprivileged user namespaces via AppArmor (allow with `sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`, or ship an AppArmor profile for bwrap)"
            : "managed policy requires runtime isolation, but bwrap is not installed (install bubblewrap)"
          : platform === "darwin"
            ? which("sandbox-exec")
              ? "managed policy requires runtime isolation, but sandbox-exec cannot apply a Seatbelt profile in this environment - this process is itself running under a sandbox (nested profiles are not permitted); launch LUCID from Finder or an unsandboxed shell"
              : "managed policy requires runtime isolation, but sandbox-exec is not available (macOS Seatbelt)"
            : platform === "win32"
              ? helperPresent
                ? "managed policy requires runtime isolation, but the lucid-appcontainer helper failed its containment probe on this host - the smallest real AppContainer could not be established (profile creation or the workspace ACL grant refused); exec would be fail-closed blocked by the helper anyway"
                : "managed policy requires runtime isolation, but the lucid-appcontainer helper is not installed (Windows AppContainer; `<repo>/bin/lucid-appcontainer.exe`, built by `make build-appcontainer`)"
              : `managed policy requires runtime isolation, but no sandbox backend exists for ${platform} yet`,
    };
  }
  return { ok: true, backend: new NoopBackend(), disclosed: true, ...(fallback ? { fallback } : {}) };
}

export type SandboxDecision =
  | { action: "spawn"; plan: SandboxPlan; isolated: boolean; disclosed: boolean }
  | { action: "refuse"; reason: string };

/** Whether one of the two paths is, holds or lies in the other, as Windows compares them: one separator, no case, no
 *  trailing separator. */
function windowsOverlap(a: string, b: string): boolean {
  const [x, y] = [a, b].map((p) => win32Path.normalize(p).replace(/\\+$/, "").toLowerCase()) as [string, string];
  return x === y || x.startsWith(`${y}\\`) || y.startsWith(`${x}\\`);
}

/** The engine folder part of wrapForProfile (ADR-R014), for an isolating backend: the context to wrap with, or why the
 *  start is refused. A Windows container is given folders one by one, the folder of `program` among them, so none it
 *  is given may be, hold or lie in the folder; the native real path tells a short 8.3 name or a substituted drive as
 *  the folder it is. bwrap and Seatbelt lay a cover over it, which a workspace or start folder inside it would not
 *  have. */
function coverEngineFiles(backend: SandboxBackend["name"], ctx: SandboxCtx, program: string | undefined): { ctx: SandboxCtx } | { reason: string } {
  const home = ctx.home ?? homedir();
  const folder = engineFilesDir(home);
  const windows = backend === "appcontainer" || backend === "mxc";
  const place = windows ? (p: string) => placeBy(realpathSync.native, p) : realPlace;
  const real = place(folder);
  const refused = windows
    ? [ctx.workspace, ...(ctx.grantRw ?? []), ...(ctx.grantRx ?? []), ctx.tmpDir, ctx.startFolder, program && dirname(program)]
        .find((p) => p && (windowsOverlap(p, folder) || windowsOverlap(place(p), real)))
    : [ctx.workspace, ctx.startFolder].find((p) => p && pathCovered(place(p), [real]));
  if (refused !== undefined) return { reason: `${refused} ${windows ? "is, holds or lies" : "lies"} in LUCID's engine folder (${folder}), which the sandbox is never given; choose another folder` };
  if (windows) return { ctx };
  try {
    const engineFiles = makeEngineFilesDir(home);
    return { ctx: engineFiles === null ? ctx : { ...ctx, engineFiles } };
  } catch (e) {
    return { reason: `${e instanceof Error ? e.message : String(e)}; without that folder LUCID's engine files cannot be kept out of the sandbox` };
  }
}

/**
 * The single decision point callers use at a spawn site. Owns every fail-closed rule so no caller
 * can accidentally treat "cannot isolate" as "run anyway" (invariant #3).
 */
export function wrapForProfile(o: {
  argv: string[];
  caps: ProfileCaps;
  ctx: SandboxCtx;
  resolution: BackendResolution;
}): SandboxDecision {
  if (!o.resolution.ok) return { action: "refuse", reason: o.resolution.reason };
  if (!o.caps.canExec) {
    return { action: "refuse", reason: "profile forbids exec (canExec=false) - refusing to spawn an exec-capable agent process" };
  }
  const { backend, disclosed } = o.resolution;
  if (!o.caps.canNetwork && !backend.isolates) {
    return {
      action: "refuse",
      reason:
        "profile requires network isolation (canNetwork=false) but no isolating backend is available - " +
        "refusing rather than running networked (fail-closed)",
    };
  }
  if (backend.name === "bwrap" || backend.name === "seatbelt") {
    const elsewhere = ompDaemonElsewhere(backend.name, o.ctx.home ?? homedir());
    if (elsewhere !== null) {
      return { action: "refuse", reason: `OMP_DAEMON_DIR sets omp's daemon folder to ${elsewhere}, in the environment or in one of omp's env files. A contained session can be kept from that daemon only in its usual place: remove the setting to start - refusing to start` };
    }
    const linked = ompDaemonFolders(backend.name, o.ctx.home ?? homedir()).find((d) => !inItsPlace(d));
    if (linked) return { action: "refuse", reason: `omp's daemon folder ${linked} is a link to another folder (${realPlace(linked)}), which cannot be hidden in its place: remove the link to start - refusing to start` };
  }
  const covered = backend.isolates ? coverEngineFiles(backend.name, o.ctx, o.argv[0]) : { ctx: o.ctx };
  if ("reason" in covered) return { action: "refuse", reason: covered.reason };
  return { action: "spawn", plan: backend.wrap(o.argv, o.caps, covered.ctx), isolated: backend.isolates, disclosed };
}
