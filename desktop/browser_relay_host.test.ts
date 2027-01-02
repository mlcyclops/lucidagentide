// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/browser_relay_host.test.ts - the omp 19 Chrome relay host LUCID ships: command building, status
// parsing (registered / unregistered / foreign launcher), the policy gate, idempotent auto registration,
// the read-only-folder fallback, and parity with omp's own id derivation and manifest writer. Everything runs on
// injected deps: no registry, no Chrome, no real omp.
//
// Paths: the module under test builds paths for the platform it is told about (path.win32 / path.posix), so the
// fakes here do the same; never the host's `join`, which would differ on the machine running the test.

import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { getBrowserRelayInstallRegistryFile } from "@oh-my-pi/pi-utils";
import { extensionIdForPath as ompExtensionIdForPath } from "@oh-my-pi/pi-coding-agent/tools/browser/relay/extension-files";
import { writeRelayNativeHost } from "@oh-my-pi/pi-coding-agent/tools/browser/relay/native-host-manifest";
import {
  autoRegisterRelayHost, BESIDE, browserManifestFiles, defaultExtensionDir, extensionIdForPath, hostDir, installArgv, installRelayHost,
  launcherGated, launcherText, lucidHostDir, lucidLauncherCommand, manifestText, parseLauncher, parseManifest, parseRegDefault, realRelayHostDeps, relayInstallRunning, RelayInstallRefused,
  relayHostStatus, RELAY_HOST_NAME, RELAY_REG_KEY, unpackedExtensionId, type RelayHostDeps, type RunResult,
} from "./browser_relay_host.ts";
import type { BrowserRelayPolicy } from "./managed_config.ts";
import { system32Exe } from "./exe_path.ts";

/** reg.exe by its System32 path (P-SEC.SPAWNPATH1): never a bare name a working folder could supply. */
const REG = system32Exe("reg.exe");

const USER: BrowserRelayPolicy = { mode: "user", extensionDir: null, managed: false };
const AUTO: BrowserRelayPolicy = { mode: "auto", extensionDir: null, managed: true };
const OFF: BrowserRelayPolicy = { mode: "off", extensionDir: null, managed: true };

const done = (exitCode: number | null, stdout = "", stderr = ""): RunResult => ({ exitCode, stdout, stderr, timedOut: false });
const pathOf = (platform: NodeJS.Platform) => (platform === "win32" ? path.win32 : path.posix);

interface FakeOpts {
  platform?: NodeJS.Platform;
  files?: Record<string, string>;
  /** The Windows registry default value, when the key exists. */
  reg?: string;
  writable?: boolean;
  installExit?: number;
  /** A failing install that has registered omp's own launcher before it fails. */
  halfInstall?: boolean;
  /** The argv the (simulated) omp install writes into the launcher: omp writes ITS OWN command. */
  installCommand?: string[];
  alive?: number[];
  /** null: LUCID's bun or omp entry cannot be found. */
  hostCommand?: string[] | null;
}

/** A machine in memory: files, one registry value, and a recorded list of every child process run. */
function fake(o: FakeOpts = {}) {
  const platform = o.platform ?? "linux";
  const win = platform === "win32";
  const P = pathOf(platform);
  const omp = win ? "C:\\Lucid\\resources\\omp.exe" : "/opt/lucid/resources/omp";
  // LUCID's gated launcher (what LUCID's host must run) and what omp's own installer writes (plain omp).
  const hostCmd = o.hostCommand === undefined
    ? (win ? ["C:\\Lucid\\resources\\runtimes\\bun.exe", "C:\\Lucid\\resources\\repo\\harness\\launcher\\lucid_acp.ts"] : ["/opt/lucid/resources/runtimes/bun", "/opt/lucid/resources/repo/harness/launcher/lucid_acp.ts"])
    : o.hostCommand;
  const ompOwn = win ? ["C:\\Lucid\\resources\\runtimes\\bun.exe", "C:\\Lucid\\resources\\repo\\node_modules\\@oh-my-pi\\pi-coding-agent\\dist\\cli.js"] : ["/opt/lucid/resources/runtimes/bun", "/opt/lucid/resources/repo/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js"];
  const files = new Map(Object.entries(o.files ?? {}));
  const runs: string[][] = [];
  const writes: string[] = [];
  let reg: string | null = o.reg ?? null;
  const base = { platform, home: win ? "C:\\Users\\u" : "/home/u", env: {} };

  /** What `omp browser-relay install --dir D` leaves behind: the launcher, the manifest(s) and the extension. */
  const simulateInstall = (dir: string): void => {
    const launcher = P.join(hostDir(base), win ? "native-host.cmd" : "native-host");
    files.set(launcher, launcherText(platform, o.installCommand ?? ompOwn));
    const text = manifestText(launcher, [extensionIdForPath(dir, platform)]);
    if (win) {
      const manifest = P.join(hostDir(base), `${RELAY_HOST_NAME}.json`);
      files.set(manifest, text);
      reg = manifest;
    } else {
      for (const f of browserManifestFiles(base)) files.set(f, text);
    }
    files.set(P.join(dir, "manifest.json"), "{}");
  };

  const deps: RelayHostDeps = {
    ...base,
    ompBin: () => omp,
    hostCommand: () => hostCmd,
    run: async (argv) => {
      runs.push(argv);
      if (argv[0] === REG && argv[1] === "query") return reg ? done(0, `\r\nHKEY_CURRENT_USER\\Software\\x\r\n    (Default)    REG_SZ    ${reg}\r\n`) : done(1, "", "ERROR: The system was unable to find the specified registry key or value.");
      if (argv[0] === REG && argv[1] === "add") { reg = argv[argv.indexOf("/d") + 1] ?? null; return done(0); }
      if (argv.includes("install")) {
        const exit = o.installExit ?? 0;
        if (exit === 0 || o.halfInstall) simulateInstall(argv[argv.indexOf("--dir") + 1]!);
        return done(exit, "Installed the omp extension", exit === 0 ? "" : "boom");
      }
      return done(1);
    },
    readText: async (f) => files.get(f) ?? null,
    exists: async (f) => files.has(f),
    realpath: async (p) => p,
    readDir: async (dir) => [...files.keys()].filter((k) => k.startsWith(dir + P.sep)).map((k) => k.slice(dir.length + 1).split(/[\\/]/)[0]!),
    pidAlive: (pid) => (o.alive ?? []).includes(pid),
    canWrite: async () => o.writable !== false,
    writeFile: async (f, t) => { writes.push(f); files.set(f, t); },
    removeFile: async (f) => { files.delete(f); },
  };
  return { deps, files, runs, writes, omp, hostCmd, ompOwn, P, reg: () => reg };
}

const installRuns = (runs: string[][]): string[][] => runs.filter((r) => r.includes("install"));

describe("command building", () => {
  test("the install argv runs the given omp, always with --dir, and --no-chrome unless Chrome loading is asked for", () => {
    expect(installArgv("/opt/lucid/omp", "/d/ext", false)).toEqual(["/opt/lucid/omp", "browser-relay", "install", "--no-chrome", "--dir", "/d/ext"]);
    expect(installArgv("/opt/lucid/omp", "/d/ext", true)).toEqual(["/opt/lucid/omp", "browser-relay", "install", "--dir", "/d/ext"]);
  });

  test("an install spawns LUCID's omp, never a bare omp from PATH", async () => {
    const f = fake();
    await installRelayHost(f.deps, USER);
    const [argv] = installRuns(f.runs);
    expect(argv?.[0]).toBe(f.omp);
    expect(argv).toContain(defaultExtensionDir(f.deps));
    expect(argv).toContain("--no-chrome");
  });

  test("the gated launcher command is LUCID's bun plus lucid_acp.ts, both absolute and present", () => {
    const launcher = "/opt/lucid/repo/harness/launcher/lucid_acp.ts"; // the command is saved, so it names the config in LUCID's code (ADR-0858)
    const present = new Set(["/opt/lucid/runtimes/bun", launcher]);
    const cmd = (over: Partial<Parameters<typeof lucidLauncherCommand>[0]>) => lucidLauncherCommand({ platform: "linux", bunBin: "/opt/lucid/runtimes/bun", launcher, exists: (p) => present.has(p), ...over });
    // ADR-0838: Chrome's host starts the launcher in the panel's project folder, so Bun reads neither its bunfig nor its .env.
    expect(cmd({})).toEqual(["/opt/lucid/runtimes/bun", "--config=/opt/lucid/repo/harness/omp/empty_bunfig.toml", "--no-env-file", launcher]);
    expect(lucidLauncherCommand({ platform: "win32", bunBin: "C:\\L\\bun.exe", launcher: "C:\\L\\harness\\launcher\\lucid_acp.ts", exists: () => true })).toEqual(["C:\\L\\bun.exe", "--config=C:\\L\\harness\\omp\\empty_bunfig.toml", "--no-env-file", "C:\\L\\harness\\launcher\\lucid_acp.ts"]);
    expect(cmd({ bunBin: undefined })).toBeNull();
    expect(cmd({ bunBin: "bun" })).toBeNull(); // PATH lookup is exactly what the launcher must not depend on
    expect(cmd({ exists: (p) => p !== launcher })).toBeNull();
    expect(cmd({ launcher: "harness/launcher/lucid_acp.ts" })).toBeNull();
  });

  test("an install leaves the launcher on the gated launcher, never omp's plain one", async () => {
    const f = fake();
    const r = await installRelayHost(f.deps, USER);
    expect(r.ok).toBe(true);
    expect(f.files.get(f.P.join(lucidHostDir(f.deps), "native-host"))).toBe(launcherText("linux", f.hostCmd!));
    // omp's own launcher is gone, so omp's version sync (which only repoints while it exists) cannot ungate the host
    expect(f.files.has(f.P.join(hostDir(f.deps), "native-host"))).toBe(false);
    for (const m of browserManifestFiles(f.deps)) expect(parseManifest(f.files.get(m)!)?.launcher).toBe(f.P.join(lucidHostDir(f.deps), "native-host"));
    expect(r.status.launcherGated).toBe(true);
    expect(r.status.state).toBe("ready");
  });

  test("without LUCID's bun and gated launcher nothing is left half-done: the install reports it", async () => {
    const hostOnly = fake({ writable: false, hostCommand: null });
    const r = await installRelayHost(hostOnly.deps, { mode: "user", extensionDir: "/srv/relay-ext", managed: true });
    expect(r.ok).toBe(false);
    expect(r.message).toContain("gated launcher");
    expect(hostOnly.writes).toEqual([]);
    const viaOmp = fake({ hostCommand: null });
    const r2 = await installRelayHost(viaOmp.deps, USER);
    expect(r2.ok).toBe(false); // omp's plain launcher is there, and LUCID says it could not gate it
    expect(r2.status.launcherGated).toBe(false);
  });

  test("loading into Chrome drops --no-chrome", async () => {
    const f = fake();
    await installRelayHost(f.deps, USER, { loadIntoChrome: true });
    expect(installRuns(f.runs)[0]).not.toContain("--no-chrome");
  });

  test("a policy folder wins over the requested one", async () => {
    const f = fake();
    await installRelayHost(f.deps, { mode: "user", extensionDir: "/srv/relay-ext", managed: true }, { extensionDir: "/home/u/other" });
    expect(installRuns(f.runs)[0]).toContain("/srv/relay-ext");
  });

  test("with no resolved omp (a bare name) nothing is installed", async () => {
    const f = fake();
    f.deps.ompBin = () => "omp";
    await expect(installRelayHost(f.deps, USER)).rejects.toBeInstanceOf(RelayInstallRefused);
    expect(f.runs).toEqual([]);
  });

  test("a relative folder is refused", async () => {
    const f = fake();
    await expect(installRelayHost(f.deps, USER, { extensionDir: "relative/ext" })).rejects.toBeInstanceOf(RelayInstallRefused);
    expect(f.runs).toEqual([]);
  });

  test("a failed omp install resolves not-ok with omp's output, and registers nothing itself", async () => {
    const f = fake({ installExit: 3 });
    const r = await installRelayHost(f.deps, USER);
    expect(r.ok).toBe(false);
    expect(r.how).toBeNull();
    expect(r.detail).toContain("boom");
    expect(f.writes).toEqual([]);
  });

  test("a failed install that had registered omp's own launcher leaves the host on the gated one", async () => {
    const f = fake({ installExit: 3, halfInstall: true });
    const r = await installRelayHost(f.deps, USER);
    expect(r.ok).toBe(false);
    expect(r.how).toBeNull();
    expect(r.message).toContain("exit 3");
    expect(r.status.launcherGated).toBe(true);
  });

  test("a running install counts as work that a restart would cut off", async () => {
    const f = fake();
    const during: boolean[] = [];
    const run = f.deps.run;
    f.deps.run = async (argv, ms) => { during.push(relayInstallRunning()); return run(argv, ms); };
    expect(relayInstallRunning()).toBe(false);
    await installRelayHost(f.deps, USER);
    expect(during).toContain(true);
    expect(relayInstallRunning()).toBe(false);
  });
});

describe("status", () => {
  test("nothing registered: unregistered, no launcher, the default folder's id", async () => {
    const f = fake();
    const s = await relayHostStatus(f.deps, USER);
    expect(s.supported).toBe(true);
    expect(s.registered).toBe(false);
    expect(s.state).toBe("unregistered");
    expect(s.manifestPath).toBeNull();
    expect(s.launcherTarget).toBeNull();
    expect(s.launcherGated).toBeNull();
    expect(s.extensionDir).toBe(defaultExtensionDir(f.deps));
    expect(s.extensionId).toMatch(/^[a-p]{32}$/);
  });

  test("registered with the gated launcher, the extension installed and admitted: ready", async () => {
    const f = fake();
    await installRelayHost(f.deps, USER);
    const s = await relayHostStatus(f.deps, USER);
    expect(s.registered).toBe(true);
    expect(s.state).toBe("ready");
    expect(s.problems).toEqual([]);
    expect(s.launcherTarget).toEqual(f.hostCmd);
    expect(s.launcherGated).toBe(true);
    expect(s.allowedExtensionIds).toEqual([s.extensionId]);
    expect(s.extensionIdAllowed).toBe(true);
    expect(s.extensionInstalled).toBe(true);
  });

  test("a launcher omp rewrote (plain omp, even LUCID's own copy) is flagged: its panel sessions would be ungated", async () => {
    for (const plain of [["/usr/local/bin/omp"], fake().ompOwn]) {
      const f = fake();
      await installRelayHost(f.deps, USER);
      f.files.set(f.P.join(lucidHostDir(f.deps), "native-host"), launcherText("linux", plain));
      const s = await relayHostStatus(f.deps, USER);
      expect(s.registered).toBe(true);
      expect(s.launcherTarget).toEqual(plain);
      expect(s.launcherGated).toBe(false);
      expect(s.state).toBe("needs-repair");
      expect(s.problems.join(" ")).toContain("gated launcher");
    }
  });

  test("only the exact gated argv counts", () => {
    const gated = ["/opt/lucid/runtimes/bun", "/opt/lucid/repo/harness/launcher/lucid_acp.ts"];
    expect(launcherGated(gated, gated, "linux")).toBe(true);
    expect(launcherGated(["omp"], gated, "linux")).toBe(false);
    expect(launcherGated([gated[0]!], gated, "linux")).toBe(false);
    expect(launcherGated([...gated].reverse(), gated, "linux")).toBe(false);
    expect(launcherGated(gated, null, "linux")).toBe(false); // nothing to compare with is never gated
  });

  test("a launcher that is not an omp native-host launcher has no target", async () => {
    const f = fake();
    await installRelayHost(f.deps, USER);
    f.files.set(f.P.join(lucidHostDir(f.deps), "native-host"), "#!/bin/sh\necho hello\n");
    const s = await relayHostStatus(f.deps, USER);
    expect(s.launcherTarget).toBeNull();
    expect(s.state).toBe("needs-repair");
  });

  test("a manifest that does not admit the folder's id needs repair", async () => {
    const f = fake();
    await installRelayHost(f.deps, USER);
    expect((await relayHostStatus(f.deps, USER)).extensionIdAllowed).toBe(true);
    for (const m of browserManifestFiles(f.deps)) f.files.set(m, manifestText(f.P.join(hostDir(f.deps), "native-host"), ["a".repeat(32)]));
    const s = await relayHostStatus(f.deps, USER);
    expect(s.extensionIdAllowed).toBe(false);
    expect(s.state).toBe("needs-repair");
    expect(s.allowedExtensionIds).toEqual(["a".repeat(32)]);
  });

  test("live endpoints are the records whose process is alive, on loopback", async () => {
    const dir = path.posix.join(hostDir({ platform: "linux", home: "/home/u", env: {} }), "endpoints");
    const f = fake({ files: { [path.posix.join(dir, "4242-51234")]: "", [path.posix.join(dir, "999-40000")]: "", [path.posix.join(dir, "junk")]: "" }, alive: [4242] });
    const s = await relayHostStatus(f.deps, USER);
    expect(s.endpoints).toEqual(["http://127.0.0.1:51234"]);
  });

  test("the policy rides along", async () => {
    const f = fake();
    expect((await relayHostStatus(f.deps, OFF)).policy).toEqual(OFF);
  });

  test("an unsupported platform is reported, not guessed at", async () => {
    const f = fake({ platform: "freebsd" });
    const s = await relayHostStatus(f.deps, USER);
    expect(s.supported).toBe(false);
    expect(s.state).toBe("unsupported");
  });

  describe("Windows (registry)", () => {
    test("the HKCU default value names the manifest; no key means unregistered", async () => {
      const none = fake({ platform: "win32" });
      expect((await relayHostStatus(none.deps, USER)).state).toBe("unregistered");
      expect(none.runs[0]).toEqual([REG, "query", RELAY_REG_KEY, "/ve"]);

      const f = fake({ platform: "win32" });
      await installRelayHost(f.deps, USER);
      const s = await relayHostStatus(f.deps, USER);
      expect(s.registered).toBe(true);
      expect(s.manifestPath).toBe(f.reg());
      expect(s.launcherTarget).toEqual(f.hostCmd);
      expect(s.state).toBe("ready");
    });

    test("a foreign launcher omp wrote is repaired to the gated launcher", async () => {
      const f = fake({ platform: "win32", installCommand: ["C:\\Users\\u\\.bun\\bin\\omp.exe"] });
      const r = await installRelayHost(f.deps, USER);
      expect(r.status.launcherTarget).toEqual(f.hostCmd);
      expect(r.status.state).toBe("ready");
      expect(f.runs.some((x) => x[0] === REG && x[1] === "add")).toBe(true);
    });

    test("paths compare case-insensitively and normalized on Windows; a sibling folder does not match", () => {
      const gated = ["C:\\Lucid\\resources\\runtimes\\bun.exe", "C:\\Lucid\\resources\\repo\\harness\\launcher\\lucid_acp.ts"];
      expect(launcherGated(["C:\\LUCID\\resources\\runtimes\\bun.exe", "c:/lucid/resources/repo/harness/launcher/lucid_acp.ts"], gated, "win32")).toBe(true);
      expect(launcherGated(["C:\\Lucid\\resources-evil\\runtimes\\bun.exe", gated[1]!], gated, "win32")).toBe(false);
    });
  });
});

describe("the managed policy gate", () => {
  test("off refuses the install, says why, and touches nothing", async () => {
    const f = fake();
    const err = await installRelayHost(f.deps, OFF).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(RelayInstallRefused);
    expect(err instanceof Error ? err.message : "").toContain("organization");
    expect(f.runs).toEqual([]);
    expect(f.writes).toEqual([]);
  });

  test("off also stops auto registration and Chrome loading", async () => {
    const f = fake();
    expect(await autoRegisterRelayHost(f.deps, OFF)).toEqual({ ran: false, reason: "policy is off" });
    await expect(installRelayHost(f.deps, OFF, { loadIntoChrome: true })).rejects.toBeInstanceOf(RelayInstallRefused);
    expect(f.runs).toEqual([]);
  });

  test("user (the default) never registers at start; only auto does", async () => {
    const f = fake();
    expect(await autoRegisterRelayHost(f.deps, USER)).toEqual({ ran: false, reason: "not installed" });
    expect(installRuns(f.runs)).toEqual([]);
    expect(f.writes).toEqual([]);
  });

  test("user: a host the user installed is repaired at start once omp's own install pointed it back at plain omp", async () => {
    const f = fake();
    await installRelayHost(f.deps, USER);
    expect(await autoRegisterRelayHost(f.deps, USER)).toEqual({ ran: false, reason: "already registered" });
    await f.deps.run([f.omp, "browser-relay", "install", "--dir", defaultExtensionDir(f.deps)]); // someone ran omp's own install
    const installs = installRuns(f.runs).length;
    const r = await autoRegisterRelayHost(f.deps, USER);
    expect(r.ran).toBe(true);
    expect(installRuns(f.runs).length).toBe(installs + 1); // omp's install runs again, so its sync stamp is current
    expect((await relayHostStatus(f.deps, USER)).launcherGated).toBe(true);
  });
});

describe("auto registration", () => {
  test("an install beside the installed LUCID registers no host, repairs none and offers none", async () => {
    const f = fake();
    const beside = { ...f.deps, beside: true };
    expect(await autoRegisterRelayHost(beside, AUTO)).toEqual({ ran: false, reason: "left to the installed LUCID" });
    await installRelayHost(f.deps, USER); // the installed LUCID did
    await f.deps.run([f.omp, "browser-relay", "install", "--dir", defaultExtensionDir(f.deps)]); // and the host now needs a repair
    const [runs, writes] = [f.runs.length, f.writes.length];
    for (const policy of [USER, AUTO]) {
      expect((await autoRegisterRelayHost(beside, policy)).ran).toBe(false);
      await expect(installRelayHost(beside, policy)).rejects.toThrow(BESIDE);
      expect(await relayHostStatus(beside, policy)).toMatchObject({ supported: false, state: "unsupported", note: BESIDE });
    }
    expect([f.runs.length, f.writes.length]).toEqual([runs, writes]);
    expect((await autoRegisterRelayHost(f.deps, USER)).ran).toBe(true); // the installed LUCID still repairs it
  });

  test("registers once, then is idempotent: no child process and no write the second time", async () => {
    const f = fake();
    const first = await autoRegisterRelayHost(f.deps, AUTO);
    expect(first.ran).toBe(true);
    expect(first.result?.ok).toBe(true);
    expect(first.result?.status.state).toBe("ready");
    expect(installRuns(f.runs)).toHaveLength(1);
    expect(installRuns(f.runs)[0]).toContain("--no-chrome"); // auto never restarts the user's Chrome

    const runs = f.runs.length;
    const writes = f.writes.length;
    const second = await autoRegisterRelayHost(f.deps, AUTO);
    expect(second).toEqual({ ran: false, reason: "already registered" });
    expect(f.runs.length).toBe(runs);
    expect(f.writes.length).toBe(writes);
  });

  test("on Windows the second start only reads the registry", async () => {
    const f = fake({ platform: "win32" });
    await autoRegisterRelayHost(f.deps, AUTO);
    const before = f.runs.length;
    const second = await autoRegisterRelayHost(f.deps, AUTO);
    expect(second.ran).toBe(false);
    expect(f.runs.slice(before).every((r) => r[0] === REG && r[1] === "query")).toBe(true);
    expect(installRuns(f.runs)).toHaveLength(1);
  });

  test("a launcher that drifted to another omp is repaired on the next start", async () => {
    const f = fake();
    await autoRegisterRelayHost(f.deps, AUTO);
    await f.deps.run(["/usr/local/bin/omp", "browser-relay", "install", "--dir", defaultExtensionDir(f.deps)]);
    const again = await autoRegisterRelayHost(f.deps, AUTO);
    expect(again.ran).toBe(true);
    expect((await relayHostStatus(f.deps, AUTO)).launcherGated).toBe(true);
  });
});

describe("repair of a foreign launcher after omp's own install", () => {
  test("rewrites the launcher to the gated launcher, keeping the admitted ids", async () => {
    const f = fake({ installCommand: ["/usr/local/bin/omp"] });
    const r = await installRelayHost(f.deps, USER);
    expect(r.ok).toBe(true);
    expect(r.how).toBe("omp");
    expect(f.files.get(f.P.join(lucidHostDir(f.deps), "native-host"))).toBe(launcherText("linux", f.hostCmd!));
    expect(r.status.launcherGated).toBe(true);
    expect(r.status.allowedExtensionIds).toEqual([r.extensionId]);
    expect(r.status.state).toBe("ready");
  });
});

describe("a folder that is not writable (an administrator's read-only extension)", () => {
  test("runs no omp install; writes the host for the gated launcher, admitting the existing ids plus the folder's", async () => {
    const dir = "/srv/relay-ext";
    const policy: BrowserRelayPolicy = { mode: "user", extensionDir: dir, managed: true };
    const f = fake({ writable: false, files: { [path.posix.join(dir, "manifest.json")]: "{}" } });
    const existing = "b".repeat(32);
    for (const m of browserManifestFiles(f.deps)) f.files.set(m, manifestText(f.P.join(hostDir(f.deps), "native-host"), [existing]));
    const r = await installRelayHost(f.deps, policy);
    expect(installRuns(f.runs)).toEqual([]);
    expect(r.ok).toBe(true);
    expect(r.how).toBe("host-only");
    expect(r.extensionId).toBe(extensionIdForPath(dir, "linux"));
    expect(r.status.allowedExtensionIds).toEqual([existing, r.extensionId].sort());
    expect(f.files.get(f.P.join(lucidHostDir(f.deps), "native-host"))).toBe(launcherText("linux", f.hostCmd!));
    expect(r.status.state).toBe("ready");
  });

  test("on Windows it registers the manifest in HKCU with reg.exe", async () => {
    const dir = "D:\\relay-ext";
    const policy: BrowserRelayPolicy = { mode: "user", extensionDir: dir, managed: true };
    const f = fake({ platform: "win32", writable: false, files: { [path.win32.join(dir, "manifest.json")]: "{}" } });
    const r = await installRelayHost(f.deps, policy);
    const add = f.runs.find((x) => x[0] === REG && x[1] === "add");
    expect(add).toEqual([REG, "add", RELAY_REG_KEY, "/ve", "/t", "REG_SZ", "/d", f.reg()!, "/f"]);
    expect(f.reg()).toBe(`C:\\Users\\u\\.omp\\browser-relay\\lucid\\${RELAY_HOST_NAME}.json`);
    expect(r.how).toBe("host-only");
    expect(r.status.state).toBe("ready");
    expect(r.extensionId).toBe(extensionIdForPath(dir, "win32"));
  });

  test("a folder with no extension in it still registers the host and says what is missing", async () => {
    const f = fake({ writable: false });
    const r = await installRelayHost(f.deps, { mode: "user", extensionDir: "/srv/empty", managed: true });
    expect(r.ok).toBe(true);
    expect(r.status.state).toBe("needs-repair");
    expect(r.message).toContain("no extension");
  });
});

describe("parsers", () => {
  test("parseRegDefault reads the default value however the name is localized", () => {
    expect(parseRegDefault("\r\nHKEY_CURRENT_USER\\Software\\Google\\Chrome\\NativeMessagingHosts\\sh.omp.browser\r\n    (Default)    REG_SZ    C:\\Users\\u\\.omp\\browser-relay\\sh.omp.browser.json\r\n")).toBe("C:\\Users\\u\\.omp\\browser-relay\\sh.omp.browser.json");
    expect(parseRegDefault("    (Standard)    REG_SZ    C:\\x y\\m.json\r\n")).toBe("C:\\x y\\m.json");
    expect(parseRegDefault("    <NO NAME>    REG_SZ    C:\\m.json")).toBe("C:\\m.json");
    expect(parseRegDefault("ERROR: The system was unable to find the specified registry key or value.")).toBeNull();
    expect(parseRegDefault("    Other    REG_DWORD    0x1")).toBeNull();
  });

  test("a launcher round-trips on both platforms, including spaces, quotes and percent signs", () => {
    const win = ["C:\\Program Files\\Lucid 100%\\omp.exe", "--x"];
    const posix = ["/opt/lucid dir/it's/omp", "--x"];
    expect(parseLauncher(launcherText("win32", win), "win32")).toEqual(win);
    expect(parseLauncher(launcherText("linux", posix), "linux")).toEqual(posix);
    expect(parseLauncher(launcherText("darwin", posix), "darwin")).toEqual(posix);
  });

  test("a script that is not omp's native-host launcher parses to null", () => {
    expect(parseLauncher("#!/bin/sh\nexec '/usr/bin/omp' 'acp'\n", "linux")).toBeNull();
    expect(parseLauncher("@echo off\r\n\"C:\\omp.exe\" \"acp\"\r\n", "win32")).toBeNull();
    expect(parseLauncher("", "linux")).toBeNull();
    expect(parseLauncher("#!/bin/sh\nexec 'unterminated\n", "linux")).toBeNull();
  });

  test("parseManifest keeps only this host's manifest and its well-formed extension origins", () => {
    const id = "c".repeat(32);
    const m = parseManifest(JSON.stringify({ name: RELAY_HOST_NAME, path: "/x/native-host", allowed_origins: [`chrome-extension://${id}/`, "chrome-extension://short/", "https://evil.example/", 7] }));
    expect(m).toEqual({ launcher: "/x/native-host", ids: [id] });
    expect(parseManifest(JSON.stringify({ name: "other.host", path: "/x" }))).toBeNull();
    expect(parseManifest("not json")).toBeNull();
  });
});

describe("parity with omp 19", () => {
  test("extension id derivation matches omp's extensionIdForPath", () => {
    const samples: [string, NodeJS.Platform][] = [
      ["C:\\Users\\Test\\.omp\\browser-relay\\extension", "win32"],
      ["c:\\Lucid\\relay", "win32"],
      ["/home/test/.omp/browser-relay/extension", "linux"],
      ["/Users/test/Library/\u00dcn\u00ef/ext", "darwin"],
    ];
    for (const [p, platform] of samples) {
      expect(extensionIdForPath(p, platform)).toBe(ompExtensionIdForPath(p, platform));
      expect(extensionIdForPath(p, platform)).toMatch(/^[a-p]{32}$/);
    }
    // the drive letter's case does not change the id; the folder's case does
    expect(extensionIdForPath("c:\\Lucid\\relay", "win32")).toBe(extensionIdForPath("C:\\Lucid\\relay", "win32"));
    expect(extensionIdForPath("C:\\Lucid\\relay", "win32")).not.toBe(extensionIdForPath("C:\\lucid\\relay", "win32"));
  });

  test("a fixed folder gives a fixed id: the same on every machine", async () => {
    const deps = { platform: "win32" as const, realpath: async (p: string) => p };
    const a = await unpackedExtensionId(deps, "C:\\ProgramData\\LucidAgentIDE\\relay-extension");
    const b = await unpackedExtensionId(deps, "c:\\ProgramData\\LucidAgentIDE\\relay-extension\\");
    expect(a).toBe(b);
    expect(a).toBe(ompExtensionIdForPath("C:\\ProgramData\\LucidAgentIDE\\relay-extension", "win32"));
  });

  test("macOS and Linux derive the id from the real path (symlinks resolved)", async () => {
    const id = await unpackedExtensionId({ platform: "linux", realpath: async () => "/real/ext" }, "/link/ext");
    expect(id).toBe(extensionIdForPath("/real/ext", "linux"));
  });

  test("the host folder is the one omp's install registry lives in", () => {
    expect(hostDir({ platform: process.platform, home: homedir(), env: process.env })).toBe(path.dirname(getBrowserRelayInstallRegistryFile()));
  });

  test("the launcher and manifest are what omp's own writeRelayNativeHost writes, in the same places", async () => {
    const root = mkdtempSync(path.join(tmpdir(), "lucid-brh-"));
    try {
      const platform = process.platform;
      const command = platform === "win32" ? ["C:\\Lucid 100%\\omp.exe"] : ["/opt/lucid dir/it's/omp"];
      const ids = [extensionIdForPath(path.join(root, "a"), platform), extensionIdForPath(path.join(root, "b"), platform)];
      const dir = path.join(root, "host");
      const home = path.join(root, "home");
      const targets = await writeRelayNativeHost(ids, { platform, dir, home, command });
      const launcher = path.join(dir, platform === "win32" ? "native-host.cmd" : "native-host");
      expect(readFileSync(launcher, "utf8")).toBe(launcherText(platform, command));
      expect(readFileSync(targets[0]!, "utf8")).toBe(manifestText(launcher, ids));
      expect(parseLauncher(readFileSync(launcher, "utf8"), platform)).toEqual(command);
      expect(parseManifest(readFileSync(targets[0]!, "utf8"))).toEqual({ launcher, ids: [...ids].sort() });
      if (platform !== "win32") expect(browserManifestFiles({ platform, home, env: {} })).toEqual(targets);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("the real machine", () => {
  const real = () => realRelayHostDeps({ home: homedir(), ompBin: () => "omp", hostCommand: () => null });

  test("only a plain file of a normal size is read", async () => {
    const root = mkdtempSync(path.join(tmpdir(), "lucid-brh-"));
    try {
      const small = path.join(root, "small");
      const large = path.join(root, "large");
      writeFileSync(small, "text");
      writeFileSync(large, "x".repeat(2 << 20));
      expect(await real().readText(small)).toBe("text");
      expect(await real().readText(large)).toBeNull();
      expect(await real().readText(root)).toBeNull();
      expect(await real().readText(path.join(root, "absent"))).toBeNull();
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test.skipIf(process.platform === "win32")("a run that is late ends with all it started", async () => {
    const root = mkdtempSync(path.join(tmpdir(), "lucid-brh-"));
    try {
      const left = path.join(root, "left");
      const result = await real().run(["/bin/sh", "-c", '(sleep 1; echo x > "$0") & echo out; wait', left], 300);
      expect(result).toMatchObject({ timedOut: true, exitCode: null, stdout: "out\n" });
      await Bun.sleep(1500); // longer than the program it started would have taken to write
      expect(existsSync(left)).toBe(false);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
