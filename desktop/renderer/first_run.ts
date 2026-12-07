// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/first_run.ts - #778: pure first-run onboarding decisions (nudge hold, provider "later", Esc).

/** The uiPrefs key that remembers "I'll do it later" on Connect an AI provider. */
export const PROV_LATER_KEY = "lucid.provPromptLater";

/** True while first-run onboarding still owns the screen, so a toast must wait. */
export function onboardingBusy(s: { settled: boolean; tourActive: boolean; overlayOpen: boolean }): boolean {
  return !s.settled || s.tourActive || s.overlayOpen;
}

/** Show Connect an AI provider only with no provider, no gateway lockdown and no stored "later". */
export function providerPromptNeeded(s: { lockdown: boolean; configured: number; later: string | null }): boolean {
  return !s.lockdown && s.configured === 0 && s.later !== "1";
}

/** What Esc does on a first-run modal. CUI is a security posture question: Esc never answers it. */
export function firstRunEscAction(modal: "provider" | "role" | "email" | "cui", allowSkip: boolean): "later" | "developer" | "skip" | null {
  if (modal === "provider") return "later";
  if (modal === "role") return "developer";
  if (modal === "email") return allowSkip ? "skip" : null;
  return null;
}
