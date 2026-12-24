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
//   - The machine file and Group Policy are the administrator's sources. LUCID_MANAGED_CONFIG names the
//     policy only when neither exists; beside them its file is not used (ADR-0844).
//   - Absent ⇒ run unmanaged. A source that is present and cannot be used (unreadable, not a JSON object, over
//     64 MiB, nested over 512 levels, writable by group or others on POSIX) ⇒ STRICTEST_POLICY until it is
//     repaired. On Windows the directory ACL is the tamper control (admins lock C:\ProgramData\LucidAgentIDE,
//     documented in the deployment runbook).
//   - A known setting of the wrong type gets its strictest value where the policy is loaded (RULES).
//   - We NEVER write this file. A present file only ever ADDS constraints, never relaxes the security gate
//     (invariants #3/#4 are untouched).

import { closeSync, constants, existsSync, fstatSync, lstatSync, openSync, readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { powershellExe, system32Exe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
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

// ── The type and the strictest value of every setting (P-POLICY.5, ADR-0844) ─────────────────────

/** Matches no program, host, relay, model or email domain (RFC 2606 reserves .invalid). */
const NO_MATCH = "policy-unreadable.invalid";
/** The `denylist` entry that stands for every program (exec_policy.ts). */
export const EVERY_PROGRAM = "*";

/** `read` gives the setting's value, or undefined for a value of the wrong type. That becomes `strict`; without one the
 *  setting is dropped (it restricts nothing). */
interface Rule<V> { read: (v: unknown) => V | undefined; strict?: V }
type Named<T> = { [K in keyof T as string extends K ? never : number extends K ? never : K]-?: NonNullable<T[K]> };
type RuleFor<V> = [V] extends [string | number | boolean | readonly unknown[]] ? Rule<V> : RulesFor<V>;
/** One rule per named setting: a setting added to the interface without a rule here fails the typecheck. */
type RulesFor<T> = { [K in keyof Named<T>]: RuleFor<Named<T>[K]> };
interface RuleTree { [k: string]: Rule<unknown> | RuleTree }

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
/** A list of strings without its entries of empty text. Undefined when it is not one, or when nothing else was in it:
 *  only a list written as `[]` is an empty list. */
function readStrings(v: unknown): string[] | undefined {
  if (!Array.isArray(v) || !v.every((x) => typeof x === "string")) return undefined;
  const kept = v.filter((x) => x.trim());
  return kept.length || !v.length ? kept : undefined;
}
const readText = (v: unknown): string | undefined => (typeof v === "string" ? v : undefined);
const onOff = (strict: boolean): Rule<boolean> => ({ read: (v) => (typeof v === "boolean" ? v : undefined), strict });
const count = (strict: number): Rule<number> => ({ read: (v) => (typeof v === "number" && Number.isFinite(v) ? v : undefined), strict });
const strings = (strict: string[]): Rule<string[]> => ({ read: readStrings, strict });
const text: Rule<string> = { read: readText };
const oneOf = <V extends string>(values: readonly V[], strict?: V): Rule<V> => ({ read: (v) => values.find((x) => x === v), strict });
const tier: Rule<RiskTier> = { read: (v) => (isRiskTier(v) ? v : undefined), strict: "T0" };

const RULES: RulesFor<ManagedConfig> = {
  orgName: text,
  attribution: { requireEmail: onOff(true), allowSkip: onOff(false), allowedEmailDomains: strings([NO_MATCH]) },
  asksageOnly: onOff(true),
  updateChannel: oneOf<UpdateChannel>(["github", "feed", "managed"], "managed"),
  updateFeedUrl: text, // "feed" without a URL is "managed" (resolveUpdatePolicy)
  security: {
    exec: { maxAutoTier: tier, disableDangerMode: onOff(true), denylist: strings([EVERY_PROGRAM]), requireIsolation: onOff(true), lock: onOff(true) },
    egress: { allowedHosts: strings([NO_MATCH]), deniedHosts: strings([NO_MATCH]), disableDangerMode: onOff(true), lock: onOff(true) }, // deniedHosts: see closeEgress
    loop: { maxAutoTier: tier, lock: onOff(true) },
    sandbox: { allowUserOff: onOff(false), readFolders: strings([]), readWriteFolders: strings([]), lockUserFolders: onOff(true) },
    crypto: { requireFips: onOff(true) },
    attachments: { enabled: onOff(false), maxFiles: count(1), maxBytes: count(1), retentionDays: count(ATTACH_LIMITS.retentionDays) }, // a short retention deletes, so the normal time is the safe value
  },
  logging: {
    enabled: onOff(true),
    sink: oneOf<NonNullable<ManagedLogging["sink"]>>(["file", "splunk", "syslog", "elastic", "aws", "azure", "gcp", "tenable"], "file"),
    endpoint: text,
    format: oneOf<NonNullable<ManagedLogging["format"]>>(["ocsf", "cef", "json"]),
  },
  models: { asksageOnly: onOff(true), allowed: strings([NO_MATCH]), denied: strings([NO_MATCH]), lock: onOff(true) }, // denied: see closeModels
  skillRegistry: {
    enabled: onOff(false),
    localRoot: text,
    remotes: { read: (v) => (Array.isArray(v) && v.every((r) => isObject(r) && typeof r.name === "string" && typeof r.kind === "string") ? v : undefined), strict: [] },
  },
  collab: { allowServe: onOff(false), allowedBinds: strings([]), allowedRelays: strings([NO_MATCH]), lock: onOff(true) }, // no binds listed = this machine only
  workspaceRoots: strings(["/lucid-policy-unusable"]),
  mcpCatalog: { read: (v) => (Array.isArray(v) ? v : undefined), strict: [NO_MATCH] }, // no usable entry: Quick connect offers nothing (managedMcpListed)
  browserRelay: { read: readText, strict: "off" }, // managedBrowserRelay reads an unknown word as "off"
  browserRelayExtensionDir: text,
  jobs: { enabled: onOff(false), allowExternalWake: onOff(false), maxAutoTier: tier, maxArmed: count(0), lock: onOff(true) },
  fleet: { maxLanes: count(0) },
  features: { agentNames: onOff(false) },
};

const isRule = (r: Rule<unknown> | RuleTree): r is Rule<unknown> => typeof r.read === "function";

function strictestOf(rules: RuleTree): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [k, r] of Object.entries(rules)) {
    const v = isRule(r) ? r.strict : strictestOf(r);
    if (v !== undefined) out[k] = v;
  }
  return out;
}

/** A copy of `raw` in which every setting `rules` names has its type or its strictest value. Null means absent;
 *  a setting `rules` does not name is kept as it is. */
function conform(rules: RuleTree, raw: Record<string, unknown>): Record<string, unknown> {
  const out = { ...raw };
  for (const [k, r] of Object.entries(rules)) {
    const v = out[k];
    if (v === undefined) continue;
    let next: unknown;
    if (v === null) next = undefined;
    else if (isRule(r)) next = r.read(v) ?? r.strict;
    else next = isObject(v) ? conform(r, v) : strictestOf(r);
    if (next === undefined) delete out[k]; else out[k] = next;
  }
  return out;
}

/** P-COLLAB.22: the collab setting of `mc` that has the wrong type, as a reason naming it, or null. Pure. */
export function collabSettingProblem(mc: ManagedConfig | null): string | null {
  const c: unknown = (mc as { collab?: unknown } | null)?.collab;
  if (c === undefined || c === null) return null;
  const org = mc?.orgName ?? "your organization";
  if (typeof c !== "object" || Array.isArray(c)) return `the collab setting of ${org}'s policy is not a set of collaboration settings, so sharing is turned off`;
  const s = c as Record<string, unknown>;
  const strings = (v: unknown) => v === undefined || (Array.isArray(v) && v.every((x) => typeof x === "string"));
  if (!strings(s.allowedRelays)) return `the allowedRelays setting of ${org}'s policy is not a list of relay addresses, so sharing is turned off`;
  if (!strings(s.allowedBinds)) return `the allowedBinds setting of ${org}'s policy is not a list of addresses, so sharing is turned off`;
  if (s.allowServe !== undefined && typeof s.allowServe !== "boolean") return `the allowServe setting of ${org}'s policy is not true or false, so sharing is turned off`;
  return null;
}

/** The loaded policies in which a `collab` setting had the wrong type (collabSettingProblem). The conformed policy no
 *  longer shows it, and hosting a share is refused then, whatever the strictest value of that setting allows. */
const collabProblems = new WeakMap<ManagedConfig, string>();

function conformPolicy(raw: Record<string, unknown>): ManagedConfig {
  const policy = conform(RULES as unknown as RuleTree, raw) as ManagedConfig;
  // `raw` may itself be a loaded policy: Group Policy's flat values are laid over its `Json` value.
  const problem = collabSettingProblem(raw as ManagedConfig) ?? collabProblems.get(raw as ManagedConfig);
  if (problem) collabProblems.set(policy, problem);
  return policy;
}

/** What applies while a policy source is present and cannot be used: every restriction on, every list closed. */
export const STRICTEST_POLICY: ManagedConfig = strictestOf(RULES as unknown as RuleTree) as ManagedConfig;

/** A deny list cannot say "everything", so one that could not be read closes the allow list beside it. */
const closeEgress = (e: ManagedEgressPolicy): ManagedEgressPolicy => (e.deniedHosts?.includes(NO_MATCH) ? { ...e, allowedHosts: [NO_MATCH] } : e);
const closeModels = (m: ManagedModels): ManagedModels => (m.denied?.includes(NO_MATCH) ? { ...m, allowed: [NO_MATCH] } : m);

/** The egress policy with every list readable: a list of the wrong type leaves no host that may auto-allow. Pure. */
export function readableEgress(managed: ManagedEgressPolicy | undefined): ManagedEgressPolicy | undefined {
  return managed && closeEgress(conform(RULES.security.egress as unknown as RuleTree, { ...managed }) as ManagedEgressPolicy);
}

/** A list setting: undefined when absent, `strict` when it is not a list of strings. Pure. */
export function policyList(v: unknown, strict: string[]): string[] | undefined {
  return v === undefined || v === null ? undefined : readStrings(v) ?? strict;
}

/** The Windows folders the machine file and the registry tools are read from. */
const WINDOWS_FOLDERS = { programData: "C:\\ProgramData", windows: "C:\\Windows" };
let windowsFolders = WINDOWS_FOLDERS;
const windowsFolder = (fixed: string, named: string | undefined): string => (named && !existsSync(fixed) ? named : fixed);

/** The environment the registry tools are found with (system32Exe, powershellExe). */
export const registryToolEnv = (): Record<string, string> => ({ SystemRoot: windowsFolder(windowsFolders.windows, process.env.SystemRoot) });

/** The canonical admin-only machine policy path for this platform. */
function machinePolicyPath(): string {
  if (process.platform === "win32") return join(windowsFolder(windowsFolders.programData, process.env.ProgramData), "LucidAgentIDE", "managed-config.json");
  if (process.platform === "darwin") return "/Library/Application Support/LucidAgentIDE/managed-config.json";
  return "/etc/lucidagentide/managed-config.json";
}

const POLICY_MAX_BYTES = 64 * 1024 * 1024;
const POLICY_MAX_DEPTH = 512;

/** Is `json` nested more than POLICY_MAX_DEPTH levels deep? Counts brackets outside strings, without recursion. */
function tooDeep(json: string): boolean {
  let depth = 0;
  let quoted = false;
  for (let i = 0; i < json.length; i++) {
    const c = json[i];
    if (quoted) { if (c === "\\") i++; else if (c === '"') quoted = false; }
    else if (c === '"') quoted = true;
    else if (c === "{" || c === "[") { if (++depth > POLICY_MAX_DEPTH) return true; }
    else if (c === "}" || c === "]") depth--;
  }
  return false;
}

/** A source that is present and cannot be used, and why, as a clause: "it is not valid JSON". */
class Unusable { constructor(readonly reason: string) {} }

/** Policy text as a policy with every setting conformed. */
function parsePolicy(json: string): ManagedConfig | Unusable {
  if (!json.trim()) return new Unusable("it is empty");
  if (tooDeep(json)) return new Unusable(`it is nested more than ${POLICY_MAX_DEPTH} levels deep`);
  let o: unknown;
  try { o = JSON.parse(json); } catch { return new Unusable("it is not valid JSON"); }
  return isObject(o) ? conformPolicy(o) : new Unusable("it is not a JSON object");
}

/** One policy source: its policy, null when it is absent, or why it cannot be used. */
type PolicySource = ManagedConfig | Unusable | null;

/** Is `path` a link that leads nowhere? */
function brokenLink(path: string): boolean {
  try { return lstatSync(path).isSymbolicLink() && !existsSync(path); } catch { return false; }
}

const TOO_LARGE = new Unusable("it is larger than 64 MiB");

/** Read one policy file through a single handle. O_NONBLOCK: opening a named pipe returns at once. */
function readPolicyFile(path: string): PolicySource {
  let fd: number;
  try { fd = openSync(path, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0)); } catch (e) {
    const code = (e as NodeJS.ErrnoException).code;
    if (code === "ENOENT" || code === "ENOTDIR") return null;
    return new Unusable(code === "EACCES" || code === "EPERM" ? "LUCID has no permission to read it" : `it cannot be opened (${code ?? "unknown error"})`);
  }
  try {
    const st = fstatSync(fd);
    if (!st.isFile()) return new Unusable("it is not a regular file");
    if (st.size > POLICY_MAX_BYTES) return TOO_LARGE;
    if (process.platform !== "win32" && (st.mode & 0o022) !== 0) return new Unusable("group or others can write to it");
    const bytes = readFileSync(fd);
    if (bytes.length > POLICY_MAX_BYTES) return TOO_LARGE;
    const utf16 = bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le" : bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be" : null;
    return parsePolicy(new TextDecoder((utf16 ?? "utf-8") as ConstructorParameters<typeof TextDecoder>[0]).decode(bytes)); // drops the mark
  } catch (e) { return new Unusable(`it cannot be read (${(e as NodeJS.ErrnoException).code ?? "unknown error"})`); } finally { closeSync(fd); }
}

/** The machine file. A link there that leads nowhere is an administrator's file that is missing, not "no policy". */
function readMachineFile(path: string): PolicySource {
  return readPolicyFile(path) ?? (brokenLink(path) || brokenLink(dirname(path)) ? new Unusable("it is a link to a missing file") : null);
}

/** Do both paths name one file by their spelling? */
function samePath(a: string, b: string): boolean {
  const [x, y] = [resolve(a), resolve(b)];
  return x === y || (process.platform === "win32" && x.toLowerCase() === y.toLowerCase());
}

/** What `reg query` said: null = no policy, `unusable` = no clean answer. */
export type GroupPolicyText = { text: string } | { unusable: true } | null;
export interface PolicySources { machinePath: string; variablePath: string | null; registry: GroupPolicyText }
export interface LoadedPolicy {
  config: ManagedConfig | null;
  /** Where the policy came from. */
  path: string | null;
  /** The source in force that is present and cannot be used; `config` is then STRICTEST_POLICY. */
  damaged: string | null;
  /** Why `damaged` cannot be used, as a clause ("it is not valid JSON"). */
  reason?: string;
  /** The LUCID_MANAGED_CONFIG file that is not used because an administrator's source exists. */
  ignoredVariablePath: string | null;
}

/** The effective policy, the sources that require FIPS (requireFipsFrom), and the `collab` setting of the wrong type in
 *  a source in force, as a reason naming it (null while `damaged`). */
interface EvaluatedPolicy extends LoadedPolicy { fipsBy: string[]; collabProblem: string | null }

/** Precedence: the machine file and Group Policy win over the variable's file, which is never merged with them; the
 *  machine file wins over Group Policy per leaf (ADR-0068). */
function evaluatePolicy(s: PolicySources): EvaluatedPolicy {
  const machine = readMachineFile(s.machinePath);
  const variable = s.variablePath && !samePath(s.variablePath, s.machinePath) ? readPolicyFile(s.variablePath) : null;
  const regText = s.registry && "text" in s.registry ? s.registry.text : null;
  const json = regText === null ? null : registryJsonProblem(regText);
  const group: PolicySource = !s.registry ? null
    : regText === null ? new Unusable("Group Policy gave no usable answer: the registry tools are refused or too slow, or it is larger than 64 MiB")
    : json ?? parseRegistryPolicy(regText);

  const admin = machine !== null || group !== null;
  const file = admin ? machine : variable;
  const filePath = admin ? s.machinePath : s.variablePath;
  const ignoredVariablePath = admin && variable !== null ? s.variablePath : null;
  const readable = (p: PolicySource): ManagedConfig | null => (p instanceof Unusable ? null : p);
  const fipsBy = requireFipsFrom({ registry: readable(group), machineFile: readable(machine), envFile: readable(variable) });
  // A source in force that cannot be read may be one that requires FIPS; one that is not in force says nothing.
  if (group instanceof Unusable) fipsBy.push("Group Policy, which cannot be read");
  if (machine instanceof Unusable) fipsBy.push("the machine policy file, which cannot be read");
  if (!admin && variable instanceof Unusable) fipsBy.push("the LUCID_MANAGED_CONFIG policy file, which cannot be read");
  if (file instanceof Unusable || group instanceof Unusable) {
    const damaged = file instanceof Unusable ? filePath : json ? `${GPO_KEY}\\Json` : GPO_KEY;
    const { reason } = file instanceof Unusable ? file : group as Unusable;
    return { config: STRICTEST_POLICY, path: damaged, damaged, reason, ignoredVariablePath, fipsBy, collabProblem: null };
  }
  const collabProblem = (file && collabProblems.get(file)) || (group && collabProblems.get(group)) || null;
  const config = mergeManaged(group, file);
  if (config?.security?.egress) config.security = { ...config.security, egress: closeEgress(config.security.egress) };
  if (config?.models) config.models = closeModels(config.models);
  return { config, path: file ? filePath : group ? GPO_KEY : null, damaged: null, ignoredVariablePath, fipsBy, collabProblem };
}

/** The effective policy of the given sources (the shared cases in fixtures/policy_cases/policy_file.json). */
export function loadPolicy(sources: PolicySources): LoadedPolicy {
  const { fipsBy: _, collabProblem: __, ...loaded } = evaluatePolicy(sources);
  return loaded;
}

let cached: EvaluatedPolicy | undefined;
/** The Group Policy text, read (reg.exe spawned) once per process. Undefined = not read yet. */
let cachedRegistry: GroupPolicyText | undefined;

/** `registry` is a Group Policy answer to use instead of the one kept for this process. */
function evaluateThisMachine(registry?: GroupPolicyText): EvaluatedPolicy {
  if (registry === undefined) registry = cachedRegistry === undefined ? (cachedRegistry = registryText()) : cachedRegistry;
  return evaluatePolicy({ machinePath: machinePolicyPath(), variablePath: process.env.LUCID_MANAGED_CONFIG || null, registry });
}

/** How long one registry answer serves managedPolicyNow (reg.exe is a process start; the files are read every time). */
const REGISTRY_NOW_MS = 2_000;
let registryNow: { at: number; registry: GroupPolicyText } | undefined;

/** The administrator's policy as its sources say at this call, for a check that runs while LUCID stays open: the policy
 *  files are read on every call and the Windows registry at most every REGISTRY_NOW_MS. The sources count as they do
 *  for managedConfig, and nothing here is kept for its callers. */
export function managedPolicyNow(): Pick<EvaluatedPolicy, "config" | "damaged" | "collabProblem"> {
  const at = Date.now();
  if (!registryNow || at < registryNow.at || at - registryNow.at >= REGISTRY_NOW_MS) registryNow = { at, registry: registryText() };
  return evaluateThisMachine(registryNow.registry);
}

/** ADR-0783 amendment: the policy source in force that is present and cannot be used, or null. The files are read on
 *  every call, the registry once per process. managedConfig() already answers with the strictest policy then; this
 *  names the source, for a refusal that says what to repair (git_ai). */
export function managedPolicyDamaged(): string | null {
  return evaluateThisMachine().damaged;
}

/** One value in `reg query` output. */
interface RegistryValue { name: string; type: string; text: string; whole: boolean }

/** The values in `reg query` output, names in lower case (Windows does not distinguish their case). A line that is no
 *  value, no key name and not empty belongs to the value before it, which is then not `whole`: it holds a line break. */
function registryValues(regOutput: string): RegistryValue[] {
  const out: RegistryValue[] = [];
  let last: RegistryValue | null = null;
  for (const line of regOutput.split(/\r\n|[\n\r\u2028\u2029]/)) {
    const m = /^\s+(.+?)\s{4,}(REG_\w+)(?:\s{4,}(.*))?$/.exec(line);
    if (m) out.push((last = { name: m[1]!.trim().toLowerCase(), type: m[2]!, text: (m[3] ?? "").trim(), whole: true }));
    else if (/^HKEY_/i.test(line)) last = null;
    else if (last && line.trim() && line !== PS_PRESENT) last.whole = false;
  }
  return out;
}

/** Why a GPO `Json` value in `reg query` output cannot be used, or null. One that is there and empty cannot. */
function registryJsonProblem(regOutput: string): Unusable | null {
  for (const v of registryValues(regOutput)) {
    if (v.name !== "json") continue;
    const parsed = v.whole ? parsePolicy(v.text) : new Unusable("it holds a line break");
    if (parsed instanceof Unusable) return parsed;
  }
  return null;
}

/** PURE: a GPO `Json` value in `reg query` output is present and is not a usable JSON object. */
export function registryJsonDamaged(regOutput: string): boolean {
  return registryJsonProblem(regOutput) !== null;
}

/** The effective managed policy of this machine, read once per process. Null config ⇒ unmanaged. */
export function managedConfig(): LoadedPolicy {
  return (cached ??= evaluateThisMachine());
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
 *  `requireFips: false`) can turn off a mandate another source sets. The variable's file adds the requirement even
 *  where an administrator's source replaces it as the policy. Pure. */
export function requireFipsFrom(s: FipsPolicySources): string[] {
  const by: string[] = [];
  if (managedRequireFips(s.registry)) by.push(`GPO ${GPO_KEY}\\CryptoRequireFips`);
  if (managedRequireFips(s.machineFile)) by.push("the machine policy file security.crypto.requireFips");
  if (managedRequireFips(s.envFile)) by.push("the LUCID_MANAGED_CONFIG policy file security.crypto.requireFips");
  return by;
}

/** requireFipsFrom over the live sources (cached with managedConfig; __resetManagedCache re-reads). A source in
 *  force that cannot be used requires FIPS; a variable's file that is not in force and cannot be read adds nothing. */
export function managedRequireFipsBy(): string[] {
  return (cached ??= evaluateThisMachine()).fipsBy;
}

/** Test-only: drop the cache so a freshly-written policy file is re-read. */
export function __resetManagedCache(): void { cached = undefined; cachedRegistry = undefined; registryNow = undefined; }
/** Test-only: read the machine file and the registry tools from these folders; null = the real ones. */
export function __setWindowsFoldersForTest(folders: typeof WINDOWS_FOLDERS | null): void { windowsFolders = folders ?? WINDOWS_FOLDERS; }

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
 *   - unmanaged / unset ⇒ "github" (a loaded policy never holds an unknown value: it loads as "managed"),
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

const GPO_PARENT = "HKLM\\Software\\Policies";
const GPO_KEY = `${GPO_PARENT}\\LucidAgentIDE`;

// A flat value that is not what its setting needs is handed on as its text: conformPolicy then gives the setting its
// strictest value, as it does for a wrong type in a file.

/** A REG_DWORD prints as hex ("0x1"), and a number may be written as text ("1"); any nonzero is true. */
const dwordTrue = (v: string): boolean => (/^(0x[0-9a-f]+|\d+)$/i.test(v) ? Number(v) !== 0 : (v as unknown as boolean));

/** A REG_DWORD's number ("0x19" -> 25); absent = undefined. */
const dwordNum = (v?: string): number | undefined => (v === undefined ? undefined : /^\s*0x[0-9a-f]+\s*$/i.test(v) ? parseInt(v.trim(), 16) : (v as unknown as number));

/** Split a list value: REG_MULTI_SZ (reg.exe prints `\0` between entries) or a CSV REG_SZ. */
function regList(v?: string): string[] | undefined {
  if (v == null) return undefined;
  if (!v.trim()) return undefined;
  const parts = (v.includes("\\0") ? v.split("\\0") : v.split(/[,;]/)).map((s) => s.trim()).filter(Boolean);
  return parts.length ? parts : [""]; // separators only: not an empty list (readStrings)
}

/** Parse `reg query <key> /s` output into the ManagedConfig shape. Recognizes a `Json` value (a full
 *  JSON policy blob) as the base, then overlays known flat values. Unknown values are ignored; output without a
 *  policy value ⇒ null. A `Json` value that cannot be used is registryJsonDamaged's to report. Pure + total: the
 *  test surface for the GPO channel. */
export function parseRegistryPolicy(regOutput: string): ManagedConfig | null {
  const vals = new Map(registryValues(regOutput).map((v) => [v.name, v]));
  if (vals.size === 0) return null;
  const isText = (v: RegistryValue): boolean => v.whole && /^REG_(SZ|MULTI_SZ|EXPAND_SZ)$/.test(v.type);
  /** The value's text, absent when it is empty. One with a line break, or empty and of a type that holds no text, is
   *  handed on as a wrong value. */
  const str = (k: string): string | undefined => { const v = vals.get(k.toLowerCase()); return !v ? undefined : !v.whole ? "?" : v.text || (isText(v) ? undefined : "?"); };
  /** A setting that is free text and restricts nothing: absent unless the value is text. */
  const label = (k: string): string | undefined => { const v = vals.get(k.toLowerCase()); return v && isText(v) && v.text ? v.text : undefined; };
  /** A switch is a number or text; of any other type it is a wrong value, also where reg.exe prints digits. */
  const bool = (k: string) => { const v = str(k); return v === undefined ? undefined : dwordTrue(/^REG_([DQ]WORD|SZ|MULTI_SZ|EXPAND_SZ)$/.test(vals.get(k.toLowerCase())!.type) ? v : "?"); };
  const num = (k: string) => dwordNum(str(k));
  const list = (k: string) => { const v = vals.get(k.toLowerCase()); return !v ? undefined : isText(v) ? regList(v.text) : [""]; };

  const json = str("Json");
  const parsed = json ? parsePolicy(json) : null;
  const base = parsed instanceof Unusable ? null : parsed;
  const cfg: ManagedConfig = base ?? {};

  const orgName = label("OrgName"); if (orgName) cfg.orgName = orgName;
  const asksageOnly = bool("AsksageOnly"); if (asksageOnly !== undefined) cfg.asksageOnly = asksageOnly;
  const updateChannel = str("UpdateChannel"); if (updateChannel) cfg.updateChannel = updateChannel as UpdateChannel;
  const updateFeedUrl = label("UpdateFeedUrl"); if (updateFeedUrl) cfg.updateFeedUrl = updateFeedUrl;

  const exec: ManagedExecPolicy = { ...(cfg.security?.exec ?? {}) };
  const execTier = str("ExecMaxAutoTier"); if (execTier) exec.maxAutoTier = execTier as RiskTier;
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
  const loopTier = str("LoopMaxAutoTier"); if (loopTier) loop.maxAutoTier = loopTier as RiskTier;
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
  const atFiles = num("AttachmentsMaxFiles"); if (atFiles !== undefined) attachments.maxFiles = atFiles;
  const atBytes = num("AttachmentsMaxBytes"); if (atBytes !== undefined) attachments.maxBytes = atBytes;
  const atDays = num("AttachmentsRetentionDays"); if (atDays !== undefined) attachments.retentionDays = atDays;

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
  const brDir = label("BrowserRelayExtensionDir"); if (brDir) cfg.browserRelayExtensionDir = brDir;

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
  const lSink = str("LoggingSink"); if (lSink) logging.sink = lSink as ManagedLogging["sink"];
  const lEndpoint = label("LoggingEndpoint"); if (lEndpoint) logging.endpoint = lEndpoint;
  const lFormat = str("LoggingFormat"); if (lFormat) logging.format = lFormat as ManagedLogging["format"];
  if (Object.keys(logging).length) cfg.logging = logging;

  return base || Object.keys(cfg).length ? conformPolicy(cfg) : null;
}

interface QueryLimits { timeout: number; maxBuffer: number }

/** Does `reg query` output name the policy key or a key under it? */
const namesPolicyKey = (text: string): boolean => /^HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE(\\.*)?\s*$/im.test(text);

/** One `reg query`, tried once more with 15 seconds. "absent" = exit code 1 without output, which reg.exe also gives
 *  when it is not allowed to run a query; output over the cap is not read again. `named`: what any try printed, one
 *  that failed included, names the policy key by `names`. */
function regQuery(run: (o: QueryLimits) => string, names: (text: string) => boolean): ({ text: string } | { failed: "absent" | "over the cap" | "no answer" }) & { named: boolean } {
  let named = false;
  for (const timeout of [4_000, 15_000]) {
    try { const text = run({ timeout, maxBuffer: POLICY_MAX_BYTES }); return { text, named: named || names(text) }; } catch (e) {
      const r = e as { status?: number | null; code?: string; stdout?: unknown };
      const printed = String(r.stdout ?? "");
      named ||= names(printed);
      if (r.status === 1 && !printed.trim()) return { failed: "absent", named };
      if (r.code === "ENOBUFS") return { failed: "over the cap", named };
    }
  }
  return { failed: "no answer", named };
}

/** The answer of one `reg query <key> /s` on its own: null = the key is not there. */
export function readGroupPolicy(run: (o: QueryLimits) => string): GroupPolicyText {
  const r = regQuery(run, namesPolicyKey);
  return "text" in r ? { text: r.text } : r.failed === "absent" ? null : { unusable: true };
}

const PS_PRESENT = "LUCID-POLICY present";
const PS_ABSENT = "LUCID-POLICY absent";

/** The PowerShell query for `key` ("HKLM\..."): its values and those of its subkeys as `reg query` prints them, then
 *  PS_PRESENT, or PS_ABSENT alone; exit code 3 when it cannot tell. Cmdlets, properties and core types only, so it also
 *  runs in Constrained Language mode. No double quotes: it travels as one argument. */
export function policyQueryScript(key: string): string {
  return [
    "$ErrorActionPreference = 'Stop'; try {",
    "if (-not (Test-Path -LiteralPath 'HKLM:\\Software\\Policies')) { exit 3 }",
    `$k = '${key.replace(/^HKLM(?=\\)/, "HKLM:")}'`,
    `if (-not (Test-Path -LiteralPath $k)) { '${PS_ABSENT}'; exit 0 }`,
    "foreach ($i in @(Get-Item -LiteralPath $k) + @(Get-ChildItem -LiteralPath $k -Recurse)) {",
    "$i.Name; $all = Get-ItemProperty -LiteralPath $i.PSPath",
    "foreach ($n in $i.Property) { $v = $all.$n",
    "if ($v -is [string]) { $t = 'REG_SZ' }",
    "elseif ($v -is [string[]]) { $t = 'REG_MULTI_SZ'; $v = $v -join '\\0' }",
    "elseif ($v -is [int] -or $v -is [uint32]) { $t = 'REG_DWORD'; $v = '0x{0:x}' -f $v }",
    "elseif ($v -is [long] -or $v -is [uint64]) { $t = 'REG_QWORD'; $v = '0x{0:x}' -f $v }",
    "else { $t = 'REG_BINARY'; $v = '' }",
    "'    ' + $n + '    ' + $t + '    ' + $v } }",
    `'${PS_PRESENT}'; exit 0 } catch { exit 3 }`,
  ].join("\n");
}

/** How the registry is asked. Each returns the program's output or throws what execFileSync throws. */
export interface RegistryPrograms {
  reg: (key: string, o: QueryLimits) => string;
  powershell: (o: QueryLimits) => string;
}

/** The Group Policy text. reg.exe is asked first. Its text counts when it names the key or holds a value; its "absent"
 *  counts once the parent key, which every computer has, answers with its keys and the policy key is not among them.
 *  Otherwise (a company may refuse reg.exe) PowerShell is asked once. When any try of reg.exe named the key, "absent"
 *  from PowerShell contradicts it and is no answer. In the answer to the key's own query every key name counts, also
 *  one cut short. No answer from either is a source that cannot be used. */
export function readRegistryPolicy(ask: RegistryPrograms): GroupPolicyText {
  const own = regQuery((o) => ask.reg(GPO_KEY, o), (text) => /^HKEY_/im.test(text));
  let named = own.named;
  if ("text" in own) {
    if (namesPolicyKey(own.text) || registryValues(own.text).length) return { text: own.text };
  } else {
    if (own.failed === "over the cap") return { unusable: true };
    if (own.failed === "absent") {
      const parent = regQuery((o) => ask.reg(GPO_PARENT, o), namesPolicyKey);
      named ||= parent.named;
      if (!named && "text" in parent && /^HKEY_LOCAL_MACHINE\\Software\\Policies\\./im.test(parent.text)) return null;
    }
  }
  try {
    const text = ask.powershell({ timeout: 15_000, maxBuffer: POLICY_MAX_BYTES });
    if (text.trim() === PS_ABSENT && !named) return null;
    if (text.trimEnd().endsWith(`\n${PS_PRESENT}`)) return { text };
  } catch { /* no answer */ }
  return { unusable: true };
}

/** Read the Windows Group-Policy registry. Non-Windows ⇒ null. */
function registryText(): GroupPolicyText {
  if (process.platform !== "win32") return null;
  // stderr is discarded: with no policy key (the normal unmanaged case) reg.exe prints "ERROR: The system
  // was unable to find the specified registry key or value." and, inherited, that line leaked onto every
  // caller's stderr (the `lucid` CLI's JSON error stream included).
  const tools = registryToolEnv();
  // PowerShell loads its cmdlets from PSModulePath; an inherited one can name another version's modules.
  const env = { ...process.env, PSModulePath: powershellExe(tools).replace(/powershell\.exe$/, "Modules") };
  const run = (exe: string, args: string[], o: QueryLimits): string => execFileSync(exe, args, { encoding: "utf8", windowsHide: true, stdio: ["ignore", "pipe", "ignore"], env, ...o });
  return readRegistryPolicy({
    reg: (key, o) => run(system32Exe("reg.exe", tools), key === GPO_KEY ? ["query", key, "/s"] : ["query", key], o),
    powershell: (o) => run(powershellExe(tools), ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", policyQueryScript(GPO_KEY)], o),
  });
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
  for (const k of ["attribution", "models", "logging", "skillRegistry", "collab", "jobs", "fleet", "features"] as const) {
    if (base[k] && over[k]) (merged as Record<string, unknown>)[k] = { ...base[k], ...over[k] };
  }
  return merged;
}

// ── Pure clamp / lock helpers (ADR-0068) ─────────────────────────────────────────────────────────

/** The cardinal clamp: the effective auto-run tier is never RISKIER than the managed CEILING — the
 *  user may go safer, never higher. Pure + total, ALWAYS returns a concrete tier. An unset/garbage user
 *  choice fails closed to the safest tier (T0); an unset ceiling means no limit, a garbage one is T0. */
export function clampToManaged(userTier: RiskTier | undefined, ceiling: RiskTier | undefined): RiskTier {
  const user: RiskTier = isRiskTier(userTier) ? userTier : "T0";
  if (ceiling === undefined) return user;
  if (!isRiskTier(ceiling)) return "T0";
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

/** Days a staged attachment is kept before the sweeper deletes it, or null to delete nothing: a policy that cannot be
 *  used may ask for a longer time, and a repair does not bring a deleted copy back. */
export function attachmentRetentionDays(): number | null {
  const { config, damaged } = managedConfig();
  return damaged ? null : managedAttachmentPolicy(config).retentionDays;
}

/** ADR-0616 (P-SETUX.1): the org-authorized MCP catalog, normalized (https only, `source: "org"`). Unmanaged
 *  or absent = []. Pure when given `mc`. */
export function managedMcpCatalog(mc: ManagedConfig | null = managedConfig().config): McpCatalogEntry[] {
  return normalizeOrgCatalog(mc?.mcpCatalog);
}

/** Does the policy list its own MCP servers? Then Quick connect shows those only, also when no entry is usable. */
export function managedMcpListed(mc: ManagedConfig | null = managedConfig().config): boolean {
  return !!mc?.mcpCatalog?.length;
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
  const ceiling = jobs === null ? (loop === undefined ? null : isRiskTier(loop) ? loop : "T0") : clampToManaged(jobs, loop);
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
  const binds = policyList(mc?.collab?.allowedBinds, []);
  if (binds?.length) {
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
  const allow = policyList(mc?.collab?.allowedRelays, [NO_MATCH]);
  if (!allow?.length) return { ok: true };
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
