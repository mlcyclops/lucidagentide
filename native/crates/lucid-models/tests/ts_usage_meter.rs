// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/usage_meter.test.ts` over a copy of its recorded headers
//! (`desktop/scripts/fixtures/usage_headers.json`).

use lucid_models::usage_meter::*;
use serde_json::{Value, json};

/// `recordedAt` of the fixture.
const T0: f64 = 1_796_482_800_000.0;

fn responses() -> Value {
    let all: Value =
        serde_json::from_str(include_str!("fixtures/usage_headers.json")).expect("json");
    assert_eq!(all["recordedAt"].as_f64(), Some(T0), "fixture moved");
    all["responses"].clone()
}

fn parsed(name: &str) -> ParsedUsage {
    parse_usage_headers(&responses()[name]["headers"], T0).expect(name)
}

fn window<'a>(p: &'a ParsedUsage, id: &str) -> &'a UsageWindow {
    p.windows.iter().find(|w| w.id == id).expect(id)
}

fn ids(p: &ParsedUsage) -> Vec<&str> {
    p.windows.iter().map(|w| w.id.as_str()).collect()
}

fn close(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 5e-7)
}

#[test]
fn ts_usage_meter_anthropic_subscription_unified_windows_overage_ignored() {
    let p = parsed("anthropic_subscription_warn");
    assert_eq!(p.auth, UsageAuth::Subscription);
    assert_eq!(p.status.as_deref(), Some("allowed_warning"));
    assert_eq!(ids(&p), ["5h", "7d"]);
    assert_eq!(
        p.windows[0],
        UsageWindow {
            id: "5h".into(),
            label: "5-hour".into(),
            used_fraction: Some(0.82),
            resets_at: Some(1_796_490_840_000.0),
            limit: None,
            remaining: None,
            status: Some("allowed_warning".into()),
        }
    );
    assert_eq!(p.windows[1].label, "7-day");
    assert_eq!(p.windows[1].used_fraction, Some(0.41));
    assert_eq!(
        p.windows[1].resets_at,
        Some(T0 + (3.0 * 24.0 + 4.0) * 3_600_000.0)
    );
}

#[test]
fn ts_usage_meter_anthropic_subscription_a_model_scoped_weekly_window_is_its_own_row() {
    let p = parse_usage_headers(
        &json!({ "anthropic-ratelimit-unified-7d_oi-utilization": "0.3", "anthropic-ratelimit-unified-7d_oi-reset": "1796756400" }),
        T0,
    )
    .expect("parsed");
    assert_eq!(p.windows.len(), 1);
    assert_eq!(p.windows[0].label, "7-day (model scoped)");
}

#[test]
fn ts_usage_meter_anthropic_subscription_overage_slow_and_grace_are_not_windows() {
    let p = parse_usage_headers(
        &json!({
            "anthropic-ratelimit-unified-5h-utilization": "0.1",
            "anthropic-ratelimit-unified-overage-status": "rejected",
            "anthropic-ratelimit-unified-slow-status": "slow",
            "anthropic-ratelimit-unified-grace-5h-utilization": "0.2",
        }),
        T0,
    )
    .expect("parsed");
    assert_eq!(ids(&p), ["5h"]);
}

#[test]
fn ts_usage_meter_anthropic_api_key_buckets_and_rfc3339_resets() {
    let p = parsed("anthropic_api_key");
    assert_eq!(p.auth, UsageAuth::ApiKey);
    assert_eq!(
        ids(&p),
        ["requests", "tokens", "input-tokens", "output-tokens"]
    );
    let tokens = window(&p, "tokens");
    assert!(close(tokens.used_fraction, 0.18));
    assert_eq!(tokens.limit, Some(2_000_000.0));
    assert_eq!(tokens.remaining, Some(1_640_000.0));
    assert_eq!(tokens.resets_at, Some(T0 + 3000.0));
    assert!(close(p.windows[0].used_fraction, 0.0025));
}

#[test]
fn ts_usage_meter_codex_subscription_percent_window_minutes_and_reset_at() {
    let p = parsed("codex_subscription");
    assert_eq!(p.auth, UsageAuth::Subscription);
    let rows: Vec<_> = p
        .windows
        .iter()
        .map(|w| (w.label.as_str(), w.used_fraction, w.resets_at))
        .collect();
    assert_eq!(
        rows,
        [
            ("5-hour", Some(0.4), Some(T0 + 5_400_000.0)),
            ("7-day", Some(0.12), Some(T0 + 5.0 * 86_400_000.0)),
        ]
    );
}

#[test]
fn ts_usage_meter_codex_at_its_limit_reset_after_seconds_is_relative() {
    let p = parsed("codex_at_limit");
    assert_eq!(p.windows[0].used_fraction, Some(1.0));
    assert_eq!(p.windows[0].resets_at, Some(T0 + 1_260_000.0));
    assert_eq!(
        usage_level(p.windows[0].used_fraction, None),
        UsageLevel::Limit
    );
}

#[test]
fn ts_usage_meter_openai_api_key_buckets_and_duration_resets() {
    let p = parsed("openai_api_key_warn");
    assert_eq!(p.auth, UsageAuth::ApiKey);
    let tokens = window(&p, "tokens");
    assert!(close(tokens.used_fraction, 0.85));
    assert_eq!(tokens.resets_at, Some(T0 + 360_000.0));
    assert_eq!(window(&p, "requests").resets_at, Some(T0 + 6.0));
}

#[test]
fn ts_usage_meter_a_response_without_rate_limit_headers_reports_nothing() {
    assert_eq!(
        parse_usage_headers(&responses()["no_rate_limit_headers"]["headers"], T0),
        None
    );
    assert_eq!(parse_usage_headers(&Value::Null, T0), None);
    assert_eq!(
        parse_usage_headers(&json!({ "x-ratelimit-limit-tokens": "not a number" }), T0),
        None
    );
}

#[test]
fn ts_usage_meter_only_rate_limit_headers_pass_the_filter() {
    let r = responses();
    let mut all = serde_json::Map::new();
    for name in [
        "anthropic_subscription_warn",
        "codex_subscription",
        "openai_api_key_warn",
    ] {
        all.extend(r[name]["headers"].as_object().expect("headers").clone());
    }
    all.insert("Authorization".into(), json!("Bearer sk-secret"));
    let kept = pick_usage_headers(&Value::Object(all));
    assert!(
        kept.keys()
            .all(|k| USAGE_HEADER_PREFIXES.iter().any(|p| k.starts_with(p)))
    );
    for gone in [
        "request-id",
        "anthropic-organization-id",
        "openai-organization",
        "x-request-id",
        "x-codex-turn-state",
        "authorization",
        "content-type",
    ] {
        assert!(!kept.contains_key(gone), "{gone}");
    }
    assert_eq!(
        pick_usage_headers(&json!({ "X-RateLimit-Limit-Tokens": "5" })),
        UsageHeaders::from([("x-ratelimit-limit-tokens".to_owned(), "5".to_owned())])
    );
    assert_eq!(
        pick_usage_headers(&json!({ "x-ratelimit-limit-tokens": "9".repeat(500) })),
        UsageHeaders::new()
    );
}

#[test]
fn ts_usage_meter_ok_below_80_warn_from_80_limit_at_100() {
    assert!((WARN_AT - 0.8).abs() < f64::EPSILON);
    for (f, level) in [
        (0.0, UsageLevel::Ok),
        (0.799, UsageLevel::Ok),
        (0.8, UsageLevel::Warn),
        (0.999, UsageLevel::Warn),
        (1.0, UsageLevel::Limit),
    ] {
        assert_eq!(usage_level(Some(f), None), level, "{f}");
    }
}

#[test]
fn ts_usage_meter_the_providers_verdict_counts_and_nothing_is_unknown() {
    assert_eq!(
        usage_level(Some(0.5), Some("allowed_warning")),
        UsageLevel::Warn
    );
    assert_eq!(usage_level(Some(0.2), Some("rejected")), UsageLevel::Limit);
    assert_eq!(usage_level(None, Some("allowed")), UsageLevel::Unknown);
    assert_eq!(usage_level(None, None), UsageLevel::Unknown);
}

#[test]
fn ts_usage_meter_only_a_full_window_reads_100() {
    let shown = |xs: &[f64]| xs.iter().map(|&x| used_percent(x)).collect::<Vec<_>>();
    assert_eq!(
        shown(&[0.0, 0.004, 0.5, 0.826, 0.9849]),
        [0.0, 0.0, 50.0, 83.0, 98.0]
    );
    assert_eq!(
        shown(&[0.99, 0.995, 0.999, 0.999_99]),
        [99.0, 99.5, 99.9, 99.9]
    );
    assert_eq!(shown(&[1.0]), [100.0]);
}

#[test]
fn ts_usage_meter_parse_duration_reads_whole_openai_durations_only() {
    assert_eq!(parse_duration("6m0s", 0.0), Some(360_000.0));
    assert_eq!(parse_duration(" 1h2m ", 0.0), Some(3_720_000.0));
    assert_eq!(parse_duration("100ms", 0.0), Some(100.0));
    for bad in ["abc5s", "5s later", "1..2s", "5", "s", "-5s", "5 s", "5x3s"] {
        assert_eq!(parse_duration(bad, 0.0), None, "{bad}");
    }
}

fn reading(observed_at: f64) -> UsageReading {
    UsageReading {
        usage: parsed("anthropic_subscription_warn"),
        provider: "anthropic".into(),
        model: Some("claude-sonnet-4-5".into()),
        observed_at,
    }
}

#[test]
fn ts_usage_meter_stale_strictly_after_stale_ms() {
    assert!(!is_stale(T0, T0 + STALE_MS));
    assert!(is_stale(T0, T0 + STALE_MS + 1.0));
}

fn peak_percent(v: &UsageProviderView) -> Option<f64> {
    v.peak.as_ref().and_then(|w| w.percent)
}

#[test]
fn ts_usage_meter_a_stale_reading_keeps_its_figure_and_says_it_is_stale() {
    let v = provider_view(&reading(T0), T0 + STALE_MS + 60_000.0);
    assert!(v.stale);
    assert_eq!(peak_percent(&v), Some(82.0));
    assert_eq!(v.level, UsageLevel::Warn);
}

#[test]
fn ts_usage_meter_a_window_past_its_reset_reports_no_percent() {
    let after_five = provider_view(&reading(T0), 1_796_490_840_001.0);
    assert!(after_five.windows[0].expired);
    assert_eq!(after_five.windows[0].percent, None);
    assert_eq!(after_five.windows[0].remaining, None);
    assert_eq!(
        after_five.peak.as_ref().map(|w| w.label.as_str()),
        Some("7-day")
    );
    // The overall allowed_warning lapsed with its own reset, so 41% reads ok.
    assert_eq!(after_five.level, UsageLevel::Ok);
    let after_all = provider_view(&reading(T0), 1_796_756_400_001.0);
    assert_eq!(after_all.peak, None);
    assert_eq!(after_all.level, UsageLevel::Unknown);
}

fn feed(s: &mut UsageMeterStore, name: &str, now: f64) -> bool {
    let r = &responses()[name];
    s.record(
        &json!({ "provider": r["provider"], "model": r["model"], "headers": r["headers"] }),
        now,
    )
}

fn keys(v: &UsageMeterView) -> Vec<&str> {
    v.providers.iter().map(|p| p.key.as_str()).collect()
}

#[test]
fn ts_usage_meter_store_refuses_reports_without_a_provider_or_headers() {
    let mut s = UsageMeterStore::default();
    let headers = responses()["codex_subscription"]["headers"].clone();
    assert!(!s.record(&Value::Null, T0));
    for provider in [
        json!("../etc"),
        json!(""),
        json!(7),
        json!("é"),
        json!("a".repeat(65)),
        json!(".a"),
    ] {
        assert!(
            !s.record(&json!({ "provider": provider, "headers": headers }), T0),
            "{provider}"
        );
    }
    assert!(!feed(&mut s, "no_rate_limit_headers", T0));
    assert_eq!(s.view(T0).providers, []);
    assert_eq!(bar_text(&s.view(T0)), "");
}

#[test]
fn ts_usage_meter_store_one_row_per_provider_and_auth_newest_wins_most_used_first() {
    let mut s = UsageMeterStore::default();
    assert!(feed(&mut s, "codex_subscription", T0));
    assert!(feed(&mut s, "anthropic_subscription_warn", T0));
    assert!(feed(&mut s, "anthropic_api_key", T0));
    let v = s.view(T0 + 1000.0);
    assert_eq!(
        keys(&v),
        [
            "anthropic|subscription",
            "openai-codex|subscription",
            "anthropic|api-key"
        ]
    );
    assert_eq!(v.level, UsageLevel::Warn);
    assert_eq!(bar_text(&v), "Claude 82% \u{b7} Codex 40% +1");
    assert!(feed(&mut s, "codex_at_limit", T0 + 2000.0));
    let after = s.view(T0 + 3000.0);
    assert_eq!(after.providers.len(), 3);
    assert_eq!(keys(&after)[0], "openai-codex|subscription");
    assert_eq!(after.level, UsageLevel::Limit);
    assert_eq!(bar_text(&after), "Codex 100% \u{b7} Claude 82% +1");
}

#[test]
fn ts_usage_meter_store_model_and_age_ride_along() {
    let mut s = UsageMeterStore::default();
    feed(&mut s, "codex_subscription", T0);
    let p = &s.view(T0 + 120_000.0).providers[0];
    assert_eq!(p.model.as_deref(), Some("gpt-5.1-codex"));
    assert!((p.age_ms - 120_000.0).abs() < f64::EPSILON);
}

#[test]
fn ts_usage_meter_reset_and_age_wording() {
    assert_eq!(reset_in(None, T0), "not reported");
    assert_eq!(reset_in(Some(T0 - 1.0), T0), "passed");
    assert_eq!(reset_in(Some(T0 + 45_000.0), T0), "in 45s");
    assert_eq!(reset_in(Some(T0 + 8_040_000.0), T0), "in 2h 14m");
    assert_eq!(reset_in(Some(T0 + 273_600_000.0), T0), "in 3d 4h");
    assert_eq!(seen_ago(30_000.0), "just now");
    assert_eq!(seen_ago(4.0 * 60_000.0), "4m ago");
    assert_eq!(seen_ago(3.0 * 3_600_000.0), "3h ago");
}

#[test]
fn usage_meter_the_store_keeps_the_newest_readings_and_clips_the_model_by_utf16() {
    let mut s = UsageMeterStore::default();
    let headers = json!({ "x-ratelimit-limit-tokens": "10", "x-ratelimit-remaining-tokens": "5" });
    for n in 0..30_u32 {
        let report = json!({ "provider": format!("p{n}"), "model": "\u{1f600}".repeat(100), "headers": headers });
        assert!(s.record(&report, T0 + f64::from(n)));
    }
    let v = s.view(T0 + 100.0);
    assert_eq!(v.providers.len(), MAX_READINGS);
    assert_eq!(v.providers[0].provider, "p29");
    assert_eq!(v.providers[MAX_READINGS - 1].provider, "p6");
    assert_eq!(
        v.providers[0].model.as_ref().map(|m| m.chars().count()),
        Some(60)
    );
}
