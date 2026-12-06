// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/update_schedule.ts - P-UPDATE.1 (ADR-0741): when the updater checks and when it may prompt. Pure, clock
// injected; one instance per launch, so a snooze never outlives the app.
//
//   checks   on launch, on resume from sleep, from "Check for updates", and from the timer once 4 hours have passed
//            since the last check of any kind.
//   pending  the release downloaded and waiting; only a newer one replaces it.
//   prompt   never while a prompt is open or a download runs; "Later" snoozes it 24 hours (or until the next launch);
//            "Check for updates" prompts during a snooze, because the person asked.

export const CHECK_INTERVAL_MS = 4 * 3600_000;
export const SNOOZE_MS = 24 * 3600_000;

export type CheckTrigger = "launch" | "timer" | "resume" | "manual";

export interface UpdateSchedule {
  shouldCheck(trigger: CheckTrigger): boolean;
  noteChecked(): void;
  nextCheckInMs(): number;
  offerPending(version: string): boolean;
  pending(): string | null;
  canPrompt(manual?: boolean): boolean;
  promptOpened(): void;
  promptClosed(choice: "later" | "install" | "dismiss"): void;
  downloadStarted(): void;
  downloadEnded(): void;
}

/** Semver order: numeric core, then a release above its own prereleases, then prerelease identifiers in order. */
export function compareVersions(a: string, b: string): number {
  const split = (v: string) => {
    const [core = "", pre] = v.replace(/^v/, "").split("+")[0]!.split(/-(.*)/s);
    return { core: core.split(".").map((n) => Number(n) || 0), pre: pre ? pre.split(".") : [] };
  };
  const x = split(a), y = split(b);
  for (let i = 0; i < Math.max(x.core.length, y.core.length); i++) {
    const d = (x.core[i] ?? 0) - (y.core[i] ?? 0);
    if (d) return Math.sign(d);
  }
  if (!x.pre.length || !y.pre.length) return Math.sign(y.pre.length - x.pre.length);
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i], q = y.pre[i];
    if (p === undefined || q === undefined) return p === undefined ? -1 : 1;
    if (p === q) continue;
    const pn = /^\d+$/.test(p), qn = /^\d+$/.test(q);
    if (pn && qn) return Math.sign(Number(p) - Number(q));
    if (pn !== qn) return pn ? -1 : 1;
    return p < q ? -1 : 1;
  }
  return 0;
}

export function createUpdateSchedule(now: () => number): UpdateSchedule {
  let checkedAt: number | null = null;
  let pendingVersion: string | null = null;
  let open = false;
  let downloading = false;
  let snoozedUntil = 0;
  return {
    shouldCheck: (trigger) => trigger !== "timer" || checkedAt === null || now() - checkedAt >= CHECK_INTERVAL_MS,
    noteChecked: () => { checkedAt = now(); },
    nextCheckInMs: () => (checkedAt === null ? 0 : Math.max(0, CHECK_INTERVAL_MS - (now() - checkedAt))),
    offerPending(version) {
      if (pendingVersion !== null && compareVersions(version, pendingVersion) <= 0) return false;
      pendingVersion = version;
      return true;
    },
    pending: () => pendingVersion,
    canPrompt: (manual = false) => !open && !downloading && (manual || now() >= snoozedUntil),
    promptOpened: () => { open = true; },
    promptClosed(choice) {
      open = false;
      if (choice === "later") snoozedUntil = now() + SNOOZE_MS;
    },
    downloadStarted: () => { downloading = true; },
    downloadEnded: () => { downloading = false; },
  };
}
