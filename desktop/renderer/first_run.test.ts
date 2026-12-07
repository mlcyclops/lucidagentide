// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { firstRunEscAction, onboardingBusy, providerPromptNeeded } from "./first_run.ts";

describe("first-run onboarding (#778)", () => {
  test("nudge holds while onboarding is unsettled, the tour runs, or a modal is open", () => {
    const idle = { settled: true, tourActive: false, overlayOpen: false };
    expect(onboardingBusy(idle)).toBe(false);
    expect(onboardingBusy({ ...idle, settled: false })).toBe(true);
    expect(onboardingBusy({ ...idle, tourActive: true })).toBe(true);
    expect(onboardingBusy({ ...idle, overlayOpen: true })).toBe(true);
  });

  test("provider prompt: lockdown, a connected provider, or a stored later skip it", () => {
    const base = { lockdown: false, configured: 0, later: null as string | null };
    expect(providerPromptNeeded(base)).toBe(true);
    expect(providerPromptNeeded({ ...base, lockdown: true })).toBe(false);
    expect(providerPromptNeeded({ ...base, configured: 1 })).toBe(false);
    expect(providerPromptNeeded({ ...base, later: "1" })).toBe(false);
  });

  test("Esc maps to the skip choice, never on CUI or a no-skip email", () => {
    expect(firstRunEscAction("provider", true)).toBe("later");
    expect(firstRunEscAction("role", true)).toBe("developer");
    expect(firstRunEscAction("email", true)).toBe("skip");
    expect(firstRunEscAction("email", false)).toBeNull();
    expect(firstRunEscAction("cui", true)).toBeNull();
  });
});
