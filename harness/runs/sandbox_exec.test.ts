// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_exec.test.ts — P-SANDBOX.1 (ADR-0157).
//
// Over-tests the fail-closed rules of the runtime-sandbox seam (invariant #3): backend resolution
// per platform, cap→flag mapping (canNetwork:false ⇒ --unshare-net total deny), refuse-exec for
// canExec:false profiles, the managed require-isolation knob, and the "never silently networked"
// rule for network-off profiles on a passthrough backend. Hermetic: `which` is injected everywhere.

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  appContainerArgs,
  AppContainerBackend,
  appContainerHelperPath,
  appContainerProbeArgv,
  appContainerProbePassed,
  appContainerRuntimeGrants,
  APPCONTAINER_PROBE_MARKER,
  carriedAgentEnv,
  discoverGitRoot,
  hostGitPath,
  installFolders,
  laneContainmentRefusal,
  lanePosture,
  WINDOWS_COMMAND_LINE_MAX,
  windowsCommandLineLength,
  windowsCommandLineVerdict,
  parseOmpShellPath,
  prependPathOverlay,
  proxyChildEnv,
  shellInstallRoot,
  runtimeProbeVerdict,
  BwrapBackend,
  bwrapExecRoot,
  bwrapHostBinds,
  pathCovered,
  listingExemptsMoniker,
  NoopBackend,
  resolveBackend,
  sandboxDisclosure,
  SeatbeltBackend,
  seatbeltProfile,
  wrapForProfile,
  type BackendResolution,
} from "./sandbox_exec.ts";
import { caps, chooseProfile } from "./profiles.ts";
import { managedRequireIsolation, parseRegistryPolicy } from "../../desktop/managed_config.ts";

const hasBwrap = () => true;
const noBwrap = () => false;
// Functional probes. bwrap being ON PATH and bwrap WORKING are different facts (Ubuntu 24.04+ blocks
// unprivileged user namespaces), so every linux resolveBackend call injects both — otherwise the
// default probe shells out to the host's real bwrap and these stop being hermetic.
const bwrapWorks = () => true;
const bwrapBlocked = () => false;
const has = (bin: string) => (b: string) => b === bin; // only `bin` is on PATH
const none = () => false;
// Seatbelt functional probes: sandbox-exec being ON PATH and sandbox-exec WORKING are different facts
// (a sandboxed parent cannot nest a profile), so every darwin resolveBackend call injects both -
// otherwise the default probe shells out to the host's real sandbox-exec and these stop being hermetic.
const seatbeltWorks = () => true;
const seatbeltBlocked = () => false;
// AppContainer functional probes: the helper being present and the helper being ABLE to contain are
// different facts (profile creation or the workspace ACL grant can be refused on a host), so every
// win32 resolveBackend call injects both - otherwise the default probe shells out to the host's real
// helper and these stop being hermetic.
const acWorks = () => true;
const acBroken = () => false;
// P-SEC.SPAWNPATH1 (ADR-0833): a bare helper name is located on PATH's absolute entries (injected here, so the
// host's PATH never decides), and that absolute path is what the probe runs and the plan spawns.
const AC_EXE = "C:\\tools\\lucid-appcontainer.exe";
const acOnPath = (b: string) => (b === "lucid-appcontainer" ? AC_EXE : null);
const acNowhere = () => null;
const ARGV = ["/opt/omp", "acp", "-e", "/repo/gate.ts"];
const CTX = { workspace: "/work/ws", home: "/home/u" };
const PROXY = { host: "127.0.0.1", httpPort: 8888, httpProxyUrl: "http://127.0.0.1:8888" };

// ── backend resolution ────────────────────────────────────────────────────────

test("linux with bwrap on PATH resolves the ISOLATING backend (no disclosure)", () => {
  const r = resolveBackend({ platform: "linux", which: hasBwrap, probe: bwrapWorks });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("bwrap");
    expect(r.backend.isolates).toBe(true);
    expect(r.disclosed).toBe(false);
  }
});

test("linux WITHOUT bwrap falls back to the disclosed passthrough (personal default)", () => {
  const r = resolveBackend({ platform: "linux", which: noBwrap, probe: bwrapBlocked });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("noop");
    expect(r.disclosed).toBe(true);
  }
});

// ── regression: bwrap present but NON-FUNCTIONAL (Ubuntu/Debian 24.04+) ──────────────────────────
// Shipped bug: `available()` probed PATH only. On 24.04 bwrap exists but AppArmor blocks unprivileged
// user namespaces, so it was chosen as the backend and then died with "setting up uid map: Permission
// denied" at every spawn — taking `omp acp` with it. No ACP session ⇒ empty configOptions ⇒ the picker
// showed only its hardcoded Anthropic fallback, so a correctly-OAuth'd OpenAI/xAI vanished silently.
test("linux with bwrap on PATH but BLOCKED userns does NOT resolve bwrap - it discloses instead", () => {
  const r = resolveBackend({ platform: "linux", which: hasBwrap, probe: bwrapBlocked });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("noop"); // never "bwrap" — a backend that cannot spawn is not a backend
    expect(r.backend.isolates).toBe(false);
    expect(r.disclosed).toBe(true); // degraded, but DISCLOSED and the agent still runs
  }
});

test("BwrapBackend.available() requires presence AND capability", () => {
  expect(new BwrapBackend(hasBwrap, bwrapWorks).available()).toBe(true);
  expect(new BwrapBackend(hasBwrap, bwrapBlocked).available()).toBe(false); // the shipped bug
  expect(new BwrapBackend(noBwrap, bwrapWorks).available()).toBe(false);
});

test("managed require-isolation on a BLOCKED-userns host refuses with the actionable apparmor reason", () => {
  const r = resolveBackend({ platform: "linux", requireIsolation: true, which: hasBwrap, probe: bwrapBlocked });
  expect(r.ok).toBe(false); // gov/managed still fails CLOSED — degrading to passthrough is not an option
  if (!r.ok) {
    expect(r.reason).toMatch(/user namespace/);
    expect(r.reason).toMatch(/apparmor_restrict_unprivileged_userns/); // tells the admin what to actually do
    expect(r.reason).not.toMatch(/not installed/); // the old, misleading message
  }
});

test("darwin with sandbox-exec resolves the Seatbelt ISOLATING backend (P-SANDBOX.4)", () => {
  const r = resolveBackend({ platform: "darwin", which: has("sandbox-exec"), probe: seatbeltWorks });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("seatbelt");
    expect(r.backend.isolates).toBe(true);
    expect(r.disclosed).toBe(false);
  }
});

test("win32 WITH the lucid-appcontainer helper resolves the ISOLATING AppContainer backend (P-SANDBOX.6)", () => {
  const r = resolveBackend({ platform: "win32", which: has(AC_EXE), probe: acWorks, locate: acOnPath });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("appcontainer");
    expect(r.backend.isolates).toBe(true);
    expect(r.disclosed).toBe(false);
    expect(r.backend.wrap(ARGV, caps("container-local"), CTX).cmd).toBe(AC_EXE); // never the bare name
  }
});

test("win32 WITHOUT the helper still discloses (helper ships in P-SANDBOX.7); darwin without sandbox-exec too", () => {
  const win = resolveBackend({ platform: "win32", which: has("bwrap"), locate: acOnPath }); // bwrap "present" but not the win helper
  expect(win.ok && win.backend.name === "noop" && win.disclosed).toBe(true);
  const macNoSb = resolveBackend({ platform: "darwin", which: none });
  expect(macNoSb.ok && macNoSb.backend.name === "noop" && macNoSb.disclosed).toBe(true);
});

test("managed require-isolation with NO isolating backend REFUSES (fail-closed, never a passthrough)", () => {
  const linux = resolveBackend({ platform: "linux", requireIsolation: true, which: noBwrap, probe: bwrapBlocked });
  expect(linux.ok).toBe(false);
  if (!linux.ok) expect(linux.reason).toMatch(/bubblewrap/);
  const mac = resolveBackend({ platform: "darwin", requireIsolation: true, which: none });
  expect(mac.ok).toBe(false);
  if (!mac.ok) expect(mac.reason).toMatch(/Seatbelt/);
  const win = resolveBackend({ platform: "win32", requireIsolation: true, which: none, locate: acOnPath }); // helper absent
  expect(win.ok).toBe(false);
  if (!win.ok) expect(win.reason).toMatch(/lucid-appcontainer/);
});

test("managed require-isolation is SATISFIED by an available sandbox-exec on macOS + lucid-appcontainer on Windows", () => {
  const mac = resolveBackend({ platform: "darwin", requireIsolation: true, which: has("sandbox-exec"), probe: seatbeltWorks });
  expect(mac.ok).toBe(true);
  if (mac.ok) expect(mac.backend.name).toBe("seatbelt");
  const win = resolveBackend({ platform: "win32", requireIsolation: true, which: has(AC_EXE), probe: acWorks, locate: acOnPath });
  expect(win.ok).toBe(true);
  if (win.ok) expect(win.backend.name).toBe("appcontainer");
});

test("managed require-isolation is SATISFIED by an available bwrap", () => {
  const r = resolveBackend({ platform: "linux", requireIsolation: true, which: hasBwrap, probe: bwrapWorks });
  expect(r.ok).toBe(true);
  if (r.ok) expect(r.backend.name).toBe("bwrap");
});

// ── regression: sandbox-exec present but NON-FUNCTIONAL (sandboxed parent, P-SANDBOX.4) ──────────
// The bwrap-on-Ubuntu-24.04 silent-kill bug on macOS: sandbox-exec ships on EVERY macOS so presence
// always passes, but a LUCID itself running under a sandbox (CI runner, MDM wrapper, a dev build
// launched from another agent's gated shell) cannot NEST a Seatbelt profile - the wrapped child dies
// at spawn with "sandbox_apply: Operation not permitted", `omp acp` never comes up, and the model
// picker sits empty on a correctly-authed box.
test("darwin with sandbox-exec on PATH but BLOCKED sandbox_apply does NOT resolve seatbelt - it discloses instead", () => {
  const r = resolveBackend({ platform: "darwin", which: has("sandbox-exec"), probe: seatbeltBlocked });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("noop"); // never "seatbelt" - a backend that cannot spawn is not a backend
    expect(r.backend.isolates).toBe(false);
    expect(r.disclosed).toBe(true); // degraded, but DISCLOSED and the agent still runs
  }
});

test("SeatbeltBackend.available() requires presence AND capability", () => {
  expect(new SeatbeltBackend(has("sandbox-exec"), seatbeltWorks).available()).toBe(true);
  expect(new SeatbeltBackend(has("sandbox-exec"), seatbeltBlocked).available()).toBe(false); // the silent-kill bug
  expect(new SeatbeltBackend(none, seatbeltWorks).available()).toBe(false);
});

test("managed require-isolation on a nested-sandbox mac refuses with the actionable nested-sandbox reason", () => {
  const r = resolveBackend({ platform: "darwin", requireIsolation: true, which: has("sandbox-exec"), probe: seatbeltBlocked });
  expect(r.ok).toBe(false); // gov/managed still fails CLOSED - degrading to passthrough is not an option
  if (!r.ok) {
    expect(r.reason).toMatch(/nested profiles are not permitted/);
    expect(r.reason).toMatch(/unsandboxed shell/); // tells the operator what to actually do
    expect(r.reason).not.toMatch(/not available/); // the old, misleading message
  }
});

// ── cap → flag mapping ────────────────────────────────────────────────────────

test("canNetwork:false maps to --unshare-net (total network deny, DNS included)", () => {
  const plan = new BwrapBackend(hasBwrap).wrap(ARGV, caps("container-local"), CTX);
  expect(plan.cmd).toBe("bwrap");
  expect(plan.args).toContain("--unshare-net");
});

test("canNetwork:true WITHOUT a proxy falls back to --unshare-net (P-SANDBOX.2: no mediator ⇒ no net, fail-closed)", () => {
  const plan = new BwrapBackend(hasBwrap).wrap(ARGV, caps("trusted-local"), CTX);
  expect(plan.args).toContain("--unshare-net");
});

test("canNetwork:true WITH a proxy is MEDIATED — no --unshare-net, HTTP(S)_PROXY set, resolv.conf steered (P-SANDBOX.2)", () => {
  const proxy = { host: "127.0.0.1", httpPort: 8888, httpProxyUrl: "http://127.0.0.1:8888", resolvConfPath: "/tmp/lucid-egress-x/resolv.conf" };
  const plan = new BwrapBackend(hasBwrap).wrap(ARGV, caps("trusted-local"), { ...CTX, proxy });
  expect(plan.args).not.toContain("--unshare-net");
  expect(plan.args.join(" ")).toContain("--ro-bind /tmp/lucid-egress-x/resolv.conf /etc/resolv.conf");
  expect(plan.env.HTTPS_PROXY).toBe("http://127.0.0.1:8888");
  expect(plan.env.HTTP_PROXY).toBe("http://127.0.0.1:8888");
  expect(plan.env.NO_PROXY).toContain("127.0.0.1");
});

test("canNetwork:true WITH a proxy but no privileged :53 mediates HTTP only — no resolv.conf bind (P-SANDBOX.2)", () => {
  const proxy = { host: "127.0.0.1", httpPort: 8888, httpProxyUrl: "http://127.0.0.1:8888" }; // resolvConfPath omitted
  const plan = new BwrapBackend(hasBwrap).wrap(ARGV, caps("trusted-local"), { ...CTX, proxy });
  expect(plan.args).not.toContain("--unshare-net");
  expect(plan.args.join(" ")).not.toContain("/etc/resolv.conf");
  expect(plan.env.HTTPS_PROXY).toBe("http://127.0.0.1:8888");
});

// ── macOS Seatbelt (P-SANDBOX.4) ──────────────────────────────────────────────

test("seatbelt canNetwork:false denies ALL network + cuts DNS (mDNSResponder mach-lookup)", () => {
  const plan = new SeatbeltBackend(has("sandbox-exec")).wrap(ARGV, caps("container-local"), CTX);
  expect(plan.cmd).toBe("sandbox-exec");
  const profile = plan.args[1]!; // -p <profile> <cmd...>
  expect(profile).toContain("(deny network*)");
  expect(profile).toContain("mDNSResponder");
  expect(plan.env.HTTPS_PROXY).toBeUndefined(); // no network ⇒ no proxy env
});

test("seatbelt canNetwork:true WITHOUT a proxy fails closed to total network+DNS deny (no mediator ⇒ no net)", () => {
  const profile = seatbeltProfile(caps("trusted-local"), CTX); // no proxy in CTX
  expect(profile).toContain("(deny network*)");
  expect(profile).toContain("mDNSResponder");
  expect(profile).not.toContain("localhost:*");
});

test("seatbelt canNetwork:true WITH a proxy confines egress to LOOPBACK only + sets HTTP(S)_PROXY (raw-IP sockets denied)", () => {
  const plan = new SeatbeltBackend(has("sandbox-exec")).wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY });
  const profile = plan.args[1]!;
  expect(profile).toContain("(deny network-outbound)");
  expect(profile).toContain('(allow network-outbound (remote ip "localhost:*"))');
  expect(profile).not.toContain("(deny network*)"); // DNS/loopback stay reachable for the mediated case
  expect(plan.env.HTTPS_PROXY).toBe("http://127.0.0.1:8888");
  expect(plan.env.NO_PROXY).toContain("127.0.0.1");
});

test("seatbelt preserves the wrapped argv verbatim as the tail (sandbox-exec -p <profile> <argv...>)", () => {
  const plan = new SeatbeltBackend(has("sandbox-exec")).wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY });
  expect(plan.args[0]).toBe("-p");
  expect(plan.args.slice(2)).toEqual(ARGV);
});

test("seatbelt through wrapForProfile: a network-off downgrade profile yields a network-denied, isolated plan", () => {
  const downgrade = chooseProfile({ requested: "trusted-local", trustLabel: "suspicious" }); // → container-local
  const res: BackendResolution = { ok: true, backend: new SeatbeltBackend(has("sandbox-exec")), disclosed: false };
  const d = wrapForProfile({ argv: ARGV, caps: caps(downgrade.profile), ctx: CTX, resolution: res });
  expect(d.action).toBe("spawn");
  if (d.action === "spawn") {
    expect(d.isolated).toBe(true);
    expect(d.plan.args[1]!).toContain("(deny network*)");
  }
});

// ── Windows AppContainer (P-SANDBOX.6) ────────────────────────────────────────

const AC = new AppContainerBackend(has(AC_EXE), "lucid-appcontainer", acWorks, acOnPath);

test("appContainerArgs canNetwork:false → --deny-network (total deny), binds the workspace", () => {
  const a = appContainerArgs(caps("container-local"), CTX);
  expect(a).toContain("--deny-network");
  expect(a).not.toContain("--loopback-only");
  expect(a.join(" ")).toContain("--workspace /work/ws");
});

test("appContainerArgs canNetwork:true WITHOUT a proxy fails closed to --deny-network (no mediator ⇒ no net)", () => {
  const a = appContainerArgs(caps("trusted-local"), CTX); // no proxy
  expect(a).toContain("--deny-network");
  expect(a).not.toContain("--loopback-only");
});

test("appContainer canNetwork:true WITH a proxy → --loopback-only + HTTP(S)_PROXY (raw-IP sockets WFP-denied)", () => {
  const plan = AC.wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY });
  expect(plan.cmd).toBe(AC_EXE);
  expect(plan.args).toContain("--loopback-only");
  expect(plan.args).not.toContain("--deny-network");
  expect(plan.env.HTTPS_PROXY).toBe("http://127.0.0.1:8888");
  expect(plan.env.NO_PROXY).toContain("127.0.0.1");
});

test("appContainer sets the ctx env (P-SANDBOX.20: PATH with the git broker first, omp's own daemon dir) on top of the inherited env", () => {
  const env = { Path: "C:\\r\\tools\\git-broker;C:\\WINDOWS\\system32", OMP_DAEMON_DIR: "C:\\Users\\me\\.omp\\run\\daemon-contained" };
  const plan = AC.wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY, env });
  expect(plan.env).toMatchObject({ ...env, HTTPS_PROXY: "http://127.0.0.1:8888" });
});

test("carriedAgentEnv (P-SANDBOX.21): the engine's namespaces and its vault credentials ride into MXC; the user's own environment does not", () => {
  const env = {
    LUCID_DEV_URL: "http://127.0.0.1:5319", LUCID_LANE_CHANNEL: "k", PI_SESSION_FILE: "s", OMP_DAEMON_DIR: "d",
    LUCID_VAULT_REDACT_NAMES: "ANTHROPIC_API_KEY,WS_TOKEN", ANTHROPIC_API_KEY: "sk", WS_TOKEN: "w",
    SCANNER_PYTHON: "C:\\r\\runtimes\\python-win32-x64\\python.exe",
    GEMINI_API_KEY: "user-set", LUCIDMAC_SUDO_PASSWORD: "x", Path: "C:\\x", EMPTY: undefined,
  };
  // SCANNER_PYTHON: without it the contained security gate finds no interpreter and blocks every tool call.
  expect(carriedAgentEnv(env)).toEqual({
    LUCID_DEV_URL: "http://127.0.0.1:5319", LUCID_LANE_CHANNEL: "k", PI_SESSION_FILE: "s", OMP_DAEMON_DIR: "d",
    LUCID_VAULT_REDACT_NAMES: "ANTHROPIC_API_KEY,WS_TOKEN", ANTHROPIC_API_KEY: "sk", WS_TOKEN: "w",
    SCANNER_PYTHON: "C:\\r\\runtimes\\python-win32-x64\\python.exe",
  });
});

// ADR-0826 amendment 3: the variables the engine sets for omp outside its own LUCID_/PI_/OMP_ namespaces, read from
// where it sets them, so a new one that would never reach an MXC container fails here instead of silently. AskSage's
// come from Settings (settings_store applyEnv / setAsksage): without ASKSAGE_BASE_URL a contained session on another
// tenant called the default endpoint. PATH is the sandbox's own (agentSandboxCtx, broker shim first); provider keys
// ride by name through LUCID_VAULT_REDACT_NAMES (above).
test("carriedAgentEnv (P-SANDBOX.21, ADR-0826 amendment 3): every variable the engine sets for omp reaches the MXC container, AskSage's included", () => {
  const ENGINE_SET_UNPREFIXED = ["ASKSAGE_BASE_URL", "ASKSAGE_DATASETS", "ASKSAGE_PERSONA", "ASKSAGE_QUERY_MODEL", "SCANNER_PYTHON"];
  const desktop = join(import.meta.dir, "..", "..", "desktop");
  const set = new Set<string>();
  for (const f of ["settings_store.ts", "acp_backend.ts", "dev.ts"]) for (const m of readFileSync(join(desktop, f), "utf8").matchAll(/process\.env\.([A-Z][A-Z0-9_]*)\s*=(?!=)|putEnv\("([A-Z][A-Z0-9_]*)"/g)) set.add((m[1] ?? m[2])!);
  for (const m of readFileSync(join(desktop, "runtime.ts"), "utf8").matchAll(/\benv\.([A-Z][A-Z0-9_]*)\s*=(?!=)/g)) set.add(m[1]!);
  set.delete("PATH");
  expect([...set].filter((k) => !/^(LUCID|PI|OMP)_/.test(k)).sort()).toEqual(ENGINE_SET_UNPREFIXED);
  const env = Object.fromEntries([...set].map((k) => [k, `set-${k}`]));
  expect(carriedAgentEnv({ ...env, Path: "C:\\x", USERPROFILE: "C:\\Users\\me" })).toEqual(env);
});

test("lanePosture (P-SANDBOX.21, ADR-0826 amendment 3): a lane follows the main session's actual posture", () => {
  const contained = { isolated: true, disclosed: false, execBlocked: null };
  const fellBack = { isolated: false, disclosed: true, execBlocked: null }; // the main session's own runtime check failed
  const blocked = { isolated: false, disclosed: false, execBlocked: "managed policy requires runtime isolation, but omp exited 1" };
  expect(lanePosture(fellBack, false)).toBe("passthrough"); // the lane runs the same disclosed passthrough
  expect(lanePosture(contained, false)).toBe("contain"); // its own failed check then refuses it by name
  expect(lanePosture(blocked, true)).toBe("contain");
  expect(lanePosture(null, false)).toBe("contain"); // no main session yet: nothing to follow outside the sandbox
  expect(lanePosture(fellBack, true)).toBe("contain"); // managed policy never lets a lane run the passthrough
});

test("windowsCommandLineLength (P-SANDBOX.21) bounds the command line from above, so a too-long contained spawn is caught before it runs", () => {
  const argv = ["C:\\mxc\\wxc-exec.exe", "--config-base64", "QUJD", "--", "omp", "say \"hi\""];
  const quoted = argv.map((a) => `"${a.replace(/(["\\])/g, "\\$1")}"`).join(" ");
  expect(windowsCommandLineLength(argv)).toBeGreaterThanOrEqual(quoted.length);
  expect(windowsCommandLineLength(["x".repeat(WINDOWS_COMMAND_LINE_MAX)])).toBeGreaterThan(WINDOWS_COMMAND_LINE_MAX);
});

test("P-SANDBOX.21 (ADR-0826 amendment 2): a lane whose agent cannot start in the container, the 32,767-character limit included, is refused with what to do, never run uncontained", () => {
  const long = ["C:\\mxc\\wxc-exec.exe", "--config", "C:\\data\\mxc-requests\\r.json", "--", "omp", "--append-system-prompt", "p".repeat(WINDOWS_COMMAND_LINE_MAX)];
  const verdict = windowsCommandLineVerdict(long);
  expect(verdict.ok).toBe(false);
  if (verdict.ok) return;
  expect(verdict.reason).toContain(`over the Windows limit of ${WINDOWS_COMMAND_LINE_MAX}`);
  expect(windowsCommandLineVerdict(long.slice(0, -1)).ok).toBe(true);
  // Without managed policy the lane is still refused (before, it ran as the disclosed passthrough with only a log
  // line), and the refusal names the runtime, the measured cause and the two ways forward.
  const byDefault = laneContainmentRefusal("lane-1", "mxc", verdict.reason, false);
  expect(byDefault).toStartWith('agent "lane-1" was not started: it could not start inside the MXC container (the contained command line would be ');
  expect(byDefault).toContain("runs an agent outside the sandbox only when the main session itself runs outside it");
  expect(byDefault).toContain("turn the Windows sandbox off in the Security panel");
  expect(laneContainmentRefusal("lane-1", "appcontainer", "omp exited 1", true)).toBe('agent "lane-1" was not started: managed policy requires runtime isolation, but it could not start inside the AppContainer: omp exited 1');
});

test("appContainer preserves the wrapped argv verbatim after the -- separator", () => {
  const plan = AC.wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY });
  const sep = plan.args.indexOf("--");
  expect(sep).toBeGreaterThan(0);
  expect(plan.args.slice(sep + 1)).toEqual(ARGV);
});

test("appContainer available() needs presence AND a passing containment probe (P-SANDBOX.7)", () => {
  expect(new AppContainerBackend(has(AC_EXE), "lucid-appcontainer", acWorks, acOnPath).available()).toBe(true);
  expect(new AppContainerBackend(none, "lucid-appcontainer", acWorks, acOnPath).available()).toBe(false);
  expect(new AppContainerBackend(has("bwrap"), "lucid-appcontainer", acWorks, acOnPath).available()).toBe(false); // a different tool doesn't count
  // present but INCAPABLE (profile creation / ACL grant refused) ⇒ unavailable, same bwrap doctrine
  expect(new AppContainerBackend(has(AC_EXE), "lucid-appcontainer", acBroken, acOnPath).available()).toBe(false);
});

test("P-SEC.SPAWNPATH1: a bare helper is probed and spawned by its PATH location; unresolved = unavailable, never the bare name", () => {
  const probed: string[] = [];
  const ac = new AppContainerBackend(() => true, "lucid-appcontainer", (b) => { probed.push(b); return true; }, acOnPath);
  expect(ac.available()).toBe(true);
  expect(probed).toEqual([AC_EXE]); // the probe ran the located path, not a working-folder lookup
  expect(ac.wrap(ARGV, caps("container-local"), CTX).cmd).toBe(AC_EXE);
  // Not on PATH: every check passes except location, and that alone makes it unavailable; wrap refuses.
  const missing = new AppContainerBackend(() => true, "lucid-appcontainer", () => true, acNowhere);
  expect(missing.exe).toBeNull();
  expect(missing.available()).toBe(false);
  expect(() => missing.wrap(ARGV, caps("container-local"), CTX)).toThrow(/not installed/);
  const r = resolveBackend({ platform: "win32", which: () => true, probe: () => true, locate: acNowhere });
  expect(r.ok && r.backend.name === "noop" && r.disclosed).toBe(true);
  if (r.ok) expect(r.fallback?.[0]?.kind).toBe("helper-missing");
  expect(resolveBackend({ platform: "win32", requireIsolation: true, which: () => true, probe: () => true, locate: acNowhere }).ok).toBe(false);
});

test("P-SEC.SPAWNPATH1: gitExe's lookup takes a PATH git with no Git for Windows layout (msys2, cygwin) by absolute path", () => {
  const msys = "C:\\msys64\\usr\\bin\\git.exe";
  const cyg = "C:\\cygwin64\\bin\\git.exe";
  expect(hostGitPath({ PATH: "C:\\msys64\\usr\\bin", PATHEXT: ".EXE" }, "win32", (p) => p === msys)).toBe(msys);
  expect(hostGitPath({ Path: ".;bin;\\cygwin64\\bin;C:\\cygwin64\\bin", PATHEXT: ".EXE" }, "win32", (p) => p === cyg)).toBe(cyg);
  // Relative and drive-less entries are the working folder: never searched, so nothing is found (gitExe throws).
  expect(hostGitPath({ PATH: ".;bin;\\tools", PATHEXT: ".EXE" }, "win32", () => true)).toBeNull();
  expect(hostGitPath({ PATH: "/usr/bin" }, "linux", (p) => p === "/usr/bin/git")).toBe("/usr/bin/git");
});

test("appContainerHelperPath: fully qualified kept; bare located; relative, drive-less or a relative locate answer refused", () => {
  expect(appContainerHelperPath("D:\\app\\bin\\lucid-appcontainer.exe", acNowhere)).toBe("D:\\app\\bin\\lucid-appcontainer.exe");
  expect(appContainerHelperPath("lucid-appcontainer", acOnPath)).toBe(AC_EXE);
  expect(appContainerHelperPath("lucid-appcontainer", acNowhere)).toBeNull();
  expect(appContainerHelperPath("bin\\lucid-appcontainer.exe", () => AC_EXE)).toBeNull();
  expect(appContainerHelperPath("\\bin\\lucid-appcontainer.exe", () => AC_EXE)).toBeNull();
  expect(appContainerHelperPath("lucid-appcontainer", () => "lucid-appcontainer.exe")).toBeNull();
});

test("win32 with a present-but-incapable helper DISCLOSES rather than committing to a dead backend", () => {
  const r = resolveBackend({ platform: "win32", which: has(AC_EXE), probe: acBroken, locate: acOnPath });
  expect(r.ok && r.backend.name === "noop" && r.disclosed).toBe(true);
});

test("win32 require-isolation with a present-but-incapable helper REFUSES and names the probe failure", () => {
  const r = resolveBackend({ platform: "win32", requireIsolation: true, which: has(AC_EXE), probe: acBroken, locate: acOnPath });
  expect(r.ok).toBe(false);
  if (!r.ok) expect(r.reason).toMatch(/containment probe/);
});

test("listingExemptsMoniker: only a listing carrying OUR moniker counts, case-insensitively (P-SANDBOX.7b)", () => {
  expect(listingExemptsMoniker("\nList Loopback Exempted AppContainers \n\nOK.\n")).toBe(false); // no exemptions (live -s shape)
  expect(listingExemptsMoniker("[1] -----\n    Name: lucidagentide.sandbox.v1\n    SID: S-1-15-2-1\nOK.")).toBe(true); // CheckNetIsolation lowercases
  expect(listingExemptsMoniker("[1] -----\n    Name: microsoft.windows.authhost.a\nOK.")).toBe(false); // someone else's exemption
});

test("the packaged helper path (P-SANDBOX.7) becomes the plan's cmd verbatim", () => {
  const packaged = "C:\\app\\resources\\repo\\bin\\lucid-appcontainer.exe";
  const r = resolveBackend({ platform: "win32", which: has(packaged), appContainerHelper: packaged, probe: acWorks });
  expect(r.ok).toBe(true);
  if (r.ok) {
    expect(r.backend.name).toBe("appcontainer");
    const plan = r.backend.wrap(ARGV, caps("container-local"), CTX);
    expect(plan.cmd).toBe(packaged);
  }
});

test("appContainer through wrapForProfile: a network-off downgrade yields a --deny-network isolated plan", () => {
  const downgrade = chooseProfile({ requested: "trusted-local", trustLabel: "suspicious" });
  const res: BackendResolution = { ok: true, backend: AC, disclosed: false };
  const d = wrapForProfile({ argv: ARGV, caps: caps(downgrade.profile), ctx: CTX, resolution: res });
  expect(d.action).toBe("spawn");
  if (d.action === "spawn") {
    expect(d.isolated).toBe(true);
    expect(d.plan.cmd).toBe(AC_EXE);
    expect(d.plan.args).toContain("--deny-network");
  }
});

test("bwrap binds the workspace rw, home rw (omp state; fs containment stays omp --isolate's), system ro", () => {
  const plan = new BwrapBackend(hasBwrap).wrap(ARGV, caps("trusted-local"), CTX);
  const a = plan.args.join(" ");
  expect(a).toContain("--bind /work/ws /work/ws");
  expect(a).toContain("--bind-try /home/u /home/u");
  expect(a).toContain("--ro-bind-try /usr /usr");
  expect(a).toContain("--die-with-parent");
});

test("the wrapped argv is preserved verbatim after the -- separator", () => {
  const plan = new BwrapBackend(hasBwrap).wrap(ARGV, caps("trusted-local"), CTX);
  const sep = plan.args.indexOf("--");
  expect(sep).toBeGreaterThan(0);
  expect(plan.args.slice(sep + 1)).toEqual(ARGV);
});

// Mint deb, 2.3.0-beta.14: bwrap execvp of the packaged omp died with "No such file or directory".
// The file exists on the host. The stock mount plan never binds /opt, so the sandbox cannot see it.
const MINT_OMP = "/opt/LucidAgentIDE/resources/repo/node_modules/.bin/omp";
const MINT_GATE = "/opt/LucidAgentIDE/resources/repo/harness/omp/security_extension.ts";

test("bwrapExecRoot of a packaged path is the install prefix, not all of /opt", () => {
  expect(bwrapExecRoot(MINT_OMP)).toBe("/opt/LucidAgentIDE");
  expect(bwrapExecRoot("/opt/omp")).toBe("/opt");
  expect(bwrapExecRoot("omp")).toBeNull();
  expect(bwrapExecRoot("/")).toBeNull();
});

test("a path already under home or /usr needs no extra bind", () => {
  expect(pathCovered("/home/u/.bun/bin/omp", ["/home/u", "/usr"])).toBe(true);
  expect(bwrapHostBinds(["/home/u/.bun/bin/omp", "/usr/bin/bun"], ["/home/u", "/usr"])).toEqual([]);
});

test("bwrap binds the packaged install root so execvp can see omp and the bundled bun", () => {
  const plan = new BwrapBackend(hasBwrap).wrap([MINT_OMP, "acp", "-e", MINT_GATE], caps("trusted-local"), CTX);
  const a = plan.args.join(" ");
  expect(a).toContain("--ro-bind-try /opt/LucidAgentIDE /opt/LucidAgentIDE");
  expect(a).not.toContain("--ro-bind-try /opt /opt");
  // one bind for the whole install, not one per argv path
  expect(a.split("--ro-bind-try /opt/LucidAgentIDE /opt/LucidAgentIDE").length - 1).toBe(1);
  // the rw workspace bind stays after the ro install bind, so a project inside the install stays writable
  expect(a.indexOf("--ro-bind-try /opt/LucidAgentIDE")).toBeLessThan(a.indexOf("--bind /work/ws"));
  expect(plan.args.slice(plan.args.indexOf("--") + 1)).toEqual([MINT_OMP, "acp", "-e", MINT_GATE]);
});

// ── LUCID's own folders ───────────────────────────────────────────────────────

test("LUCID's folders are named: a linked checkout by both places, bundled runtimes beside the repo, a lane copy whole", () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-install-")));
  try {
    const repo = join(root, "res", "repo"), packages = join(root, "packages");
    for (const d of [repo, packages, join(root, "res", "runtimes")]) mkdirSync(d, { recursive: true });
    symlinkSync(packages, join(repo, "node_modules"));
    symlinkSync(repo, join(root, "link"));
    expect(installFolders(repo, undefined)).toEqual([repo, packages]);
    expect(installFolders(repo, join(root, "res", "runtimes", "bun"))).toEqual([repo, join(root, "res", "runtimes"), packages]);
    expect(installFolders(repo, "/home/u/.bun/bin/bun")).toEqual([repo, packages]); // the user's own bun is his
    expect(installFolders(join(root, "link"), undefined)).toEqual([join(root, "link"), repo, packages]);
    expect(installFolders(repo, join(root, "res", "runtimes", "bun"), join(root, "res"))).toEqual([join(root, "res"), packages]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("bwrap mounts LUCID's folders read-only after the home folder and before the workspace, and must find them", () => {
  const { args } = new BwrapBackend(hasBwrap).wrap(ARGV, caps("trusted-local"), { ...CTX, installRoots: ["/home/u/lucid"] });
  const a = args.join(" ");
  expect(a).toContain("--ro-bind /home/u/lucid /home/u/lucid"); // not --ro-bind-try
  expect(a.indexOf("--bind-try /home/u /home/u")).toBeLessThan(a.indexOf("--ro-bind /home/u/lucid"));
  expect(a.indexOf("--ro-bind /home/u/lucid")).toBeLessThan(a.indexOf("--bind /work/ws"));
});

test("seatbelt denies writing LUCID's folders, and a workspace inside one stays writable", () => {
  const p = seatbeltProfile(caps("trusted-local"), { ...CTX, installRoots: ["/Users/u/lucid"] });
  const deny = p.indexOf('(deny file-write* (subpath "/Users/u/lucid"))');
  expect(deny).toBeGreaterThan(0);
  expect(p.indexOf('(allow file-write* (subpath "/work/ws"))')).toBeGreaterThan(deny); // the later rule wins
  // Without them no write rule of their own: only omp's daemon folders are denied.
  expect(seatbeltProfile(caps("trusted-local"), CTX)).not.toMatch(/\((allow|deny) file-write\* /);
});

test("a start whose daemon folder cannot be hidden is refused by both backends that hide them", () => {
  const ctx = { ...CTX, startFolder: "/srv/start", installRoots: ["/srv/lucid"] };
  const hiding: BackendResolution[] = [bwrapRes, { ok: true, backend: new SeatbeltBackend(has("sandbox-exec")), disclosed: false }];
  const start = (resolution: BackendResolution) => wrapForProfile({ argv: ARGV, caps: caps("trusted-local"), ctx, resolution });
  const saved = process.env.OMP_DAEMON_DIR;
  try {
    // The home folder, the workspace, a folder above it, LUCID's folder, one inside it, the start folder.
    for (const dir of [CTX.home, CTX.workspace, "/work", "/srv/lucid", "/srv/lucid/run", "/srv/start"]) {
      process.env.OMP_DAEMON_DIR = dir;
      for (const r of hiding) expect(start(r), dir).toEqual({ action: "refuse", reason: expect.stringContaining(`omp's daemon folder ${dir} cannot be hidden`) });
      expect(start(noopRes).action, dir).toBe("spawn"); // the passthrough hides nothing
    }
    // Inside the workspace or the home folder, or apart from all of them: hidden there.
    for (const dir of [`${CTX.workspace}/d`, `${CTX.home}/d`, "/srv/daemon"]) {
      process.env.OMP_DAEMON_DIR = dir;
      for (const r of hiding) expect(start(r).action, dir).toBe("spawn");
    }
  } finally {
    if (saved === undefined) delete process.env.OMP_DAEMON_DIR; else process.env.OMP_DAEMON_DIR = saved;
  }
});

// ── wrapForProfile: the fail-closed decision point ────────────────────────────

const bwrapRes: BackendResolution = { ok: true, backend: new BwrapBackend(hasBwrap), disclosed: false };
const noopRes: BackendResolution = { ok: true, backend: new NoopBackend(), disclosed: true };

test("a failed resolution refuses the spawn (managed require-isolation carries through)", () => {
  const d = wrapForProfile({ argv: ARGV, caps: caps("trusted-local"), ctx: CTX, resolution: { ok: false, reason: "policy requires isolation" } });
  expect(d.action).toBe("refuse");
  if (d.action === "refuse") expect(d.reason).toMatch(/policy requires isolation/);
});

test("canExec:false profiles (read-only-audit, quarantine) refuse exec on ANY backend", () => {
  for (const profile of ["read-only-audit", "quarantine"] as const) {
    for (const resolution of [bwrapRes, noopRes]) {
      const d = wrapForProfile({ argv: ARGV, caps: caps(profile), ctx: CTX, resolution });
      expect(d.action).toBe("refuse");
      if (d.action === "refuse") expect(d.reason).toMatch(/canExec=false/);
    }
  }
});

test("a network-off profile on the PASSTHROUGH refuses — never silently networked (fail-closed)", () => {
  const d = wrapForProfile({ argv: ARGV, caps: caps("container-local"), ctx: CTX, resolution: noopRes });
  expect(d.action).toBe("refuse");
  if (d.action === "refuse") expect(d.reason).toMatch(/canNetwork=false/);
});

test("the chooseProfile suspicious-chain downgrade now yields a GENUINELY network-denied plan", () => {
  // ADR-0157's profiles.ts gap: chooseProfile downgraded to container-local but nothing enforced it.
  const downgrade = chooseProfile({ requested: "trusted-local", trustLabel: "suspicious" });
  expect(downgrade.profile).toBe("container-local");
  const d = wrapForProfile({ argv: ARGV, caps: caps(downgrade.profile), ctx: CTX, resolution: bwrapRes });
  expect(d.action).toBe("spawn");
  if (d.action === "spawn") {
    expect(d.isolated).toBe(true);
    expect(d.plan.args).toContain("--unshare-net");
  }
});

test("trusted-local on the passthrough spawns the IDENTICAL argv, flagged disclosed", () => {
  const d = wrapForProfile({ argv: ARGV, caps: caps("trusted-local"), ctx: CTX, resolution: noopRes });
  expect(d.action).toBe("spawn");
  if (d.action === "spawn") {
    expect(d.plan.cmd).toBe(ARGV[0]!);
    expect(d.plan.args).toEqual(ARGV.slice(1));
    expect(d.isolated).toBe(false);
    expect(d.disclosed).toBe(true); // the caller MUST emit sandboxDisclosure()
  }
});

test("the disclosure line names the platform and the un-isolated state (greppable audit bytes)", () => {
  const line = sandboxDisclosure("darwin");
  expect(line).toContain("darwin");
  expect(line).toMatch(/NOT runtime-isolated/);
  expect(line).toContain("ADR-0157");
});

// ── the managed knob (ADR-0068 channel plumbing) ──────────────────────────────

test("GPO flat value ExecRequireIsolation parses into security.exec.requireIsolation", () => {
  const reg = [
    "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE",
    "    OrgName    REG_SZ    Acme Corp",
    "    ExecRequireIsolation    REG_DWORD    0x1",
  ].join("\r\n");
  const cfg = parseRegistryPolicy(reg);
  expect(cfg?.security?.exec?.requireIsolation).toBe(true);
  expect(managedRequireIsolation(cfg)).toBe(true);
});

test("managedRequireIsolation is tighten-only: absent/false/unmanaged means no requirement", () => {
  expect(managedRequireIsolation(null)).toBe(false);
  expect(managedRequireIsolation({})).toBe(false);
  expect(managedRequireIsolation({ security: { exec: { requireIsolation: false } } })).toBe(false);
  expect(managedRequireIsolation({ security: { exec: { requireIsolation: true } } })).toBe(true);
});

// ── P-SANDBOX.9 (ADR-0386): contained chat actually works ─────────────────────

test("proxyChildEnv steers omp too: PI_PROXY + ALL_PROXY ride with HTTP(S)_PROXY, loopback bypasses", () => {
  const env = proxyChildEnv("http://127.0.0.1:8888");
  for (const k of ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy", "PI_PROXY", "ALL_PROXY", "all_proxy"]) expect(env[k]).toBe("http://127.0.0.1:8888");
  expect(env.NO_PROXY).toBe("localhost,127.0.0.1,::1");
});

test("every isolating backend sets PI_PROXY on a mediated wrap (omp 18 reads only PI_PROXY for inference)", () => {
  expect(AC.wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY }).env.PI_PROXY).toBe("http://127.0.0.1:8888");
  expect(new SeatbeltBackend(has("sandbox-exec"), seatbeltWorks).wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY }).env.PI_PROXY).toBe("http://127.0.0.1:8888");
  expect(new BwrapBackend(hasBwrap, bwrapWorks).wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY }).env.PI_PROXY).toBe("http://127.0.0.1:8888");
  // network-off never gets a proxy (there is nothing to steer at)
  expect(AC.wrap(ARGV, caps("container-local"), CTX).env.PI_PROXY).toBeUndefined();
});

test("appContainerArgs passes the runtime grants and the temp dir as --grant-rx / --grant-rw", () => {
  const a = appContainerArgs(caps("trusted-local"), { ...CTX, proxy: PROXY, grantRx: ["C:\\repo"], grantRw: ["C:\\Users\\u\\.omp"], tmpDir: "C:\\Users\\u\\.omp\\lucid-sandbox-tmp" });
  expect(a.join(" ")).toContain("--grant-rx C:\\repo");
  expect(a.join(" ")).toContain("--grant-rw C:\\Users\\u\\.omp");
  expect(a.join(" ")).toContain("--grant-rw C:\\Users\\u\\.omp\\lucid-sandbox-tmp");
  expect(a).toContain("--loopback-only");
});

test("appContainer wrap points TEMP/TMP at the granted temp dir (the user's %TEMP% is not granted)", () => {
  const plan = AC.wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY, tmpDir: "C:\\t" });
  expect(plan.env.TEMP).toBe("C:\\t");
  expect(plan.env.TMP).toBe("C:\\t");
  expect(AC.wrap(ARGV, caps("trusted-local"), { ...CTX, proxy: PROXY }).env.TEMP).toBeUndefined();
});

test("appContainerRuntimeGrants: bundled omp -> repo + bun dir rx, ~/.omp rw, temp inside it", () => {
  const g = appContainerRuntimeGrants({
    repoRoot: "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo",
    home: "C:\\Users\\u",
    bunBin: "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\runtimes\\bun-win32-x64.exe",
    ompBin: "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo\\node_modules\\.bin\\omp.exe",
  });
  expect(g.grantRx).toEqual([
    "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo",
    "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\runtimes",
  ]); // omp under the repo adds nothing
  expect(g.grantRw).toEqual(["C:\\Users\\u\\.omp"]);
  expect(g.tmpDir).toBe("C:\\Users\\u\\.omp\\lucid-sandbox-tmp");
});

test("appContainerRuntimeGrants: an omp outside the repo is granted by its install root; bare names are skipped", () => {
  const g = appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\Users\\u", bunBin: "bun", ompBin: "C:\\Users\\u\\.bun\\bin\\omp.exe" });
  expect(g.grantRx).toEqual(["C:\\r", "C:\\Users\\u\\.bun"]);
  // same dir twice (case differs) is granted once
  const d = appContainerRuntimeGrants({ repoRoot: "C:\\R", home: "C:\\h", bunBin: "c:\\r\\bun.exe", ompBin: null });
  expect(d.grantRx).toEqual(["C:\\R"]);
});

test("appContainerRuntimeGrants: omp's script run on Bun directly (ADR-0838) is granted by the node_modules that holds it", () => {
  const g = appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\Users\\u", bunBin: null, ompBin: "C:\\Users\\u\\.bun\\install\\global\\node_modules\\@oh-my-pi\\pi-coding-agent\\dist\\cli.js" });
  expect(g.grantRx).toEqual(["C:\\r", "C:\\Users\\u\\.bun\\install\\global\\node_modules"]);
});

test("the AppContainer probe is a stdio round trip: exit 0 WITHOUT the echoed marker does not pass", () => {
  const argv = appContainerProbeArgv("lucid-appcontainer", "C:\\tmp");
  expect(argv.slice(0, 4)).toEqual(["lucid-appcontainer", "--workspace", "C:\\tmp", "--deny-network"]);
  expect(argv.join(" ")).toContain(`echo ${APPCONTAINER_PROBE_MARKER}`);
  expect(appContainerProbePassed({ exitCode: 0, stdout: `${APPCONTAINER_PROBE_MARKER}\r\n` })).toBe(true);
  expect(appContainerProbePassed({ exitCode: 0, stdout: "" })).toBe(false); // the beta.7 helper: runs, but no stdio
  expect(appContainerProbePassed({ exitCode: 3, stdout: APPCONTAINER_PROBE_MARKER })).toBe(false);
});

// ── P-SANDBOX.10 (ADR-0387): the pill needs the REAL runtime to boot in the container ──
test("runtimeProbeVerdict: only a clean exit WITH output commits the session to the AppContainer", () => {
  expect(runtimeProbeVerdict({ exitCode: 0, stdout: "omp 18.2.10\n", stderr: "" })).toEqual({ ok: true });
  // the field failure: bun cannot open a cwd ancestor inside the container
  const bunDied = runtimeProbeVerdict({ exitCode: 1, stdout: "", stderr: "error: An internal error occurred (CouldntReadCurrentDirectory)\n" });
  expect(bunDied.ok).toBe(false);
  if (!bunDied.ok) expect(bunDied.reason).toContain("CouldntReadCurrentDirectory");
  expect(runtimeProbeVerdict({ exitCode: 0, stdout: "  ", stderr: "" }).ok).toBe(false); // no stdio carried
  expect(runtimeProbeVerdict({ exitCode: null, stdout: "", stderr: "", timedOut: true }).ok).toBe(false);
  expect(runtimeProbeVerdict({ exitCode: 3, stdout: "", stderr: "" }).ok).toBe(false); // helper fail-closed
});

// ── P-SANDBOX.11 (ADR-0389): a shellPath pinned in omp's config is reachable in the container ──
test("parseOmpShellPath reads plain, single- and double-quoted scalars (unescaping YAML backslashes)", () => {
  expect(parseOmpShellPath("theme: dark\nshellPath: C:\\Users\\User\\AppData\\Local\\Programs\\MinGit\\usr\\bin\\sh.exe\n")).toBe("C:\\Users\\User\\AppData\\Local\\Programs\\MinGit\\usr\\bin\\sh.exe");
  expect(parseOmpShellPath('shellPath: "C:\\\\Tools\\\\Git\\\\bin\\\\bash.exe"')).toBe("C:\\Tools\\Git\\bin\\bash.exe");
  expect(parseOmpShellPath("shellPath: 'D:\\git\\bin\\bash.exe'")).toBe("D:\\git\\bin\\bash.exe");
  expect(parseOmpShellPath("shellPath: C:\\g\\bin\\bash.exe  # pinned")).toBe("C:\\g\\bin\\bash.exe");
  expect(parseOmpShellPath("model: x\n  shellPath: nested-is-not-top-level\n")).toBeNull();
  expect(parseOmpShellPath("theme: dark\n")).toBeNull();
});

test("shellInstallRoot climbs out of bin and usr\\bin so the sibling tools come with the shell", () => {
  expect(shellInstallRoot("C:\\Users\\U\\AppData\\Local\\Programs\\MinGit\\usr\\bin\\sh.exe")).toBe("C:\\Users\\U\\AppData\\Local\\Programs\\MinGit");
  expect(shellInstallRoot("C:\\Users\\U\\scoop\\apps\\git\\current\\bin\\bash.exe")).toBe("C:\\Users\\U\\scoop\\apps\\git\\current");
  expect(shellInstallRoot("C:\\tools\\busybox.exe")).toBe("C:\\tools");
});

test("appContainerRuntimeGrants adds the pinned shell's root, and never re-ACLs Program Files / Windows", () => {
  const g = appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\Users\\U", shellPath: "C:\\Users\\U\\AppData\\Local\\Programs\\MinGit\\usr\\bin\\sh.exe" });
  expect(g.grantRx).toEqual(["C:\\r", "C:\\Users\\U\\AppData\\Local\\Programs\\MinGit"]);
  const pf = appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\Users\\U", shellPath: "C:\\Program Files\\Git\\bin\\bash.exe", bunBin: "C:\\Windows\\bun.exe" });
  expect(pf.grantRx).toEqual(["C:\\r"]); // already readable by every AppContainer; a standard user cannot write those DACLs
  expect(appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\h", shellPath: "bash" }).grantRx).toEqual(["C:\\r"]); // a bare name is not a path
});

test("ADR-0837: a shellPath the agent wrote into omp's config never widens the read grant past a shell's own folder", () => {
  const home = "C:\\Users\\U";
  const grants = (shellPath: string) => appContainerRuntimeGrants({ repoRoot: "C:\\r", home, shellPath }).grantRx;
  expect(grants("C:\\Users\\U\\Documents\\bin\\notes.exe")).toEqual(["C:\\r"]); // not a shell: Documents is not read
  expect(grants("C:\\Users\\U\\bin\\bash.exe")).toEqual(["C:\\r"]); // its root is the home folder
  expect(grants("C:\\bin\\bash.exe")).toEqual(["C:\\r"]); // its root is a drive
  expect(grants("C:\\Users\\usr\\bin\\sh.exe")).toEqual(["C:\\r"]); // its root holds the home folder
  expect(grants("\\\\srv\\share\\bin\\bash.exe")).toEqual(["C:\\r"]); // a share root
  expect(grants("C:\\Users\\U\\scoop\\apps\\git\\current\\bin\\BASH.EXE")).toEqual(["C:\\r", "C:\\Users\\U\\scoop\\apps\\git\\current"]);
});

// P-SANDBOX.16 (ADR-0397): git discovery. A fake filesystem keyed by lowercase path.
const fakeFs = (files: string[], dirs: Record<string, string[]> = {}) => ({
  exists: (p: string) => files.some((f) => f.toLowerCase() === p.toLowerCase()),
  list: (d: string) => { const k = Object.keys(dirs).find((x) => x.toLowerCase() === d.toLowerCase()); if (!k) throw new Error("ENOENT"); return dirs[k]!; },
});
const WIN_ENV = { LOCALAPPDATA: "C:\\Users\\U\\AppData\\Local", USERPROFILE: "C:\\Users\\U", ProgramFiles: "C:\\Program Files", ProgramW6432: "C:\\Program Files" };

test("discoverGitRoot finds a MinGit the host never put on PATH", () => {
  const fs = fakeFs(["C:\\Users\\U\\AppData\\Local\\Programs\\MinGit\\cmd\\git.exe"]);
  expect(discoverGitRoot({ ...WIN_ENV, PATH: "C:\\Windows\\system32" }, fs)).toBe("C:\\Users\\U\\AppData\\Local\\Programs\\MinGit");
});

test("discoverGitRoot prefers the git on the host PATH over a vendor default, from cmd, bin or mingw64\\bin", () => {
  const fs = fakeFs(["C:\\Program Files\\Git\\cmd\\git.exe", "D:\\tools\\git\\cmd\\git.exe"]);
  expect(discoverGitRoot({ ...WIN_ENV, PATH: "C:\\Windows;D:\\tools\\git\\mingw64\\bin" }, fs)).toBe("D:\\tools\\git");
  expect(discoverGitRoot({ ...WIN_ENV, Path: "D:\\tools\\git\\cmd\\" }, fs)).toBe("D:\\tools\\git");
  expect(discoverGitRoot({ ...WIN_ENV, PATH: "" }, fs)).toBe("C:\\Program Files\\Git");
});

test("discoverGitRoot picks the NEWEST GitHub Desktop version dir, and skips a root with no cmd\\git.exe", () => {
  const gd = "C:\\Users\\U\\AppData\\Local\\GitHubDesktop";
  const fs = fakeFs(
    [`${gd}\\app-3.9.2\\resources\\app\\git\\cmd\\git.exe`, `${gd}\\app-3.10.1\\resources\\app\\git\\cmd\\git.exe`, "C:\\Users\\U\\AppData\\Local\\Programs\\Git\\bin\\bash.exe"],
    { [gd]: ["app-3.9.2", "app-3.10.1", "packages"] },
  );
  expect(discoverGitRoot(WIN_ENV, fs)).toBe(`${gd}\\app-3.10.1\\resources\\app\\git`);
  expect(discoverGitRoot(WIN_ENV, fakeFs([]))).toBeNull();
});

test("prependPathOverlay puts a dir first under the env's own PATH spelling, once", () => {
  expect(prependPathOverlay({ Path: "C:\\Windows" }, "C:\\g\\cmd")).toEqual({ Path: "C:\\g\\cmd;C:\\Windows" });
  expect(prependPathOverlay({ PATH: "c:\\G\\CMD\\;C:\\Windows" }, "C:\\g\\cmd")).toEqual({});
  expect(prependPathOverlay({ PATH: "C:\\Windows" }, null)).toEqual({});
});

test("appContainerRuntimeGrants grants a discovered git root outside Program Files", () => {
  expect(appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\Users\\U", gitRoot: "C:\\Users\\U\\scoop\\apps\\git\\current" }).grantRx).toEqual(["C:\\r", "C:\\Users\\U\\scoop\\apps\\git\\current"]);
  expect(appContainerRuntimeGrants({ repoRoot: "C:\\r", home: "C:\\Users\\U", gitRoot: "C:\\Program Files\\Git" }).grantRx).toEqual(["C:\\r"]);
});
