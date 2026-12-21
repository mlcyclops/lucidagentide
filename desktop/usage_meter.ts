// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/usage_meter.ts - P-USAGE.1 (ADR-0790): per-provider rate-limit usage from the headers of the user's
// OWN model calls, for the status-bar usage meter and its popover.
//
// WHERE THE DATA COMES FROM. omp fires `after_provider_response` for every provider response with its status and
// lowercase headers. harness/omp/usage_capture_extension.ts forwards only the rate-limit headers (the prefixes in
// USAGE_HEADER_PREFIXES) to the engine with the omp provider id and model. No extra network call is ever made:
// the figures ride responses the user's turns already paid for. Header families:
//   - Anthropic subscription (OAuth): `anthropic-ratelimit-unified-<window>-{utilization,reset,status}`
//     (utilization is a 0..1 fraction, reset is epoch seconds; windows 5h, 7d and model-scoped 7d_<tier>).
//   - Anthropic API key: `anthropic-ratelimit-<kind>-{limit,remaining,reset}` (reset is RFC 3339).
//   - OpenAI Codex subscription: `x-codex-{primary,secondary}-{used-percent,window-minutes,reset-at}`
//     (used-percent is 0..100, reset-at is epoch seconds; reset-after-seconds is accepted too).
//   - OpenAI API key (and OpenAI-compatible providers): `x-ratelimit-{limit,remaining,reset}-<kind>`
//     (reset is a duration such as "6m0s").
//
// HONESTY RULES. A value the headers did not carry is null and renders "not reported", never a guess. Response
// headers do not name the account, so the account is never filled in. A window whose reset time has passed
// carries no current figure (the allowance may have refilled), so its percent becomes null. A reading older
// than STALE_MS is flagged stale; staleness never raises or clears a warning by itself.
//
// PURE: no DOM, no Node imports. The engine holds one UsageMeterStore; the renderer imports the view helpers.

/** At or above this fraction a window is in the warning state (Orca parity: 80%). */
export const WARN_AT = 0.8;
/** A reading older than this is shown as stale (its age is always shown). */
export const STALE_MS = 15 * 60_000;
/** Readings kept at most (one per provider and auth kind). */
export const MAX_READINGS = 24;
/** The only header names the capture extension forwards and the engine accepts. */
export const USAGE_HEADER_PREFIXES: readonly string[] = ["anthropic-ratelimit-", "x-ratelimit-", "x-codex-primary-", "x-codex-secondary-"];
const MAX_HEADERS = 64;
const MAX_VALUE_LEN = 200;
const PROVIDER_RE = /^[a-z0-9][a-z0-9._-]{0,63}$/i;

export type UsageAuth = "subscription" | "api-key";
export type UsageLevel = "ok" | "warn" | "limit" | "unknown";

export interface UsageWindow {
  id: string;
  label: string;
  /** 0..1, or null when the headers did not report it. */
  usedFraction: number | null;
  /** Epoch ms, or null when not reported. */
  resetsAt: number | null;
  limit: number | null;
  remaining: number | null;
  /** The provider's own verdict for this window (for example "allowed_warning", "rejected"), or null. */
  status: string | null;
}

export interface ParsedUsage {
  auth: UsageAuth;
  windows: UsageWindow[];
  /** The provider's overall verdict, or null. */
  status: string | null;
  /** When the overall verdict lapses (epoch ms), or null when not reported. */
  statusResetsAt: number | null;
}

export interface UsageReading extends ParsedUsage {
  provider: string;
  model: string | null;
  observedAt: number;
}

export interface UsageWindowView {
  id: string;
  label: string;
  /** Whole percent 0..100, or null ("not reported"). */
  percent: number | null;
  resetsAt: number | null;
  /** The reset time has passed: the figure is history, not current use. */
  expired: boolean;
  level: UsageLevel;
  limit: number | null;
  remaining: number | null;
}

export interface UsageProviderView {
  key: string;
  provider: string;
  name: string;
  auth: UsageAuth;
  model: string | null;
  observedAt: number;
  ageMs: number;
  stale: boolean;
  level: UsageLevel;
  /** The window that binds first (highest percent), or null when no window reported a percent. */
  peak: UsageWindowView | null;
  windows: UsageWindowView[];
}

export interface UsageMeterView {
  providers: UsageProviderView[];
  level: UsageLevel;
}

// ── small parsers ──────────────────────────────────────────────────────────────────────────────────────

function num(v: string | undefined): number | null {
  if (v === undefined) return null;
  const t = v.trim();
  if (!t) return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : null;
}

const clamp01 = (n: number): number => Math.max(0, Math.min(1, n));

/** Epoch seconds (or ms, when already that large) to epoch ms; null for anything non-positive. */
function epochMs(v: string | undefined): number | null {
  const n = num(v);
  if (n === null || n <= 0) return null;
  return n < 1e12 ? n * 1000 : n;
}

/** The whole of an OpenAI-style duration: one or more number-unit parts and nothing else. */
const DURATION_RE = /^(?:\d+(?:\.\d+)?(?:ms|s|m|h|d))+$/;

/** Parse an OpenAI-style duration ("6m0s", "1.5s", "100ms", "1h2m") to an absolute epoch ms, or null. Anchored: a value
 *  with anything else in it ("abc5s", "5s later", "1..2s") is not a duration. */
export function parseDuration(d: string | null | undefined, nowMs?: number): number | null {
  const s = d?.trim();
  if (!s || !DURATION_RE.test(s)) return null;
  let ms = 0;
  for (const m of s.matchAll(/(\d+(?:\.\d+)?)(ms|s|m|h|d)/g)) {
    const v = Number(m[1]);
    ms += m[2] === "ms" ? v : m[2] === "s" ? v * 1e3 : m[2] === "m" ? v * 6e4 : m[2] === "h" ? v * 36e5 : v * 864e5;
  }
  return Number.isFinite(ms) ? (nowMs ?? Date.now()) + ms : null;
}

function rfc3339(v: string | undefined): number | null {
  if (!v) return null;
  const t = Date.parse(v);
  return Number.isFinite(t) && t > 0 ? t : null;
}

function windowLabelFromMinutes(minutes: number | null, fallback: string): string {
  if (minutes === null || minutes <= 0) return fallback;
  if (minutes % 1440 === 0) return `${minutes / 1440}-day`;
  if (minutes % 60 === 0) return `${minutes / 60}-hour`;
  return `${minutes}-minute`;
}

/** "5h" -> "5-hour", "7d" -> "7-day", "7d_oi" -> "7-day (model scoped)", "7d_opus" -> "7-day (opus)". */
function unifiedLabel(id: string): string {
  const m = /^(\d+)([hd])(?:_([a-z0-9]+))?$/.exec(id)!;
  const base = `${m[1]}-${m[2] === "h" ? "hour" : "day"}`;
  return m[3] === undefined ? base : `${base} (${m[3] === "oi" ? "model scoped" : m[3]})`;
}

const KIND_LABEL: Record<string, string> = { requests: "Requests", tokens: "Tokens", "input-tokens": "Input tokens", "output-tokens": "Output tokens" };

/** used = 1 - remaining / limit, when both are reported and the limit is positive. */
function fromRemaining(limit: number | null, remaining: number | null): number | null {
  return limit !== null && remaining !== null && limit > 0 ? clamp01(1 - remaining / limit) : null;
}

// ── per-family parsers (headers are lowercase) ─────────────────────────────────────────────────────────

/** Anthropic subscription windows: anthropic-ratelimit-unified-<window>-{utilization,reset,status}. */
export function parseAnthropicUnified(h: Record<string, string>): ParsedUsage | null {
  // Window ids are a duration with an optional model scope (5h, 7d, 7d_oi). The other unified families
  // (overage-*, slow-*, grace-*, fallback-*) are not usage windows.
  const ids = new Set<string>();
  for (const k of Object.keys(h)) {
    const m = /^anthropic-ratelimit-unified-(\d+[hd](?:_[a-z0-9]+)?)-(utilization|reset|status)$/.exec(k);
    if (m) ids.add(m[1]!);
  }
  const windows: UsageWindow[] = [];
  for (const id of ids) {
    const p = `anthropic-ratelimit-unified-${id}-`;
    const util = num(h[`${p}utilization`]);
    const resetsAt = epochMs(h[`${p}reset`]);
    const status = h[`${p}status`]?.trim() || null;
    if (util === null && resetsAt === null && status === null) continue;
    windows.push({ id, label: unifiedLabel(id), usedFraction: util === null ? null : clamp01(util), resetsAt, limit: null, remaining: null, status });
  }
  windows.sort((a, b) => order(a.id) - order(b.id) || a.id.localeCompare(b.id));
  const status = h["anthropic-ratelimit-unified-status"]?.trim() || null;
  if (!windows.length && status === null) return null;
  return { auth: "subscription", windows, status, statusResetsAt: epochMs(h["anthropic-ratelimit-unified-reset"]) };
}
const order = (id: string): number => (id === "5h" ? 0 : id === "7d" ? 1 : 2);

/** Anthropic API key: anthropic-ratelimit-<kind>-{limit,remaining,reset}. */
export function parseAnthropicApiKey(h: Record<string, string>): ParsedUsage | null {
  const windows: UsageWindow[] = [];
  for (const kind of ["requests", "tokens", "input-tokens", "output-tokens"]) {
    const p = `anthropic-ratelimit-${kind}-`;
    const limit = num(h[`${p}limit`]);
    const remaining = num(h[`${p}remaining`]);
    const resetsAt = rfc3339(h[`${p}reset`]);
    if (limit === null && remaining === null && resetsAt === null) continue;
    windows.push({ id: kind, label: KIND_LABEL[kind]!, usedFraction: fromRemaining(limit, remaining), resetsAt, limit, remaining, status: null });
  }
  return windows.length ? { auth: "api-key", windows, status: null, statusResetsAt: null } : null;
}

/** OpenAI Codex subscription: x-codex-{primary,secondary}-{used-percent,window-minutes,reset-at|reset-after-seconds}. */
export function parseCodex(h: Record<string, string>, nowMs: number): ParsedUsage | null {
  const windows: UsageWindow[] = [];
  for (const key of ["primary", "secondary"]) {
    const p = `x-codex-${key}-`;
    const pct = num(h[`${p}used-percent`]);
    const minutes = num(h[`${p}window-minutes`]);
    const after = num(h[`${p}reset-after-seconds`]);
    const resetsAt = epochMs(h[`${p}reset-at`]) ?? (after !== null && after >= 0 ? nowMs + after * 1000 : null);
    if (pct === null && resetsAt === null) continue;
    windows.push({
      id: key, label: windowLabelFromMinutes(minutes, key === "primary" ? "Primary" : "Secondary"),
      usedFraction: pct === null ? null : clamp01(pct / 100), resetsAt, limit: null, remaining: null, status: null,
    });
  }
  return windows.length ? { auth: "subscription", windows, status: null, statusResetsAt: null } : null;
}

/** OpenAI API key and OpenAI-compatible providers: x-ratelimit-{limit,remaining,reset}-<kind>. */
export function parseOpenAIApiKey(h: Record<string, string>, nowMs: number): ParsedUsage | null {
  const windows: UsageWindow[] = [];
  for (const kind of ["requests", "tokens"]) {
    const limit = num(h[`x-ratelimit-limit-${kind}`]);
    const remaining = num(h[`x-ratelimit-remaining-${kind}`]);
    const resetsAt = parseDuration(h[`x-ratelimit-reset-${kind}`], nowMs);
    if (limit === null && remaining === null) continue;
    windows.push({ id: kind, label: KIND_LABEL[kind]!, usedFraction: fromRemaining(limit, remaining), resetsAt, limit, remaining, status: null });
  }
  return windows.length ? { auth: "api-key", windows, status: null, statusResetsAt: null } : null;
}

/** Keep only well-formed rate-limit headers, lowercased. Anything else (auth, cookies, request ids) is dropped. */
export function pickUsageHeaders(raw: unknown): Record<string, string> {
  const out: Record<string, string> = {};
  if (!raw || typeof raw !== "object") return out;
  let n = 0;
  for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
    if (typeof v !== "string" || v.length > MAX_VALUE_LEN) continue;
    const key = k.toLowerCase();
    if (!USAGE_HEADER_PREFIXES.some((p) => key.startsWith(p))) continue;
    out[key] = v;
    if (++n >= MAX_HEADERS) break;
  }
  return out;
}

/** Which header family a response carries, parsed. Subscription families win over API-key ones. */
export function parseUsageHeaders(raw: unknown, nowMs: number): ParsedUsage | null {
  const h = pickUsageHeaders(raw);
  const keys = Object.keys(h);
  if (keys.some((k) => k.startsWith("anthropic-ratelimit-unified-"))) return parseAnthropicUnified(h);
  if (keys.some((k) => k.startsWith("x-codex-"))) return parseCodex(h, nowMs);
  if (keys.some((k) => k.startsWith("anthropic-ratelimit-"))) return parseAnthropicApiKey(h);
  if (keys.some((k) => k.startsWith("x-ratelimit-"))) return parseOpenAIApiKey(h, nowMs);
  return null;
}

// ── threshold and staleness ────────────────────────────────────────────────────────────────────────────

/** ok below WARN_AT, warn from WARN_AT, limit at 100% or when the provider says the window is rejected.
 *  A provider "allowed_warning" verdict is a warning even below 80%. No figure and no verdict: unknown. */
export function usageLevel(usedFraction: number | null, status: string | null = null): UsageLevel {
  const s = status?.toLowerCase() ?? "";
  if (s === "rejected" || (usedFraction !== null && usedFraction >= 1)) return "limit";
  if (s === "allowed_warning" || (usedFraction !== null && usedFraction >= WARN_AT)) return "warn";
  if (usedFraction === null) return "unknown";
  return "ok";
}

const RANK: Record<UsageLevel, number> = { unknown: 0, ok: 1, warn: 2, limit: 3 };
/** The more severe of two levels. */
export function worstLevel(a: UsageLevel, b: UsageLevel): UsageLevel { return RANK[b] > RANK[a] ? b : a; }

/** Whether a reading is older than STALE_MS at `now`. */
export function isStale(observedAt: number, now: number): boolean { return now - observedAt > STALE_MS; }

/** PURE: a used fraction (0..1) as the percent shown. Whole numbers below 99; from 99 one decimal, cut rather than
 *  rounded, so only a full window reads 100 (0.995 is 99.5, never 100). */
export function usedPercent(fraction: number): number {
  if (fraction >= 1) return 100;
  const p = fraction * 100;
  return p >= 99 ? Math.floor(fraction * 1000 + 1e-9) / 10 : Math.round(p);
}

export function windowView(w: UsageWindow, now: number): UsageWindowView {
  const expired = w.resetsAt !== null && w.resetsAt <= now;
  const fraction = expired ? null : w.usedFraction;
  return {
    id: w.id, label: w.label,
    percent: fraction === null ? null : usedPercent(fraction),
    resetsAt: w.resetsAt, expired,
    level: expired ? "unknown" : usageLevel(fraction, w.status),
    limit: w.limit, remaining: expired ? null : w.remaining,
  };
}

const NAMES: Record<string, string> = {
  anthropic: "Claude", openai: "OpenAI", "openai-codex": "Codex", google: "Gemini", "google-gemini-cli": "Gemini",
  xai: "Grok", "github-copilot": "Copilot", deepseek: "DeepSeek", groq: "Groq", openrouter: "OpenRouter", mistral: "Mistral",
};
/** A short display name for an omp provider id (the id itself when unknown). */
export function providerName(provider: string): string { return NAMES[provider.toLowerCase()] ?? provider; }

export function providerView(r: UsageReading, now: number): UsageProviderView {
  const windows = r.windows.map((w) => windowView(w, now));
  let peak: UsageWindowView | null = null;
  for (const w of windows) if (w.percent !== null && (peak === null || w.percent > peak.percent!)) peak = w;
  let level: UsageLevel = "unknown";
  for (const w of windows) level = worstLevel(level, w.level);
  // The overall verdict counts only until its own reset (or, when that is not reported, while some window is
  // still current); after that it is history, like an expired window.
  const verdictLive = r.statusResetsAt !== null ? r.statusResetsAt > now : windows.some((w) => !w.expired);
  const s = r.status?.toLowerCase();
  if (verdictLive) level = worstLevel(level, s === "rejected" ? "limit" : s === "allowed_warning" ? "warn" : "unknown");
  return {
    key: readingKey(r.provider, r.auth), provider: r.provider, name: providerName(r.provider), auth: r.auth, model: r.model,
    observedAt: r.observedAt, ageMs: Math.max(0, now - r.observedAt), stale: isStale(r.observedAt, now), level, peak, windows,
  };
}

export const readingKey = (provider: string, auth: UsageAuth): string => `${provider.toLowerCase()}|${auth}`;

// ── status-bar text ────────────────────────────────────────────────────────────────────────────────────

/** How many providers the status bar names before folding the rest into "+N". */
export const BAR_PROVIDERS = 2;

/** One provider in the bar: "Claude 82%", or "Claude not reported" when no window carries a current percent. */
export function providerBarText(p: UsageProviderView): string {
  return p.peak ? `${p.name} ${p.peak.percent}%` : `${p.name} not reported`;
}

/** The status-bar text: the most-used providers first, then "+N" for the rest. "" when there is nothing. */
export function barText(view: UsageMeterView): string {
  const ps = view.providers;
  if (!ps.length) return "";
  const head = ps.slice(0, BAR_PROVIDERS).map(providerBarText).join(" \u00b7 ");
  return ps.length > BAR_PROVIDERS ? `${head} +${ps.length - BAR_PROVIDERS}` : head;
}

/** "in 2h 14m", "in 3d 4h", "in 45s"; "passed" for a reset in the past; "not reported" for null. */
export function resetIn(resetsAt: number | null, now: number): string {
  if (resetsAt === null) return "not reported";
  const s = Math.round((resetsAt - now) / 1000);
  if (s <= 0) return "passed";
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  if (d > 0) return `in ${d}d ${h}h`;
  if (h > 0) return `in ${h}h ${m}m`;
  if (m > 0) return `in ${m}m`;
  return `in ${s}s`;
}

/** "just now", "4m ago", "2h ago". */
export function seenAgo(ageMs: number): string {
  const s = Math.floor(ageMs / 1000);
  if (s < 60) return "just now";
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ago`;
  const h = Math.floor(m / 60);
  return h < 48 ? `${h}h ago` : `${Math.floor(h / 24)}d ago`;
}

// ── the engine's store ─────────────────────────────────────────────────────────────────────────────────

/** What the capture extension posts. Everything is re-validated here: the route takes the agent token. */
export interface UsageReport { provider?: unknown; model?: unknown; status?: unknown; headers?: unknown }

export class UsageMeterStore {
  readonly #readings = new Map<string, UsageReading>();

  /** Record one response's rate-limit headers. Returns false (and keeps nothing) when the report names no valid
   *  provider or carries no rate-limit header this meter understands. The newest reading per provider and auth
   *  kind replaces the older one. */
  record(report: unknown, now: number): boolean {
    if (!report || typeof report !== "object") return false;
    const r = report as UsageReport;
    const provider = typeof r.provider === "string" ? r.provider.trim() : "";
    if (!PROVIDER_RE.test(provider)) return false;
    const parsed = parseUsageHeaders(r.headers, now);
    if (!parsed) return false;
    const model = typeof r.model === "string" && r.model.trim() ? r.model.trim().slice(0, 120) : null;
    const key = readingKey(provider, parsed.auth);
    this.#readings.delete(key); // re-insert so Map order is recency order
    this.#readings.set(key, { ...parsed, provider: provider.toLowerCase(), model, observedAt: now });
    while (this.#readings.size > MAX_READINGS) this.#readings.delete(this.#readings.keys().next().value!);
    return true;
  }

  /** Every provider, most used first (no percent sorts last), and the worst level among them. */
  view(now: number): UsageMeterView {
    const providers = [...this.#readings.values()].map((r) => providerView(r, now));
    providers.sort((a, b) => (b.peak?.percent ?? -1) - (a.peak?.percent ?? -1) || b.observedAt - a.observedAt);
    let level: UsageLevel = "unknown";
    for (const p of providers) level = worstLevel(level, p.level);
    return { providers, level };
  }
}
