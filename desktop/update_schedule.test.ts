// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.1 (ADR-0741): when the updater checks and when it may prompt. What must hold for an app left open:
//   - it checks on launch, on resume from sleep, from "Check for updates", and again every 4 hours;
//   - a newer release replaces an older one already pending; an older or equal one never does;
//   - no new prompt while a prompt is open or a download is running, not even from "Check for updates";
//   - "Later" snoozes the prompt for 24 hours or until the next launch, whichever comes first;
//     "Check for updates" still prompts during a snooze, because the person asked.
// The clock is injected; nothing here waits on real time.

import { describe, expect, test } from "bun:test";
import { createUpdateSchedule } from "./update_schedule.ts";

const H = 3600_000;
const clock = (start = 1_000_000) => {
  let t = start;
  return { now: () => t, advance: (ms: number) => { t += ms; } };
};

describe("checks", () => {
  test("the timer checks again 4 hours after the last check, and Later snoozes for 24 hours", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    s.noteChecked();
    c.advance(4 * H - 1);
    expect(s.shouldCheck("timer")).toBe(false);
    c.advance(1);
    expect(s.shouldCheck("timer")).toBe(true);
    s.promptOpened();
    s.promptClosed("later");
    c.advance(24 * H - 1);
    expect(s.canPrompt()).toBe(false);
    c.advance(1);
    expect(s.canPrompt()).toBe(true);
  });

  test("launch, resume and manual always check", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    expect(s.shouldCheck("launch")).toBe(true);
    s.noteChecked();
    c.advance(60_000);
    expect(s.shouldCheck("resume")).toBe(true);
    expect(s.shouldCheck("manual")).toBe(true);
  });

  test("the timer checks again only once 4 hours have passed since the last check", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    s.noteChecked();
    c.advance(4 * H - 1);
    expect(s.shouldCheck("timer")).toBe(false);
    c.advance(1);
    expect(s.shouldCheck("timer")).toBe(true);
  });

  test("a resume check restarts the 4-hour window", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    s.noteChecked();
    c.advance(3 * H);
    s.noteChecked(); // resume from sleep checked
    c.advance(2 * H);
    expect(s.shouldCheck("timer")).toBe(false);
    expect(s.nextCheckInMs()).toBe(2 * H);
  });

  test("the timer checks when nothing has been checked yet", () => {
    const s = createUpdateSchedule(clock().now);
    expect(s.shouldCheck("timer")).toBe(true);
    expect(s.nextCheckInMs()).toBe(0);
  });

  test("nextCheckInMs counts down and never goes negative", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    s.noteChecked();
    expect(s.nextCheckInMs()).toBe(4 * H);
    c.advance(H);
    expect(s.nextCheckInMs()).toBe(3 * H);
    c.advance(10 * H);
    expect(s.nextCheckInMs()).toBe(0);
  });
});

describe("pending release", () => {
  test("the first downloaded release becomes pending", () => {
    const s = createUpdateSchedule(clock().now);
    expect(s.pending()).toBeNull();
    expect(s.offerPending("2.7.2-beta.7")).toBe(true);
    expect(s.pending()).toBe("2.7.2-beta.7");
  });

  test("a newer release replaces an older one already pending", () => {
    const s = createUpdateSchedule(clock().now);
    s.offerPending("2.7.2-beta.7");
    expect(s.offerPending("2.8.1")).toBe(true);
    expect(s.pending()).toBe("2.8.1");
  });

  test("an older or equal release never replaces the pending one", () => {
    const s = createUpdateSchedule(clock().now);
    s.offerPending("2.8.1");
    expect(s.offerPending("2.8.1")).toBe(false);
    expect(s.offerPending("2.7.2-beta.7")).toBe(false);
    expect(s.offerPending("2.8.1-beta.3")).toBe(false);
    expect(s.pending()).toBe("2.8.1");
  });

  test("compares versions numerically, not as text", () => {
    const s = createUpdateSchedule(clock().now);
    s.offerPending("2.9.0");
    expect(s.offerPending("2.10.0")).toBe(true);
    expect(s.pending()).toBe("2.10.0");
    expect(s.offerPending("2.9.9")).toBe(false);
  });

  test("a release replaces its own prerelease", () => {
    const s = createUpdateSchedule(clock().now);
    s.offerPending("2.8.1-beta.3");
    expect(s.offerPending("2.8.1")).toBe(true);
    expect(s.pending()).toBe("2.8.1");
  });
});

describe("prompting", () => {
  test("may prompt by default", () => {
    const s = createUpdateSchedule(clock().now);
    expect(s.canPrompt()).toBe(true);
  });

  test("no second prompt while one is open, not even from Check for updates", () => {
    const s = createUpdateSchedule(clock().now);
    s.promptOpened();
    expect(s.canPrompt()).toBe(false);
    expect(s.canPrompt(true)).toBe(false);
    s.promptClosed("dismiss");
    expect(s.canPrompt()).toBe(true);
  });

  test("no prompt while a download is running", () => {
    const s = createUpdateSchedule(clock().now);
    s.downloadStarted();
    expect(s.canPrompt()).toBe(false);
    expect(s.canPrompt(true)).toBe(false);
    s.downloadEnded();
    expect(s.canPrompt()).toBe(true);
  });

  test("Later snoozes for 24 hours", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    s.promptOpened();
    s.promptClosed("later");
    expect(s.canPrompt()).toBe(false);
    c.advance(24 * H - 1);
    expect(s.canPrompt()).toBe(false);
    c.advance(1);
    expect(s.canPrompt()).toBe(true);
  });

  test("Later does not stop the background checks, only the prompt", () => {
    const c = clock();
    const s = createUpdateSchedule(c.now);
    s.noteChecked();
    s.promptOpened();
    s.promptClosed("later");
    c.advance(4 * H);
    expect(s.shouldCheck("timer")).toBe(true);
    expect(s.canPrompt()).toBe(false);
  });

  test("Check for updates prompts during a snooze", () => {
    const s = createUpdateSchedule(clock().now);
    s.promptOpened();
    s.promptClosed("later");
    expect(s.canPrompt(true)).toBe(true);
  });

  test("a snooze ends at the next launch", () => {
    const c = clock();
    const first = createUpdateSchedule(c.now);
    first.promptOpened();
    first.promptClosed("later");
    c.advance(H);
    const next = createUpdateSchedule(c.now); // the app restarted
    expect(next.canPrompt()).toBe(true);
  });

  test("closing without Later does not snooze", () => {
    const s = createUpdateSchedule(clock().now);
    s.promptOpened();
    s.promptClosed("install");
    expect(s.canPrompt()).toBe(true);
  });
});
