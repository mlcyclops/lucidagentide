// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_settings.test.ts - P-POLICY.5 (ADR-0844): every known setting has its type or its strictest value once
// a policy is loaded, whichever source it came from. The sources and the reading are in policy_file.test.ts.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { attachmentRetentionDays, loadPolicy, managedMcpListed, managedRequireFipsBy, __resetManagedCache, modelAllowed, parseRegistryPolicy, readGroupPolicy, STRICTEST_POLICY, type ManagedConfig } from "./managed_config.ts";
import { clampEgress, egressVerdict } from "./egress_policy.ts";
import { clampExec, classifyCommand, denies, execVerdict } from "./exec_policy.ts";
import { ATTACH_LIMITS } from "./attach_kinds.ts";

let root = "";
beforeAll(() => { root = mkdtempSync(join(tmpdir(), "lucid-policy-settings-")); });
afterAll(() => rmSync(root, { recursive: true, force: true }));

const REG = (lines: string[]): string => ["k", ...lines.map((l) => `    ${l}`)].join("\r\n");
function load(policy: unknown, registry: string[] | null = null): ManagedConfig {
  const machinePath = join(root, "machine.json");
  writeFileSync(machinePath, typeof policy === "string" ? policy : JSON.stringify(policy), { mode: 0o644 });
  const r = loadPolicy({ machinePath, variablePath: null, registry: registry && { text: REG(registry) } });
  expect(r.config).not.toBeNull();
  return r.config!;
}

/** Every setting that has a strictest value, as [path, value]. */
function leaves(o: Record<string, unknown>, at: string[] = []): [string[], unknown][] {
  return Object.entries(o).flatMap(([k, v]): [string[], unknown][] =>
    v && typeof v === "object" && !Array.isArray(v) ? leaves(v as Record<string, unknown>, [...at, k]) : [[[...at, k], v]]);
}
const nest = (path: string[], v: unknown): Record<string, unknown> => path.reduceRight<unknown>((inner, k) => ({ [k]: inner }), v) as Record<string, unknown>;
const at = (o: unknown, path: string[]): unknown => path.reduce<unknown>((v, k) => (v as Record<string, unknown> | undefined)?.[k], o);

describe("a loaded setting has its type or its strictest value", () => {
  for (const [path, strict] of leaves(STRICTEST_POLICY)) {
    test(path.join("."), () => {
      expect(at(load(nest(path, { wrong: "type" })), path)).toEqual(strict);
      expect(at(load(nest(path, null)), path), "null means absent").toBeUndefined();
      if (path.length > 1) expect(at(load(nest(path.slice(0, -1), "wrong type")), path), "the whole section has the wrong type").toEqual(strict);
    });
  }

  test("text settings that restrict nothing are dropped when they are not text", () => {
    const c = load({ orgName: 7, updateFeedUrl: [], logging: { endpoint: 1, format: "xml" }, skillRegistry: { localRoot: {} }, browserRelayExtensionDir: true });
    expect(c).toEqual({ logging: {}, skillRegistry: {} });
  });

  test("settings of the right type and unknown keys stay as written", () => {
    const policy = { orgName: "Example Corp", future: { a: [1, null] }, security: { other: null, exec: { denylist: [], lock: false } }, jobs: { maxArmed: 2 }, workspaceRoots: ["/srv/work"] };
    expect(load(policy)).toEqual(policy);
  });

  test("a deny list that cannot be read leaves nothing allowed, also beside a good allow list", () => {
    const c = load({ models: { allowed: ["example"], denied: "example/x" }, security: { egress: { allowedHosts: ["docs.example.com"], deniedHosts: 7 } } });
    expect(modelAllowed("example/some-model", c.models)).toBe(false);
    expect(egressVerdict(clampEgress({ allowHosts: ["docs.example.com"] }, c.security?.egress), "https://docs.example.com/")).toBe("prompt");
  });

  test("a deny list in Group Policy that cannot be read closes the allow list of the machine file", () => {
    const c = load({ security: { egress: { allowedHosts: ["docs.example.com"] } } }, ["EgressDeniedHosts    REG_DWORD    0x1"]);
    expect(egressVerdict(clampEgress({ allowHosts: ["docs.example.com"] }, c.security?.egress), "https://docs.example.com/")).toBe("prompt");
  });

  test("a null in the machine file leaves the Group Policy value in place", () => {
    expect(load({ security: { exec: { requireIsolation: null } } }, ["ExecRequireIsolation    REG_DWORD    0x1"]).security?.exec?.requireIsolation).toBe(true);
  });

  test("entries of empty text do not count; a list with nothing else has the wrong type", () => {
    const c = load({ models: { allowed: ["", " "], denied: [" ", "example/x"] }, workspaceRoots: [""], security: { exec: { denylist: [] }, egress: { allowedHosts: [" "] } } });
    expect(c).toEqual({
      models: { allowed: STRICTEST_POLICY.models!.allowed, denied: ["example/x"] }, workspaceRoots: STRICTEST_POLICY.workspaceRoots!,
      security: { exec: { denylist: [] }, egress: { allowedHosts: STRICTEST_POLICY.security!.egress!.allowedHosts } },
    });
  });

  test("the denylist entry * stands for every program, read-only commands and compound ones too", () => {
    const store = clampExec({ dangerMode: true, allowPrograms: ["ls"] }, { denylist: ["*"] });
    for (const cmd of ["ls", "git status", "npm install", "cd a && make b"]) {
      expect(execVerdict(store, classifyCommand(cmd)), cmd).toBe("prompt");
      expect(execVerdict(store, classifyCommand(cmd), { unattended: true }), cmd).toBe("block");
      expect(denies(store, classifyCommand(cmd).key), cmd).toBe(true);
    }
    const named = clampExec({}, { denylist: ["npm"] });
    expect(denies(named, "npm")).toBe(true);
    expect(denies(named, null)).toBe(false);
    expect(execVerdict(named, classifyCommand("ls"))).toBe("allow");
  });

  test("the machine file wins per setting in every section", () => {
    const json = { attribution: { requireEmail: true, allowSkip: false }, jobs: { enabled: false }, skillRegistry: { enabled: false }, fleet: { maxLanes: 2 } };
    const c = load({ attribution: { allowSkip: true }, jobs: { lock: true }, skillRegistry: { localRoot: "/srv/skills" }, fleet: { maxLanes: null } }, [`Json    REG_SZ    ${JSON.stringify(json)}`]);
    expect(c).toEqual({ attribution: { requireEmail: true, allowSkip: true }, jobs: { enabled: false, lock: true }, skillRegistry: { enabled: false, localRoot: "/srv/skills" }, fleet: { maxLanes: 2 } });
  });

  test("an MCP list without a usable entry is still the organization's list", () => {
    expect(managedMcpListed(load({ mcpCatalog: "x" }))).toBe(true);
    expect(managedMcpListed(load({ mcpCatalog: [] }))).toBe(false);
    expect(managedMcpListed(null)).toBe(false);
  });
});

describe("flat Group Policy values", () => {
  test("a value that is not what its setting needs has its strictest meaning", () => {
    const c = parseRegistryPolicy(REG([
      "ExecDisableDangerMode    REG_SZ    yes", "CollabAllowServe    REG_SZ    false", "ExecDenylist    REG_DWORD    0x1",
      "AttachmentsMaxFiles    REG_SZ    many", "UpdateChannel    REG_SZ    nightly", "WorkspaceRoots    REG_BINARY    00",
    ]))!;
    expect(c).toEqual({
      security: { exec: { disableDangerMode: true, denylist: ["*"] }, attachments: { maxFiles: 1 } },
      collab: { allowServe: false }, updateChannel: "managed", workspaceRoots: STRICTEST_POLICY.workspaceRoots!,
    });
  });
  test("value names are read without regard to case, and an empty value is absent", () => {
    expect(parseRegistryPolicy(REG(["execdenylist    REG_SZ    npm", "ORGNAME    REG_SZ    Example Corp", "ExecLock    REG_SZ    ", "ExecMaxAutoTier    REG_SZ    "]))).toEqual({ orgName: "Example Corp", security: { exec: { denylist: ["npm"] } } });
    expect(parseRegistryPolicy(REG(["json    REG_SZ    {\"asksageOnly\":true}"]))).toEqual({ asksageOnly: true });
  });
  test("a value with a line break has the wrong type, whatever its first line says", () => {
    for (const [lines, want] of [
      [["ExecDenylist    REG_SZ    ", "npm"], { security: { exec: { denylist: ["*"] } } }],
      [["ExecDenylist    REG_SZ    npm", "curl", "ExecLock    REG_DWORD    0x0"], { security: { exec: { denylist: ["*"], lock: false } } }],
      [["ExecMaxAutoTier    REG_SZ    ", "", "T0"], { security: { exec: { maxAutoTier: "T0" } } }],
      [["ExecRequireIsolation    REG_SZ    0", "x"], { security: { exec: { requireIsolation: true } } }],
      [["OrgName    REG_SZ    Example", "Corp", "AsksageOnly    REG_DWORD    0x0"], { asksageOnly: false }],
    ] as const) expect(parseRegistryPolicy(["k", ...lines.map((l) => (l.includes("REG_") ? `    ${l}` : l))].join("\r\n")), lines.join(" / ")).toEqual(want as ManagedConfig);
    const json = ["HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE", "    Json    REG_SZ    {}", "{\"asksageOnly\":true}"].join("\r\n");
    expect(loadPolicy({ machinePath: join(root, "none.json"), variablePath: null, registry: { text: json } })).toMatchObject({ config: STRICTEST_POLICY, reason: "it holds a line break" });
  });
  test("a key name, an empty line and the closing line of the PowerShell query are not part of a value", () => {
    const text = ["HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE", "    ExecDenylist    REG_SZ    npm", "", "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\\Sub", "    X    REG_SZ    y", "LUCID-POLICY present"].join("\r\n");
    expect(parseRegistryPolicy(text)).toEqual({ security: { exec: { denylist: ["npm"] } } });
  });
  test("a switch written as text is on or off only as a number", () => {
    for (const [value, on] of [["1", true], ["0", false], ["0x1", true], ["0x0", false], ["00", false], ["10", true], ["f", false], ["fa", false], ["ad", false], ["yes", false]] as const) {
      expect(parseRegistryPolicy(REG([`CollabAllowServe    REG_SZ    ${value}`])), value).toEqual({ collab: { allowServe: on } });
    }
  });
  test("a text setting of a binary type is absent", () => {
    expect(parseRegistryPolicy(REG(["OrgName    REG_BINARY    0102", "ExecLock    REG_DWORD    0x1"]))).toEqual({ security: { exec: { lock: true } } });
  });
  test("a list of separators only, and a list that holds no text, have the wrong type", () => {
    expect(parseRegistryPolicy(REG(["ModelsAllowed    REG_SZ    ,", "ExecDenylist    REG_BINARY    "]))).toEqual({ models: { allowed: STRICTEST_POLICY.models!.allowed }, security: { exec: { denylist: ["*"] } } });
  });
  test("a Json value that is there and empty cannot be used", () => {
    for (const json of ["Json    REG_SZ    \r\n{\"asksageOnly\":true}", "Json    REG_SZ    ", "JSON    REG_SZ"]) {
      expect(loadPolicy({ machinePath: join(root, "none.json"), variablePath: null, registry: { text: REG([json]) } }), json).toMatchObject({ config: STRICTEST_POLICY, damaged: "HKLM\\Software\\Policies\\LucidAgentIDE\\Json" });
    }
  });
  test("every kind of line break counts; one at the end of a value does not", () => {
    const registry = (value: string) => loadPolicy({ machinePath: join(root, "none.json"), variablePath: null, registry: { text: REG([value]) } });
    for (const br of ["\n", "\r\n", "\r", "\r\r\n", "\u2028", "\u2029"]) {
      expect(registry(`ExecDenylist    REG_SZ    npm${br}curl`).config).toEqual({ security: { exec: { denylist: ["*"] } } });
      expect(registry(`ExecDenylist    REG_SZ    ${br}npm`).config).toEqual({ security: { exec: { denylist: ["*"] } } });
      expect(registry(`ExecDenylist    REG_SZ    npm${br}`).config).toEqual({ security: { exec: { denylist: ["npm"] } } });
      expect(registry(`Json    REG_SZ    {${br}"asksageOnly":true}`)).toMatchObject({ config: STRICTEST_POLICY, reason: "it holds a line break" });
      expect(registry(`Json    REG_SZ    {"asksageOnly":true}${br}`).config).toEqual({ asksageOnly: true });
    }
  });
  test("a switch of a type that holds neither a number nor text has its strictest value", () => {
    for (const type of ["REG_BINARY", "REG_NONE"]) {
      expect(parseRegistryPolicy(REG([`ExecRequireIsolation    ${type}    00`, `CollabAllowServe    ${type}    01`]))).toEqual({ security: { exec: { requireIsolation: true } }, collab: { allowServe: false } });
    }
    expect(parseRegistryPolicy(REG(["ExecRequireIsolation    REG_QWORD    0x0", "CollabAllowServe    REG_EXPAND_SZ    1"]))).toEqual({ security: { exec: { requireIsolation: false } }, collab: { allowServe: true } });
  });
  test("a collab setting of the wrong type is named, also in a Json value under a flat value (ADR-0847)", () => {
    const registry = (...values: string[]) => loadPolicy({ machinePath: join(root, "none.json"), variablePath: null, registry: { text: REG(values) } });
    const relays = "CollabAllowedRelays    REG_SZ    relay.corp.example";
    const wrong = registry(`Json    REG_SZ    {"collab":{"allowServe":"false"}}`, relays);
    expect(wrong.config?.collab).toEqual({ allowServe: false, allowedRelays: ["relay.corp.example"] });
    expect(wrong.collabProblem).toContain("allowServe");
    expect(registry("CollabAllowServe    REG_SZ    off", relays).collabProblem).toContain("allowServe");
    expect(registry(`Json    REG_SZ    {"collab":{"allowServe":false}}`, relays).collabProblem).toBeUndefined();
  });
  test("numbers written as text still read as on and off", () => {
    expect(parseRegistryPolicy(REG(["ExecLock    REG_SZ    1", "LoopLock    REG_SZ    0"]))).toEqual({ security: { exec: { lock: true }, loop: { lock: false } } });
  });
  test("an empty Json object is a policy", () => {
    const registry = { text: REG(["Json    REG_SZ    {}"]) };
    const variablePath = join(root, "variable.json");
    writeFileSync(variablePath, "{\"orgName\":\"User File\"}", { mode: 0o644 });
    expect(loadPolicy({ machinePath: join(root, "none.json"), variablePath, registry })).toMatchObject({ config: {}, ignoredVariablePath: variablePath });
  });
});

describe("reading", () => {
  const nested = (levels: number): string => `{"a":${"[".repeat(levels - 1)}${"]".repeat(levels - 1)}}`;
  test("512 levels are read, 513 are not", () => {
    expect(load(nested(512)).security).toBeUndefined();
    expect(load(nested(513))).toEqual(STRICTEST_POLICY);
  });
  test("brackets inside text are not levels", () => {
    const policy = { orgName: `\\" ${"[{".repeat(600)}` };
    expect(load(policy)).toEqual(policy);
  });
  test("reg.exe: partial output and a failed start are tried once more, then unusable", () => {
    for (const props of [{ status: 1, stdout: "k\r\n    OrgName" }, { status: null, code: "ENOENT" }, { status: 2, stdout: "" }]) {
      const timeouts: number[] = [];
      expect(readGroupPolicy((o) => { timeouts.push(o.timeout); throw Object.assign(new Error("x"), props); })).toEqual({ unusable: true });
      expect(timeouts).toEqual([4_000, 15_000]);
    }
  });
});

describe("what is wrong with a policy that cannot be used", () => {
  const POSIX = process.platform !== "win32";
  const at = (name: string, body: string, mode = 0o644): string => { const p = join(root, name); writeFileSync(p, body); chmodSync(p, mode); return p; };
  const reason = (machinePath: string): string | undefined => loadPolicy({ machinePath, variablePath: null, registry: null }).reason;
  test("the reason is named", () => {
    expect(reason(at("a.json", "{ no"))).toBe("it is not valid JSON");
    expect(reason(at("b.json", "[1]"))).toBe("it is not a JSON object");
    expect(reason(at("c.json", " "))).toBe("it is empty");
    expect(reason(at("d.json", "[".repeat(600)))).toBe("it is nested more than 512 levels deep");
    expect(reason(at("e.json", "{}"))).toBeUndefined();
    mkdirSync(join(root, "f.json"));
    if (POSIX) {
      expect(reason(join(root, "f.json"))).toBe("it is not a regular file");
      expect(reason(at("g.json", "{}", 0o664))).toBe("group or others can write to it");
      if (process.getuid?.() !== 0) expect(reason(at("h.json", "{}", 0))).toBe("LUCID has no permission to read it");
    }
    expect(loadPolicy({ machinePath: join(root, "none.json"), variablePath: null, registry: { unusable: true } }).reason).toContain("Group Policy");
  });
  test.skipIf(!POSIX)("a machine path that is a link to a missing file is present; the variable's is not a policy", () => {
    const link = join(root, "link.json");
    symlinkSync(join(root, "missing.json"), link);
    expect(loadPolicy({ machinePath: link, variablePath: null, registry: null })).toMatchObject({ config: STRICTEST_POLICY, damaged: link, reason: "it is a link to a missing file" });
    expect(loadPolicy({ machinePath: join(root, "none.json"), variablePath: link, registry: null }).config).toBeNull();
    symlinkSync(join(root, "missing"), join(root, "folder"));
    expect(loadPolicy({ machinePath: join(root, "folder", "p.json"), variablePath: null, registry: null }).damaged).not.toBeNull();
  });
  test("another spelling of the machine path in the variable is the same file", () => {
    const p = at("same.json", "{}");
    expect(loadPolicy({ machinePath: p, variablePath: join(root, "x").replace(/x$/, "./same.json"), registry: null }).ignoredVariablePath).toBeNull();
  });
});

describe("attachment copies", () => {
  const saved = process.env.LUCID_MANAGED_CONFIG;
  const live = (body: string | null): number | null => {
    const p = join(root, "live.json");
    if (body === null) delete process.env.LUCID_MANAGED_CONFIG; else { writeFileSync(p, body, { mode: 0o644 }); process.env.LUCID_MANAGED_CONFIG = p; }
    __resetManagedCache();
    try { return attachmentRetentionDays(); } finally { if (saved === undefined) delete process.env.LUCID_MANAGED_CONFIG; else process.env.LUCID_MANAGED_CONFIG = saved; }
  };
  afterAll(() => __resetManagedCache());
  test("are kept while the policy cannot be used, and for the normal time when the number has the wrong type", () => {
    expect(live("{ no")).toBeNull();
    expect(managedRequireFipsBy()).toEqual(["the LUCID_MANAGED_CONFIG policy file, which cannot be read"]);
    expect(live('{"security":{"attachments":{"retentionDays":"3"}}}')).toBe(ATTACH_LIMITS.retentionDays);
    expect(live('{"security":{"attachments":{"retentionDays":3}}}')).toBe(3);
  });
});
