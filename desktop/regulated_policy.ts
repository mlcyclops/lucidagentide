// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/regulated_policy.ts - ADR-0804: one gate for the features that reach a third-party service or act on their
// own, so the CUI, gov and FIPS postures turn them off in one place and every refusal says why.
//
//   feature       reaches                              off by default under a    CUI lockdown          FIPS
//                                                      regulated managed posture
//   github        GitHub through the gh CLI            no                        off                   off
//   linear        api.linear.app                       yes                       off                   off
//   phonePush     the phone vendors' push services     yes                       off                   off
//   gitPush       the repository's remote (and gh)     yes                       local, enclave or     -
//                                                                                org-allowed hosts only
//   coordinator   nothing new (worker agents)          no                        -                     -
//   agentNames    OS notifications, lock screens       yes                       hidden                -
//   worktreeSetup nothing new (a repository's commands yes                       -                     -
//                 on this host, worktree_setup.ts)
//
// A regulated posture is a managed config that requires the gov gateway (AsksageOnly), a FIPS module or exec
// isolation. Under it a feature marked "yes" stays off unless the admin sets its switch to literally true
// (ManagedConfig.features). A `false` switch turns a feature off under any config. CUI lockdown is the user's own
// AskSage-only lock or the org's (lockdown_route.ts): only AskSage and DGX enclave services may see user content, so
// a feature that sends anything to a non-authorized service is off, and a push may go only to this workstation, an
// enclave host or a host the org lists in security.egress.allowedHosts. The managed egress host lists are applied to
// every feature that names a host. Tighten-only: nothing here allows what another control refuses.

import { fipsRequired } from "../harness/crypto/fips_crypto.ts";
import { emitSecurityEvent } from "./audit_export.ts";
import { enclaveHostSet, isLoopbackHost } from "./lockdown_route.ts";
import { managedAsksageOnly, managedConfig, managedRequireFips, managedRequireIsolation, type ManagedConfig, type ManagedFeatures } from "./managed_config.ts";
import { asksageOnly, listLocalProviders } from "./settings_store.ts";

export type RegulatedFeature = keyof ManagedFeatures;

interface FeatureSpec {
  /** What the user and the admin call it. */
  label: string;
  /** The GPO flat value that switches it. */
  gpo: string;
  /** Off under a regulated posture unless the switch is literally true. */
  regulatedDefaultOff: boolean;
  /** Under CUI lockdown: off, allowed only toward local or authorized hosts, or not affected. */
  lockdown: "off" | "host" | "none";
  /** What it would reach, for the lockdown refusal. */
  reaches: string;
  /** Off when a FIPS-validated module is required (its crypto does not go through fips_crypto.ts). */
  fipsOff: boolean;
}

export const FEATURES: Readonly<Record<RegulatedFeature, FeatureSpec>> = {
  // S2 (#885): gh's TLS (Go crypto) and the Linear request (the engine's own fetch) do not go through LUCID's FIPS module.
  github: { label: "GitHub through the gh CLI", gpo: "FeatureGitHub", regulatedDefaultOff: false, lockdown: "off", reaches: "GitHub", fipsOff: true },
  linear: { label: "Linear issues", gpo: "FeatureLinear", regulatedDefaultOff: true, lockdown: "off", reaches: "Linear", fipsOff: true },
  phonePush: { label: "Phone push", gpo: "FeaturePhonePush", regulatedDefaultOff: true, lockdown: "off", reaches: "the phone vendors' push services", fipsOff: true },
  gitPush: { label: "Push and Create PR", gpo: "FeatureGitPush", regulatedDefaultOff: true, lockdown: "host", reaches: "the repository's remote", fipsOff: false },
  coordinator: { label: "Coordinator agents", gpo: "FeatureCoordinator", regulatedDefaultOff: false, lockdown: "none", reaches: "", fipsOff: false },
  agentNames: { label: "Agent names in notifications", gpo: "NotificationAgentNames", regulatedDefaultOff: true, lockdown: "off", reaches: "notifications outside LUCID", fipsOff: false },
  worktreeSetup: { label: "Worktree setup commands", gpo: "FeatureWorktreeSetup", regulatedDefaultOff: true, lockdown: "none", reaches: "", fipsOff: false },
};

/** The facts a verdict reads. Pure input, so every rule is testable without a machine policy. */
export interface PolicyContext {
  managed: ManagedConfig | null;
  /** CUI lockdown: the user's AskSage-only lock or the org-managed one. */
  lockdown: boolean;
  /** Under lockdown, the enabled DGX enclave hosts (empty under the org-managed lock, lockdown_route.ts). */
  enclaveHosts: ReadonlySet<string>;
  /** A FIPS 140-validated module is required (any source, fips_crypto.fipsRequired). */
  fips: boolean;
}

export type FeatureBlocker = "managed" | "regulated" | "fips" | "lockdown" | "egress";
export interface FeatureVerdict { allowed: boolean; by: FeatureBlocker | null; reason: string }

/** A managed config that requires the gov gateway, a FIPS module or exec isolation, or one whose policy file is
 *  damaged (S6, #885: what it required cannot be known, so the regulated defaults hold). */
export function regulatedPosture(mc: ManagedConfig | null): boolean {
  return !!mc && (!!mc.policyDamaged || managedAsksageOnly(mc) || managedRequireFips(mc) || managedRequireIsolation(mc));
}

/** The refusal for a damaged policy file, or null. */
export function damagedPolicyReason(mc: ManagedConfig | null, what: string): string | null {
  return mc?.policyDamaged ? `The managed policy file ${mc.policyDamaged} cannot be read, so LUCID keeps ${what} off until an administrator repairs it.` : null;
}

const norm = (h: string): string => h.trim().toLowerCase().replace(/^\[|\]$/g, "");

/** `target.host`: the host the feature would reach; null for a folder on this machine (a local git remote). */
export interface FeatureTarget { host: string | null }

/** PURE: may `feature` run now, toward `target` when it names one. */
export function featureVerdict(feature: RegulatedFeature, ctx: PolicyContext, target?: FeatureTarget): FeatureVerdict {
  const spec = FEATURES[feature];
  const org = ctx.managed?.orgName?.trim() || "your organization";
  const block = (by: FeatureBlocker, reason: string): FeatureVerdict => ({ allowed: false, by, reason });
  const value = ctx.managed?.features?.[feature];
  const Org = org.charAt(0).toUpperCase() + org.slice(1);
  if (value === false) return block("managed", `${Org} turned off ${spec.label} (${spec.gpo}).`);
  if (spec.regulatedDefaultOff && value !== true && regulatedPosture(ctx.managed)) {
    const damaged = damagedPolicyReason(ctx.managed, spec.label);
    if (damaged) return block("regulated", damaged);
    return block("regulated", `${Org}'s regulated policy (CUI, FIPS or required isolation) keeps ${spec.label} off. An administrator can turn it on with ${spec.gpo}=1.`);
  }
  if (spec.fipsOff && ctx.fips) return block("fips", `LUCID keeps ${spec.label} off while a FIPS 140-validated crypto module is required: its encryption does not go through LUCID's FIPS module.`);
  const host = target?.host ? norm(target.host) : null;
  if (ctx.lockdown && spec.lockdown === "off") return block("lockdown", `CUI lockdown is on: ${spec.label} would reach ${spec.reaches}, which is not CUI-authorized, so LUCID keeps it off.`);
  if (ctx.lockdown && spec.lockdown === "host" && host !== null && !isLoopbackHost(host) && !ctx.enclaveHosts.has(host)
    && !(ctx.managed?.security?.egress?.allowedHosts ?? []).map(norm).includes(host)) {
    return block("lockdown", `CUI lockdown is on: ${host} is neither this workstation, a DGX enclave host nor a host ${org} allows, so LUCID does not send to it.`);
  }
  if (host !== null) {
    const egress = ctx.managed?.security?.egress;
    if ((egress?.deniedHosts ?? []).map(norm).includes(host)) return block("egress", `${host} is on ${org}'s denied hosts, so LUCID does not reach it (${spec.label}).`);
    const allowed = (egress?.allowedHosts ?? []).map(norm).filter(Boolean);
    if (allowed.length && !allowed.includes(host)) return block("egress", `${host} is not on ${org}'s allowed hosts, so LUCID does not reach it (${spec.label}).`);
  }
  return { allowed: true, by: null, reason: "" };
}

/** The live context: this machine's managed policy, lockdown, enclave hosts and FIPS requirement. */
export function livePolicyContext(): PolicyContext {
  const managed = managedConfig().config;
  const managedLock = managedAsksageOnly(managed);
  const lockdown = asksageOnly() || managedLock;
  return { managed, lockdown, enclaveHosts: lockdown ? enclaveHostSet(listLocalProviders(), managedLock) : new Set(), fips: fipsRequired() };
}

/** The live verdict. A refusal is audited (metadata only): an egress decision for a feature that reaches a service,
 *  an exec decision for one that acts on its own. `tool` names the caller in the event. */
export function featureAllowed(feature: RegulatedFeature, tool: string, target?: FeatureTarget, ctx: PolicyContext = livePolicyContext()): FeatureVerdict {
  const v = featureVerdict(feature, ctx, target);
  if (!v.allowed && feature !== "agentNames") {
    const egress = FEATURES[feature].reaches !== "";
    emitSecurityEvent({
      category: egress ? "egress" : "exec", type: egress ? "egress_decision" : "exec_decision", decision: "block",
      severity: v.by === "lockdown" || v.by === "fips" ? "high" : "medium", tool, reason: `${feature} (${v.by}): ${v.reason}`.slice(0, 200),
    });
  }
  return v;
}

/** What a notification shows for an agent: its name, or a neutral word when names are hidden. */
export function notificationAgentName(name: string, ctx: PolicyContext = livePolicyContext()): string {
  return featureVerdict("agentNames", ctx).allowed ? name : "An agent";
}
