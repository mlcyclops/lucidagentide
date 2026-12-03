// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_exports.ts - KG8: how to get your chat history out of ChatGPT, Claude, Gemini and Grok.
//
// PURE data and helpers (no DOM, no fetch). Each vendor hands out the history as an emailed link to a .zip; LUCID
// takes that .zip as downloaded and finds the file it needs inside (harness/personal/import_adapters.ts parses
// it). The waits below are what users typically see, never a promise: the vendors set them and change them.

import type { ImportVendor } from "../../harness/personal/import_adapters.ts";

export interface ChatExportGuide {
  /** The import adapter's vendor id, so a parsed export and its guide line up. */
  vendor: ImportVendor;
  label: string;
  /** The page where the export is requested. */
  url: string;
  /** Plain ordered steps, 3 to 6 short lines. */
  steps: readonly string[];
  /** What arrives, and how. */
  arrives: string;
  /** The typical wait, in words. */
  wait: string;
  /** The typical wait as a range in minutes (the reminder's "longer than usual" line uses `max`). */
  waitMinutes: { min: number; max: number };
  /** What to hand LUCID. */
  needs: string;
  /** The file LUCID reads inside the .zip. */
  innerFile: string;
}

const HOUR = 60;
const DAY = 24 * HOUR;

/** Every waiting time here is typical, not promised. */
export const WAIT_NOTE = "These waits are typical, not promised. The vendor decides how long an export takes.";

export const CHAT_EXPORT_GUIDES: Readonly<Record<ImportVendor, ChatExportGuide>> = {
  openai: {
    vendor: "openai",
    label: "ChatGPT",
    url: "https://chatgpt.com/#settings/DataControls",
    steps: [
      "Open ChatGPT, then Settings, then Data controls.",
      "Choose Export data, then Confirm export.",
      "Wait for the email from OpenAI and open its Download data export link.",
      "The link stops working after 24 hours, so download the .zip soon.",
      "Give LUCID the .zip exactly as it downloaded.",
    ],
    arrives: "An email from OpenAI with a link to a .zip file.",
    wait: "Typically a few minutes, sometimes a few hours.",
    waitMinutes: { min: 2, max: 4 * HOUR },
    needs: "The .zip as downloaded. LUCID reads conversations.json inside (larger accounts get conversations-000.json and up, which LUCID joins).",
    innerFile: "conversations.json",
  },
  anthropic: {
    vendor: "anthropic",
    label: "Claude",
    url: "https://claude.ai/settings/data-privacy-controls",
    steps: [
      "Open Claude, then Settings, then Privacy.",
      "Choose Export data.",
      "Wait for the email from Anthropic and open its download link.",
      "Give LUCID the .zip exactly as it downloaded.",
    ],
    arrives: "An email from Anthropic with a link to a .zip file.",
    wait: "Typically a few minutes, sometimes up to a day.",
    waitMinutes: { min: 2, max: DAY },
    needs: "The .zip as downloaded. LUCID reads conversations.json inside.",
    innerFile: "conversations.json",
  },
  gemini: {
    vendor: "gemini",
    label: "Gemini",
    url: "https://takeout.google.com",
    steps: [
      "Open Google Takeout and choose Deselect all.",
      "Tick only My Activity, open All activity data included, and keep only Gemini Apps (some accounts call it Gemini).",
      "Open Multiple formats and set My Activity to JSON.",
      "Choose Next step, keep Send download link via email and .zip, then Create export.",
      "When the email from Google arrives, download the .zip and give it to LUCID as it is.",
    ],
    arrives: "An email from Google with a link to a .zip file (a very large export can come in several parts).",
    wait: "Typically a few hours, sometimes a few days.",
    waitMinutes: { min: HOUR, max: 3 * DAY },
    needs: "The .zip as downloaded. LUCID reads My Activity/Gemini Apps/MyActivity.json inside.",
    innerFile: "MyActivity.json",
  },
  grok: {
    vendor: "grok",
    label: "Grok",
    url: "https://accounts.x.ai/data",
    steps: [
      "Open accounts.x.ai/data, signed in with the account you use for Grok.",
      "Choose Download account data.",
      "Wait for the email from xAI and open its download link.",
      "Give LUCID the .zip exactly as it downloaded.",
    ],
    arrives: "An email from xAI with a link to a .zip file.",
    wait: "Typically a few minutes, sometimes up to a day.",
    waitMinutes: { min: 2, max: DAY },
    needs: "The .zip as downloaded. LUCID finds prod-grok-backend.json inside, in whichever folder xAI put it.",
    innerFile: "prod-grok-backend.json",
  },
};

/** The guides in the order the picker shows them. */
export const CHAT_EXPORT_ORDER: readonly ImportVendor[] = ["openai", "anthropic", "gemini", "grok"];

const plural = (n: number, unit: string): string => `${n} ${unit}${n === 1 ? "" : "s"}`;

/** PURE: how long ago `ms` elapsed, in the words a reminder uses ("a moment ago", "3 hours ago", "2 days ago"). */
export function agoText(ms: number): string {
  const min = Math.floor(Math.max(0, ms) / 60_000);
  if (min < 1) return "a moment ago";
  if (min < HOUR) return `${plural(min, "minute")} ago`;
  const hours = Math.floor(min / HOUR);
  if (hours < 48) return `${plural(hours, "hour")} ago`;
  return `${plural(Math.floor(min / DAY), "day")} ago`;
}

/** PURE: the reminder for an export the user asked `vendor` for at `requestedAt` (epoch ms), seen at `now`. Past the
 *  typical longest wait it says so and suggests asking again. */
export function pendingReminder(requestedAt: number, now: number, vendor: ImportVendor): string {
  const g = CHAT_EXPORT_GUIDES[vendor];
  const elapsed = Math.max(0, now - requestedAt);
  const head = `You asked ${g.label} for your export ${agoText(elapsed)}.`;
  if (elapsed > g.waitMinutes.max * 60_000)
    return `${head} That is longer than it usually takes, so check your spam folder too, or ask ${g.label} again.`;
  return `${head} Check your email for the link.`;
}
