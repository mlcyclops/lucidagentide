// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/usage_meter.test.ts - P-USAGE.1 (ADR-0790): header parsing per provider over recorded fixtures, the 80%
// threshold, staleness and reset expiry, the store's validation and ordering, and the status-bar text.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  barText, isStale, parseDuration, parseUsageHeaders, pickUsageHeaders, providerView, resetIn, seenAgo, STALE_MS, UsageMeterStore, usageLevel, usedPercent, WARN_AT,
} from "./usage_meter.ts";

interface RecordedResponse { provider: string; model: string; status: number; headers: Record<string, string> }
const FIXTURE_NAMES = ["anthropic_subscription_warn", "anthropic_api_key", "codex_subscription", "codex_at_limit", "openai_api_key_warn", "no_rate_limit_headers"] as const;
const fixtures = JSON.parse(readFileSync(join(import.meta.dir, "scripts", "fixtures", "usage_headers.json"), "utf8")) as {
  recordedAt: number; responses: Record<(typeof FIXTURE_NAMES)[number], RecordedResponse>;
};
const T0 = fixtures.recordedAt;
const R = fixtures.responses;

describe("header parsing per provider (recorded fixtures)", () => {
  test("Anthropic subscription: unified 5h and 7d windows, fraction and epoch-second reset, overage ignored", () => {
    const p = parseUsageHeaders(R.anthropic_subscription_warn.headers, T0)!;
    expect(p.auth).toBe("subscription");
    expect(p.status).toBe("allowed_warning");
    expect(p.windows.map((w) => w.id)).toEqual(["5h", "7d"]);
    expect(p.windows[0]).toEqual({ id: "5h", label: "5-hour", usedFraction: 0.82, resetsAt: 1796490840_000, limit: null, remaining: null, status: "allowed_warning" });
    expect(p.windows[1]!.label).toBe("7-day");
    expect(p.windows[1]!.usedFraction).toBe(0.41);
    expect(p.windows[1]!.resetsAt).toBe(T0 + (3 * 24 + 4) * 3600_000);
  });

  test("Anthropic subscription: a model-scoped weekly window is its own row", () => {
    const p = parseUsageHeaders({ "anthropic-ratelimit-unified-7d_oi-utilization": "0.3", "anthropic-ratelimit-unified-7d_oi-reset": "1796756400" }, T0)!;
    expect(p.windows).toHaveLength(1);
    expect(p.windows[0]!.label).toBe("7-day (model scoped)");
  });

  test("Anthropic subscription: overage, slow and grace headers are not usage windows", () => {
    const p = parseUsageHeaders({
      "anthropic-ratelimit-unified-5h-utilization": "0.1",
      "anthropic-ratelimit-unified-overage-status": "rejected",
      "anthropic-ratelimit-unified-slow-status": "slow",
      "anthropic-ratelimit-unified-grace-5h-utilization": "0.2",
    }, T0)!;
    expect(p.windows.map((w) => w.id)).toEqual(["5h"]);
  });

  test("Anthropic API key: requests and token buckets from limit and remaining, RFC 3339 resets", () => {
    const p = parseUsageHeaders(R.anthropic_api_key.headers, T0)!;
    expect(p.auth).toBe("api-key");
    expect(p.windows.map((w) => w.id)).toEqual(["requests", "tokens", "input-tokens", "output-tokens"]);
    const tokens = p.windows.find((w) => w.id === "tokens")!;
    expect(tokens.usedFraction).toBeCloseTo(0.18, 6);
    expect(tokens.limit).toBe(2_000_000);
    expect(tokens.remaining).toBe(1_640_000);
    expect(tokens.resetsAt).toBe(T0 + 3000);
    expect(p.windows[0]!.usedFraction).toBeCloseTo(0.0025, 6);
  });

  test("Codex subscription: used-percent over 100, window minutes name the window, reset-at in epoch seconds", () => {
    const p = parseUsageHeaders(R.codex_subscription.headers, T0)!;
    expect(p.auth).toBe("subscription");
    expect(p.windows.map((w) => [w.label, w.usedFraction, w.resetsAt])).toEqual([
      ["5-hour", 0.4, T0 + 5400_000],
      ["7-day", 0.12, T0 + 5 * 86_400_000],
    ]);
  });

  test("Codex at its limit: reset-after-seconds is relative to the response time", () => {
    const p = parseUsageHeaders(R.codex_at_limit.headers, T0)!;
    expect(p.windows[0]!.usedFraction).toBe(1);
    expect(p.windows[0]!.resetsAt).toBe(T0 + 1260_000);
    expect(usageLevel(p.windows[0]!.usedFraction)).toBe("limit");
  });

  test("OpenAI API key: x-ratelimit buckets, duration resets", () => {
    const p = parseUsageHeaders(R.openai_api_key_warn.headers, T0)!;
    expect(p.auth).toBe("api-key");
    const tokens = p.windows.find((w) => w.id === "tokens")!;
    expect(tokens.usedFraction).toBeCloseTo(0.85, 6);
    expect(tokens.resetsAt).toBe(T0 + 360_000);
    expect(p.windows.find((w) => w.id === "requests")!.resetsAt).toBe(T0 + 6);
  });

  test("a response without rate-limit headers reports nothing", () => {
    expect(parseUsageHeaders(R.no_rate_limit_headers.headers, T0)).toBeNull();
    expect(parseUsageHeaders(null, T0)).toBeNull();
    expect(parseUsageHeaders({ "x-ratelimit-limit-tokens": "not a number" }, T0)).toBeNull();
  });

  test("only rate-limit headers pass the filter; ids, organization and other headers are dropped", () => {
    const kept = Object.keys(pickUsageHeaders({ ...R.anthropic_subscription_warn.headers, ...R.codex_subscription.headers, ...R.openai_api_key_warn.headers, Authorization: "Bearer sk-secret" }));
    expect(kept.every((k) => k.startsWith("anthropic-ratelimit-") || k.startsWith("x-ratelimit-") || k.startsWith("x-codex-primary-") || k.startsWith("x-codex-secondary-"))).toBe(true);
    for (const gone of ["request-id", "anthropic-organization-id", "openai-organization", "x-request-id", "x-codex-turn-state", "authorization", "content-type"]) expect(kept).not.toContain(gone);
    expect(pickUsageHeaders({ "X-RateLimit-Limit-Tokens": "5" })).toEqual({ "x-ratelimit-limit-tokens": "5" });
    expect(pickUsageHeaders({ "x-ratelimit-limit-tokens": "9".repeat(500) })).toEqual({});
  });
});

describe("the 80% threshold", () => {
  test("ok below 80%, warn from 80%, limit at 100%", () => {
    expect(WARN_AT).toBe(0.8);
    expect(usageLevel(0)).toBe("ok");
    expect(usageLevel(0.799)).toBe("ok");
    expect(usageLevel(0.8)).toBe("warn");
    expect(usageLevel(0.999)).toBe("warn");
    expect(usageLevel(1)).toBe("limit");
  });
  test("the provider's own verdict counts; no figure and no verdict is unknown, never ok", () => {
    expect(usageLevel(0.5, "allowed_warning")).toBe("warn");
    expect(usageLevel(0.2, "rejected")).toBe("limit");
    expect(usageLevel(null, "allowed")).toBe("unknown");
    expect(usageLevel(null)).toBe("unknown");
  });
  // Review of #868: a window at 99.5% is not full, so it never reads "100%" while the level still says warn.
  test("only a full window reads 100%; from 99% one decimal shows, cut rather than rounded", () => {
    expect([0, 0.004, 0.5, 0.826, 0.9849].map(usedPercent)).toEqual([0, 0, 50, 83, 98]);
    expect([0.99, 0.995, 0.999, 0.99999].map(usedPercent)).toEqual([99, 99.5, 99.9, 99.9]);
    expect(usedPercent(1)).toBe(100);
  });
});

describe("parseDuration", () => {
  test("reads whole OpenAI durations only; anything else around the parts is not a duration", () => {
    expect(parseDuration("6m0s", 0)).toBe(360_000);
    expect(parseDuration(" 1h2m ", 0)).toBe(3_720_000);
    expect(parseDuration("100ms", 0)).toBe(100);
    for (const bad of ["abc5s", "5s later", "1..2s", "5", "s", "-5s", "5 s", "5x3s"]) expect(parseDuration(bad, 0)).toBeNull();
  });
});

describe("staleness and reset expiry", () => {
  const reading = (observedAt: number) => ({ ...parseUsageHeaders(R.anthropic_subscription_warn.headers, T0)!, provider: "anthropic", model: "claude-sonnet-4-5", observedAt });

  test("stale strictly after STALE_MS", () => {
    expect(isStale(T0, T0 + STALE_MS)).toBe(false);
    expect(isStale(T0, T0 + STALE_MS + 1)).toBe(true);
  });

  test("a stale reading keeps its figure and warning but says it is stale", () => {
    const v = providerView(reading(T0), T0 + STALE_MS + 60_000);
    expect(v.stale).toBe(true);
    expect(v.peak!.percent).toBe(82);
    expect(v.level).toBe("warn");
  });

  test("a window whose reset passed reports no percent; once every window reset the provider is not reported", () => {
    const afterFive = providerView(reading(T0), 1796490840_000 + 1);
    expect(afterFive.windows[0]!.expired).toBe(true);
    expect(afterFive.windows[0]!.percent).toBeNull();
    expect(afterFive.windows[0]!.remaining).toBeNull();
    expect(afterFive.peak!.label).toBe("7-day");
    // the overall allowed_warning verdict lapsed with its own reset (the 5-hour one), so 41% reads ok
    expect(afterFive.level).toBe("ok");
    const afterAll = providerView(reading(T0), 1796756400_000 + 1);
    expect(afterAll.peak).toBeNull();
    expect(afterAll.level).toBe("unknown");
  });
});

describe("UsageMeterStore", () => {
  const feed = (s: UsageMeterStore, r: { provider: string; model: string; headers: Record<string, string> }, now = T0) => s.record({ provider: r.provider, model: r.model, headers: r.headers }, now);

  test("refuses reports without a valid provider or without rate-limit headers", () => {
    const s = new UsageMeterStore();
    expect(s.record(null, T0)).toBe(false);
    expect(s.record({ provider: "../etc", headers: R.codex_subscription.headers }, T0)).toBe(false);
    expect(s.record({ provider: "", headers: R.codex_subscription.headers }, T0)).toBe(false);
    expect(s.record({ provider: 7, headers: R.codex_subscription.headers }, T0)).toBe(false);
    expect(feed(s, R.no_rate_limit_headers)).toBe(false);
    expect(s.view(T0).providers).toEqual([]);
    expect(barText(s.view(T0))).toBe("");
  });

  test("one row per provider and auth kind, newest wins, most used first, worst level overall", () => {
    const s = new UsageMeterStore();
    expect(feed(s, R.codex_subscription)).toBe(true);
    expect(feed(s, R.anthropic_subscription_warn)).toBe(true);
    expect(feed(s, R.anthropic_api_key)).toBe(true);
    const v = s.view(T0 + 1000);
    expect(v.providers.map((p) => p.key)).toEqual(["anthropic|subscription", "openai-codex|subscription", "anthropic|api-key"]);
    expect(v.level).toBe("warn");
    expect(barText(v)).toBe("Claude 82% \u00b7 Codex 40% +1");
    expect(feed(s, R.codex_at_limit, T0 + 2000)).toBe(true);
    const after = s.view(T0 + 3000);
    expect(after.providers).toHaveLength(3);
    expect(after.providers[0]!.key).toBe("openai-codex|subscription");
    expect(after.level).toBe("limit");
    expect(barText(after)).toBe("Codex 100% \u00b7 Claude 82% +1");
  });

  test("model and age ride along; the account is never invented", () => {
    const s = new UsageMeterStore();
    feed(s, R.codex_subscription);
    const p = s.view(T0 + 120_000).providers[0]!;
    expect(p.model).toBe("gpt-5.1-codex");
    expect(p.ageMs).toBe(120_000);
    expect(Object.keys(p)).not.toContain("account");
  });
});

describe("text", () => {
  test("reset and age wording", () => {
    expect(resetIn(null, T0)).toBe("not reported");
    expect(resetIn(T0 - 1, T0)).toBe("passed");
    expect(resetIn(T0 + 45_000, T0)).toBe("in 45s");
    expect(resetIn(T0 + 8040_000, T0)).toBe("in 2h 14m");
    expect(resetIn(T0 + 273_600_000, T0)).toBe("in 3d 4h");
    expect(seenAgo(30_000)).toBe("just now");
    expect(seenAgo(4 * 60_000)).toBe("4m ago");
    expect(seenAgo(3 * 3600_000)).toBe("3h ago");
  });
});
