// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/managed_config.ts
//
// Enterprise-managed configuration. Admins place a read-only policy file in a machine-wide,
// admin-controlled location (pushed by GPO / Intune / JAMF / other MDM); LucidAgentIDE consumes it
// at startup to ENFORCE org policy — e.g. "attribution requires a corporate email, no skip" and
// "restrict to @company.com". The capability lives here (public repo); the org's actual policy file
// is a tested template kept in the private add-on repo as IP.
//
// SECURITY MODEL (this is policy, not a security-gate decision):
//   - The file must live in an admin-only-writable path so a non-admin user cannot forge policy.
//     Canonical machine paths below; an MDM may instead set LUCID_MANAGED_CONFIG to an explicit path.
//   - On POSIX we ignore a group/world-writable file (tamper guard). On Windows the directory ACL is
//     the control (admins lock %ProgramData%\LucidAgentIDE — documented in the deployment runbook).
//   - We NEVER write this file. Absent/malformed ⇒ run unmanaged (the safe default); a present file
//     only ever ADDS constraints, never relaxes the security gate (invariants #3/#4 are untouched).

import { existsSync, readFileSync, statSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { isAbsolute, join } from "node:path";
import { system32Exe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { ATTACH_LIMITS, type AttachPolicyView } from "./attach_kinds.ts"; // P-ATTACH.1 (ADR-0598)
import { normalizeOrgCatalog, type McpCatalogEntry } from "./renderer/mcp_catalog.ts"; // P-SETUX.1 (ADR-0616): pure, DOM-free

export interface ManagedAttribution {
  /** Require a corporate email (no workstation-only attribution; implies skip is disabled). */
  requireEmail?: boolean;
  /** Allow the user to skip the email prompt (workstation fallback). Default true unless requireEmail. */
  allowSkip?: boolean;
  /** If set, the email must end in one of these domains (e.g. ["company.com","contractor.company.com"]). */
  allowedEmailDomains?: string[];
}
export type UpdateChannel = "github" | "feed" | "managed";

// ── Enterprise security-knob governance (ADR-0068, P-ENT.1) ──────────────────────────────────────
// Managed policy may centrally SET + LOCK the security knobs (exec approval ADR-0066, the loop
// Speed↔Risk dial ADR-0067, egress ADR-0062, and model routing). Cardinal rule, mirroring the existing
// attribution policy: a managed value is a CEILING — the user may always pick something SAFER, never
// riskier — and a `lock` disables the matching UI control ("Managed by <org>"). Absent ⇒ unmanaged for
// that knob (fail-safe). The scanner / fail-closed gate is NEVER touched by policy (invariants #3/#4);
// this module owns the SCHEMA + the pure clamp helpers each decision point calls.

/** The graded exec risk ladder (ADR-0067): T0 read-only · T1 local-mutate · T2 reach-out ·
 *  T3 destructive · T4 catastrophic. Ordered; higher = riskier. */
export type RiskTier = "T0" | "T1" | "T2" | "T3" | "T4";
export const TIER_ORDER: Record<RiskTier, number> = { T0: 0, T1: 1, T2: 2, T3: 3, T4: 4 };
/** Type guard: a value is a known tier. Unknown/garbage ⇒ false (callers fail closed). */
export function isRiskTier(v: unknown): v is RiskTier {
  return typeof v === "string" && Object.prototype.hasOwnProperty.call(TIER_ORDER, v);
}

export interface ManagedExecPolicy {
  /** CEILING for the per-command auto-run tier (ADR-0066/0067). The user may auto-run at a LOWER tier,
   *  never higher. Absent ⇒ no exec ceiling. */
  maxAutoTier?: RiskTier;
  /** Forbid the exec "allow-all shell" danger mode entirely. */
  disableDangerMode?: boolean;
  /** Programs (argv0) the org forbids from any standing allow — they ALWAYS prompt/block. */
  denylist?: string[];
  /** ADR-0157 (P-SANDBOX.1): REQUIRE runtime isolation for exec. When true and no isolating sandbox
   *  backend is available on this machine, exec fail-closes to BLOCKED — never the disclosed
   *  passthrough. Tighten-only, like every managed knob. */
  requireIsolation?: boolean;
  /** Lock the exec controls in the UI ("Managed by <org>"). */
  lock?: boolean;
}

export interface ManagedEgressPolicy {
  /** Restrictive allow-list: when present, ONLY these hosts may be auto-allowed (a host outside the
   *  list always prompts, even if the user allowed it). A ceiling, not an additive pre-approval. */
  allowedHosts?: string[];
  /** Hosts that may NEVER be auto-allowed (always prompt; overrides user allow + danger mode). */
  deniedHosts?: string[];
  /** Forbid the egress "allow-all" danger mode entirely. */
  disableDangerMode?: boolean;
  /** Lock the egress controls in the UI ("Managed by <org>"). */
  lock?: boolean;
}

export interface ManagedLoopPolicy {
  /** CEILING for every unattended /goal dial row (ADR-0067). Clamps each per-command-type dial. */
  maxAutoTier?: RiskTier;
  /** Lock the loop dial in the UI ("Managed by <org>"). */
  lock?: boolean;
}

/** P-SANDBOX.14 (ADR-0394): governance for the Windows AppContainer sandbox the user controls from the
 *  Security panel (ADR-0390 switch, ADR-0391 folders). `allowUserOff: false` locks the switch ON without
 *  the fail-closed exec block that `exec.requireIsolation` adds; the folder lists are admin-approved grants
 *  applied at every contained spawn (still bounded by refuseGrantPath); `lockUserFolders` stops users and
 *  the agent from adding folders of their own (revoking stays allowed, it only narrows access). */
export interface ManagedSandboxPolicy {
  /** false: the user cannot turn the Windows sandbox off. Absent or true: the switch is the user's. */
  allowUserOff?: boolean;
  /** Folders the contained agent may read. `%VAR%` and a leading `~` expand per user. */
  readFolders?: string[];
  /** Folders the contained agent may read and write. */
  readWriteFolders?: string[];
  /** Users (and the agent's sandbox_grant_dir tool) may not add folders; only the policy lists apply. */
  lockUserFolders?: boolean;
}

/** ADR-0473 (P-FIPS.1): cryptography governance. `requireFips: true` makes every crypto operation of
 *  harness/crypto/fips_crypto.ts fail closed (FipsRequiredError) unless a FIPS 140-validated OS module
 *  performs it; there is no non-validated fallback. Tighten-only by construction: fips_crypto.ts reads it
 *  from each source on its own (managedRequireFipsBy) and ORs them, so `false` in one source never
 *  overrides `true` in another. */
export interface ManagedCryptoPolicy {
  requireFips?: boolean;
}

/** P-ATTACH.1 (ADR-0598): files users add to the prompt bars. Each number is a ceiling clamped to
 *  ATTACH_LIMITS (a policy can only tighten); `enabled: false` turns attachments off. Absent = on, at the
 *  built-in limits. */
export interface ManagedAttachmentsPolicy {
  enabled?: boolean;
  /** Files per message (images included). */
  maxFiles?: number;
  /** Bytes per file. */
  maxBytes?: number;
  /** Days a staged copy is kept before the sweeper deletes it. */
  retentionDays?: number;
}

export interface ManagedSecurity {
  exec?: ManagedExecPolicy;
  egress?: ManagedEgressPolicy;
  loop?: ManagedLoopPolicy;
  sandbox?: ManagedSandboxPolicy;
  crypto?: ManagedCryptoPolicy;
  attachments?: ManagedAttachmentsPolicy;
}

/** SIEM/audit sink configuration, consumed by ADR-0069 (P-ENT.2). Schema only here; the dispatcher +
 *  connectors live in the export seam. */
export interface ManagedLogging {
  enabled?: boolean;
  sink?: "file" | "splunk" | "syslog" | "elastic" | "aws" | "azure" | "gcp" | "tenable";
  endpoint?: string;
  format?: "ocsf" | "cef" | "json";
}

/** Central model-routing governance — generalizes the legacy top-level `asksageOnly` lock. */
export interface ManagedModels {
  /** Force gov-gateway-only (AskSage) routing — generalizes top-level `asksageOnly`. */
  asksageOnly?: boolean;
  /** Restrictive allow-list of provider/model id substrings; when present, only matching models route. */
  allowed?: string[];
  /** Provider/model id substrings that are always forbidden (overrides `allowed`). */
  denied?: string[];
  /** Lock the model picker / routing controls in the UI ("Managed by <org>"). */
  lock?: boolean;
}

/** ADR-0193 (P-COLLAB.6): governance for live-session collaboration - specifically the OPTIONAL embedded
 *  relay ("be the relay" toggle) and which relay endpoints a user may use. Rock-solid + tighten-only, the
 *  same model as the other knobs: a managed value only ever CONSTRAINS, never relaxes; absent ⇒ personal
 *  default. The embedded relay is the one inbound-listener attack surface, so its bind is allowlisted
 *  ABSOLUTELY (fail-closed) under management. */
export interface ManagedCollabPolicy {
  /** Master switch for hosting the embedded relay. false ⇒ the user may NOT be a relay (the toggle is
   *  disabled AND the server refuses to start). Absent/true ⇒ allowed (but the toggle is still off by
   *  default). Tighten-only. */
  allowServe?: boolean;
  /** ABSOLUTE allowlist of bind targets the embedded relay may listen on: `host` or `host:port`, where host
   *  is an IP or DNS name (e.g. "10.0.0.5:8790", "relay.corp.internal"). Localhost (127.0.0.1/::1/localhost)
   *  is ALWAYS permitted. Under management, a NON-localhost (LAN) bind is REFUSED unless it matches an entry
   *  here - LAN exposure is admin-allowlist-only (fail-closed). Absent + unmanaged ⇒ the user's own machine,
   *  their call. */
  allowedBinds?: string[];
  /** Restrict which relay ENDPOINTS a user may CONNECT to (host or guest): `host`/`host:port`/IP/DNS. When
   *  present, hosting-through or joining a relay outside the list is refused. Absent ⇒ no connect restriction
   *  (connecting is lower-risk than serving; restrict only if the admin opts in). */
  allowedRelays?: string[];
  /** Lock the collaboration controls in the UI ("Managed by <org>"). */
  lock?: boolean;
}

/** ADR-0102 (P-SKILLREG.2): the skill-registry publish targets. Public ships only the LOCAL publisher +
 *  the seam; remote publishers (cloud OCI / custom git) are private add-on IP that register against the
 *  same interface and read their own endpoints from here. Schema only — no remote impls in this repo. */
export interface ManagedSkillRegistry {
  /** Master switch; false disables publishing entirely. Default on. */
  enabled?: boolean;
  /** Absolute path to the Local Skills Registry store. Default ~/.omp/skill-registry. */
  localRoot?: string;
  /** Declared remote publish targets. A target with no registered publisher (public repo) is a clean
   *  no-op at publish time; the private add-on's connectors implement these against RegistryPublisher. */
  remotes?: { name: string; kind: string; endpoint?: string }[];
}

/** ADR-0804: one admin switch per feature (regulated_policy.ts RegulatedFeature). */
export interface ManagedFeatures {
  /** Agent names in OS notifications (they can carry ticket titles). */
  agentNames?: boolean;
}

export interface ManagedConfig {
  /** Shown as "Managed by <orgName>" in the UI. */
  orgName?: string;
  attribution?: ManagedAttribution;
  /** Force AskSage-only (gov gateway) routing. */
  asksageOnly?: boolean;
  /** ADR-A009: which in-app update channel this fleet uses. Default "github" (today's public feed).
   *  "feed" = electron-updater generic provider against a customer-hosted mirror (needs updateFeedUrl);
   *  "managed" = IT owns the version (MSI/MSIX/rpm/deb/pkg), so the in-app update check is DISABLED. */
  updateChannel?: UpdateChannel;
  /** The customer-hosted feed URL for updateChannel:"feed" (mirrors latest*.yml + installers). */
  updateFeedUrl?: string;
  /** ADR-0068 (P-ENT.1): centrally set + lock the exec/egress/loop security knobs. */
  security?: ManagedSecurity;
  /** ADR-0068: SIEM/audit sink config (consumed by ADR-0069, P-ENT.2). */
  logging?: ManagedLogging;
  /** ADR-0068: central model-routing governance (generalizes `asksageOnly`). */
  models?: ManagedModels;
  /** ADR-0102 (P-SKILLREG.2): skill-registry publish targets (local publisher public; remotes private). */
  skillRegistry?: ManagedSkillRegistry;
  /** ADR-0193 (P-COLLAB.6): governance for the optional embedded collab relay + allowed relay endpoints. */
  collab?: ManagedCollabPolicy;
  /** ADR-0103 (P-FS.1): restrict the in-app folder browser + workspace selection to these roots.
   *  Unset/empty = the full filesystem (the individual-user default). When set, the browser is confined
   *  to these subtrees and never offers a parent above them. Only TIGHTENS (mirrors ADR-0068). */
  workspaceRoots?: string[];
  /** ADR-0616 (P-SETUX.1): the org-authorized MCP servers shown in Settings > Connectors "Quick connect"
   *  instead of the community catalog. Each item: `{ id?, name, url, transport?: "http"|"sse",
   *  auth?: "oauth"|"token"|"none", docsUrl?, category?, note? }`. Untrusted JSON: managedMcpCatalog
   *  keeps only well-formed https entries. Absent or empty = the community catalog. */
  mcpCatalog?: unknown[];
  /** The omp Chrome browser relay's native-messaging host (desktop/browser_relay_host.ts): "off" refuses
   *  installing it, "user" (default) lets the user install it from Settings, "auto" registers it at engine
   *  start. Read through managedBrowserRelay, which fails closed on a value it does not know. */
  browserRelay?: string;
  /** Absolute folder the relay's Chrome extension is installed to, so its path-derived extension id is the
   *  same on every machine and an admin can allowlist it. Absent or not absolute = omp's per-user folder. */
  browserRelayExtensionDir?: string;
  /** ADR-0483 (P-WAKE.1): scheduled-job policy. Every key tightens, except `allowExternalWake: true`, which turns
   *  running armed jobs while LUCID is closed on for the organization (off by default). Read through managedJobsPolicy. */
  jobs?: { enabled?: boolean; allowExternalWake?: boolean; maxAutoTier?: RiskTier; maxArmed?: number; lock?: boolean };
  /** ADR-0483 (P-WAKE.1): `maxLanes` caps concurrent Fleet lanes, scheduled and interactive alike. Read through
   *  managedFleetMaxLanes. */
  fleet?: { maxLanes?: number };
  /** ADR-0804: admin switches for what LUCID shows outside itself. `false` turns one off. Under a regulated posture
   *  (managed AsksageOnly, RequireFips or RequireIsolation) the features marked off by default in regulated_policy.ts
   *  stay off unless the value is literally `true`; CUI lockdown still applies on top. GPO flat value (DWORD):
   *  NotificationAgentNames. */
  features?: ManagedFeatures;
  /** Reserved/extensible: pinned mcpServers, BI endpoint, etc. */
  [k: string]: unknown;
}

export interface UpdatePolicy {
  channel: UpdateChannel;
  /** Present only when channel === "feed". */
  feedUrl?: string;
}

/** The canonical admin-only machine policy path for this platform. */
function machinePolicyPath(): string {
  if (process.platform === "win32") return join(process.env.ProgramData || "C:\\ProgramData", "LucidAgentIDE", "managed-config.json");
  if (process.platform === "darwin") return "/Library/Application Support/LucidAgentIDE/managed-config.json";
  return "/etc/lucidagentide/managed-config.json";
}

function candidatePaths(): string[] {
  const list: string[] = [];
  const envPath = process.env.LUCID_MANAGED_CONFIG; // MDM may point us at an explicit path
  if (envPath) list.push(envPath);
  list.push(machinePolicyPath());
  return list;
}

/** POSIX tamper guard: a policy file a non-admin could write (group/world-writable) is not trusted. */
function trustworthy(path: string): boolean {
  if (process.platform === "win32") return true; // directory ACL is the control (deployment runbook)
  try { return (statSync(path).mode & 0o022) === 0; } catch { return false; }
}

let cached: { config: ManagedConfig | null; path: string | null } | undefined;
/** The GPO registry policy, read (reg.exe spawned) once per process and shared by both readers. */
let cachedRegistry: { config: ManagedConfig | null; path: string | null; damaged?: string } | undefined;

/** First trustworthy policy FILE candidate (the canonical MDM channel). Null ⇒ no file policy. */
function fileConfig(): { config: ManagedConfig | null; path: string | null } {
  for (const p of candidatePaths()) {
    if (!existsSync(p) || !trustworthy(p)) continue;
    try {
      const c = JSON.parse(readFileSync(p, "utf8"));
      if (c && typeof c === "object") return { config: c as ManagedConfig, path: p };
    } catch { /* malformed admin file → run unmanaged rather than lock users out */ }
  }
  return { config: null, path: null };
}

/** ADR-0783 amendment (F5, PR #868 review item 5): the policy source that is present but cannot be used, or null.
 *  managedConfig() runs unmanaged past such a file so users are not locked out, but a caller that refuses under a
 *  managed policy (Commit, which runs repository hooks on the host) must not read "damaged" as "unmanaged": it
 *  refuses while this names a source. A policy file candidate that exists but is unreadable, not a JSON object, or
 *  writable by non-admins (POSIX), and a GPO `Json` blob that does not parse, are damaged. The files are read on
 *  every call (a repaired file takes effect at once); the registry is read once per process, as managedConfig reads it. */
export function managedPolicyDamaged(): string | null {
  for (const p of candidatePaths()) {
    if (!existsSync(p)) continue;
    if (!trustworthy(p) || !policyFileAt(p)) return p;
  }
  const reg = (cachedRegistry ??= registryConfig());
  return reg.damaged ?? null;
}

/** PURE: the GPO `Json` value in `reg query` output is present and is not a JSON object. */
export function registryJsonDamaged(regOutput: string): boolean {
  for (const line of regOutput.split(/\r?\n/)) {
    const m = /^\s+Json\s{4,}REG_\w+\s{4,}(.*)$/.exec(line);
    if (!m || !m[1]!.trim()) continue;
    try { const o: unknown = JSON.parse(m[1]!.trim()); return !(o && typeof o === "object" && !Array.isArray(o)); } catch { return true; }
  }
  return false;
}

/** Load + cache the effective managed config: the Windows Group-Policy registry (admin-only HKLM)
 *  merged UNDER the policy file (the file wins per leaf), per ADR-0068. Null config ⇒ unmanaged. */
export function managedConfig(): { config: ManagedConfig | null; path: string | null } {
  if (cached) return cached;
  const file = fileConfig();
  const reg = (cachedRegistry ??= registryConfig()); // win32-only; null elsewhere
  const config = mergeManaged(reg.config, file.config); // file overlays registry
  return (cached = { config, path: file.path ?? reg.path });
}

/** How long one registry answer serves managedPolicyNow (reg.exe is a process start; the files are read every time). */
const REGISTRY_NOW_MS = 2_000;
let registryNow: { at: number; reg: { config: ManagedConfig | null; path: string | null; damaged?: string } } | undefined;

/** The administrator's policy as its sources say at this call, for a check that runs while LUCID stays open:
 *  the policy files are read on every call and the Windows registry at most every REGISTRY_NOW_MS. `config` is
 *  merged as managedConfig merges it; `damaged` names a source that is present but cannot be used, as
 *  managedPolicyDamaged does. Nothing here is kept for managedConfig's callers. */
export function managedPolicyNow(): { config: ManagedConfig | null; damaged: string | null } {
  const at = Date.now();
  if (!registryNow || at < registryNow.at || at - registryNow.at >= REGISTRY_NOW_MS) registryNow = { at, reg: registryConfig() };
  const reg = registryNow.reg;
  let damaged: string | null = null;
  for (const p of candidatePaths()) {
    if (!existsSync(p)) continue;
    if (!trustworthy(p) || !policyFileAt(p)) { damaged = p; break; }
  }
  return { config: mergeManaged(reg.config, fileConfig().config), damaged: damaged ?? reg.damaged ?? null };
}

/** One policy file parsed on its own (no trust or precedence rule: see managedRequireFipsBy). */
function policyFileAt(path: string): ManagedConfig | null {
  try {
    const c: unknown = JSON.parse(readFileSync(path, "utf8"));
    return c && typeof c === "object" && !Array.isArray(c) ? (c as ManagedConfig) : null;
  } catch { return null; }
}

/** The policy sources requireFips is read from, each on its own. */
export interface FipsPolicySources {
  registry: ManagedConfig | null;
  machineFile: ManagedConfig | null;
  envFile: ManagedConfig | null;
}

/** ADR-0473 (P-FIPS.1, security review FIPS-POLICY-LOOSENABLE): the sources that REQUIRE a FIPS
 *  140-validated module. Monotonic by construction: requireFips is the OR of the GPO registry
 *  (`CryptoRequireFips`), the canonical machine policy file and the LUCID_MANAGED_CONFIG file, each read
 *  independently, so no single source (in particular a user-chosen LUCID_MANAGED_CONFIG file saying
 *  `requireFips: false`) can turn off a mandate another source sets. Pure. */
export function requireFipsFrom(s: FipsPolicySources): string[] {
  const by: string[] = [];
  if (managedRequireFips(s.registry)) by.push(`GPO ${GPO_KEY}\\CryptoRequireFips`);
  if (managedRequireFips(s.machineFile)) by.push("the machine policy file security.crypto.requireFips");
  if (managedRequireFips(s.envFile)) by.push("the LUCID_MANAGED_CONFIG policy file security.crypto.requireFips");
  return by;
}

let cachedFipsBy: string[] | undefined;
/** requireFipsFrom over the live sources (cached like managedConfig; __resetManagedCache re-reads). A
 *  source can only ADD the requirement, so no trust check is needed to honor it: the most a forged file
 *  can do is make this host stricter. */
export function managedRequireFipsBy(): string[] {
  if (cachedFipsBy) return cachedFipsBy;
  const machine = machinePolicyPath();
  const envPath = process.env.LUCID_MANAGED_CONFIG;
  return (cachedFipsBy = requireFipsFrom({
    registry: (cachedRegistry ??= registryConfig()).config,
    machineFile: existsSync(machine) ? policyFileAt(machine) : null,
    envFile: envPath && existsSync(envPath) ? policyFileAt(envPath) : null,
  }));
}

/** Test-only: drop the cache so a freshly-written policy file is re-read. */
export function __resetManagedCache(): void { cached = undefined; cachedRegistry = undefined; cachedFipsBy = undefined; registryNow = undefined; }

/** Does `email` satisfy the managed allowed-domains policy? (true when no policy / no email check.) */
export function emailDomainAllowed(email: string): boolean {
  const domains = managedConfig().config?.attribution?.allowedEmailDomains;
  if (!domains || domains.length === 0) return true;
  const e = email.trim().toLowerCase();
  return domains.some((d) => e.endsWith("@" + d.toLowerCase().replace(/^@/, "")));
}

/** Whether the user is allowed to skip the email prompt under managed policy. */
export function skipAllowed(): boolean {
  const a = managedConfig().config?.attribution;
  if (!a) return true;
  if (a.requireEmail) return false;
  return a.allowSkip !== false;
}

/** ADR-A009 (#74): resolve the effective update policy from a (possibly null) managed config. PURE so it
 *  is unit-testable without files. Fail-safe defaults:
 *   - unmanaged / unset / unknown value ⇒ "github" (today's behavior — never silently disable updates),
 *   - "feed" with a non-blank URL ⇒ feed against that URL,
 *   - "feed" with NO usable URL ⇒ "managed" (disable the check rather than hit a wrong/empty feed); usable means
 *     https, or http only on a loopback host (a local test feed), so update bytes never travel in the clear,
 *   - "managed" ⇒ disable the in-app check (IT owns the version). */
export function resolveUpdatePolicy(mc: ManagedConfig | null): UpdatePolicy {
  const channel = mc?.updateChannel;
  if (channel === "managed") return { channel: "managed" };
  if (channel === "feed") {
    const feedUrl = typeof mc?.updateFeedUrl === "string" ? mc.updateFeedUrl.trim() : "";
    return safeFeedUrl(feedUrl) ? { channel: "feed", feedUrl } : { channel: "managed" };
  }
  return { channel: "github" }; // default + unknown value
}

/** An update feed URL the updater may call: https anywhere, http only on a loopback host. */
function safeFeedUrl(raw: string): boolean {
  let u: URL;
  try { u = new URL(raw); } catch { return false; }
  if (u.protocol === "https:") return true;
  return u.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(u.hostname);
}

/** Read-side: the effective update policy from the live managed config. */
export function updatePolicy(): UpdatePolicy { return resolveUpdatePolicy(managedConfig().config); }

// ── Windows Group-Policy channel (ADR-0068) ──────────────────────────────────────────────────────
// ADMX/Intune push to HKLM\Software\Policies\LucidAgentIDE; that hive is admin-only by ACL, the same
// tamper model as the file. The READER (spawns reg.exe) is thin; the pure PARSER + MERGE are tested.

const GPO_KEY = "HKLM\\Software\\Policies\\LucidAgentIDE";

/** A REG_DWORD prints as hex ("0x1"); treat any nonzero as true. */
function dwordTrue(v?: string): boolean {
  const n = v ? parseInt(v.trim(), 16) : 0;
  return Number.isFinite(n) && n !== 0;
}

/** A REG_DWORD's number ("0x19" -> 25); absent or unparsable = undefined. */
function dwordNum(v?: string): number | undefined {
  if (!v || !/^\s*0x[0-9a-f]+\s*$/i.test(v)) return undefined;
  return parseInt(v.trim(), 16);
}

/** Split a list value: REG_MULTI_SZ (reg.exe prints `\0` between entries) or a CSV REG_SZ. */
function regList(v?: string): string[] | undefined {
  if (v == null) return undefined;
  const parts = (v.includes("\\0") ? v.split("\\0") : v.split(/[,;]/)).map((s) => s.trim()).filter(Boolean);
  return parts.length ? parts : undefined;
}

/** Parse `reg query <key> /s` output into the ManagedConfig shape. Recognizes a `Json` value (a full
 *  JSON policy blob) as the base, then overlays known flat values. Unknown values are ignored; malformed
 *  input ⇒ null (fail-safe to unmanaged). Pure + total — the test surface for the GPO channel. */
export function parseRegistryPolicy(regOutput: string): ManagedConfig | null {
  const vals = new Map<string, string>();
  for (const line of regOutput.split(/\r?\n/)) {
    const m = /^\s+(.+?)\s{4,}REG_\w+\s{4,}(.*)$/.exec(line);
    if (m) vals.set(m[1]!.trim(), m[2]!);
  }
  if (vals.size === 0) return null;
  const str = (k: string) => { const v = vals.get(k); return v != null && v.trim() ? v.trim() : undefined; };
  const bool = (k: string) => (vals.has(k) ? dwordTrue(vals.get(k)) : undefined);
  const list = (k: string) => regList(vals.get(k));

  let cfg: ManagedConfig = {};
  const json = str("Json");
  if (json) { try { const o = JSON.parse(json); if (o && typeof o === "object") cfg = o as ManagedConfig; } catch { /* ignore malformed blob */ } }

  const orgName = str("OrgName"); if (orgName) cfg.orgName = orgName;
  const asksageOnly = bool("AsksageOnly"); if (asksageOnly !== undefined) cfg.asksageOnly = asksageOnly;
  const updateChannel = str("UpdateChannel");
  if (updateChannel === "github" || updateChannel === "feed" || updateChannel === "managed") cfg.updateChannel = updateChannel;
  const updateFeedUrl = str("UpdateFeedUrl"); if (updateFeedUrl) cfg.updateFeedUrl = updateFeedUrl;

  const exec: ManagedExecPolicy = { ...(cfg.security?.exec ?? {}) };
  const execTier = str("ExecMaxAutoTier"); if (isRiskTier(execTier)) exec.maxAutoTier = execTier;
  const execDanger = bool("ExecDisableDangerMode"); if (execDanger !== undefined) exec.disableDangerMode = execDanger;
  const execLock = bool("ExecLock"); if (execLock !== undefined) exec.lock = execLock;
  const execDeny = list("ExecDenylist"); if (execDeny) exec.denylist = execDeny;
  const execIso = bool("ExecRequireIsolation"); if (execIso !== undefined) exec.requireIsolation = execIso; // ADR-0157

  const egress: ManagedEgressPolicy = { ...(cfg.security?.egress ?? {}) };
  const egAllowed = list("EgressAllowedHosts"); if (egAllowed) egress.allowedHosts = egAllowed;
  const egDenied = list("EgressDeniedHosts"); if (egDenied) egress.deniedHosts = egDenied;
  const egDanger = bool("EgressDisableDangerMode"); if (egDanger !== undefined) egress.disableDangerMode = egDanger;
  const egLock = bool("EgressLock"); if (egLock !== undefined) egress.lock = egLock;

  const loop: ManagedLoopPolicy = { ...(cfg.security?.loop ?? {}) };
  const loopTier = str("LoopMaxAutoTier"); if (isRiskTier(loopTier)) loop.maxAutoTier = loopTier;
  const loopLock = bool("LoopLock"); if (loopLock !== undefined) loop.lock = loopLock;

  // P-SANDBOX.14 (ADR-0394): the Windows sandbox switch and folders.
  const sandbox: ManagedSandboxPolicy = { ...(cfg.security?.sandbox ?? {}) };
  const sbOff = bool("SandboxAllowUserOff"); if (sbOff !== undefined) sandbox.allowUserOff = sbOff;
  const sbRead = list("SandboxReadFolders"); if (sbRead) sandbox.readFolders = sbRead;
  const sbRw = list("SandboxReadWriteFolders"); if (sbRw) sandbox.readWriteFolders = sbRw;
  const sbLock = bool("SandboxLockFolders"); if (sbLock !== undefined) sandbox.lockUserFolders = sbLock;

  // ADR-0473 (P-FIPS.1): require a FIPS 140-validated crypto module.
  const crypto: ManagedCryptoPolicy = { ...(cfg.security?.crypto ?? {}) };
  const cryptoFips = bool("CryptoRequireFips"); if (cryptoFips !== undefined) crypto.requireFips = cryptoFips;

  // P-ATTACH.1 (ADR-0598): prompt-bar file attachments (DWORDs; managedAttachmentPolicy clamps them).
  const attachments: ManagedAttachmentsPolicy = { ...(cfg.security?.attachments ?? {}) };
  const atOn = bool("AttachmentsEnabled"); if (atOn !== undefined) attachments.enabled = atOn;
  const atFiles = dwordNum(vals.get("AttachmentsMaxFiles")); if (atFiles !== undefined) attachments.maxFiles = atFiles;
  const atBytes = dwordNum(vals.get("AttachmentsMaxBytes")); if (atBytes !== undefined) attachments.maxBytes = atBytes;
  const atDays = dwordNum(vals.get("AttachmentsRetentionDays")); if (atDays !== undefined) attachments.retentionDays = atDays;

  const security: ManagedSecurity = { ...(cfg.security ?? {}) };
  if (Object.keys(attachments).length) security.attachments = attachments;
  if (Object.keys(crypto).length) security.crypto = crypto;
  if (Object.keys(sandbox).length) security.sandbox = sandbox;
  if (Object.keys(exec).length) security.exec = exec;
  if (Object.keys(egress).length) security.egress = egress;
  if (Object.keys(loop).length) security.loop = loop;
  if (Object.keys(security).length) cfg.security = security;

  const models: ManagedModels = { ...(cfg.models ?? {}) };
  const mAsk = bool("ModelsAsksageOnly"); if (mAsk !== undefined) models.asksageOnly = mAsk;
  const mAllowed = list("ModelsAllowed"); if (mAllowed) models.allowed = mAllowed;
  const mDenied = list("ModelsDenied"); if (mDenied) models.denied = mDenied;
  const mLock = bool("ModelsLock"); if (mLock !== undefined) models.lock = mLock;
  if (Object.keys(models).length) cfg.models = models;

  const wsRoots = list("WorkspaceRoots"); if (wsRoots) cfg.workspaceRoots = wsRoots; // ADR-0103 (P-FS.1)

  const brMode = str("BrowserRelay"); if (brMode) cfg.browserRelay = brMode; // the omp Chrome relay host
  const brDir = str("BrowserRelayExtensionDir"); if (brDir) cfg.browserRelayExtensionDir = brDir;

  // ADR-0804: per-feature admin switches.
  const agentNames = bool("NotificationAgentNames");
  if (agentNames !== undefined) cfg.features = { ...(cfg.features ?? {}), agentNames };

  // ADR-0193 (P-COLLAB.6): embedded-relay governance.
  const collab: ManagedCollabPolicy = { ...(cfg.collab ?? {}) };
  const cServe = bool("CollabAllowServe"); if (cServe !== undefined) collab.allowServe = cServe;
  const cBinds = list("CollabAllowedBinds"); if (cBinds) collab.allowedBinds = cBinds;
  const cRelays = list("CollabAllowedRelays"); if (cRelays) collab.allowedRelays = cRelays;
  const cLock = bool("CollabLock"); if (cLock !== undefined) collab.lock = cLock;
  if (Object.keys(collab).length) cfg.collab = collab;

  const logging: ManagedLogging = { ...(cfg.logging ?? {}) };
  const lEnabled = bool("LoggingEnabled"); if (lEnabled !== undefined) logging.enabled = lEnabled;
  const lSink = str("LoggingSink");
  if (lSink && ["file", "splunk", "syslog", "elastic", "aws", "azure", "gcp", "tenable"].includes(lSink)) logging.sink = lSink as ManagedLogging["sink"];
  const lEndpoint = str("LoggingEndpoint"); if (lEndpoint) logging.endpoint = lEndpoint;
  const lFormat = str("LoggingFormat"); if (lFormat === "ocsf" || lFormat === "cef" || lFormat === "json") logging.format = lFormat;
  if (Object.keys(logging).length) cfg.logging = logging;

  return Object.keys(cfg).length ? cfg : null;
}

/** Read the Windows Group-Policy registry. Non-Windows ⇒ null; any failure ⇒ null (fail-safe). */
function registryConfig(): { config: ManagedConfig | null; path: string | null; damaged?: string } {
  if (process.platform !== "win32") return { config: null, path: null };
  try {
    // stderr is discarded: with no policy key (the normal unmanaged case) reg.exe prints "ERROR: The system
    // was unable to find the specified registry key or value." and, inherited, that line leaked onto every
    // caller's stderr (the `lucid` CLI's JSON error stream included). The catch below already maps the
    // non-zero exit to "unmanaged".
    const out = execFileSync(system32Exe("reg.exe"), ["query", GPO_KEY, "/s"], { encoding: "utf8", windowsHide: true, timeout: 4000, stdio: ["ignore", "pipe", "ignore"] });
    const cfg = parseRegistryPolicy(out);
    const damaged = registryJsonDamaged(out) ? `${GPO_KEY}\\Json` : undefined;
    return { ...(cfg ? { config: cfg, path: GPO_KEY } : { config: null, path: null }), ...(damaged ? { damaged } : {}) };
  } catch { return { config: null, path: null }; }
}

/** Overlay `over` onto `base` (over wins per leaf), deep for the `security` sub-objects so a file can
 *  override ONE sub-knob without wiping the registry's other sub-policies. Pure. */
export function mergeManaged(base: ManagedConfig | null, over: ManagedConfig | null): ManagedConfig | null {
  if (!base) return over;
  if (!over) return base;
  const merged: ManagedConfig = { ...base, ...over };
  if (base.security || over.security) {
    const sec: ManagedSecurity = { ...(base.security ?? {}), ...(over.security ?? {}) };
    for (const k of ["exec", "egress", "loop", "sandbox", "crypto", "attachments"] as const) {
      const b = base.security?.[k]; const o = over.security?.[k];
      if (b || o) (sec as Record<string, unknown>)[k] = { ...(b ?? {}), ...(o ?? {}) };
    }
    merged.security = sec;
  }
  if (base.models || over.models) merged.models = { ...(base.models ?? {}), ...(over.models ?? {}) };
  if (base.logging || over.logging) merged.logging = { ...(base.logging ?? {}), ...(over.logging ?? {}) };
  if (base.collab || over.collab) merged.collab = { ...(base.collab ?? {}), ...(over.collab ?? {}) };
  if (base.features || over.features) merged.features = { ...(base.features ?? {}), ...(over.features ?? {}) };
  return merged;
}

// ── Pure clamp / lock helpers (ADR-0068) ─────────────────────────────────────────────────────────

/** The cardinal clamp: the effective auto-run tier is never RISKIER than the managed CEILING — the
 *  user may go safer, never higher. Pure + total, ALWAYS returns a concrete tier. An unset/garbage user
 *  choice fails closed to the safest tier (T0); an unset/garbage ceiling means no limit (user stands). */
export function clampToManaged(userTier: RiskTier | undefined, ceiling: RiskTier | undefined): RiskTier {
  const user: RiskTier = isRiskTier(userTier) ? userTier : "T0";
  if (!isRiskTier(ceiling)) return user;
  return TIER_ORDER[user] <= TIER_ORDER[ceiling] ? user : ceiling;
}

/** Whether the "allow-all" danger mode is permitted for a knob (a managed `disableDangerMode` forbids
 *  it — tighten only). */
export function dangerModeAllowed(kind: "exec" | "egress", mc: ManagedConfig | null = managedConfig().config): boolean {
  const s = mc?.security;
  return kind === "exec" ? !s?.exec?.disableDangerMode : !s?.egress?.disableDangerMode;
}

/** Whether a model id may route under managed policy: a denied substring always blocks (overrides
 *  allow); a non-empty allow-list restricts routing to matching ids. asksageOnly is enforced
 *  separately (it forces the gateway). Pure when given `models`. */
export function modelAllowed(modelId: string, models: ManagedModels | undefined = managedConfig().config?.models): boolean {
  if (!models) return true;
  const id = (modelId ?? "").trim().toLowerCase();
  if (!id) return true;
  const denied = (models.denied ?? []).map((d) => d.toLowerCase()).filter(Boolean);
  if (denied.some((d) => id.includes(d))) return false;
  const allowed = (models.allowed ?? []).map((a) => a.toLowerCase()).filter(Boolean);
  if (allowed.length && !allowed.some((a) => id.includes(a))) return false;
  return true;
}

/** The effective gov-gateway-only lock, OR-ing the legacy top-level flag and the new models block. */
export function managedAsksageOnly(mc: ManagedConfig | null = managedConfig().config): boolean {
  return !!mc?.asksageOnly || !!mc?.models?.asksageOnly;
}

/** ADR-0157 (P-SANDBOX.1): whether managed policy REQUIRES runtime isolation for exec (the tighten-only
 *  "require-isolation" knob). Absent/unmanaged/false = no requirement (personal default = the disclosed
 *  passthrough). Pure when given `mc`. */
export function managedRequireIsolation(mc: ManagedConfig | null = managedConfig().config): boolean {
  return !!mc?.security?.exec?.requireIsolation;
}

/** ADR-0473 (P-FIPS.1): whether managed policy REQUIRES a FIPS 140-validated crypto module
 *  (`security.crypto.requireFips === true`, GPO flat value `CryptoRequireFips`). Only a literal true
 *  counts. Pure when given `mc`. Reads ONE config; the enforced requirement is managedRequireFipsBy (the
 *  OR over every source), never this applied to the merged config. */
export function managedRequireFips(mc: ManagedConfig | null = managedConfig().config): boolean {
  return mc?.security?.crypto?.requireFips === true;
}

/** P-SANDBOX.14 (ADR-0394): does policy keep the Windows sandbox switch ON? Either knob does:
 *  exec.requireIsolation (which also blocks exec when isolation is unavailable) or sandbox.allowUserOff
 *  === false (which only removes the user's Off). Pure when given `mc`. */
export function managedSandboxLocksOn(mc: ManagedConfig | null = managedConfig().config): boolean {
  return managedRequireIsolation(mc) || mc?.security?.sandbox?.allowUserOff === false;
}

/** P-ATTACH.1 (ADR-0598): the effective attachment policy. Each number is floored to an integer and clamped to
 *  [1, ATTACH_LIMITS], so a policy can only tighten (a value below 1 is the tightest, 1); a missing or
 *  non-numeric value keeps the built-in limit. Only a literal `enabled: false` turns attachments off. Pure
 *  when given `mc`. */
export function managedAttachmentPolicy(mc: ManagedConfig | null = managedConfig().config): AttachPolicyView {
  const a = mc?.security?.attachments;
  const clamp = (v: unknown, ceiling: number): number =>
    typeof v === "number" && Number.isFinite(v) ? Math.max(1, Math.min(Math.floor(v), ceiling)) : ceiling;
  return {
    enabled: a?.enabled !== false,
    files: clamp(a?.maxFiles, ATTACH_LIMITS.files),
    bytes: clamp(a?.maxBytes, ATTACH_LIMITS.bytes),
    retentionDays: clamp(a?.retentionDays, ATTACH_LIMITS.retentionDays),
  };
}

/** ADR-0616 (P-SETUX.1): the org-authorized MCP catalog, normalized (https only, `source: "org"`). Unmanaged
 *  or absent = []. Pure when given `mc`. */
export function managedMcpCatalog(mc: ManagedConfig | null = managedConfig().config): McpCatalogEntry[] {
  return normalizeOrgCatalog(mc?.mcpCatalog);
}

/** P-SANDBOX.14: may users (and the agent) add sandbox folders of their own? Pure when given `mc`. */
export function managedSandboxFoldersLocked(mc: ManagedConfig | null = managedConfig().config): boolean {
  return !!mc?.security?.sandbox?.lockUserFolders;
}

/** P-SANDBOX.14: the admin-approved folder lists, unexpanded (sandbox_control.policyFolderPlan resolves
 *  them). Non-string entries are dropped. Pure when given `mc`. */
export function managedSandboxFolders(mc: ManagedConfig | null = managedConfig().config): { read: string[]; readWrite: string[] } {
  const clean = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && !!x.trim()).map((x) => x.trim()) : []);
  return { read: clean(mc?.security?.sandbox?.readFolders), readWrite: clean(mc?.security?.sandbox?.readWriteFolders) };
}

/** ADR-0103 (P-FS.1): the managed folder-browser/workspace root allowlist, or null when unmanaged
 *  (full-filesystem browsing). Pure when given `mc`. */
export function managedWorkspaceRoots(mc: ManagedConfig | null = managedConfig().config): string[] | null {
  const r = mc?.workspaceRoots;
  return Array.isArray(r) && r.length ? r.map(String).filter(Boolean) : null;
}

// ── The omp Chrome browser relay's native-messaging host (desktop/browser_relay_host.ts) ──────────

export type BrowserRelayMode = "off" | "user" | "auto";

export interface BrowserRelayPolicy {
  mode: BrowserRelayMode;
  /** The admin's fixed extension folder, or null for omp's per-user default. */
  extensionDir: string | null;
  /** True when the admin set either key (Settings says "Managed by <org>"). */
  managed: boolean;
}

/** What the admin decided about the relay host. Unmanaged or `browserRelay` absent = "user". A value that is
 *  present but not off/user/auto fails CLOSED to "off": the relay lets an agent drive the user's signed-in
 *  Chrome, so a typo must never switch it on. An extension folder that is not absolute is ignored (a relative
 *  path would resolve against whatever the engine's cwd is, so its extension id would differ per launch).
 *  Pure when given `mc`. */
export function managedBrowserRelay(mc: ManagedConfig | null = managedConfig().config): BrowserRelayPolicy {
  const raw = typeof mc?.browserRelay === "string" ? mc.browserRelay.trim().toLowerCase() : "";
  const mode: BrowserRelayMode = raw === "" ? "user" : raw === "off" || raw === "user" || raw === "auto" ? raw : "off";
  const dir = typeof mc?.browserRelayExtensionDir === "string" ? mc.browserRelayExtensionDir.trim() : "";
  return { mode, extensionDir: dir && isAbsolute(dir) ? dir : null, managed: raw !== "" || dir !== "" };
}

/** `allowExternalWake`: the organization turned external wake ON (managed `true`). `externalWakeForcedOff`: it set any
 *  other value, so the user setting cannot turn it on. Both false: unset, and the user setting decides (default off). */
export interface JobsPolicy { enabled: boolean; allowExternalWake: boolean; externalWakeForcedOff: boolean; maxAutoTier: RiskTier | null; maxArmed: number | null; lock: boolean }

/** A managed count: unset = no cap (null); anything but a finite number >= 0 fails CLOSED to 0. */
const managedCount = (v: unknown): number | null => (v === undefined ? null : typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : 0);

/** ADR-0483 item 6: `jobs.enabled: false` refuses arming (and the scheduler fires nothing); `allowExternalWake:
 *  false` registers no OS task and the wake route refuses; `maxAutoTier` caps what a job may auto-approve
 *  (jobAutoAllowed); `maxArmed` caps armed jobs; `lock: true` refuses creating, editing, arming and deleting jobs
 *  (disarming stays allowed). Unset = today's behavior, EXCEPT external wake: unset `allowExternalWake` is OFF under
 *  every posture (an unattended run with LUCID closed is opt-in through the user's Jobs setting, ADR-0483), `true`
 *  turns it on for the organization, and anything else forces it off. A value of the wrong type fails CLOSED: a
 *  switch reads off, a tier reads T0, a count reads 0, a lock reads locked. Pure when given `mc`. */
export function managedJobsPolicy(mc: ManagedConfig | null = managedConfig().config): JobsPolicy {
  const j: Record<string, unknown> = mc?.jobs && typeof mc.jobs === "object" ? mc.jobs : {};
  const on = (v: unknown) => v === undefined || v === true;
  return {
    enabled: on(j.enabled),
    allowExternalWake: j.allowExternalWake === true,
    externalWakeForcedOff: j.allowExternalWake !== undefined && j.allowExternalWake !== true,
    maxAutoTier: j.maxAutoTier === undefined ? null : isRiskTier(j.maxAutoTier) ? j.maxAutoTier : "T0",
    maxArmed: managedCount(j.maxArmed),
    lock: j.lock !== undefined && j.lock !== false,
  };
}

/** ADR-0483 item 6: may a scheduled job turn its lane's auto-approve on? Lane auto-approve grants every tier, so
 *  it is allowed only when the ceiling (the lower of `jobs.maxAutoTier` and `security.loop.maxAutoTier`) is unset
 *  or T4. Pure when given `mc`. */
export function jobAutoAllowed(mc: ManagedConfig | null = managedConfig().config): boolean {
  const jobs = managedJobsPolicy(mc).maxAutoTier;
  const loop = mc?.security?.loop?.maxAutoTier;
  const ceiling = jobs === null ? (isRiskTier(loop) ? loop : null) : clampToManaged(jobs, loop);
  return ceiling === null || ceiling === "T4";
}

/** ADR-0483 item 6: the managed cap on concurrent Fleet lanes, or null when unset (fails closed to 0). */
export function managedFleetMaxLanes(mc: ManagedConfig | null = managedConfig().config): number | null {
  const f: Record<string, unknown> = mc?.fleet && typeof mc.fleet === "object" ? mc.fleet : {};
  return managedCount(f.maxLanes);
}

// ── ADR-0193 (P-COLLAB.6): embedded-relay governance (pure, tighten-only) ─────────────────────────

/** The result of a relay authorization check. `ok:false` carries a user-facing `reason`. */
export interface RelayAuthz { ok: boolean; reason?: string }

/** Loopback aliases - always permitted to bind (the safe default; reach a remote guest via a tunnel/VPN that
 *  terminates on loopback). NOTE: `0.0.0.0` / `::` are all-interfaces (the BROADEST LAN exposure), so they
 *  are deliberately NOT loopback and must pass the allowlist. Pure + total. */
function isLocalhostHost(host: string): boolean {
  const h = (host ?? "").trim().toLowerCase().replace(/^\[|\]$/g, ""); // strip [] from an IPv6 literal
  return h === "127.0.0.1" || h === "::1" || h === "localhost";
}

/** Split "host", "host:port", or an IPv6 "[::1]:port" into `{ host, port? }`. Pure + total. */
function splitHostPort(entry: string): { host: string; port?: number } {
  const s = (entry ?? "").trim();
  if (!s) return { host: "" };
  // bracketed IPv6 with optional port
  const v6 = /^\[([^\]]+)\](?::(\d+))?$/.exec(s);
  if (v6) return { host: v6[1]!.toLowerCase(), port: v6[2] ? Number(v6[2]) : undefined };
  // host:port only when there is exactly one colon (a bare IPv6 has several → treat whole as host)
  if ((s.match(/:/g) || []).length === 1) {
    const [h, p] = s.split(":");
    return { host: (h ?? "").toLowerCase(), port: p ? Number(p) : undefined };
  }
  return { host: s.toLowerCase() };
}

/** Does an allowlist `entry` match this bind? Host must equal (case-insensitive); a port in the entry must
 *  equal too (an entry with no port matches any port for that host). Pure. */
function bindMatches(entry: string, host: string, port: number): boolean {
  const e = splitHostPort(entry);
  if (!e.host) return false;
  if (e.host !== (host ?? "").trim().toLowerCase().replace(/^\[|\]$/g, "")) return false;
  return e.port === undefined || e.port === port;
}

/** Whether the user may host the embedded relay at all. Default true (personal); a managed `allowServe:false`
 *  forbids it (tighten-only). Pure when given `mc`. */
export function collabServeAllowed(mc: ManagedConfig | null = managedConfig().config): boolean {
  return mc?.collab?.allowServe !== false;
}

/**
 * Authorize the embedded relay to bind `host:port` — the rock-solid, fail-closed gate for the inbound
 * listener. Rules (tighten-only):
 *   - if hosting is disabled by policy ⇒ DENY;
 *   - localhost binds are ALWAYS allowed;
 *   - a managed `allowedBinds` list is ABSOLUTE: a non-matching bind ⇒ DENY;
 *   - with NO allowedBinds: under management a non-localhost (LAN) bind ⇒ DENY (LAN exposure is admin-
 *     allowlist-only); unmanaged ⇒ allowed (the user's own machine).
 * Pure when given `mc`.
 */
export function authorizeRelayBind(host: string, port: number, mc: ManagedConfig | null = managedConfig().config): RelayAuthz {
  const org = mc?.orgName ?? "your organization";
  if (!collabServeAllowed(mc)) return { ok: false, reason: `hosting a collaboration relay is disabled by ${org}` };
  if (isLocalhostHost(host)) return { ok: true };
  const binds = mc?.collab?.allowedBinds;
  if (Array.isArray(binds) && binds.length) {
    return binds.some((e) => bindMatches(e, host, port))
      ? { ok: true }
      : { ok: false, reason: `bind ${host}:${port} is not in the managed relay allowlist (${org})` };
  }
  if (mc) return { ok: false, reason: `binding the relay to a non-localhost address requires an admin allowlist (${org})` };
  return { ok: true }; // unmanaged personal machine
}

/** Authorize CONNECTING (as host or guest) to a relay endpoint. Only restricts when the admin sets
 *  `allowedRelays` (connecting is lower-risk than serving). `endpoint` may be a ws(s):// URL or host[:port].
 *  Pure when given `mc`. */
export function authorizeRelayConnect(endpoint: string, mc: ManagedConfig | null = managedConfig().config): RelayAuthz {
  const allow = mc?.collab?.allowedRelays;
  if (!Array.isArray(allow) || !allow.length) return { ok: true };
  let host = "";
  let port = NaN;
  try {
    const u = new URL(/^wss?:\/\//i.test(endpoint) ? endpoint : `ws://${endpoint}`);
    host = u.hostname.toLowerCase();
    port = u.port ? Number(u.port) : (u.protocol === "wss:" ? 443 : 80);
  } catch { return { ok: false, reason: "malformed relay endpoint" }; } // fail closed on a bad URL
  const org = mc?.orgName ?? "your organization";
  return allow.some((e) => bindMatches(e, host, port))
    ? { ok: true }
    : { ok: false, reason: `relay ${host} is not in the approved relay list (${org})` };
}

export interface ManagedLocks { exec: boolean; egress: boolean; loop: boolean; models: boolean; collab: boolean; }
/** Which UI controls a managed policy locks (the renderer disables them + shows "Managed by <org>").
 *  Forcing AskSage-only implies a models lock (the picker is constrained). */
export function managedLocks(mc: ManagedConfig | null = managedConfig().config): ManagedLocks {
  const s = mc?.security;
  return {
    exec: !!s?.exec?.lock,
    egress: !!s?.egress?.lock,
    loop: !!s?.loop?.lock,
    models: !!mc?.models?.lock || managedAsksageOnly(mc),
    // A forced allowServe:false also disables the toggle (there is nothing left to toggle).
    collab: !!mc?.collab?.lock || mc?.collab?.allowServe === false,
  };
}
