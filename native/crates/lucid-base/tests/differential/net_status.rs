// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_base::net_status as n;
use serde_json::{Value, json};

fn parsed<'a>(fx: &'a Value, key: &str) -> impl Iterator<Item = Value> + 'a {
    fx[key]
        .as_array()
        .expect("fixture rows")
        .iter()
        .map(|r| serde_json::from_str(r.as_str().expect("row")).expect("fixture row is JSON"))
}

fn text(v: &Value) -> &str {
    v.as_str().expect("fixture string")
}

fn view_of(samples: &Value, target: &str) -> n::NetView {
    let samples: Vec<n::NetSample> = samples
        .as_array()
        .expect("samples")
        .iter()
        .map(|s| n::NetSample {
            at: s["at"].as_f64().expect("at"),
            ok: s["ok"].as_bool().expect("ok"),
            ms: s["ms"].as_f64(),
        })
        .collect();
    n::summarize_net(&samples, target)
}

fn cause_of(s: &str) -> n::FailureCause {
    [
        n::FailureCause::Network,
        n::FailureCause::Starting,
        n::FailureCause::Model,
    ]
    .into_iter()
    .find(|c| c.as_str() == s)
    .expect("cause")
}

#[test]
fn diff_net_status_summaries_and_verdicts() {
    let fx = super::common::fixture();
    let fx = &fx["net_status"];
    assert_eq!(
        fx["constants"],
        json!([
            n::NET_WINDOW,
            800,
            n::RECENT,
            n::UNSTABLE_LOSS,
            n::STABLE_RUN,
            n::MAX_AUTO_RESEND,
            15000
        ])
    );
    assert_eq!((n::SLOW_MS, n::STARTUP_GRACE_MS), (800.0, 15_000.0));
    let mut views = Vec::new();
    for row in parsed(fx, "summaries") {
        let view = view_of(&row[0], text(&row[1]));
        assert_eq!(view.to_json(), row[2], "{}", row[0]);
        views.push(view);
    }
    assert!(!views.is_empty(), "no summaries");
    for row in parsed(fx, "judged") {
        let view = row["at"]
            .as_u64()
            .map(|i| &views[usize::try_from(i).expect("index")]);
        let online = n::OsNet::from(row["browserOnline"].as_bool().expect("online"));
        let label = n::net_label(view, online);
        let verdict = n::standby_verdict(&n::StandbyInput {
            cause: cause_of(text(&row["cause"])),
            view,
            os: online,
            models_ready: row["modelsReady"].as_bool().expect("modelsReady"),
            waited_ms: row["waitedMs"].as_f64().expect("waitedMs"),
            attempts: u32::try_from(row["attempts"].as_u64().expect("attempts")).expect("fits"),
        });
        let toast = &row["toast"];
        let got = json!({
            "state": n::effective_state(view, online).as_str(),
            "label": {"tone": label.tone.as_str(), "text": label.text, "title": label.title, "detail": label.detail},
            "failure": n::classify_turn_failure(Some(text(&row["reason"])), view, online).as_str(),
            "verdict": {"resend": verdict.resend, "giveUp": verdict.give_up, "line": verdict.line},
            "hold": n::should_hold_toast(toast[0].as_str(), text(&toast[1]), text(&toast[2]), view, online),
        });
        for (key, got) in got.as_object().expect("object") {
            assert_eq!(got, &row[key], "{key} for {row}");
        }
    }
}

#[test]
fn diff_net_status_tables() {
    let fx = super::common::fixture();
    let fx = &fx["net_status"];
    let rows = |key: &str| fx[key].as_array().expect("fixture rows").iter();
    let healthy = view_of(&json!([{"at": 0, "ok": true, "ms": 9}]), "h");
    let slow = view_of(
        &json!([{"at": 0, "ok": true, "ms": 900}, {"at": 1, "ok": true, "ms": 900}, {"at": 2, "ok": true, "ms": 900}]),
        "h",
    );
    for row in rows("reasons") {
        let reason = text(&row[0]);
        let judge =
            |view| n::classify_turn_failure(Some(reason), Some(view), n::OsNet::Up).as_str();
        assert_eq!(json!([reason, judge(&healthy), judge(&slow)]), *row);
    }
    for row in rows("latency") {
        assert_eq!(
            Value::from(n::fmt_latency(row[0].as_f64())),
            row[1],
            "{}",
            row[0]
        );
    }
    for (i, want) in (0u8..).zip(rows("readiness")) {
        let r = n::Readiness {
            engine: i & 1 != 0,
            network: i & 2 != 0,
            models: i & 4 != 0,
            settings: i & 8 != 0,
        };
        assert_eq!(json!(n::readiness_pending(r)), *want, "{r:?}");
    }
    for row in parsed(fx, "targets") {
        let model = text(&row[0]);
        let opts = n::ProbeOpts {
            override_url: row[1]["override"].as_str(),
            asksage_base: row[1]["asksageBase"].as_str(),
        };
        assert_eq!(
            Value::from(n::probe_target_for(model, opts)),
            row[2],
            "{model:?} {}",
            row[1]
        );
    }
    for row in rows("hosts") {
        let url = text(&row[0]);
        assert_eq!(Value::from(n::host_of(url)), row[1], "{url:?}");
    }
}
