// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/managed_config.ts (and the catalog of desktop/renderer/mcp_catalog.ts, which the
// Rust side takes from lucid-base). Policies travel as TEXT and are loaded as a policy file or Group Policy text, so
// both sides parse and check them themselves.

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as m from "../../../../desktop/managed_config.ts";
import { MCP_COMMUNITY_CATALOG } from "../../../../desktop/renderer/mcp_catalog.ts";

type Case = { input: unknown; output: unknown };

/** Loads policy texts from files in a fresh folder; a null file is absent. */
function load(machine: string | null, variable: string | null, registry: string | null) {
  const dir = mkdtempSync(join(tmpdir(), "lucid-diff-policy-"));
  try {
    const [machinePath, variablePath] = [join(dir, "machine.json"), join(dir, "variable.json")];
    if (machine !== null) writeFileSync(machinePath, machine, { mode: 0o600 });
    if (variable !== null) writeFileSync(variablePath, variable, { mode: 0o600 });
    const r = m.loadPolicy({ machinePath, variablePath, registry: registry === null ? null : { text: registry } });
    const named = (p: string | null) => p?.replace(machinePath, "machine").replace(variablePath, "variable") ?? null;
    return { config: r.config, path: named(r.path), unusable: named(r.damaged), reason: r.reason ?? null, ignored: named(r.ignoredVariablePath) };
  } finally { rmSync(dir, { recursive: true, force: true }); }
}

const POLICIES: string[] = [
  "{}", "[]", '[{"collab":1}]', '{"orgName":"Acme"}', '{"orgName":7}', '{"orgName":null,"collab":{}}',
  '{"updateChannel":"feed","updateFeedUrl":"HTTPS://Feed.acme.com"}', '{"updateChannel":"feed","updateFeedUrl":7}',
  '{"updateChannel":"feed","updateFeedUrl":"http://127.1/"}', '{"updateChannel":"feed","updateFeedUrl":"http://[0:0::1]/"}',
  '{"updateChannel":"feed","updateFeedUrl":"http://LOCALHOST:80/x"}', '{"updateChannel":"feed","updateFeedUrl":"https://"}',
  '{"asksageOnly":"false"}', '{"asksageOnly":0}', '{"models":{"asksageOnly":[]}}',
  '{"security":{"exec":{"disableDangerMode":"no","requireIsolation":1,"lock":{}}}}',
  '{"security":{"egress":{"disableDangerMode":true,"lock":""},"loop":{"lock":"x","maxAutoTier":"T2"}}}',
  '{"security":{"crypto":{"requireFips":"true"}}}', '{"security":{"crypto":{"requireFips":true}}}',
  '{"security":{"sandbox":{"allowUserOff":false,"lockUserFolders":1,"readFolders":[" a ",7,"",null,"\\ufeffb"],"readWriteFolders":"c"}}}',
  '{"security":{"sandbox":{"allowUserOff":"false"}}}', '{"security":"x"}', '{"security":null}',
  '{"security":{"attachments":{"enabled":0,"maxFiles":1e999,"maxBytes":"9","retentionDays":-0.5}}}',
  '{"security":{"attachments":{"enabled":false,"maxFiles":3.9,"maxBytes":1e300,"retentionDays":1e-9}}}',
  '{"workspaceRoots":[]}', '{"workspaceRoots":"/a"}', '{"workspaceRoots":["/a","",null,7,true,["x",null,"y"],{}]}', '{"workspaceRoots":[""]}',
  '{"browserRelay":" Off "}', '{"browserRelay":"","browserRelayExtensionDir":" /opt/x "}', '{"browserRelay":"on"}', '{"browserRelayExtensionDir":"C:\\\\x"}',
  '{"jobs":{"enabled":null,"allowExternalWake":true,"maxAutoTier":"T9","maxArmed":-1,"lock":0}}',
  '{"jobs":{"enabled":true,"allowExternalWake":"yes","maxAutoTier":"T4","maxArmed":2.7,"lock":false},"fleet":{"maxLanes":"3"}}',
  '{"jobs":{"allowExternalWake":null,"maxArmed":1e999},"fleet":{"maxLanes":0}}', '{"jobs":[],"fleet":[]}', '{"jobs":"x","fleet":{"maxLanes":4}}',
  '{"jobs":{"maxAutoTier":"T4"},"security":{"loop":{"maxAutoTier":"T3"}}}', '{"security":{"loop":{"maxAutoTier":"T4"}}}', '{"security":{"loop":{"maxAutoTier":"T0"}}}',
  '{"collab":{"allowServe":false,"lock":false}}', '{"collab":{"allowServe":0}}',
  '{"collab":{"allowedBinds":["10.0.0.5:8790","relay.corp.internal","[::2]:9","fe80::1"," HOST:abc ",":80","[]:1","h:0x50"]}}',
  '{"collab":{"allowedBinds":[null,"10.0.0.5",7,"10.0.0.6"]}}', '{"collab":{"allowedBinds":"10.0.0.5"}}', '{"collab":{"allowedBinds":[]}}',
  '{"orgName":"Acme","collab":{"allowedRelays":["relay.corp.internal:443","my.omp.sh","[::1]:9","evil.test:80"]}}',
  '{"collab":{"allowedRelays":[5]}}', '{"collab":{"allowedRelays":[]}}', '{"collab":{"allowedRelays":"my.omp.sh"}}',
  '{"models":{"denied":["GPT",""],"allowed":[""]}}', '{"models":{"allowed":["Claude"]}}', '{"models":{"denied":"gpt"}}',
  '{"models":{"denied":["x",7]}}', '{"models":{"allowed":["claude",null]}}', '{"models":{"allowed":{}}}', '{"models":"x"}', '{"models":0}',
  '{"attribution":{"allowedEmailDomains":["@Acme.com","b.org"],"requireEmail":1}}', '{"attribution":{"allowedEmailDomains":[]}}',
  '{"attribution":{"allowedEmailDomains":"acme.com","allowSkip":0}}', '{"attribution":{"allowedEmailDomains":[7,"acme.com"],"allowSkip":false}}',
  '{"attribution":{"allowedEmailDomains":""}}', '{"attribution":false}',
  '{"mcpCatalog":[{"name":"A B","url":" https://A.Example.com./mcp ","docsUrl":"https://d.example.com","category":"data","auth":"none","transport":"sse","verifiedOn":"2026-01-02x","note":"  n  ","id":"--"},{"name":"😀","url":"https://xn--e28h.example.com"},{"name":"Q","url":"https://[::1]/"}]}',
];

const BINDS: [string, number][] = [["127.0.0.1", 1], ["[::1]", 1], [" LocalHost ", 1], ["10.0.0.5", 8790], ["10.0.0.5", 1], ["relay.corp.internal", 443], ["10.0.0.6", 8790], ["::2", 9], ["[::2]", 9], ["fe80::1", 5], ["host", 0], ["h", 80], ["0.0.0.0", 80], ["", 80]];
const ENDPOINTS = [
  "wss://relay.corp.internal/r", "WSS://Relay.Corp.Internal:443", "ws://relay.corp.internal", "relay.corp.internal:443",
  "my.omp.sh", "wss://my.omp.sh./x", "ws://user@evil.test@my.omp.sh", "ws://my.omp.sh@evil.test", "wss://[::1]:9/", "ws://[::1]:9",
  "evil.test", "ws://evil.test:80", "wss://evil.test:443", "http://my.omp.sh", "not a url", "", "ws://", "ws://my.omp.sh:99999", "my.omp.sh:abc",
];
const MODEL_IDS = ["", "  ", "openai/gpt-5", "Anthropic/Claude-Opus", "x"];
const EMAILS = ["a@acme.com", " A@ACME.COM ", "a@b.org", "a@sub.acme.com", "acme.com", ""];

const view = (mc: m.ManagedConfig | null) => ({
  update: m.resolveUpdatePolicy(mc),
  asksageOnly: m.managedAsksageOnly(mc),
  dangerExec: m.dangerModeAllowed("exec", mc),
  dangerEgress: m.dangerModeAllowed("egress", mc),
  isolation: m.managedRequireIsolation(mc),
  fips: m.managedRequireFips(mc),
  sandboxOn: m.managedSandboxLocksOn(mc),
  foldersLocked: m.managedSandboxFoldersLocked(mc),
  folders: m.managedSandboxFolders(mc),
  roots: m.managedWorkspaceRoots(mc),
  relay: m.managedBrowserRelay(mc),
  jobs: m.managedJobsPolicy(mc),
  jobAuto: m.jobAutoAllowed(mc),
  lanes: m.managedFleetMaxLanes(mc),
  serve: m.collabServeAllowed(mc),
  locks: m.managedLocks(mc),
  attachments: m.managedAttachmentPolicy(mc),
  catalog: m.managedMcpCatalog(mc),
  binds: BINDS.map(([h, p]) => m.authorizeRelayBind(h, p, mc)),
  connects: ENDPOINTS.map((e) => m.authorizeRelayConnect(e, mc)),
  models: MODEL_IDS.map((id) => m.modelAllowed(id, (mc as m.ManagedConfig | null)?.models)),
});

/** These read the live config only: point it at a temp file. */
function live(policy: string | null) {
  const dir = mkdtempSync(join(tmpdir(), "lucid-diff-policy-"));
  const saved = process.env.LUCID_MANAGED_CONFIG;
  try {
    const path = join(dir, "managed-config.json");
    if (policy !== null) writeFileSync(path, policy, { mode: 0o600 });
    process.env.LUCID_MANAGED_CONFIG = path;
    m.__resetManagedCache();
    return { emails: EMAILS.map((e) => m.emailDomainAllowed(e)), skip: m.skipAllowed(), fipsBy: m.managedRequireFipsBy() };
  } finally {
    if (saved === undefined) delete process.env.LUCID_MANAGED_CONFIG; else process.env.LUCID_MANAGED_CONFIG = saved;
    m.__resetManagedCache();
    rmSync(dir, { recursive: true, force: true });
  }
}

const q = "    ";
const reg = (...rows: string[]) => ["HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE", ...rows.map((r) => q + r)].join("\r\n");
const row = (name: string, type: string, value: string) => `${name}${q}${type}${q}${value}`;
const REGISTRY: string[] = [
  "", "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n", reg(row("Unknown", "REG_SZ", "x")),
  reg(row("OrgName", "REG_SZ", "   ")), reg(row("OrgName", "REG_SZ", "  A  B  "), row("OrgName", "REG_SZ", "Last")),
  reg(row("AsksageOnly", "REG_DWORD", "0x0"), row("ExecLock", "REG_DWORD", "junk"), row("EgressLock", "REG_DWORD", "1junk"), row("LoopLock", "REG_DWORD", ""), row("ModelsLock", "REG_DWORD", "-0x2")),
  reg(row("UpdateChannel", "REG_SZ", "nightly"), row("UpdateFeedUrl", "REG_SZ", "https://f")),
  reg(row("ExecDenylist", "REG_MULTI_SZ", "rm\\0 sudo \\0\\0"), row("EgressAllowedHosts", "REG_SZ", "a.com; b.com,,"), row("EgressDeniedHosts", "REG_SZ", " , ; ")),
  reg(row("AttachmentsMaxFiles", "REG_DWORD", "0x19"), row("AttachmentsMaxBytes", "REG_DWORD", "25"), row("AttachmentsRetentionDays", "REG_DWORD", "0X1F")),
  reg(row("SandboxAllowUserOff", "REG_DWORD", "0x0"), row("SandboxReadFolders", "REG_SZ", "%USERPROFILE%\\x"), row("SandboxReadWriteFolders", "REG_SZ", "C:\\a;C:\\b"), row("SandboxLockFolders", "REG_DWORD", "0x1"), row("CryptoRequireFips", "REG_DWORD", "0x1")),
  reg(row("LoggingEnabled", "REG_DWORD", "0x1"), row("LoggingSink", "REG_SZ", "splunk"), row("LoggingEndpoint", "REG_SZ", "https://h/x"), row("LoggingFormat", "REG_SZ", "xml")),
  reg(row("NotificationAgentNames", "REG_DWORD", "0x0"), row("WorkspaceRoots", "REG_SZ", "D:\\w"), row("BrowserRelay", "REG_SZ", "off")),
  reg(row("Json", "REG_SZ", "{ bad")), reg(row("Json", "REG_SZ", "[1,2]"), row("ModelsDenied", "REG_SZ", "x")), reg(row("Json", "REG_SZ", "[]")),
  reg(row("Json", "REG_SZ", "null")), reg(row("Json", "REG_SZ", "\"ab\"")), reg(row("Json", "REG_SZ", "{}")),
  reg(row("Json", "REG_SZ", '{"security":{"exec":{"denylist":["a"],"lock":true},"crypto":{}},"models":{"allowed":["m"]},"collab":"ab","features":{"x":1}}'), row("ExecLock", "REG_DWORD", "0x0"), row("NotificationAgentNames", "REG_DWORD", "0x1"), row("CollabLock", "REG_DWORD", "0x1")),
  reg(row("Json", "REG_SZ", '{"security":"s","logging":[1]}')), reg(row("Json", "REG_SZ", '{"security":{"exec":false}}')),
  "k\n    OrgName    REG_SZ    lf only\n", "OrgName    REG_SZ    no indent", "k\r\n   OrgName   REG_SZ   three spaces",
];

/** Group Policy `Json`, machine file, variable file. */
const SOURCES: [string | null, string | null, string | null][] = [
  [null, null, null], [null, '{"a":1}', null], ['{"a":1}', null, '{"b":1}'], [null, null, '{"b":1}'], [null, '{"a":1}', "{"], ["{", '{"a":1}', null], ['{"a":1}', "{", '{"b":1}'],
  ['{"security":{"exec":{"maxAutoTier":"T3","lock":true},"sandbox":{"readFolders":["a"]}},"models":{"lock":true},"x":1}', '{"security":{"exec":{"maxAutoTier":"T1"},"egress":{"lock":false}},"models":{"denied":["d"]},"x":2}', null],
  ['{"security":{"exec":{"lock":true}}}', '{"security":null}', null], ['{"security":null}', '{"security":false}', null], ['{"a":1}', '{"security":false}', null],
  ['{"collab":{"allowServe":true}}', '{"collab":null}', null], ['{"logging":{"enabled":true}}', '{"logging":{"sink":"file"}}', null], ['{"features":{"a":1}}', '{"features":{"b":2}}', null],
  ['{"attribution":{"requireEmail":true},"jobs":{"maxArmed":1},"skillRegistry":{"enabled":true},"fleet":{"maxLanes":2}}', '{"attribution":{"allowSkip":true},"jobs":{"lock":false},"skillRegistry":{"localRoot":"/x"},"fleet":{}}', null],
  ['{"security":{"egress":{"deniedHosts":7}}}', '{"security":{"egress":{"allowedHosts":["a.example"]}}}', null], ['{"models":{"allowed":["m"]}}', '{"models":{"denied":{}}}', null],
  ['{"future":{"a":1,"b":2}}', '{"future":{"b":3}}', null], ['{"security":{"future":{"a":1}}}', '{"security":{"future":{"b":3}}}', null],
];

export default function cases(): Record<string, Case[]> {
  return {
    policies: [null, ...POLICIES].map((policy) => {
      const loaded = load(policy, null, null);
      return { input: { policy }, output: { ...loaded, view: view(loaded.config), ...live(policy) } };
    }),
    registry: REGISTRY.map((text) => ({ input: { text }, output: load(null, null, text) })),
    sources: SOURCES.map(([json, machine, variable]) => ({ input: { json, machine, variable }, output: load(machine, variable, json === null ? null : reg(row("Json", "REG_SZ", json))) })),
    communityCatalog: [{ input: {}, output: MCP_COMMUNITY_CATALOG }],
  };
}
