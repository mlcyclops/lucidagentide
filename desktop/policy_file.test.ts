// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_file.test.ts - P-POLICY.5 (ADR-0844): which policy source applies, how a policy file is read, and
// what a policy that cannot be used means. The cases are in fixtures/policy_cases/policy_file.json; the Rust engine
// reads the same file.
//
// Case format: `machine`, `variable` and `registry` are null (absent), {text}, {base64} or {state}. Registry text is
// `reg query <key> /s` output. `expect` is null (unmanaged), "strictest", or the settings the case is about, where
// null means the setting is absent. Optional: `path`, the source the policy is reported from, and `ignoredVariable`,
// true when the variable names a file that an administrator's source replaces.
//
// The functions under test in managed_config.ts:
//   loadPolicy({ machinePath, variablePath, registry }) -> { config, path, damaged, ignoredVariablePath }
//     variablePath is null when the variable is not set. registry is null (no policy), { text } or { unusable: true }.
//     damaged and ignoredVariablePath are a path or null.
//   readGroupPolicy(run) -> the `registry` value above. run({ timeout, maxBuffer }) returns the text of `reg query`
//     or throws what execFileSync throws.
//   managedConfig() returns the same four fields for this machine.

import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as policy from "./managed_config.ts";
import type { ManagedConfig, ManagedEgressPolicy, ManagedExecPolicy, RiskTier } from "./managed_config.ts";
import { clampEgress, clampPosture, egressVerdict, egressWhitelistEntry } from "./egress_policy.ts";
import { clampDialRow, clampExec, execManagedDeny, execVerdict, classifyCommand } from "./exec_policy.ts";
import type { WhitelistStore } from "./network_whitelist.ts";
import { installPluginFromUrl } from "./plugins/install.ts";

type Registry = { text: string } | { unusable: true } | null;
interface Loaded { config: ManagedConfig | null; path: string | null; damaged: string | null; ignoredVariablePath: string | null }
interface Seams {
  loadPolicy?: (s: { machinePath: string; variablePath: string | null; registry: Registry }) => Loaded;
  readGroupPolicy?: (run: (o: { timeout: number; maxBuffer: number }) => string) => Registry;
}
const seams = policy as unknown as Seams;
function loadPolicy(machinePath: string, variablePath: string | null, registry: Registry = null): Loaded {
  expect(seams.loadPolicy, "managed_config.ts exports loadPolicy").toBeFunction();
  return seams.loadPolicy!({ machinePath, variablePath, registry });
}

type Source = null | { text: string } | { base64: string } | { state: string };
interface Case { id: string; machine: Source; variable: Source; registry: Source; expect: null | "strictest" | Record<string, unknown>; path?: "machine" | "variable" | "registry"; ignoredVariable?: boolean }
const CASES = JSON.parse(readFileSync(join(import.meta.dir, "fixtures/policy_cases/policy_file.json"), "utf8")) as Case[];

const MIB = 1024 * 1024;
const POSIX = process.platform !== "win32";
/** File modes mean nothing on Windows, and root reads every file. */
const MODES = POSIX && process.getuid?.() !== 0;
const PLAIN = JSON.stringify({ orgName: "Example Corp" });
const deep = (): string => `{"a":${"[".repeat(100_000)}${"]".repeat(100_000)}}`;

let root = "";
let seq = 0;
beforeAll(() => { root = mkdtempSync(join(tmpdir(), "lucid-policy-file-")); });
afterAll(() => rmSync(root, { recursive: true, force: true }));
const freshDir = (): string => { const d = join(root, String(seq++)); mkdirSync(d); return d; };

function place(path: string, s: Source): void {
  if (!s) return;
  if ("text" in s) return writeFileSync(path, s.text, { mode: 0o644 });
  if ("base64" in s) return writeFileSync(path, Buffer.from(s.base64, "base64"), { mode: 0o644 });
  if (s.state === "directory") return mkdirSync(path);
  const body = s.state === "too_large" ? PLAIN.padEnd(64 * MIB + 1) : s.state === "too_deep" ? deep() : PLAIN;
  writeFileSync(path, body);
  chmodSync(path, s.state === "unreadable" ? 0o000 : s.state === "writable_by_others" ? 0o666 : 0o644);
}

function registryFor(s: Source): Registry {
  if (!s) return null;
  if ("text" in s) return { text: s.text };
  if ("state" in s && s.state === "too_deep") return { text: `k\r\n    Json    REG_SZ    ${deep()}\r\n` };
  return { unusable: true };
}

/** Can this machine set up the case's file modes? */
const runnable = (c: Case): boolean => [c.machine, c.variable].every((s) => !s || !("state" in s) || (s.state === "unreadable" ? MODES : s.state !== "writable_by_others" || POSIX));
/** The user's own whitelist, with the test host on it. */
const WHITELIST: WhitelistStore = { entries: [{ id: "e1", kind: "domain", pattern: "docs.example.com", zone: "external", scope: "always" }] };

function expectSettings(actual: unknown, want: Record<string, unknown>, at = ""): void {
  for (const [k, v] of Object.entries(want)) {
    const got = (actual as Record<string, unknown> | undefined)?.[k];
    if (v === null) expect(got, `${at}${k} is absent`).toBeUndefined();
    else if (typeof v === "object" && !Array.isArray(v)) expectSettings(got, v as Record<string, unknown>, `${at}${k}.`);
    else expect(got, `${at}${k}`).toEqual(v);
  }
}

/** Every gate refuses, asks or is locked, and every list and number has the type its readers expect. */
function expectStrictest(mc: ManagedConfig | null): void {
  expect(mc, "a policy that cannot be used still manages the app").not.toBeNull();
  const c = mc!;
  const s = c.security;
  const gates = {
    dangerExec: policy.dangerModeAllowed("exec", c),
    dangerEgress: policy.dangerModeAllowed("egress", c),
    isolation: policy.managedRequireIsolation(c),
    fips: policy.managedRequireFips(c),
    asksage: policy.managedAsksageOnly(c),
    model: policy.modelAllowed("example/some-model", c.models),
    bindLoopback: policy.authorizeRelayBind("127.0.0.1", 8790, c).ok,
    bindNetwork: policy.authorizeRelayBind("10.0.0.5", 8790, c).ok,
    connect: policy.authorizeRelayConnect("wss://relay.example.com", c).ok,
    sandboxOn: policy.managedSandboxLocksOn(c),
    foldersLocked: policy.managedSandboxFoldersLocked(c),
    folders: policy.managedSandboxFolders(c),
    attachments: policy.managedAttachmentPolicy(c).enabled,
    relayHost: policy.managedBrowserRelay(c).mode,
    jobs: policy.managedJobsPolicy(c),
    jobAuto: policy.jobAutoAllowed(c),
    lanes: policy.managedFleetMaxLanes(c),
    update: policy.resolveUpdatePolicy(c),
    locks: policy.managedLocks(c),
    dial: clampDialRow("T4", s?.loop?.maxAutoTier),
    execTier: s?.exec?.maxAutoTier,
    agentNames: c.features?.agentNames,
  };
  expect(gates).toEqual({
    dangerExec: false, dangerEgress: false, isolation: true, fips: true, asksage: true, model: false,
    bindLoopback: false, bindNetwork: false, connect: false, sandboxOn: true, foldersLocked: true,
    folders: { read: [], readWrite: [] }, attachments: false, relayHost: "off",
    jobs: { enabled: false, allowExternalWake: false, externalWakeForcedOff: expect.any(Boolean), maxAutoTier: "T0", maxArmed: 0, lock: true },
    jobAuto: false, lanes: 0, update: { channel: "managed" },
    locks: { exec: true, egress: true, loop: true, models: true, collab: true },
    dial: "T0", execTier: "T0", agentNames: false,
  });
  expect(policy.managedWorkspaceRoots(c)?.length ?? 0, "folders are confined").toBeGreaterThan(0);
  expectEveryProgramAsks(s?.exec);
  expectEveryHostAsks(s?.egress);
  const lists = [c.attribution?.allowedEmailDomains, c.workspaceRoots, c.models?.allowed, c.models?.denied, s?.exec?.denylist, s?.egress?.allowedHosts, s?.egress?.deniedHosts, c.collab?.allowedRelays, c.collab?.allowedBinds];
  for (const l of lists) if (l !== undefined) expect(Array.isArray(l) && l.every((x) => typeof x === "string"), "a list setting is a list of strings").toBe(true);
  expect(c.attribution?.allowedEmailDomains?.length ?? 0, "no email domain is approved").toBeGreaterThan(0);
}

function expectEveryProgramAsks(managed: ManagedExecPolicy | undefined): void {
  const store = clampExec({ dangerMode: true, allowPrograms: ["npm", "make"] }, managed);
  for (const cmd of ["npm install", "make build", "cargo build"]) {
    expect(execVerdict(store, classifyCommand(cmd)), cmd).toBe("prompt");
    expect(execVerdict(store, classifyCommand(cmd), { turnAllowed: true }), `${cmd}, allowed for this turn`).toBe("prompt");
    expect(execVerdict(store, classifyCommand(cmd), { unattended: true }), `${cmd}, unattended`).toBe("block");
    expect(execManagedDeny({ rawInput: { command: cmd } }, store), `${cmd}, managed`).not.toBeNull();
  }
}

function expectEveryHostAsks(managed: ManagedEgressPolicy | undefined): void {
  const url = "https://docs.example.com/";
  expect(egressVerdict(clampEgress({ dangerMode: true, allowHosts: ["docs.example.com"] }, managed), url)).toBe("prompt");
  expect(clampPosture({ allowAll: true, allowWebSearch: false }, managed).allowAll).toBe(false);
  expect(egressWhitelistEntry(WHITELIST, url, managed)).toBeNull();
}

describe("policy sources (shared cases)", () => {
  for (const c of CASES) {
    test.skipIf(!runnable(c))(c.id, () => {
      const dir = freshDir();
      const machinePath = join(dir, "machine.json");
      const variablePath = join(dir, "variable.json");
      place(machinePath, c.machine);
      place(variablePath, c.variable);
      const r = loadPolicy(machinePath, c.variable ? variablePath : null, registryFor(c.registry));
      if (c.expect === null) expect(r.config).toBeNull();
      else if (c.expect === "strictest") expectStrictest(r.config);
      else { expect(r.config).not.toBeNull(); expectSettings(r.config, c.expect); }
      if (c.expect === "strictest") expect(r.damaged).toContain(c.path === "machine" ? machinePath : c.path === "variable" ? variablePath : "LucidAgentIDE");
      else expect(r.damaged).toBeNull();
      if (c.path === "registry") expect(r.path).toContain("LucidAgentIDE");
      else if (c.path) expect(r.path).toBe(c.path === "machine" ? machinePath : variablePath);
      expect(r.ignoredVariablePath).toBe(c.ignoredVariable ? variablePath : null);
    });
  }
});

describe("policy sources (paths)", () => {
  test("a variable naming a file that does not exist is not a policy, and is not reported as ignored", () => {
    const dir = freshDir();
    const none = { config: null, path: null, damaged: null, ignoredVariablePath: null };
    expect(loadPolicy(join(dir, "none.json"), join(dir, "missing.json"))).toEqual(none);
    writeFileSync(join(dir, "file"), "x");
    if (POSIX) expect(loadPolicy(join(dir, "none.json"), join(dir, "file", "below.json"))).toEqual(none); // ENOTDIR
    writeFileSync(join(dir, "machine.json"), PLAIN, { mode: 0o644 });
    expect(loadPolicy(join(dir, "machine.json"), join(dir, "missing.json")).ignoredVariablePath).toBeNull();
  });

  test("a variable naming the machine file itself is not reported as ignored", () => {
    const p = join(freshDir(), "machine.json");
    writeFileSync(p, PLAIN, { mode: 0o644 });
    const r = loadPolicy(p, p);
    expect(r.config?.orgName).toBe("Example Corp");
    expect(r.ignoredVariablePath).toBeNull();
  });

  test("a policy file of exactly 64 MiB is read", () => {
    const p = join(freshDir(), "machine.json");
    writeFileSync(p, PLAIN.padEnd(64 * MIB), { mode: 0o644 });
    expect(loadPolicy(p, null).config?.orgName).toBe("Example Corp");
  });

  test.skipIf(!POSIX)("a file writable by its group only is not usable", () => {
    const p = join(freshDir(), "machine.json");
    writeFileSync(p, PLAIN);
    chmodSync(p, 0o664);
    expectStrictest(loadPolicy(p, null).config);
  });

  test.skipIf(!POSIX)("a link that leads to itself is present and cannot be used", () => {
    const p = join(freshDir(), "machine.json");
    symlinkSync(p, p);
    expectStrictest(loadPolicy(p, null).config);
  });

  test.skipIf(!MODES)("a file in a folder that may not be searched is present and cannot be used", () => {
    const dir = freshDir();
    const p = join(dir, "machine.json");
    writeFileSync(p, PLAIN, { mode: 0o644 });
    chmodSync(dir, 0o000);
    try { expectStrictest(loadPolicy(p, null).config); } finally { chmodSync(dir, 0o755); }
  });
});

describe("readGroupPolicy", () => {
  const TEXT = "k\r\n    OrgName    REG_SZ    Example Corp\r\n";
  const failed = (props: Record<string, unknown>): Error => Object.assign(new Error("reg query failed"), { status: null, signal: null, stdout: "", ...props });
  const calls: { timeout: number; maxBuffer: number }[] = [];
  function read(...answers: (string | Error)[]): Registry {
    expect(seams.readGroupPolicy, "managed_config.ts exports readGroupPolicy").toBeFunction();
    calls.length = 0;
    return seams.readGroupPolicy!((o) => {
      calls.push(o);
      const a = answers[calls.length - 1];
      if (a === undefined) throw new Error("called more often than expected");
      if (a instanceof Error) throw a;
      return a;
    });
  }

  test("the text is read once, with room for 64 MiB", () => {
    expect(read(TEXT)).toEqual({ text: TEXT });
    expect(calls).toHaveLength(1);
    expect(calls[0]!.maxBuffer).toBe(64 * MIB);
  });
  test("exit code 1 with no output is no policy", () => {
    expect(read(failed({ status: 1 }))).toBeNull();
    expect(calls).toHaveLength(1);
  });
  test("output over the cap cannot be used, and is not read again", () => {
    expect(read(failed({ code: "ENOBUFS", signal: "SIGTERM", stdout: TEXT }))).toEqual({ unusable: true });
    expect(calls).toHaveLength(1);
  });
  test("a timeout is tried once more with 15 seconds", () => {
    const late = (): Error => failed({ code: "ETIMEDOUT", signal: "SIGTERM" });
    expect(read(late(), TEXT)).toEqual({ text: TEXT });
    expect(calls).toHaveLength(2);
    expect(calls[1]!.timeout).toBe(15_000);
    expect(read(late(), failed({ status: 1 }))).toBeNull();
    expect(read(late(), late())).toEqual({ unusable: true });
    expect(calls).toHaveLength(2);
  });
});

// managedConfig() itself, with the machine file under a temp ProgramData. Off Windows a stand-in reg.exe, found through
// PATH by its full name, answers instead of the registry.
describe("managedConfig on this machine's sources", () => {
  const KEYS = ["LUCID_MANAGED_CONFIG", "ProgramData", "SystemRoot", "PATH"] as const;
  const saved = Object.fromEntries(KEYS.map((k) => [k, process.env[k]]));
  const platform = process.platform;
  afterEach(() => {
    for (const k of KEYS) { if (saved[k] === undefined) delete process.env[k]; else process.env[k] = saved[k]; }
    Object.defineProperty(process, "platform", { value: platform });
    policy.__setWindowsFoldersForTest(null);
    policy.__resetManagedCache();
  });
  function setUp(machine: string | null, variable: string | null, registry: string | null = null): { machinePath: string; variablePath: string } {
    const dir = freshDir();
    if (POSIX) {
      const exe = join(dir, "C:\\Windows\\System32\\reg.exe");
      writeFileSync(join(dir, "registry.txt"), registry ?? "");
      writeFileSync(exe, registry === null ? "#!/bin/sh\ncase \"$2\" in *LucidAgentIDE) exit 1;; esac\necho 'HKEY_LOCAL_MACHINE\\Software\\Policies\\Example'\n" : `#!/bin/sh\nexec cat '${join(dir, "registry.txt")}'\n`, { mode: 0o755 });
      process.env.PATH = `${dir}:${saved.PATH}`;
      delete process.env.SystemRoot;
      Object.defineProperty(process, "platform", { value: "win32" });
    }
    process.env.ProgramData = dir;
    policy.__setWindowsFoldersForTest({ programData: dir, windows: "C:\\Windows" });
    const machinePath = join(dir, "LucidAgentIDE", "managed-config.json");
    const variablePath = join(dir, "variable.json");
    mkdirSync(join(dir, "LucidAgentIDE"));
    if (machine !== null) writeFileSync(machinePath, machine);
    if (variable !== null) { writeFileSync(variablePath, variable); process.env.LUCID_MANAGED_CONFIG = variablePath; } else delete process.env.LUCID_MANAGED_CONFIG;
    policy.__resetManagedCache();
    return { machinePath, variablePath };
  }
  const ADMIN = JSON.stringify({ orgName: "Example Corp", security: { exec: { requireIsolation: true } } });

  test("no source: unmanaged", () => {
    setUp(null, null);
    expect(policy.managedConfig().config).toBeNull();
    expect(policy.managedPolicyDamaged()).toBeNull();
  });
  test("only the variable: its file is the policy", () => {
    const { variablePath } = setUp(null, ADMIN);
    expect(policy.managedConfig()).toMatchObject({ config: JSON.parse(ADMIN), path: variablePath });
  });
  test("the machine file wins over the variable, and the file that is not used is named", () => {
    const { machinePath, variablePath } = setUp(ADMIN, "{}");
    const r = policy.managedConfig() as Loaded;
    expect(r.config).toEqual(JSON.parse(ADMIN));
    expect(r.path).toBe(machinePath);
    expect(r.ignoredVariablePath).toBe(variablePath);
    expect(policy.managedPolicyDamaged()).toBeNull();
  });
  test.skipIf(!POSIX)("Group Policy wins over the variable", () => {
    const { variablePath } = setUp(null, "{\"security\":{\"exec\":{\"requireIsolation\":false}}}", "k\r\n    ExecRequireIsolation    REG_DWORD    0x1\r\n");
    const r = policy.managedConfig() as Loaded;
    expect(policy.managedRequireIsolation(r.config)).toBe(true);
    expect(r.ignoredVariablePath).toBe(variablePath);
  });
  test.skipIf(!POSIX)("Group Policy text over 1 MiB is read", () => {
    setUp(null, null, `k\r\n    Note    REG_SZ    ${"x".repeat(2 * MIB)}\r\n    ExecRequireIsolation    REG_DWORD    0x1\r\n`);
    expect(policy.managedRequireIsolation()).toBe(true);
  });
  test("a policy that cannot be used is the strictest policy for every gate, and is named", () => {
    const { variablePath } = setUp(null, "{ not json");
    expectStrictest(policy.managedConfig().config);
    expect(policy.managedPolicyDamaged()).toBe(variablePath);
    expect(policy.authorizeRelayBind("10.0.0.5", 8790).ok).toBe(false);
    expect(policy.emailDomainAllowed("user@example.com")).toBe(false);
    expect(policy.managedRequireFipsBy().length).toBeGreaterThan(0);
  });
  test("an unusable machine file adds the FIPS requirement on its own", () => {
    setUp("{ not json", "{\"security\":{\"crypto\":{\"requireFips\":false}}}");
    expect(policy.managedRequireFipsBy().some((s) => s.includes("machine policy file"))).toBe(true);
  });
  test("the variable's file still adds the FIPS requirement beside a machine file", () => {
    setUp(ADMIN, "{\"security\":{\"crypto\":{\"requireFips\":true}}}");
    expect(policy.managedRequireFipsBy().some((s) => s.includes("LUCID_MANAGED_CONFIG"))).toBe(true);
  });

  test.skipIf(!POSIX)("a named pipe is answered at once, with the strictest policy", () => {
    const pipe = join(freshDir(), "policy.json");
    expect(spawnSync("mkfifo", ["-m", "644", pipe]).status).toBe(0);
    const code = `import { managedConfig, dangerModeAllowed } from ${JSON.stringify(join(import.meta.dir, "managed_config.ts"))};
      Object.defineProperty(process, "platform", { value: "win32" });
      console.log(JSON.stringify({ managed: managedConfig().config !== null, danger: dangerModeAllowed("exec") }));`;
    const r = spawnSync(process.execPath, ["-e", code], { encoding: "utf8", timeout: 4_000, killSignal: "SIGKILL", env: { ...process.env, LUCID_MANAGED_CONFIG: pipe, ProgramData: root } });
    expect(r.signal, "the read ended by itself").toBeNull();
    expect(JSON.parse(r.stdout)).toEqual({ managed: true, danger: false });
  }, 10_000);
});

describe("a setting of the wrong type has its strictest meaning", () => {
  const wrongList: [string, unknown][] = [["a string", "example.com"], ["an empty string", ""], ["a number", 7], ["true", true], ["false", false], ["an object", {}], ["a list with a number", ["example.com", 7]]];

  for (const [name, value] of wrongList) {
    test(`security.exec.denylist is ${name}: every program asks`, () => {
      expectEveryProgramAsks({ denylist: value as string[] });
    });
    for (const key of ["deniedHosts", "allowedHosts"] as const) {
      test(`security.egress.${key} is ${name}: every host asks`, async () => {
        const managed = { [key]: value } as ManagedEgressPolicy;
        expectEveryHostAsks(managed);
        let fetched = 0;
        const fetchImpl = (async () => { fetched++; return new Response("", { status: 404 }); }) as unknown as typeof fetch;
        const saved = process.env.LUCID_PLUGIN_LOG_PATH;
        process.env.LUCID_PLUGIN_LOG_PATH = join(root, "plugins.jsonl");
        try {
          expect(await installPluginFromUrl("https://cdn.example.com/p.zip", "example-plugin", { fetchImpl, managedEgress: managed, record: () => {}, root })).toMatchObject({ ok: false, gate: "download" });
        } finally { if (saved === undefined) delete process.env.LUCID_PLUGIN_LOG_PATH; else process.env.LUCID_PLUGIN_LOG_PATH = saved; }
        expect(fetched).toBe(0);
      });
    }
    test(`collab.allowedRelays is ${name}: no relay is approved`, () => {
      expect(policy.authorizeRelayConnect("wss://relay.example.org", { collab: { allowedRelays: value as string[] } }).ok).toBe(false);
    });
    test(`collab.allowedBinds is ${name}: only this machine may bind`, () => {
      const mc = { collab: { allowedBinds: value as string[] } };
      expect(policy.authorizeRelayBind("10.0.0.5", 8790, mc).ok).toBe(false);
      expect(policy.authorizeRelayBind("127.0.0.1", 8790, mc).ok).toBe(true);
    });
  }

  for (const value of ["T9", "t2", "", 2, true, ["T2"], {}]) {
    test(`maxAutoTier ${JSON.stringify(value)}: nothing runs by itself`, () => {
      const tier = value as RiskTier;
      expect(clampDialRow("T4", tier)).toBe("T0");
      expect(policy.clampToManaged("T3", tier)).toBe("T0");
      expect(policy.jobAutoAllowed({ security: { loop: { maxAutoTier: tier } } })).toBe(false);
    });
  }

  test("a Group Policy tier that is not a tier is T0", () => {
    const mc = policy.parseRegistryPolicy("k\r\n    ExecMaxAutoTier    REG_SZ    T9\r\n    LoopMaxAutoTier    REG_SZ    T9\r\n");
    expect(policy.clampToManaged("T3", mc?.security?.exec?.maxAutoTier)).toBe("T0");
    expect(clampDialRow("T4", mc?.security?.loop?.maxAutoTier)).toBe("T0");
    expect(policy.jobAutoAllowed(mc)).toBe(false);
  });

  test("settings that are absent or of the right type keep their meaning", () => {
    expect(clampDialRow("T4", undefined)).toBe("T4");
    expect(policy.clampToManaged("T3", undefined)).toBe("T3");
    expect(policy.authorizeRelayConnect("wss://relay.example.org", { collab: { allowedRelays: [] } }).ok).toBe(true);
    expect(clampPosture({ allowAll: true, allowWebSearch: false }, { deniedHosts: ["docs.example.com"], allowedHosts: [] }).allowAll).toBe(true);
    expect(egressWhitelistEntry(WHITELIST, "https://docs.example.com/", { deniedHosts: ["other.example.com"], allowedHosts: ["docs.example.com"] })?.id).toBe("e1");
    const store = clampExec({ dangerMode: true }, { denylist: ["npm"] });
    expect(execVerdict(store, classifyCommand("npm install"))).toBe("prompt");
    expect(execVerdict(store, classifyCommand("make build"))).toBe("allow");
  });
});
