// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/regulated_policy.ts - ADR-0804: the runtime, tighten-only policy for what LUCID shows outside itself. Today
// it governs one thing: agent names in OS notifications (the "Needs you" notices, ADR-0781), which can carry a ticket
// title or a customer name onto a lock screen.
//
//   feature       reaches                              off by default under a    CUI lockdown
//                                                      regulated managed posture
//   agentNames    OS notifications, lock screens       yes                       hidden
//
// A regulated posture is a managed config that requires the gov gateway (AsksageOnly), a FIPS module or exec
// isolation. Under it a feature marked "yes" stays off unless the admin sets its switch to literally true
// (ManagedConfig.features). A `false` switch turns a feature off under any config. CUI lockdown is the user's own
// AskSage-only lock or the org's (lockdown_route.ts): a feature marked "hidden" is off under it whatever the switch
// says. Tighten-only: nothing here allows what another control refuses.

import { managedAsksageOnly, managedConfig, managedRequireFips, managedRequireIsolation, type ManagedConfig, type ManagedFeatures } from "./managed_config.ts";
import { asksageOnly } from "./settings_store.ts";

export type RegulatedFeature = keyof ManagedFeatures;

interface FeatureSpec {
  /** What the user and the admin call it. */
  label: string;
  /** The GPO flat value that switches it. */
  gpo: string;
  /** Off under a regulated posture unless the switch is literally true. */
  regulatedDefaultOff: boolean;
  /** Off under CUI lockdown, whatever the switch says. */
  lockdownOff: boolean;
}

export const FEATURES: Readonly<Record<RegulatedFeature, FeatureSpec>> = {
  agentNames: { label: "Agent names in notifications", gpo: "NotificationAgentNames", regulatedDefaultOff: true, lockdownOff: true },
};

/** The facts a verdict reads. Pure input, so every rule is testable without a machine policy. */
export interface PolicyContext {
  managed: ManagedConfig | null;
  /** CUI lockdown: the user's AskSage-only lock or the org-managed one. */
  lockdown: boolean;
}

export type FeatureBlocker = "managed" | "regulated" | "lockdown";
export interface FeatureVerdict { allowed: boolean; by: FeatureBlocker | null; reason: string }

/** A managed config that requires the gov gateway, a FIPS module or exec isolation. */
export function regulatedPosture(mc: ManagedConfig | null): boolean {
  return !!mc && (managedAsksageOnly(mc) || managedRequireFips(mc) || managedRequireIsolation(mc));
}

/** PURE: may `feature` run now. */
export function featureVerdict(feature: RegulatedFeature, ctx: PolicyContext): FeatureVerdict {
  const spec = FEATURES[feature];
  const org = ctx.managed?.orgName?.trim() || "your organization";
  const Org = org.charAt(0).toUpperCase() + org.slice(1);
  const block = (by: FeatureBlocker, reason: string): FeatureVerdict => ({ allowed: false, by, reason });
  const value = ctx.managed?.features?.[feature];
  if (value === false) return block("managed", `${Org} turned off ${spec.label} (${spec.gpo}).`);
  if (spec.regulatedDefaultOff && value !== true && regulatedPosture(ctx.managed)) {
    return block("regulated", `${Org}'s regulated policy (CUI, FIPS or required isolation) keeps ${spec.label} off. An administrator can turn it on with ${spec.gpo}=1.`);
  }
  if (ctx.lockdown && spec.lockdownOff) return block("lockdown", `CUI lockdown is on, so LUCID keeps ${spec.label} off.`);
  return { allowed: true, by: null, reason: "" };
}

/** The live context: this machine's managed policy and lockdown. */
export function livePolicyContext(): PolicyContext {
  const managed = managedConfig().config;
  return { managed, lockdown: asksageOnly() || managedAsksageOnly(managed) };
}

/** What a notification shows for an agent: its name, or a neutral word when names are hidden. */
export function notificationAgentName(name: string, ctx: PolicyContext = livePolicyContext()): string {
  return featureVerdict("agentNames", ctx).allowed ? name : "An agent";
}
