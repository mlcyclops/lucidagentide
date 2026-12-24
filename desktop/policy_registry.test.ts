// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_registry.test.ts - P-POLICY.5 (ADR-0844): how the Group Policy key is asked for. reg.exe answers first;
// "not there" counts once the parent key answers; PowerShell is asked when reg.exe cannot answer; no answer from
// either is a source that cannot be used. The parsing is in policy_settings.test.ts and managed_config.test.ts.

import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { __resetManagedCache, __setWindowsFoldersForTest, managedConfig, managedPolicyNow, parseRegistryPolicy, policyQueryScript, readRegistryPolicy, STRICTEST_POLICY, type GroupPolicyText } from "./managed_config.ts";
import { powershellExe, system32Exe } from "./exe_path.ts";

const KEY = "HKLM\\Software\\Policies\\LucidAgentIDE";
const PARENT = "HKLM\\Software\\Policies";
const VALUES = `\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    OrgName    REG_SZ    Example Corp\r\n`;
const OTHERS = "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\Example\r\n";
const PRESENT = `${VALUES}LUCID-POLICY present\r\n`;
const ABSENT = "LUCID-POLICY absent\r\n";
const fail = (props: Record<string, unknown>): Error => Object.assign(new Error("no answer"), { status: null, stdout: "", ...props });
const NOT_THERE = fail({ status: 1 });
const NO_START = fail({ code: "ENOENT" });
const LATE = fail({ code: "ETIMEDOUT" });

type Answer = string | Error;
function ask(a: { key: Answer; parent?: Answer; powershell?: Answer }): { result: GroupPolicyText; calls: string[] } {
  const calls: string[] = [];
  const give = (who: string, answer: Answer | undefined, timeout: number): string => {
    calls.push(`${who} ${timeout}`);
    if (answer === undefined) throw new Error(`${who} was not expected to be asked`);
    if (answer instanceof Error) throw answer;
    return answer;
  };
  const result = readRegistryPolicy({
    reg: (key, o) => give(key === KEY ? "key" : key === PARENT ? "parent" : key, key === KEY ? a.key : a.parent, o.timeout),
    powershell: (o) => give("powershell", a.powershell, o.timeout),
  });
  return { result, calls };
}

describe("asking for the Group Policy key", () => {
  test("values from reg.exe are used, and nothing else is asked", () => {
    expect(ask({ key: VALUES })).toEqual({ result: { text: VALUES }, calls: ["key 4000"] });
  });
  test("not there, and the parent answers: no policy", () => {
    expect(ask({ key: NOT_THERE, parent: OTHERS })).toEqual({ result: null, calls: ["key 4000", "parent 4000"] });
  });
  test("not there, but the parent lists the key: PowerShell is asked", () => {
    const parent = `${OTHERS}HKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\LUCIDAgentIDE\r\n`;
    expect(ask({ key: NOT_THERE, parent, powershell: PRESENT }).result).toEqual({ text: PRESENT });
    expect(ask({ key: NOT_THERE, parent, powershell: fail({ status: 3 }) }).result).toEqual({ unusable: true });
  });

  for (const [name, key, parent] of [
    ["reg.exe is refused (exit code 1 for every query)", NOT_THERE, NOT_THERE],
    ["reg.exe does not start", NO_START, undefined],
    ["reg.exe does not answer in time", LATE, undefined],
    ["reg.exe is refused with a message", fail({ status: 1, stdout: "refused by example\r\n" }), undefined],
    ["reg.exe ends well without naming the key", "refused by example\r\n", undefined],
    ["the parent query ends well without an answer", NOT_THERE, ""],
    ["the parent query ends well with other text", NOT_THERE, "refused by example\r\n"],
    ["the parent query does not answer in time", NOT_THERE, LATE],
  ] as [string, Answer, Answer | undefined][]) {
    describe(name, () => {
      test("PowerShell says not there: no policy", () => {
        const r = ask({ key, parent, powershell: ABSENT });
        expect(r.result).toBeNull();
        expect(r.calls.at(-1)).toBe("powershell 15000");
        expect(r.calls.filter((c) => c.startsWith("powershell"))).toHaveLength(1);
      });
      test("PowerShell has values: they are used", () => {
        expect(ask({ key, parent, powershell: PRESENT }).result).toEqual({ text: PRESENT });
      });
      test("PowerShell has no clean answer either: unusable", () => {
        for (const powershell of [NO_START, LATE, fail({ status: 3 }), fail({ status: 1, stdout: ABSENT }), "", VALUES, `${ABSENT}more\r\n`]) {
          expect(ask({ key, parent, powershell }).result).toEqual({ unusable: true });
        }
      });
    });
  }

  describe("reg.exe named the key", () => {
    const lists = `${OTHERS}HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n`;
    for (const [name, key, parent] of [
      ["in values cut short", fail({ status: 1, stdout: VALUES }), undefined],
      ["before a timeout", fail({ code: "ETIMEDOUT", stdout: VALUES }), undefined],
      ["in the parent's list", NOT_THERE, lists],
      ["in a parent's list cut short", NOT_THERE, fail({ status: 1, stdout: lists })],
    ] as [string, Answer, Answer | undefined][]) {
      test(`${name}: "not there" from PowerShell does not count, values do`, () => {
        expect(ask({ key, parent, powershell: ABSENT }).result).toEqual({ unusable: true });
        expect(ask({ key, parent, powershell: PRESENT }).result).toEqual({ text: PRESENT });
      });
    }
    test("on the first try only: it still counts", () => {
      let tries = 0;
      expect(readRegistryPolicy({
        reg: (key) => { if (key !== KEY) return OTHERS; throw tries++ ? NOT_THERE : fail({ code: "ETIMEDOUT", stdout: VALUES }); },
        powershell: () => ABSENT,
      })).toEqual({ unusable: true });
    });
    test("on the first try, and the second ends well without naming it: it still counts", () => {
      const late = (stdout: string): Error => fail({ code: "ETIMEDOUT", stdout });
      const answers = (key: Answer[], parent: Answer[], powershell: string): GroupPolicyText => readRegistryPolicy({
        reg: (k) => { const a = (k === KEY ? key : parent).shift(); if (typeof a !== "string") throw a; return a; },
        powershell: () => powershell,
      });
      for (const second of ["", "refused by example\r\n"]) {
        expect(answers([late(VALUES), second], [], ABSENT)).toEqual({ unusable: true });
        expect(answers([late(VALUES), second], [], PRESENT)).toEqual({ text: PRESENT });
      }
      for (const second of ["", OTHERS]) {
        expect(answers([NOT_THERE], [late(lists), second], ABSENT)).toEqual({ unusable: true });
        expect(answers([NOT_THERE], [late(lists), second], PRESENT)).toEqual({ text: PRESENT });
      }
    });
    test("in a name cut short: any key name in the answer to the key's own query counts", () => {
      const cut = "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\L";
      for (const key of [fail({ code: "ETIMEDOUT", stdout: cut }), cut]) {
        expect(ask({ key, powershell: ABSENT }).result).toEqual({ unusable: true });
        expect(ask({ key, powershell: PRESENT }).result).toEqual({ text: PRESENT });
      }
    });
  });

  test("a key without values is there, and is no policy", () => {
    expect(ask({ key: "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n" }).calls).toEqual(["key 4000"]);
  });

  test("output over the cap is unusable at once", () => {
    expect(ask({ key: fail({ code: "ENOBUFS" }) })).toEqual({ result: { unusable: true }, calls: ["key 4000"] });
  });
});

// The same through real child processes: stand-ins for the two programs, found through PATH by their full names.
describe.skipIf(process.platform === "win32")("with stand-in programs", () => {
  let root = "";
  let seq = 0;
  const KEYS = ["LUCID_MANAGED_CONFIG", "ProgramData", "SystemRoot", "PATH"] as const;
  const saved = Object.fromEntries(KEYS.map((k) => [k, process.env[k]]));
  const platform = process.platform;
  beforeAll(() => { root = mkdtempSync(join(tmpdir(), "lucid-policy-registry-")); });
  afterAll(() => rmSync(root, { recursive: true, force: true }));
  afterEach(() => {
    for (const k of KEYS) { if (saved[k] === undefined) delete process.env[k]; else process.env[k] = saved[k]; }
    Object.defineProperty(process, "platform", { value: platform });
    __setWindowsFoldersForTest(null);
    __resetManagedCache();
  });
  test("the fixed Windows folders come before the ones the environment names", () => {
    const dir = join(root, "folders");
    const machine = (folder: string, orgName: string): void => { mkdirSync(join(folder, "LucidAgentIDE"), { recursive: true }); writeFileSync(join(folder, "LucidAgentIDE", "managed-config.json"), JSON.stringify({ orgName }), { mode: 0o644 }); };
    const [fixed, other] = [join(dir, "fixed"), join(dir, "other")];
    const windows = `/${dir}`; // a folder that exists here and reads as fully qualified on Windows (//server/share)
    machine(fixed, "Example Corp"); machine(other, "User File");
    const tool = (windows: string, body: string): void => { writeFileSync(join(dir, system32Exe("reg.exe", { SystemRoot: windows })), `#!/bin/sh\n${body}\n`, { mode: 0o755 }); };
    tool(windows, `printf 'k\\r\\n    ExecLock    REG_DWORD    0x1\\r\\n'`); tool("D:\\Other", "exit 1");
    process.env.PATH = `${dir}:${saved.PATH}`;
    process.env.ProgramData = other; process.env.SystemRoot = "D:\\Other";
    delete process.env.LUCID_MANAGED_CONFIG;
    Object.defineProperty(process, "platform", { value: "win32" });
    __setWindowsFoldersForTest({ programData: fixed, windows });
    __resetManagedCache();
    expect(managedConfig().config).toEqual({ orgName: "Example Corp", security: { exec: { lock: true } } });
    __setWindowsFoldersForTest({ programData: join(dir, "missing"), windows });
    __resetManagedCache();
    expect(managedConfig().config?.orgName, "the environment's folder counts when the fixed one does not exist").toBe("User File");
  });
  /** Shell bodies for reg.exe and powershell.exe; null = the program does not start. Returns the live policy. */
  function live(reg: string | null, powershell: string | null): ReturnType<typeof managedConfig> {
    const dir = join(root, String(seq++));
    mkdirSync(dir);
    delete process.env.SystemRoot;
    for (const [exe, body] of [[system32Exe("reg.exe"), reg], [powershellExe(), powershell]] as const) {
      if (body === null) continue;
      writeFileSync(join(dir, exe), `#!/bin/sh\n${body}\n`);
      chmodSync(join(dir, exe), 0o755);
    }
    process.env.PATH = `${dir}:${saved.PATH}`;
    process.env.ProgramData = dir;
    delete process.env.LUCID_MANAGED_CONFIG;
    Object.defineProperty(process, "platform", { value: "win32" });
    __resetManagedCache();
    return managedConfig();
  }
  const NO_KEY = `case "$2" in *LucidAgentIDE) exit 1;; *) echo 'HKEY_LOCAL_MACHINE\\Software\\Policies\\Example';; esac`;
  const print = (text: string): string => `cat <<'EOF'\n${text}EOF`;

  test("no key: unmanaged, without PowerShell", () => {
    expect(live(NO_KEY, null).config).toBeNull();
  });
  test("reg.exe refused, PowerShell says not there: unmanaged", () => {
    expect(live("echo 'ERROR: disabled' >&2; exit 1", print(ABSENT)).config).toBeNull();
    expect(live(null, print(ABSENT)).config).toBeNull();
  });
  test("reg.exe refused, PowerShell has the values: the policy is in force", () => {
    expect(live("exit 1", print(PRESENT))).toMatchObject({ config: { orgName: "Example Corp" }, damaged: null });
  });
  test("no answer from either: the strictest policy", () => {
    expect(live("exit 1", "exit 3").config).toEqual(STRICTEST_POLICY);
    expect(live(null, null)).toMatchObject({ config: STRICTEST_POLICY, damaged: KEY });
  });
  test("a collab setting of the wrong type in the Json value is still named under a flat value over it", () => {
    live(print(`${VALUES}    Json    REG_SZ    {"collab":{"allowServe":"false"}}\n    CollabAllowedRelays    REG_SZ    relay.corp.example\n`), null);
    const now = managedPolicyNow();
    expect(now.config?.collab).toEqual({ allowServe: false, allowedRelays: ["relay.corp.example"] });
    expect(now.collabProblem).toContain("allowServe");
  });
  test("the Windows FIPS mode is read with the same reg.exe", () => {
    const dir = join(root, "fips");
    mkdirSync(dir);
    const windows = `/${dir}`;
    const tool = (folder: string, value: string): void => { writeFileSync(join(dir, system32Exe("reg.exe", { SystemRoot: folder })), `#!/bin/sh\necho '    Enabled    REG_DWORD    ${value}'\n`, { mode: 0o755 }); };
    tool(windows, "0x1"); tool("D:\\Other", "0x0");
    const code = `import { __setWindowsFoldersForTest } from ${JSON.stringify(join(import.meta.dir, "managed_config.ts"))};
      import { _forceModuleForTest, cryptoInfo } from ${JSON.stringify(join(import.meta.dir, "../harness/crypto/fips_crypto.ts"))};
      __setWindowsFoldersForTest(${JSON.stringify({ programData: dir, windows })});
      Object.defineProperty(process, "platform", { value: "win32" });
      _forceModuleForTest("bun-boringssl");
      console.log(cryptoInfo().osFipsPolicy);`;
    const env = { ...process.env, PATH: `${dir}:${saved.PATH}`, SystemRoot: "D:\\Other", LUCID_MANAGED_CONFIG: "" };
    expect(execFileSync(process.execPath, ["-e", code], { encoding: "utf8", env }).trim()).toBe("true");
  });
  test("PowerShell is started without a profile, with the query as one argument", () => {
    const log = join(root, "args");
    live(null, `for a in "$@"; do printf '%s\\n' "$a"; done > '${log}'; echo 'LUCID-POLICY absent'`);
    expect(readFileSync(log, "utf8")).toBe(`-NoLogo\n-NoProfile\n-NonInteractive\n-Command\n${policyQueryScript(KEY)}\n`);
  });
});

// Real Windows PowerShell and reg.exe on a small key every computer has, read only: both must read the same.
describe.skipIf(process.platform !== "win32")("on Windows", () => {
  const query = (key: string): string => execFileSync(powershellExe(), ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", policyQueryScript(key)], { encoding: "utf8", windowsHide: true });
  const lines = (text: string): string[] => text.split(/\r?\n/).filter((l) => /^\s+\S.*\s{4}REG_/.test(l)).map((l) => l.trim().toLowerCase()).sort();
  test("the query prints a key as reg.exe does", () => {
    const key = "HKLM\\SYSTEM\\CurrentControlSet\\Control\\ComputerName";
    const text = query(key);
    expect(text.trimEnd().endsWith("LUCID-POLICY present")).toBe(true);
    expect(lines(text).length).toBeGreaterThan(0);
    expect(lines(text)).toEqual(lines(execFileSync(system32Exe("reg.exe"), ["query", key, "/s"], { encoding: "utf8", windowsHide: true })));
  }, 60_000);
  test("a key that is not there is absent", () => {
    expect(query("HKLM\\Software\\Policies\\LucidExampleNotThere").trim()).toBe("LUCID-POLICY absent");
  }, 60_000);
});

test("the text PowerShell prints parses like reg.exe's", () => {
  const text = "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    ExecDenylist    REG_MULTI_SZ    npm\\0make\r\n    ExecLock    REG_DWORD    0x1\r\n    OrgName    REG_SZ    \r\nLUCID-POLICY present\r\n";
  expect(parseRegistryPolicy(text)).toEqual({ security: { exec: { denylist: ["npm", "make"], lock: true } } });
});
