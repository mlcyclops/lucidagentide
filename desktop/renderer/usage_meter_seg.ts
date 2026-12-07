// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/usage_meter_seg.ts - P-USAGE.1 (ADR-0790). The renderer half of the usage meter: polls the
// engine's per-provider view (GET /api/usage/limits, built from rate-limit headers the usage_capture extension
// forwarded), paints the status-bar segment ("Claude 82% · Codex 40%", amber from 80%, red at the limit) and its
// popover (every window's percent, reset time, auth kind, model, account and age). Every figure and verdict is
// computed in the pure ../usage_meter.ts; this file owns only the timer and DOM. Polling the engine costs no
// provider call. The segment is absent until a provider has reported.

import { bridge } from "./bridge.ts";
import { $, el } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { popover } from "./ui.ts";
import { barText, providerBarText, resetIn, seenAgo, WARN_AT, type UsageLevel, type UsageMeterView, type UsageProviderView, type UsageWindowView } from "../usage_meter.ts";

const POLL_MS = 15_000;
const HIDDEN_POLL_MS = 60_000;

let view: UsageMeterView | null = null;
let segEl: HTMLElement | null = null;
let pop: { node: HTMLElement; close: () => void; reposition: () => void } | null = null;
let pollTimer = 0;

const LEVEL_TEXT: Record<UsageLevel, string> = { ok: "Below 80%", warn: "Near limit", limit: "At limit", unknown: "Not reported" };
const AUTH_TEXT = { subscription: "Subscription", "api-key": "API key" } as const;

/** Whether any provider has reported, so the status bar shows this meter instead of the cached budget pill. */
export function hasUsageReadings(): boolean { return !!view?.providers.length; }

async function poll(): Promise<void> {
  const v = await bridge.usageLimits().catch(() => null);
  if (v && Array.isArray(v.providers)) view = v;
  paintSeg();
  paintPop();
  mountUsageSeg();
}

function schedule(): void {
  window.clearTimeout(pollTimer);
  pollTimer = window.setTimeout(() => { void poll().finally(schedule); }, document.hidden ? HIDDEN_POLL_MS : POLL_MS);
}

/** Re-read the engine's view now and re-arm the cadence. */
function checkNow(): void { void poll().finally(schedule); }

/** Start polling once at boot. */
export function startUsageMeter(): void {
  document.addEventListener("visibilitychange", () => { if (!document.hidden) checkNow(); });
  checkNow();
}

/** Re-adopt the persistent segment after renderStatus's innerHTML swap, first in the middle group. Detached while
 *  no provider has reported. */
export function mountUsageSeg(): void {
  if (!hasUsageReadings()) { segEl?.remove(); pop?.close(); return; }
  if (!segEl) {
    segEl = el(`<div class="seg seg-btn usage-seg" id="usageSeg" role="button" tabindex="0" aria-haspopup="dialog"></div>`);
    segEl.addEventListener("click", () => { if (pop) pop.close(); else openPop(); });
    segEl.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); segEl!.click(); } });
    paintSeg();
  }
  const mid = document.querySelector("#statusbar .seg-mid");
  if (!mid || mid.firstElementChild === segEl) return;
  mid.prepend(segEl);
}

/** The window a provider is judged by, in words: "5-hour 82%", or "not reported". */
function peakWords(p: UsageProviderView): string {
  return p.peak ? `${p.peak.label} ${p.peak.percent}%` : "not reported";
}

function paintSeg(): void {
  if (!segEl || !view) return;
  segEl.dataset.level = view.level;
  segEl.classList.toggle("stale", view.providers.every((p) => p.stale));
  // Every text run is its own element (invariant #11: a flex row holds single text children).
  segEl.innerHTML = `<span class="usage-dot"></span><span class="usage-txt"></span>`;
  ($(".usage-txt", segEl) as HTMLElement).textContent = barText(view);
  const lines = view.providers.map((p) => `${p.name} (${AUTH_TEXT[p.auth]}): ${peakWords(p)}, seen ${seenAgo(Date.now() - p.observedAt)}`);
  segEl.setAttribute("data-tip", `Provider usage|${lines.join(". ")}. Warning at ${Math.round(WARN_AT * 100)}%. Click for reset times.`);
  segEl.setAttribute("aria-label", `Provider usage, ${LEVEL_TEXT[view.level]}. ${view.providers.map(providerBarText).join(", ")}`);
}

function openPop(): void {
  if (!segEl) return;
  pop = popover(segEl, `<div class="usage-pop"></div>`, () => { pop = null; });
  pop.node.addEventListener("click", (e) => { if ((e.target as HTMLElement).closest("[data-usage-refresh]")) checkNow(); });
  paintPop();
}

/** One sentence on the worst provider, for the popover head. */
function headline(v: UsageMeterView): string {
  const worst = v.providers.find((p) => p.level === v.level) ?? v.providers[0];
  if (!worst) return "No provider has reported usage yet.";
  if (v.level === "limit") return `${worst.name} reports a limit reached (${peakWords(worst)}). New turns on it may wait until the reset.`;
  if (v.level === "warn") return `${worst.name} is near its limit (${peakWords(worst)}).`;
  if (v.level === "ok") return "Every reported window is below 80%.";
  return "No current figure is reported. A window whose reset passed may have refilled.";
}

function absTime(ms: number): string {
  return new Date(ms).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" });
}

function windowHtml(w: UsageWindowView, now: number): string {
  const pct = w.percent === null ? (w.expired ? "reset since, not reported" : "not reported") : `${w.percent}% used`;
  const reset = w.resetsAt === null ? "Reset time not reported" : w.expired ? `Reset ${absTime(w.resetsAt)}` : `Resets ${resetIn(w.resetsAt, now)}, ${absTime(w.resetsAt)}`;
  const left = w.remaining !== null && w.limit !== null ? `${w.remaining.toLocaleString()} of ${w.limit.toLocaleString()} left` : "";
  return `<div class="usage-win" data-level="${w.level}">
    <div class="usage-win-top"><span class="usage-win-label">${esc(w.label)}</span><span class="usage-win-pct">${esc(pct)}</span></div>
    <div class="usage-bar" aria-hidden="true"><span style="width:${w.percent ?? 0}%"></span></div>
    <div class="usage-win-reset">${esc(reset)}</div>
    ${left ? `<div class="usage-win-reset">${esc(left)}</div>` : ""}
  </div>`;
}

function providerHtml(p: UsageProviderView, now: number): string {
  const row = (k: string, v: string) => `<div class="net-row"><span class="net-k">${esc(k)}</span><span class="net-v">${esc(v)}</span></div>`;
  return `<div class="usage-prov" data-level="${p.level}" data-provider="${esc(p.key)}">
    <div class="usage-prov-h"><span class="usage-prov-name">${esc(p.name)}</span><span class="usage-chip">${AUTH_TEXT[p.auth]}</span><span class="usage-chip lvl">${LEVEL_TEXT[p.level]}</span></div>
    ${p.windows.map((w) => windowHtml(w, now)).join("")}
    ${row("Model", p.model ?? "not reported")}
    ${row("Account", "not reported by the headers")}
    ${row("Last seen", `${seenAgo(now - p.observedAt)}${p.stale ? ", may be out of date" : ""}`)}
  </div>`;
}

function paintPop(): void {
  if (!pop) return;
  const box = $(".usage-pop", pop.node) as HTMLElement | null;
  if (!box || !view) return;
  const now = Date.now();
  box.innerHTML = `
    <div class="net-pop-head" data-level="${view.level}"><span class="usage-dot"></span><span>Provider usage</span></div>
    <div class="net-pop-detail usage-head"></div>
    ${view.providers.map((p) => providerHtml(p, now)).join("")}
    <div class="usage-pop-note">Read from the rate-limit headers of your own model calls; Lucid sends no extra requests. Turns amber at ${Math.round(WARN_AT * 100)}%.</div>
    <div class="net-pop-acts"><button class="btn-mini" data-usage-refresh>${icon("refresh", 12)} Refresh</button></div>`;
  ($(".usage-head", box) as HTMLElement).textContent = headline(view);
  pop.reposition();
}
