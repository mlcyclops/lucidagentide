// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_exports.test.ts - KG8: every vendor has a page, plain steps and a typical wait, and the
// pending-export reminder reads like a person wrote it.

import { describe, expect, test } from "bun:test";
import { agoText, CHAT_EXPORT_GUIDES, CHAT_EXPORT_ORDER, pendingReminder, WAIT_NOTE } from "./kgw_exports.ts";

const H = 3_600_000;
const EM_DASH = String.fromCharCode(0x2014);

describe("CHAT_EXPORT_GUIDES", () => {
  test("covers ChatGPT, Claude, Gemini and Grok in picker order, keyed by the adapter's vendor id", () => {
    expect([...CHAT_EXPORT_ORDER]).toEqual(["openai", "anthropic", "gemini", "grok"]);
    expect(CHAT_EXPORT_ORDER.map((v) => CHAT_EXPORT_GUIDES[v].label)).toEqual(["ChatGPT", "Claude", "Gemini", "Grok"]);
    for (const v of CHAT_EXPORT_ORDER) expect(CHAT_EXPORT_GUIDES[v].vendor).toBe(v);
  });

  test("each guide has its export page, 3 to 6 short steps, an email .zip, a wait and the file LUCID reads", () => {
    expect(CHAT_EXPORT_GUIDES.openai.url).toBe("https://chatgpt.com/#settings/DataControls");
    expect(CHAT_EXPORT_GUIDES.anthropic.url).toBe("https://claude.ai/settings/data-privacy-controls");
    expect(CHAT_EXPORT_GUIDES.gemini.url).toBe("https://takeout.google.com");
    expect(CHAT_EXPORT_GUIDES.grok.url).toBe("https://accounts.x.ai/data");
    for (const v of CHAT_EXPORT_ORDER) {
      const g = CHAT_EXPORT_GUIDES[v];
      expect(g.url.startsWith("https://")).toBe(true);
      expect(g.steps.length).toBeGreaterThanOrEqual(3);
      expect(g.steps.length).toBeLessThanOrEqual(6);
      for (const s of g.steps) { expect(s.trim().length).toBeGreaterThan(0); expect(s.length).toBeLessThanOrEqual(140); }
      expect(g.arrives).toMatch(/email/i);
      expect(g.arrives).toMatch(/\.zip/);
      expect(g.wait).toMatch(/^Typically/);
      expect(g.waitMinutes.min).toBeGreaterThan(0);
      expect(g.waitMinutes.max).toBeGreaterThan(g.waitMinutes.min);
      expect(g.needs).toContain(".zip");
      expect(g.needs).toContain(g.innerFile);
    }
    expect(CHAT_EXPORT_GUIDES.gemini.steps.join(" ")).toMatch(/Gemini Apps/);
    expect(CHAT_EXPORT_GUIDES.grok.innerFile).toBe("prod-grok-backend.json");
    expect(CHAT_EXPORT_GUIDES.gemini.innerFile).toBe("MyActivity.json");
  });

  test("the typical waits keep their order: ChatGPT shortest, Gemini longest", () => {
    expect(CHAT_EXPORT_GUIDES.openai.waitMinutes.max).toBeLessThan(CHAT_EXPORT_GUIDES.anthropic.waitMinutes.max);
    expect(CHAT_EXPORT_GUIDES.anthropic.waitMinutes.max).toBe(CHAT_EXPORT_GUIDES.grok.waitMinutes.max);
    expect(CHAT_EXPORT_GUIDES.gemini.waitMinutes.max).toBeGreaterThan(CHAT_EXPORT_GUIDES.grok.waitMinutes.max);
    expect(WAIT_NOTE).toMatch(/typical, not promised/);
  });

  test("no em dash anywhere in the copy", () => {
    expect(JSON.stringify(CHAT_EXPORT_GUIDES)).not.toContain(EM_DASH);
    expect(WAIT_NOTE).not.toContain(EM_DASH);
  });
});

describe("pendingReminder", () => {
  test("names the vendor and how long ago, and points at the email", () => {
    expect(pendingReminder(0, 3 * H, "openai")).toBe("You asked ChatGPT for your export 3 hours ago. Check your email for the link.");
    expect(pendingReminder(0, 1 * H, "anthropic")).toBe("You asked Claude for your export 1 hour ago. Check your email for the link.");
    expect(pendingReminder(0, 25 * 60_000, "grok")).toBe("You asked Grok for your export 25 minutes ago. Check your email for the link.");
    expect(pendingReminder(0, 2 * 24 * H, "gemini")).toBe("You asked Gemini for your export 2 days ago. Check your email for the link.");
  });

  test("past the typical longest wait it says so and suggests asking again", () => {
    const r = pendingReminder(0, 5 * H, "openai");
    expect(r).toBe("You asked ChatGPT for your export 5 hours ago. That is longer than it usually takes, so check your spam folder too, or ask ChatGPT again.");
    expect(pendingReminder(0, 4 * 24 * H, "gemini")).toMatch(/longer than it usually takes/);
  });

  test("a clock that went backwards reads as just now, not a negative age", () => {
    expect(pendingReminder(10 * H, 9 * H, "anthropic")).toBe("You asked Claude for your export a moment ago. Check your email for the link.");
  });

  test("agoText units", () => {
    expect(agoText(30_000)).toBe("a moment ago");
    expect(agoText(60_000)).toBe("1 minute ago");
    expect(agoText(59 * 60_000)).toBe("59 minutes ago");
    expect(agoText(47 * H)).toBe("47 hours ago");
    expect(agoText(48 * H)).toBe("2 days ago");
  });
});
