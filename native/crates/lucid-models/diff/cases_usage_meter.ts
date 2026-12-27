// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/usage_meter.ts. Every time is given, so no clock is read.
import {
  barText, parseDuration, parseUsageHeaders, providerName, resetIn, seenAgo, UsageMeterStore, usageLevel, usedPercent,
} from "../../../../desktop/usage_meter.ts";

const T0 = 1_796_482_800_000;
const U = "anthropic-ratelimit-unified-";
const HEADERS: unknown[] = [
  null, 1, "x", [], {}, { "content-type": "a" }, { "x-ratelimit-limit-tokens": 5 }, { "x-ratelimit-limit-tokens": "abc" },
  { [`${U}status`]: " rejected " }, { [`${U}status`]: "  " }, { [`${U}reset`]: "1796490840" }, { [`${U}status`]: "allowed", [`${U}reset`]: "-1" },
  { [`${U}30d-utilization`]: "1.5", [`${U}7d_opus-utilization`]: "-1", [`${U}7d-utilization`]: "0.995", [`${U}5h-utilization`]: "0.8", [`${U}1h_x1-reset`]: "1796490840000", [`${U}7d_oi-status`]: "allowed_warning" },
  { [`${U}5h-utilization`]: " 0.5 ", [`${U}5H-utilization`]: "0.1", [`${U}7w-utilization`]: "0.1", [`${U}7d_-utilization`]: "0.1", [`${U}2d_a-reset`]: "0" },
  { [`${U}5h-utilization`]: "1e-1", "x-codex-primary-used-percent": "99" },
  { "x-codex-primary-used-percent": "40", "x-codex-primary-window-minutes": "90", "x-codex-secondary-used-percent": "150", "x-codex-secondary-window-minutes": "2880" },
  { "x-codex-primary-window-minutes": "300", "x-codex-secondary-reset-after-seconds": "0" },
  { "x-codex-primary-used-percent": "-5", "x-codex-primary-reset-after-seconds": "-1", "x-codex-primary-window-minutes": "-60", "x-codex-secondary-reset-at": "1.5" },
  { "x-codex-turn-state": "s", "x-ratelimit-limit-tokens": "5" },
  { "anthropic-ratelimit-tokens-limit": "0", "anthropic-ratelimit-tokens-remaining": "5", "anthropic-ratelimit-requests-reset": "2026-12-05T15:00:06.789+02:00", "anthropic-ratelimit-input-tokens-reset": "nonsense", "anthropic-ratelimit-output-tokens-limit": "10", "anthropic-ratelimit-output-tokens-remaining": "20" },
  { "anthropic-ratelimit-requests-reset": "1969-01-01T00:00:00Z" },
  { "x-ratelimit-limit-requests": "10", "x-ratelimit-remaining-requests": "1", "x-ratelimit-reset-requests": "1h2m3.5s", "x-ratelimit-limit-tokens": "Infinity", "x-ratelimit-reset-tokens": "5s" },
  { "x-ratelimit-reset-requests": "5s" },
  { "X-Ratelimit-Remaining-Tokens": "3", "x-ratelimit-limit-tokens": "9".repeat(200) },
  { "x-ratelimit-limit-tokens": "9".repeat(201), "x-ratelimit-remaining-tokens": "é".repeat(100) },
  Object.fromEntries([...Array(70)].map((_, i) => [`x-ratelimit-h${i}`, "1"]).concat([["x-ratelimit-limit-tokens", "1"]])),
];
const DURATIONS = ["6m0s", "1.5s", "100ms", "1h2m", "2d", "0s", "1m1ms", " 3s\u00a0", "", "5", "s", "-5s", "5 s", "1..2s", "5x3s", "١s", "1.s", "9".repeat(400) + "s"];
const FRACTIONS = [0, 0.004, 0.005, 0.5, 0.825, 0.826, 0.9849, 0.98999, 0.99, 0.995, 0.999, 0.99999, 1, 2];
const TIMES = [null, T0 - 1, T0, T0 + 1, T0 + 499, T0 + 500, T0 + 45_000, T0 + 59_999, T0 + 60_000, T0 + 3_599_000, T0 + 8040_000, T0 + 86_400_000, T0 + 273_600_000];
const AGES = [-1000, 0, 59_999, 60_000, 3_599_999, 3_600_000, 47 * 3_600_000, 48 * 3_600_000, 1e10];

type Report = { provider?: unknown; model?: unknown; headers?: unknown };
const codex = { "x-codex-primary-used-percent": "40", "x-codex-primary-reset-at": "1796488200" };
const rejected = { [`${U}status`]: "rejected", [`${U}reset`]: "1796490840", [`${U}5h-utilization`]: "0.1" };
const REPORTS: Report[] = [
  { provider: " OpenAI-Codex ", model: "  m  ", headers: codex },
  { provider: "anthropic", model: 7, headers: rejected },
  { provider: "constructor2", model: "é".repeat(200), headers: { [`${U}status`]: "allowed_warning" } },
  { provider: "bad id", headers: codex },
  { provider: "x_y.z-1", model: "", headers: {} },
  { provider: "openai", headers: { "x-ratelimit-limit-tokens": "10", "x-ratelimit-remaining-tokens": "4" } },
  { provider: "openai-codex", headers: { "x-codex-primary-used-percent": "100" } },
  { provider: "ANTHROPIC", headers: { "anthropic-ratelimit-tokens-reset": "2026-12-05T15:00:06Z" } },
  { provider: "groq", headers: { "x-ratelimit-limit-tokens": "10", "x-ratelimit-remaining-tokens": "4" } },
];
const VIEW_AT = [T0, T0 + 900_001, 1_796_488_200_000, 1_796_490_840_000, 1_796_800_000_000];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const at = <T>(xs: T[], out: (x: T) => unknown) => xs.map((x) => ({ in: x, out: out(x) }));
  const store = new UsageMeterStore();
  const recorded = REPORTS.map((report, i) => ({ in: { report, now: T0 + i }, out: store.record(report, T0 + i) }));
  return {
    parse_usage_headers: at(HEADERS, (h) => parseUsageHeaders(h, T0)),
    parse_duration: at(DURATIONS, (d) => parseDuration(d, T0)),
    used_percent: at(FRACTIONS, usedPercent),
    usage_level: [null, ...FRACTIONS, 0.799, 0.8].flatMap((f) => [null, "", "allowed", "ALLOWED_WARNING", "rejected", "Rejected"].map((s) => ({ in: { f, s }, out: usageLevel(f, s) }))),
    reset_in: at(TIMES, (t) => resetIn(t, T0)),
    seen_ago: at(AGES, seenAgo),
    provider_name: at(["anthropic", "OpenAI", "google-gemini-cli", "Unknown-X", ""], providerName),
    record: recorded,
    view: at(VIEW_AT, (now) => ({ view: store.view(now), bar: barText(store.view(now)) })),
  };
}
