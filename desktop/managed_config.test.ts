// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/managed_config.test.ts — the pure update-channel policy resolver (ADR-A009, #74). Fail-safe by
// design: unmanaged/unknown ⇒ github (never silently disable), feed-without-url ⇒ managed (never hit a
// wrong/empty feed), managed ⇒ disabled.

import { describe, expect, test } from "bun:test";
import {
  clampToManaged, dangerModeAllowed, managedAsksageOnly, managedLocks, mergeManaged,
  modelAllowed, parseRegistryPolicy, resolveUpdatePolicy, type ManagedConfig,
} from "./managed_config.ts";

describe("resolveUpdatePolicy (ADR-A009 #74)", () => {
  test("unmanaged (null) defaults to the github channel", () => {
    expect(resolveUpdatePolicy(null)).toEqual({ channel: "github" });
  });

  test("a managed config with no updateChannel defaults to github", () => {
    expect(resolveUpdatePolicy({ orgName: "Acme" })).toEqual({ channel: "github" });
  });

  test("an unknown channel value fails safe to github (never silently disables updates)", () => {
    expect(resolveUpdatePolicy({ updateChannel: "nonsense" as never })).toEqual({ channel: "github" });
  });

  test("github channel is explicit github", () => {
    expect(resolveUpdatePolicy({ updateChannel: "github" })).toEqual({ channel: "github" });
  });

  test("feed channel with a URL uses that internal mirror", () => {
    const mc: ManagedConfig = { updateChannel: "feed", updateFeedUrl: "https://feed.acme.com/lucid/" };
    expect(resolveUpdatePolicy(mc)).toEqual({ channel: "feed", feedUrl: "https://feed.acme.com/lucid/" });
  });

  test("feed URL is trimmed", () => {
    const mc: ManagedConfig = { updateChannel: "feed", updateFeedUrl: "  https://feed.acme.com/  " };
    expect(resolveUpdatePolicy(mc)).toEqual({ channel: "feed", feedUrl: "https://feed.acme.com/" });
  });

  test("feed channel with NO usable URL fails safe to managed (no wrong/empty feed)", () => {
    expect(resolveUpdatePolicy({ updateChannel: "feed" })).toEqual({ channel: "managed" });
    expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: "   " })).toEqual({ channel: "managed" });
  });

  test("managed channel disables the in-app check (no feedUrl)", () => {
    expect(resolveUpdatePolicy({ updateChannel: "managed" })).toEqual({ channel: "managed" });
    expect(resolveUpdatePolicy({ updateChannel: "managed", updateFeedUrl: "https://ignored/" })).toEqual({ channel: "managed" });
  });
});

// ── ADR-0068 (P-ENT.1): managed security-knob governance — clamp/lock/registry matrix ────────────

describe("clampToManaged (tier ceiling — user may go safer, never riskier)", () => {
  test("a user choice riskier than the ceiling is clamped DOWN to the ceiling", () => {
    expect(clampToManaged("T4", "T1")).toBe("T1");
    expect(clampToManaged("T3", "T2")).toBe("T2");
  });
  test("a user choice safer than the ceiling is kept (never raised)", () => {
    expect(clampToManaged("T0", "T3")).toBe("T0");
    expect(clampToManaged("T1", "T4")).toBe("T1");
  });
  test("equal tiers pass through", () => {
    expect(clampToManaged("T2", "T2")).toBe("T2");
  });
  test("no ceiling (unmanaged) ⇒ the user's choice stands", () => {
    expect(clampToManaged("T3", undefined)).toBe("T3");
  });
  test("unset/garbage user choice fails closed to the safest tier (T0)", () => {
    expect(clampToManaged(undefined, "T3")).toBe("T0");
    expect(clampToManaged("nope" as never, "T3")).toBe("T0");
    expect(clampToManaged(undefined, undefined)).toBe("T0");
  });
  test("a ceiling that is not a tier is the safest tier (T0)", () => {
    expect(clampToManaged("T3", "T9" as never)).toBe("T0");
  });
});

describe("modelAllowed (deny overrides; a non-empty allow-list restricts)", () => {
  test("no policy ⇒ everything routes", () => {
    expect(modelAllowed("anthropic/claude-opus", undefined)).toBe(true);
    expect(modelAllowed("gpt-5", {})).toBe(true);
  });
  test("a denied substring always blocks", () => {
    expect(modelAllowed("openai/gpt-5", { denied: ["gpt"] })).toBe(false);
  });
  test("a non-empty allow-list restricts routing to matching ids", () => {
    const m = { allowed: ["claude", "gemini"] };
    expect(modelAllowed("anthropic/claude-opus", m)).toBe(true);
    expect(modelAllowed("openai/gpt-5", m)).toBe(false);
  });
  test("deny wins even when also allow-listed", () => {
    expect(modelAllowed("anthropic/claude-opus", { allowed: ["claude"], denied: ["opus"] })).toBe(false);
  });
});

describe("managedAsksageOnly + managedLocks", () => {
  test("asksageOnly is OR'd from the legacy top-level flag and the models block", () => {
    expect(managedAsksageOnly({ asksageOnly: true })).toBe(true);
    expect(managedAsksageOnly({ models: { asksageOnly: true } })).toBe(true);
    expect(managedAsksageOnly({})).toBe(false);
    expect(managedAsksageOnly(null)).toBe(false);
  });
  test("each lock flag surfaces; forcing AskSage-only implies a models lock", () => {
    expect(managedLocks({ security: { exec: { lock: true } } })).toEqual({ exec: true, egress: false, loop: false, models: false, collab: false });
    expect(managedLocks({ security: { egress: { lock: true } } }).egress).toBe(true);
    expect(managedLocks({ security: { loop: { lock: true } } }).loop).toBe(true);
    expect(managedLocks({ models: { lock: true } }).models).toBe(true);
    expect(managedLocks({ asksageOnly: true }).models).toBe(true); // implied
    expect(managedLocks(null)).toEqual({ exec: false, egress: false, loop: false, models: false, collab: false });
  });
});

describe("dangerModeAllowed (a managed disableDangerMode forbids allow-all)", () => {
  test("forbidden per knob, independently", () => {
    expect(dangerModeAllowed("exec", { security: { exec: { disableDangerMode: true } } })).toBe(false);
    expect(dangerModeAllowed("egress", { security: { exec: { disableDangerMode: true } } })).toBe(true); // exec ban doesn't touch egress
    expect(dangerModeAllowed("egress", { security: { egress: { disableDangerMode: true } } })).toBe(false);
  });
  test("unmanaged ⇒ allowed", () => {
    expect(dangerModeAllowed("exec", null)).toBe(true);
    expect(dangerModeAllowed("egress", {})).toBe(true);
  });
});

describe("parseRegistryPolicy (Windows GPO channel)", () => {
  const SAMPLE = [
    "",
    "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE",
    "    OrgName    REG_SZ    Acme Corp",
    "    AsksageOnly    REG_DWORD    0x1",
    "    ExecMaxAutoTier    REG_SZ    T2",
    "    ExecDisableDangerMode    REG_DWORD    0x1",
    "    ExecDenylist    REG_SZ    rm,sudo,dd",
    "    EgressDeniedHosts    REG_MULTI_SZ    bank.example\\0evil.test",
    "    LoopMaxAutoTier    REG_SZ    T1",
    "    ModelsLock    REG_DWORD    0x1",
    "",
  ].join("\r\n");

  test("maps scalars, tiers, dwords, csv + multi-sz lists, and the JSON shape", () => {
    const cfg = parseRegistryPolicy(SAMPLE)!;
    expect(cfg.orgName).toBe("Acme Corp");
    expect(cfg.asksageOnly).toBe(true);
    expect(cfg.security?.exec).toEqual({ maxAutoTier: "T2", disableDangerMode: true, denylist: ["rm", "sudo", "dd"] });
    expect(cfg.security?.egress?.deniedHosts).toEqual(["bank.example", "evil.test"]);
    expect(cfg.security?.loop?.maxAutoTier).toBe("T1");
    expect(cfg.models?.lock).toBe(true);
  });
  test("0x0 dword is false; an invalid tier allows only T0", () => {
    const out = "k\r\n    AsksageOnly    REG_DWORD    0x0\r\n    ExecMaxAutoTier    REG_SZ    T9\r\n";
    const cfg = parseRegistryPolicy(out)!;
    expect(cfg.asksageOnly).toBe(false);
    expect(clampToManaged("T3", cfg.security?.exec?.maxAutoTier)).toBe("T0");
  });
  test("a `Json` blob is the base; flat values overlay it", () => {
    const out = [
      "k",
      `    Json    REG_SZ    {"orgName":"FromJson","models":{"denied":["x"]}}`,
      "    OrgName    REG_SZ    Override",
      "",
    ].join("\r\n");
    const cfg = parseRegistryPolicy(out)!;
    expect(cfg.orgName).toBe("Override");        // flat overlays the JSON base
    expect(cfg.models?.denied).toEqual(["x"]);   // JSON base preserved
  });
  test("empty / value-less output ⇒ null (fail-safe to unmanaged)", () => {
    expect(parseRegistryPolicy("")).toBeNull();
    expect(parseRegistryPolicy("HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n")).toBeNull();
  });
});

describe("mergeManaged (registry UNDER the file — the file wins per leaf)", () => {
  test("file overrides one security sub-knob without wiping the registry's other sub-policies", () => {
    const reg: ManagedConfig = { orgName: "Reg", security: { exec: { maxAutoTier: "T3" }, egress: { disableDangerMode: true } } };
    const file: ManagedConfig = { orgName: "File", security: { exec: { maxAutoTier: "T1" } } };
    const merged = mergeManaged(reg, file)!;
    expect(merged.orgName).toBe("File");                       // file wins
    expect(merged.security?.exec?.maxAutoTier).toBe("T1");     // file overrides the exec ceiling
    expect(merged.security?.egress?.disableDangerMode).toBe(true); // registry egress preserved
  });
  test("null handling: either side missing returns the other", () => {
    expect(mergeManaged(null, { orgName: "F" })).toEqual({ orgName: "F" });
    expect(mergeManaged({ orgName: "R" }, null)).toEqual({ orgName: "R" });
    expect(mergeManaged(null, null)).toBeNull();
  });
});

// ── ADR-0193 (P-COLLAB.6): embedded-relay governance ──────────────────────────────────────────────
import { authorizeRelayBind, authorizeRelayConnect, collabServeAllowed } from "./managed_config.ts";

describe("collab relay governance (ADR-0193 P-COLLAB.6)", () => {
  test("serve is allowed by default (unmanaged) + when not explicitly disabled", () => {
    expect(collabServeAllowed(null)).toBe(true);
    expect(collabServeAllowed({ orgName: "Acme" })).toBe(true);
    expect(collabServeAllowed({ collab: { allowServe: true } })).toBe(true);
  });

  test("a managed allowServe:false forbids hosting entirely (tighten-only)", () => {
    expect(collabServeAllowed({ collab: { allowServe: false } })).toBe(false);
    const d = authorizeRelayBind("127.0.0.1", 8790, { orgName: "Acme", collab: { allowServe: false } });
    expect(d.ok).toBe(false);
    expect(d.reason).toContain("disabled by Acme");
  });

  test("localhost binds are always allowed (unmanaged and managed)", () => {
    for (const h of ["127.0.0.1", "::1", "localhost", "LocalHost"]) {
      expect(authorizeRelayBind(h, 8790, null).ok).toBe(true);
      expect(authorizeRelayBind(h, 8790, { orgName: "Acme", collab: {} }).ok).toBe(true);
    }
  });

  test("unmanaged: a LAN bind is the user's call (allowed)", () => {
    expect(authorizeRelayBind("10.0.0.5", 8790, null).ok).toBe(true);
    expect(authorizeRelayBind("0.0.0.0", 8790, null).ok).toBe(true); // all-interfaces, personal machine
  });

  test("managed with NO allowlist: a non-localhost bind is refused (LAN needs an admin allowlist)", () => {
    const mc: ManagedConfig = { orgName: "Acme", collab: {} };
    expect(authorizeRelayBind("10.0.0.5", 8790, mc).ok).toBe(false);
    expect(authorizeRelayBind("0.0.0.0", 8790, mc).ok).toBe(false); // all-interfaces is NOT loopback
  });

  test("allowedBinds is an ABSOLUTE whitelist: only listed host[:port] pass", () => {
    const mc: ManagedConfig = { orgName: "Acme", collab: { allowedBinds: ["10.0.0.5:8790", "relay.corp.internal"] } };
    expect(authorizeRelayBind("10.0.0.5", 8790, mc).ok).toBe(true);       // exact host+port
    expect(authorizeRelayBind("10.0.0.5", 9999, mc).ok).toBe(false);      // wrong port
    expect(authorizeRelayBind("relay.corp.internal", 443, mc).ok).toBe(true);  // host-only entry → any port
    expect(authorizeRelayBind("relay.corp.internal", 8443, mc).ok).toBe(true);
    expect(authorizeRelayBind("10.0.0.6", 8790, mc).ok).toBe(false);      // host not listed
    expect(authorizeRelayBind("127.0.0.1", 1, mc).ok).toBe(true);         // localhost still always ok
  });

  test("authorizeRelayConnect: unrestricted unless allowedRelays is set, then whitelisted", () => {
    expect(authorizeRelayConnect("wss://anything.example", null).ok).toBe(true);
    const mc: ManagedConfig = { orgName: "Acme", collab: { allowedRelays: ["relay.corp.internal:443", "my.omp.sh"] } };
    expect(authorizeRelayConnect("wss://relay.corp.internal/r/abc", mc).ok).toBe(true); // wss → 443 matches
    expect(authorizeRelayConnect("wss://my.omp.sh/r/x", mc).ok).toBe(true);              // host-only → any port
    expect(authorizeRelayConnect("wss://evil.example/r/x", mc).ok).toBe(false);
    expect(authorizeRelayConnect("ws://relay.corp.internal:8790/r/x", mc).ok).toBe(false); // wrong port for that entry
    expect(authorizeRelayConnect("not a url", mc).ok).toBe(false); // fail-closed on a malformed endpoint
  });

  test("managedLocks.collab reflects lock OR a forced allowServe:false", () => {
    expect(managedLocks({ collab: { lock: true } }).collab).toBe(true);
    expect(managedLocks({ collab: { allowServe: false } }).collab).toBe(true);
    expect(managedLocks({ collab: { allowServe: true } }).collab).toBe(false);
    expect(managedLocks(null).collab).toBe(false);
  });

  test("GPO registry channel parses the collab knobs (DWORD + list)", () => {
    const out = [
      "HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE",
      "    OrgName    REG_SZ    Acme",
      "    CollabAllowServe    REG_DWORD    0x1",
      "    CollabAllowedBinds    REG_SZ    10.0.0.5:8790,relay.corp.internal",
      "    CollabAllowedRelays    REG_SZ    my.omp.sh,relay.corp.internal:443",
      "    CollabLock    REG_DWORD    0x1",
    ].join("\r\n");
    const cfg = parseRegistryPolicy(out)!;
    expect(cfg.collab?.allowServe).toBe(true);
    expect(cfg.collab?.allowedBinds).toEqual(["10.0.0.5:8790", "relay.corp.internal"]);
    expect(cfg.collab?.allowedRelays).toEqual(["my.omp.sh", "relay.corp.internal:443"]);
    expect(cfg.collab?.lock).toBe(true);
  });

  test("mergeManaged deep-merges the collab block (file wins per leaf)", () => {
    const reg: ManagedConfig = { collab: { allowServe: true, allowedBinds: ["10.0.0.5:8790"] } };
    const file: ManagedConfig = { collab: { allowServe: false } };
    const merged = mergeManaged(reg, file)!;
    expect(merged.collab?.allowServe).toBe(false);                 // file overrides
    expect(merged.collab?.allowedBinds).toEqual(["10.0.0.5:8790"]); // registry preserved
  });
});

// ── ADR-0473 (P-FIPS.1) security review FIPS-POLICY-LOOSENABLE: requireFips is monotonic ──────────
import { afterEach } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { __resetManagedCache, __setWindowsFoldersForTest, managedConfig, managedPolicyDamaged, managedRequireFipsBy, registryJsonDamaged, requireFipsFrom } from "./managed_config.ts";

describe("requireFips is the OR of every policy source (no source can turn it off)", () => {
  const ON: ManagedConfig = { security: { crypto: { requireFips: true } } };
  const OFF: ManagedConfig = { security: { crypto: { requireFips: false } } };

  test("pure: any one source requiring it is enough; a `false` elsewhere never cancels it", () => {
    expect(requireFipsFrom({ registry: null, machineFile: null, envFile: null })).toEqual([]);
    expect(requireFipsFrom({ registry: OFF, machineFile: OFF, envFile: OFF })).toEqual([]);
    for (const s of [
      { registry: ON, machineFile: OFF, envFile: OFF },
      { registry: OFF, machineFile: ON, envFile: OFF },
      { registry: OFF, machineFile: OFF, envFile: ON },
      { registry: ON, machineFile: null, envFile: OFF },
    ]) expect(requireFipsFrom(s).length).toBe(1);
    expect(requireFipsFrom({ registry: ON, machineFile: ON, envFile: ON })).toHaveLength(3);
    expect(requireFipsFrom({ registry: parseRegistryPolicy("k\r\n    CryptoRequireFips    REG_DWORD    0x1\r\n"), machineFile: null, envFile: OFF })[0]).toContain("CryptoRequireFips");
  });

  const saved = { cfg: process.env.LUCID_MANAGED_CONFIG, pd: process.env.ProgramData };
  const roots: string[] = [];
  afterEach(() => {
    if (saved.cfg === undefined) delete process.env.LUCID_MANAGED_CONFIG; else process.env.LUCID_MANAGED_CONFIG = saved.cfg;
    if (saved.pd === undefined) delete process.env.ProgramData; else process.env.ProgramData = saved.pd;
    for (const d of roots.splice(0)) rmSync(d, { recursive: true, force: true });
    __setWindowsFoldersForTest(null);
    __resetManagedCache();
  });
  const policyFile = (dir: string, cfg: ManagedConfig): string => {
    mkdirSync(dir, { recursive: true });
    const p = join(dir, "managed-config.json");
    writeFileSync(p, JSON.stringify(cfg));
    return p;
  };

  test("live: a LUCID_MANAGED_CONFIG file requiring FIPS is honored on its own", () => {
    const root = mkdtempSync(join(tmpdir(), "lucid-fips-policy-"));
    roots.push(root);
    process.env.LUCID_MANAGED_CONFIG = policyFile(join(root, "user"), ON);
    __resetManagedCache();
    expect(managedRequireFipsBy().some((s) => s.includes("LUCID_MANAGED_CONFIG"))).toBe(true);
  });

  test.skipIf(process.platform !== "win32")("live: a user LUCID_MANAGED_CONFIG saying false cannot override the machine file saying true", () => {
    const root = mkdtempSync(join(tmpdir(), "lucid-fips-policy-"));
    roots.push(root);
    process.env.ProgramData = join(root, "ProgramData");
    __setWindowsFoldersForTest({ programData: process.env.ProgramData, windows: "C:\\Windows" });
    policyFile(join(root, "ProgramData", "LucidAgentIDE"), ON);
    process.env.LUCID_MANAGED_CONFIG = policyFile(join(root, "user"), OFF);
    __resetManagedCache();
    // The machine file is the policy, and the requirement is read per source as well.
    expect(managedConfig().config?.security?.crypto?.requireFips).toBe(true);
    expect(managedRequireFipsBy().some((s) => s.includes("machine policy file"))).toBe(true);
  });
});

// ── ADR-0783 amendment (review of #868, item 5): a damaged policy never reads as unmanaged for Commit ─────────────
describe("managedPolicyDamaged", () => {
  const saved = { cfg: process.env.LUCID_MANAGED_CONFIG, pd: process.env.ProgramData };
  const roots: string[] = [];
  afterEach(() => {
    if (saved.cfg === undefined) delete process.env.LUCID_MANAGED_CONFIG; else process.env.LUCID_MANAGED_CONFIG = saved.cfg;
    if (saved.pd === undefined) delete process.env.ProgramData; else process.env.ProgramData = saved.pd;
    for (const d of roots.splice(0)) rmSync(d, { recursive: true, force: true });
    __setWindowsFoldersForTest(null);
    __resetManagedCache();
  });

  test("live: an absent or valid policy file is not damaged; malformed, non-object and array files are, by path, read fresh each call", () => {
    const root = mkdtempSync(join(tmpdir(), "lucid-damaged-policy-"));
    roots.push(root);
    process.env.ProgramData = join(root, "ProgramData"); // the Windows machine file lives under it: absent here
    __setWindowsFoldersForTest({ programData: process.env.ProgramData, windows: "C:\\Windows" });
    mkdirSync(join(root, "user"));
    const p = join(root, "user", "managed-config.json");
    process.env.LUCID_MANAGED_CONFIG = p;
    __resetManagedCache();
    expect(managedPolicyDamaged()).toBeNull();
    for (const bad of ["{ not json", "null", "[1]", "\"text\"", ""]) {
      writeFileSync(p, bad);
      expect(managedPolicyDamaged()).toBe(p);
    }
    writeFileSync(p, JSON.stringify({ security: { exec: { requireIsolation: true } } }));
    expect(managedPolicyDamaged()).toBeNull(); // the repair takes effect without a restart
  });

  test("pure: a GPO Json value that does not parse to an object is damaged; flat values alone are not", () => {
    const reg = (json: string) => `HKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\LucidAgentIDE\r\n    Json    REG_SZ    ${json}\r\n`;
    expect(registryJsonDamaged(reg("{ bad"))).toBe(true);
    expect(registryJsonDamaged(reg("[1]"))).toBe(true);
    expect(registryJsonDamaged(reg(JSON.stringify({ security: {} })))).toBe(false);
    expect(registryJsonDamaged("k\r\n    ExecRequireIsolation    REG_DWORD    0x1\r\n")).toBe(false);
    expect(registryJsonDamaged("")).toBe(false);
  });
});

// ── P-ATTACH.1 (ADR-0598): prompt-bar file attachments; the policy can only tighten ──────────────────
import { ATTACH_LIMITS } from "./attach_kinds.ts";
import { managedAttachmentPolicy } from "./managed_config.ts";

describe("managedAttachmentPolicy (P-ATTACH.1)", () => {
  const BUILT_IN = { enabled: true, files: ATTACH_LIMITS.files, bytes: ATTACH_LIMITS.bytes, retentionDays: ATTACH_LIMITS.retentionDays };

  test("unmanaged or empty: on, at the built-in limits", () => {
    expect(managedAttachmentPolicy(null)).toEqual(BUILT_IN);
    expect(managedAttachmentPolicy({ security: { attachments: {} } })).toEqual(BUILT_IN);
  });

  test("lower values tighten; higher values are clamped to the built-in ceiling", () => {
    expect(managedAttachmentPolicy({ security: { attachments: { maxFiles: 3, maxBytes: 1024, retentionDays: 2 } } }))
      .toEqual({ enabled: true, files: 3, bytes: 1024, retentionDays: 2 });
    expect(managedAttachmentPolicy({ security: { attachments: { maxFiles: 500, maxBytes: 10 ** 12, retentionDays: 365 } } })).toEqual(BUILT_IN);
  });

  test("fractions floor, values below 1 are the tightest (1), garbage keeps the built-in limit", () => {
    const garbage = JSON.parse(`{"maxFiles": "lots", "maxBytes": null, "retentionDays": 2.9}`);
    expect(managedAttachmentPolicy({ security: { attachments: garbage } })).toEqual({ ...BUILT_IN, retentionDays: 2 });
    expect(managedAttachmentPolicy({ security: { attachments: { maxFiles: 0, maxBytes: -5 } } })).toEqual({ ...BUILT_IN, files: 1, bytes: 1 });
  });

  test("only a literal false turns attachments off", () => {
    expect(managedAttachmentPolicy({ security: { attachments: { enabled: false } } }).enabled).toBe(false);
    expect(managedAttachmentPolicy({ security: { attachments: { enabled: true } } }).enabled).toBe(true);
  });

  test("the GPO channel maps the Attachments DWORDs; merge keeps the registry's other knobs", () => {
    const out = [
      "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE",
      "    AttachmentsEnabled    REG_DWORD    0x0",
      "    AttachmentsMaxFiles    REG_DWORD    0x4",
      "    AttachmentsMaxBytes    REG_DWORD    0x100000",
      "    AttachmentsRetentionDays    REG_DWORD    0x3",
    ].join("\r\n");
    const reg = parseRegistryPolicy(out)!;
    expect(reg.security?.attachments).toEqual({ enabled: false, maxFiles: 4, maxBytes: 1_048_576, retentionDays: 3 });
    const merged = mergeManaged(reg, { security: { attachments: { maxFiles: 2 } } });
    expect(merged?.security?.attachments).toEqual({ enabled: false, maxFiles: 2, maxBytes: 1_048_576, retentionDays: 3 });
    expect(managedAttachmentPolicy(merged)).toEqual({ enabled: false, files: 2, bytes: 1_048_576, retentionDays: 3 });
  });
});

// ── P-SETUX.1 (ADR-0616): the org-authorized MCP Quick connect list on the /api/managed view ─────────
import { managedMcpCatalog } from "./managed_config.ts";

describe("managedMcpCatalog (P-SETUX.1)", () => {
  test("unmanaged, absent or non-array = []", () => {
    expect(managedMcpCatalog(null)).toEqual([]);
    expect(managedMcpCatalog({ orgName: "Acme" })).toEqual([]);
    expect(managedMcpCatalog(JSON.parse(`{"mcpCatalog": {"name": "x", "url": "https://x.example.com"}}`))).toEqual([]);
  });

  test("keeps well-formed https entries as source org and drops the rest", () => {
    const mc: ManagedConfig = { orgName: "Acme", mcpCatalog: [
      { name: "Acme Jira", url: "https://mcp.atlassian.com/v2/mcp", auth: "oauth", category: "productivity" },
      { name: "Plain http", url: "http://intranet.acme.example/mcp" },
      "garbage",
    ] };
    const out = managedMcpCatalog(mc);
    expect(out.map((e) => [e.id, e.url, e.source])).toEqual([["acme-jira", "https://mcp.atlassian.com/v2/mcp", "org"]]);
  });

  test("the policy file's list replaces the registry's whole list", () => {
    const merged = mergeManaged({ mcpCatalog: [{ name: "Reg", url: "https://reg.example.com" }] }, { mcpCatalog: [{ name: "File", url: "https://file.example.com" }] });
    expect(managedMcpCatalog(merged).map((e) => e.name)).toEqual(["File"]);
  });
});

// ── The omp Chrome browser relay host: browserRelay + browserRelayExtensionDir ───────────────────────
import { managedBrowserRelay } from "./managed_config.ts";
import { isAbsolute } from "node:path";

describe("managedBrowserRelay", () => {
  const abs = process.platform === "win32" ? "C:\\ProgramData\\LucidAgentIDE\\relay-extension" : "/opt/lucid/relay-extension";

  test("unmanaged, or a policy that does not mention it, leaves the user in charge", () => {
    expect(managedBrowserRelay(null)).toEqual({ mode: "user", extensionDir: null, managed: false });
    expect(managedBrowserRelay({ orgName: "Acme" })).toEqual({ mode: "user", extensionDir: null, managed: false });
  });

  test("off, user and auto are read case-insensitively", () => {
    expect(managedBrowserRelay({ browserRelay: "off" })).toEqual({ mode: "off", extensionDir: null, managed: true });
    expect(managedBrowserRelay({ browserRelay: " AUTO " }).mode).toBe("auto");
    expect(managedBrowserRelay({ browserRelay: "user" }).mode).toBe("user");
  });

  test("a value it does not know fails CLOSED to off, never on", () => {
    expect(managedBrowserRelay({ browserRelay: "disabled" }).mode).toBe("off");
    expect(managedBrowserRelay({ browserRelay: 1 as never }).mode).toBe("user"); // not a string: not a decision
  });

  test("the extension folder must be absolute; a relative one is ignored", () => {
    expect(isAbsolute(abs)).toBe(true);
    expect(managedBrowserRelay({ browserRelayExtensionDir: abs })).toEqual({ mode: "user", extensionDir: abs, managed: true });
    expect(managedBrowserRelay({ browserRelayExtensionDir: "relay\\extension" }).extensionDir).toBeNull();
    expect(managedBrowserRelay({ browserRelayExtensionDir: "  " }).managed).toBe(false);
  });

  test("the registry channel carries both keys, and the policy file overrides them", () => {
    const reg = [
      "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE",
      "    BrowserRelay    REG_SZ    auto",
      `    BrowserRelayExtensionDir    REG_SZ    ${abs}`,
    ].join("\r\n");
    const parsed = parseRegistryPolicy(reg);
    expect(parsed?.browserRelay).toBe("auto");
    expect(parsed?.browserRelayExtensionDir).toBe(abs);
    expect(managedBrowserRelay(mergeManaged(parsed, { browserRelay: "off" }))).toEqual({ mode: "off", extensionDir: abs, managed: true });
  });
});

describe("update feed URL scheme", () => {
  test("a non-https feed fails closed to managed", () => {
    expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: "http://feed.acme.com/" })).toEqual({ channel: "managed" });
    expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: "ftp://feed.acme.com/" })).toEqual({ channel: "managed" });
    expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: "not a url" })).toEqual({ channel: "managed" });
    // a loopback-looking name or userinfo does not make a remote host loopback
    expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: "http://localhost.evil/" })).toEqual({ channel: "managed" });
    expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: "http://localhost@evil.com/" })).toEqual({ channel: "managed" });
  });
  test("loopback http is allowed", () => {
    for (const u of ["http://127.0.0.1:8080/", "http://localhost/feed/", "http://[::1]:9/"])
      expect(resolveUpdatePolicy({ updateChannel: "feed", updateFeedUrl: u })).toEqual({ channel: "feed", feedUrl: u });
  });
});
