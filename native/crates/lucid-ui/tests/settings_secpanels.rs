// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The security, status-bar and inspector panels under `areas/settings/security/`: golden values
//! from the TypeScript spec (`native/fixtures/lucid-ui/settings/secpanels/gen.ts`), real input on
//! the widgets, and evidence snapshots.
//!
//! Fixture replies follow the route handlers: `security.json` is `GET /api/security`
//! (`desktop/dev.ts:3213`, `sandbox` = `SandboxStatusView`), `net-status.json` is
//! `GET /api/net-status` (`desktop/dev.ts:7958`), `sandbox-mode.json` is
//! `POST /api/security/sandbox/mode` (`desktop/dev.ts:3303`), `grant-revoke.json` is
//! `POST /api/security/sandbox-grant/revoke` (`desktop/dev.ts:3359`).

#[path = "settings_support.rs"]
mod support;

mod double_press;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::settings::security::Tone;
use lucid_ui::areas::settings::security::budget_gate::{
    AuthGroups, ProviderAuth, budget_window_state, provider_budget_rows, provider_for_model,
    provider_has_api_key, provider_keywords,
};
use lucid_ui::areas::settings::security::config_warm::{WarmLoad, WarmSeen, warm_step};
use lucid_ui::areas::settings::security::gov_onboarding::{
    GovOnboardingInput, GovSetupDialog, GovSetupOutcome, decide_gov_onboarding, gov_setup_toast,
    plan_gov_setup,
};
use lucid_ui::areas::settings::security::gpu_probe::{
    WebglContext, classify_gpu, classify_renderer, parse_electron_gpu, short_gpu_name,
    software_by_feature_status,
};
use lucid_ui::areas::settings::security::net_monitor::{
    Landed, NetMonitor, Probe, StandbyCard, StandbyEvent,
};
use lucid_ui::areas::settings::security::net_status::{
    FailureCause, NetSample, NetView, OsNet, Readiness, StandbyInput, classify_turn_failure,
    fmt_latency, host_of, net_label, probe_target_for, readiness_pending, should_hold_toast,
    standby_verdict, summarize_net,
};
use lucid_ui::areas::settings::security::perf_tier::{
    CapNode, FrameGovernor, PERF_TIERS, PerfMode, PerfSignals, PerfTier, Power, Visibility as Vis,
    Visibility, base_tier, cap_graph, cap_tier, graph_opts, may_step_down, normalize_perf_mode,
    poll_delay, resolve_tier, step_down_tier, supported_tier, window_verdict,
};
use lucid_ui::areas::settings::security::personal_stats::{
    CuiVault, ScopeCounts, StatKg, personal_stat_tiles,
};
use lucid_ui::areas::settings::security::sandbox_panel::{SandboxPanel, sandbox_section};
use lucid_ui::areas::settings::security::sec_review::{fresh_findings, split_reviewed};
use lucid_ui::areas::settings::security::system_guard::{
    SystemSnap, fmt_mem_mb, machine_line, system_status,
};
use lucid_ui::areas::settings::security::token_meter::{
    MeterRow, MeterState, ModelSpend, ToolOutcome, fmt_ms, fmt_tokens, fmt_usd, meter_badge,
    meter_rows, model_rows, tool_rows,
};
use lucid_ui::areas::{AreaCtx, Method, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use serde_json::{Value, json};
use support::{FakeEngine, NARROW, WIDE, fixture};

fn golden() -> Value {
    serde_json::from_str(&fixture("secpanels/golden.json")).expect("golden.json parses")
}

/// JSON equality with numbers compared as f64 (JS writes 84, Rust 84.0).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() < 1e-9
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        // A key JS left out reads as null.
        (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).all(|k| {
            same(
                x.get(k).unwrap_or(&Value::Null),
                y.get(k).unwrap_or(&Value::Null),
            )
        }),
        _ => a == b,
    }
}

#[track_caller]
fn eq(got: &Value, want: &Value, what: &str) {
    assert!(same(got, want), "{what}\n got: {got}\nwant: {want}");
}

fn os(v: &Value) -> OsNet {
    if v == &Value::Bool(true) {
        OsNet::Online
    } else {
        OsNet::Offline
    }
}

fn f(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// JavaScript's `Number(v)`: null is 0, text parses or is NaN, absent is NaN.
fn js_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(t) => t.trim().parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

// ── sandbox ──

#[test]
fn sandbox_section_matches_the_typescript_text() {
    let g = golden();
    for c in g["sandbox"].as_array().expect("cases") {
        let name = s(&c["name"]);
        let sec = sandbox_section(Some(&c["input"]).filter(|v| !v.is_null()));
        let text: String = sec
            .as_ref()
            .map(lucid_ui::areas::settings::security::sandbox_panel::SandboxSection::text)
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        assert_eq!(text, s(&c["text"]), "{name} text");
        assert_eq!(
            sec.as_ref().is_some_and(|x| x.open),
            c["open"].as_bool().unwrap_or(false),
            "{name} open"
        );
    }
}

#[test]
fn findings_and_reviewed_split_match_the_spec() {
    let g = golden();
    for c in g["fresh"].as_array().expect("cases") {
        let seen = if c["seen"] == "nan" {
            Some(f64::NAN)
        } else {
            f(&c["seen"])
        };
        assert_eq!(
            fresh_findings(f(&c["total"]).unwrap_or(0.0), seen),
            f(&c["out"]).unwrap_or(-1.0),
            "{c}"
        );
    }
    let sp = &g["split"];
    let (active, reviewed) = split_reviewed(
        sp["rows"].as_array().expect("rows"),
        sp["acks"].as_object(),
        "artifact_id",
    );
    eq(&json!(active), &sp["active"], "active");
    eq(&json!(reviewed), &sp["reviewed"], "reviewed");
}

// ── net_status ──

fn samples(v: &Value) -> Vec<NetSample> {
    v.as_array()
        .expect("samples")
        .iter()
        .map(|x| NetSample {
            at: f(&x["at"]).unwrap_or(0.0),
            ok: x["ok"] == true,
            ms: f(&x["ms"]),
        })
        .collect()
}

fn view_json(v: &NetView) -> Value {
    json!({ "state": v.state.as_str(), "target": v.target, "loss": v.loss, "stable": v.stable, "lastOkAt": v.last_ok_at,
        "lastMs": v.last_ms, "medianMs": v.median_ms, "jitterMs": v.jitter_ms, "samples": v.samples, "checkedAt": v.checked_at, "history": v.history })
}

#[test]
fn net_summaries_labels_and_latency_match_the_spec() {
    let g = golden();
    let mut views = Vec::new();
    for c in g["summaries"].as_array().expect("cases") {
        let v = summarize_net(&samples(&c["samples"]), "api.anthropic.com");
        eq(&view_json(&v), &c["view"], s(&c["name"]));
        assert_eq!(
            NetView::from_json(&c["view"]).as_ref(),
            Some(&v),
            "from_json {}",
            c["name"]
        );
        views.push(v);
    }
    for c in g["latencies"].as_array().expect("cases") {
        let ms = if c["ms"] == "inf" {
            Some(f64::INFINITY)
        } else {
            f(&c["ms"])
        };
        assert_eq!(fmt_latency(ms), s(&c["out"]), "{c}");
    }
    let pick = |v: &Value| v.as_u64().and_then(|i| views.get(usize::try_from(i).ok()?));
    for c in g["labels"].as_array().expect("cases") {
        let l = net_label(pick(&c["view"]), os(&c["online"]));
        eq(
            &json!({ "tone": l.tone.as_str(), "text": l.text, "title": l.title, "detail": l.detail }),
            &c["out"],
            &c.to_string(),
        );
    }
    for c in g["failures"].as_array().expect("cases") {
        assert_eq!(
            classify_turn_failure(s(&c["reason"]), pick(&c["view"]), os(&c["online"])).as_str(),
            s(&c["out"]),
            "{c}"
        );
    }
    for c in g["readiness"].as_array().expect("cases") {
        let r = &c["r"];
        let got = readiness_pending(Readiness {
            engine: r["engine"] == true,
            network: r["network"] == true,
            models: r["models"] == true,
            settings: r["settings"] == true,
        });
        assert_eq!(got, c["out"].as_str(), "{c}");
    }
    for c in g["standby"].as_array().expect("cases") {
        let cause = if c["cause"] == "starting" {
            FailureCause::Starting
        } else {
            FailureCause::Network
        };
        let v = standby_verdict(&StandbyInput {
            cause,
            view: pick(&c["view"]),
            os: os(&c["online"]),
            models_ready: c["modelsReady"] == true,
            waited_ms: f(&c["waitedMs"]).unwrap_or(0.0),
            attempts: u32::try_from(c["attempts"].as_u64().unwrap_or(0)).unwrap_or(0),
        });
        eq(
            &json!({ "resend": v.resend, "giveUp": v.give_up, "line": v.line }),
            &c["out"],
            &c.to_string(),
        );
    }
    for c in g["toasts"].as_array().expect("cases") {
        let t = &c["toast"];
        assert_eq!(
            should_hold_toast(
                s(&t["tone"]),
                s(&t["title"]),
                s(&t["desc"]),
                pick(&c["view"]),
                os(&c["online"])
            ),
            c["out"] == true,
            "{c}"
        );
    }
    for c in g["probes"].as_array().expect("cases") {
        assert_eq!(
            probe_target_for(
                s(&c["model"]),
                c["opts"]["override"].as_str(),
                c["opts"]["asksageBase"].as_str()
            ),
            s(&c["out"]),
            "{c}"
        );
    }
    for c in g["hosts"].as_array().expect("cases") {
        assert_eq!(host_of(s(&c["url"])), s(&c["out"]), "{c}");
    }
}

// ── gpu_probe ──

#[test]
fn gpu_classification_matches_the_spec() {
    let g = golden();
    for c in g["gpuNames"].as_array().expect("cases") {
        let r = c["r"].as_str();
        assert_eq!(
            classify_renderer(r)
                .map(lucid_ui::areas::settings::security::gpu_probe::GpuClass::as_str),
            c["cls"].as_str(),
            "class of {r:?}"
        );
        assert_eq!(
            short_gpu_name(r).as_deref(),
            c["short"].as_str(),
            "name of {r:?}"
        );
    }
    for c in g["statuses"].as_array().expect("cases") {
        let st: Option<Vec<(String, String)>> = c["s"].as_object().map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), s(v).to_owned()))
                .collect()
        });
        assert_eq!(
            software_by_feature_status(st.as_deref()),
            c["out"] == true,
            "{c}"
        );
    }
    for c in g["parsed"].as_array().expect("cases") {
        let got = parse_electron_gpu(&c["raw"]).map(|e| json!({
            "featureStatus": e.feature_status.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
            "devices": e.devices.iter().map(|d| json!({ "vendorId": d.vendor_id, "deviceId": d.device_id, "active": d.active })).collect::<Vec<_>>(),
            "glRenderer": e.gl_renderer, "glVendor": e.gl_vendor }));
        eq(&got.unwrap_or(Value::Null), &c["out"], &c.to_string());
    }
    for c in g["gpuCases"].as_array().expect("cases") {
        let i = &c["input"];
        let el = parse_electron_gpu(&i["electron"]);
        let wg = if i["webglMissing"] == true {
            WebglContext::Missing
        } else {
            WebglContext::Present
        };
        let p = classify_gpu(i["renderer"].as_str(), wg, el.as_ref());
        eq(
            &json!({ "cls": p.cls.map(lucid_ui::areas::settings::security::gpu_probe::GpuClass::as_str), "name": p.name, "renderer": p.renderer, "source": p.source.as_str() }),
            &c["out"],
            &c.to_string(),
        );
    }
}

// ── perf_tier ──

fn tier(v: &Value) -> PerfTier {
    PERF_TIERS
        .into_iter()
        .find(|t| t.as_str() == s(v))
        .expect("tier")
}

#[test]
fn perf_tier_matches_the_spec() {
    let g = golden();
    let p = &g["perf"];
    let sigs: Vec<PerfSignals> = p["signals"]
        .as_array()
        .expect("sigs")
        .iter()
        .map(|x| PerfSignals {
            power: if x["onBattery"] == true {
                Power::Battery(f(&x["batteryLevel"]))
            } else {
                Power::Ac
            },
            cores: f(&x["cores"]),
            reduced_motion: x["reducedMotion"] == true,
            gpu: classify_renderer(match s(&x["gpu"]) {
                "software" => Some("llvmpipe"),
                "discrete" => Some("RTX 4070"),
                "integrated" => Some("Intel"),
                _ => None,
            }),
        })
        .collect();
    for c in p["tiers"].as_array().expect("tiers") {
        let mode = normalize_perf_mode(c["mode"].as_str());
        let i = usize::try_from(c["sig"].as_u64().unwrap_or(0)).unwrap_or(0);
        assert_eq!(resolve_tier(mode, &sigs[i]).as_str(), s(&c["out"]), "{c}");
    }
    for c in p["normalize"].as_array().expect("n") {
        let got = match normalize_perf_mode(c["raw"].as_str()) {
            PerfMode::Fixed(t) => t.as_str(),
            _ => "auto",
        };
        assert_eq!(got, s(&c["out"]), "{c}");
    }
    for c in p["base"].as_array().expect("base") {
        let t = tier(&c["t"]);
        assert_eq!(base_tier(t).as_str(), s(&c["base"]));
        assert_eq!(step_down_tier(t).as_str(), s(&c["down"]));
        let o = graph_opts(t);
        eq(
            &json!({ "forceCalm": o.force_calm, "settleFrames": o.settle_frames, "nodeCap": o.node_cap }),
            &c["opts"],
            "opts",
        );
        let caps: Vec<&str> = std::iter::once(None)
            .chain(PERF_TIERS.into_iter().map(Some))
            .map(|cap| cap_tier(t, cap).as_str())
            .collect();
        eq(&json!(caps), &c["caps"], "caps");
        let polls = [
            (1000.0, Visibility::Visible),
            (1000.0, Visibility::Hidden),
            (250.0, Visibility::Hidden),
        ]
        .map(|(b, v)| poll_delay(b, t, v));
        eq(&json!(polls), &c["polls"], "polls");
    }
    for c in p["supported"].as_array().expect("sup") {
        let got = supported_tier(tier(&c["t"]), f(&c["mean"]).unwrap_or(0.0), |x| {
            if x == PerfTier::Cinematic { 33.3 } else { 16.7 }
        });
        assert_eq!(got.as_str(), s(&c["out"]), "{c}");
    }
    for c in p["windows"].as_array().expect("w") {
        assert_eq!(
            window_verdict(
                f(&c["frames"]).unwrap_or(0.0),
                f(&c["slow"]).unwrap_or(0.0),
                f(&c["sum"]).unwrap_or(0.0)
            )
            .as_str(),
            s(&c["out"])
        );
    }
    for c in p["step"].as_array().expect("step") {
        assert_eq!(
            may_step_down(f(&c["now"]).unwrap_or(0.0), f(&c["last"]).unwrap_or(0.0)),
            c["out"] == true
        );
    }
}

#[test]
fn frame_governor_and_node_cap_match_the_spec() {
    let g = golden();
    let p = &g["perf"];
    for c in p["governor"].as_array().expect("gov") {
        let mut gov = FrameGovernor::new(0.0);
        let mut verdicts = Vec::new();
        for (i, fr) in c["frames"].as_array().expect("frames").iter().enumerate() {
            if i == 10
                && let Some(h) = f(&c["hold"])
            {
                gov.hold(h);
            }
            verdicts.push(
                gov.sample(
                    f(&fr[0]).unwrap_or(0.0),
                    f(&fr[1]).unwrap_or(0.0),
                    f(&fr[2]).unwrap_or(0.0),
                )
                .as_str(),
            );
        }
        eq(&json!(verdicts), &c["verdicts"], s(&c["name"]));
        let st = gov.stats();
        eq(
            &json!({ "verdict": st.verdict.as_str(), "frames": st.frames, "meanMs": st.mean_ms, "slowShare": st.slow_share, "budgetMs": st.budget_ms }),
            &c["stats"],
            "stats",
        );
    }
    for c in p["cap"].as_array().expect("cap") {
        let d = &c["data"];
        let nodes: Vec<CapNode> = d["nodes"]
            .as_array()
            .expect("n")
            .iter()
            .map(|n| CapNode {
                id: s(&n["id"]).to_owned(),
                count: f(&n["count"]).unwrap_or(0.0),
            })
            .collect();
        let edges: Vec<(String, String)> = d["edges"]
            .as_array()
            .expect("e")
            .iter()
            .map(|e| (s(&e["from"]).to_owned(), s(&e["to"]).to_owned()))
            .collect();
        let cap = c["cap"].as_u64().and_then(|x| usize::try_from(x).ok());
        let (kn, ke, capped) = cap_graph(&nodes, &edges, cap);
        let out = &c["out"];
        let want_n: Vec<&str> = out["data"]["nodes"]
            .as_array()
            .expect("n")
            .iter()
            .map(|n| s(&n["id"]))
            .collect();
        let got_n: Vec<&str> = kn.iter().map(|i| nodes[*i].id.as_str()).collect();
        assert_eq!(got_n, want_n, "{cap:?}");
        assert_eq!(ke.len(), out["data"]["edges"].as_array().expect("e").len());
        assert_eq!(
            Some(u64::try_from(capped).unwrap_or(0)),
            out["capped"].as_u64()
        );
    }
}

// ── config_warm, gov, budget ──

#[test]
fn warm_gov_and_budget_match_the_spec() {
    let g = golden();
    for c in g["warm"].as_array().expect("warm") {
        let seen = if c["live"] == true {
            WarmSeen::LiveModels
        } else if c["hasProvider"] == true {
            WarmSeen::Warming
        } else {
            WarmSeen::NoProvider
        };
        let load = if c["newCycle"] == true {
            WarmLoad::NewCycle
        } else {
            WarmLoad::Continue
        };
        let (a, t) = warm_step(
            u32::try_from(c["tries"].as_u64().unwrap_or(0)).unwrap_or(0),
            seen,
            load,
            6,
        );
        eq(
            &json!({ "action": a.as_str(), "tries": t }),
            &c["out"],
            &c.to_string(),
        );
    }
    for c in g["gov"]["decide"].as_array().expect("d") {
        assert_eq!(
            decide_gov_onboarding(GovOnboardingInput {
                decided: c["decided"] == true,
                managed_gov_locked: c["managed"] == true
            })
            .as_str(),
            s(&c["out"])
        );
    }
    for c in g["gov"]["plan"].as_array().expect("p") {
        let p = plan_gov_setup(s(&c["key"]), s(&c["base"]));
        eq(
            &json!({ "key": p.key, "baseUrl": p.base_url, "enableLockdown": p.enable_lockdown }),
            &c["out"],
            &c.to_string(),
        );
    }
    let b = &g["budget"];
    let grp = |k: &str| {
        b["auth"][k]
            .as_array()
            .expect("grp")
            .iter()
            .map(|p| ProviderAuth {
                id: s(&p["id"]).to_owned(),
                key_set: p["keySet"] == true,
            })
            .collect()
    };
    let auth = AuthGroups {
        gateway: grp("gateway"),
        majors: grp("majors"),
        others: grp("others"),
    };
    for c in b["models"].as_array().expect("m") {
        let m = s(&c["model"]);
        eq(&json!(provider_keywords(m)), &c["kw"], m);
        assert_eq!(
            provider_for_model(Some(&auth), m).map(|p| p.id.as_str()),
            c["prov"].as_str(),
            "{m}"
        );
        assert_eq!(
            provider_has_api_key(Some(&auth), m),
            c["key"] == true,
            "{m}"
        );
        assert_eq!(provider_has_api_key(None, m), c["keyNull"] == true, "{m}");
    }
    for c in b["rows"].as_array().expect("r") {
        let labels: Vec<&str> = c["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| s(&r["label"]))
            .collect();
        eq(
            &json!(provider_budget_rows(&labels, s(&c["provider"]))),
            &c["out"],
            s(&c["provider"]),
        );
    }
    for c in b["windows"].as_array().expect("w") {
        let w = budget_window_state(f(&c["used"]).unwrap_or(0.0), f(&c["resetsAt"]), 1000.0);
        eq(
            &json!({ "remainingPercent": w.remaining_percent, "resetsAt": w.resets_at, "expired": w.expired }),
            &c["out"],
            &c.to_string(),
        );
    }
}

// ── system_guard, personal_stats ──

#[test]
fn system_guard_and_stat_tiles_match_the_spec() {
    let g = golden();
    for c in g["sys"]["mem"].as_array().expect("mem") {
        assert_eq!(fmt_mem_mb(f(&c["mb"]).unwrap_or(0.0)), s(&c["out"]), "{c}");
    }
    for c in g["sys"]["machine"].as_array().expect("m") {
        let x = &c["snap"];
        let snap = SystemSnap {
            cpu_model: s(&x["cpuModel"]).to_owned(),
            cores: f(&x["cores"]).unwrap_or(0.0),
            speed_mhz: f(&x["speedMHz"]).unwrap_or(0.0),
            cpu_busy_pct: f(&x["cpuBusyPct"]),
            mem_total_mb: f(&x["memTotalMB"]).unwrap_or(0.0),
            mem_free_mb: f(&x["memFreeMB"]).unwrap_or(0.0),
        };
        assert_eq!(machine_line(&snap), s(&c["out"]));
    }
    for c in g["sys"]["valid"].as_array().expect("v") {
        assert_eq!(system_status(&c["v"]).is_some(), c["out"] == true, "{c}");
    }
    for c in g["stats"].as_array().expect("stats") {
        let i = &c["input"];
        let counts = i["counts"].as_object().map(|m| ScopeCounts {
            personal: f(&m["personal"]).unwrap_or(0.0),
            work: f(&m["work"]).unwrap_or(0.0),
            cui: f(&m["cui"]).unwrap_or(0.0),
        });
        let cui = match (i["cuiConfigured"] == true, i["cuiUnlocked"] == true) {
            (false, _) => CuiVault::Absent,
            (true, false) => CuiVault::Locked,
            (true, true) => CuiVault::Unlocked,
        };
        let kgs: Vec<StatKg> = i["kgs"]
            .as_array()
            .expect("kgs")
            .iter()
            .map(|k| StatKg {
                kg_id: s(&k["kg_id"]).to_owned(),
                name: s(&k["name"]).to_owned(),
                read_only: k["read_only"] == true,
                active: k["active"] == true,
            })
            .collect();
        let pages = |id: &str| f(&i["kgPages"][id]);
        let tiles = personal_stat_tiles(counts, cui, &kgs, &pages);
        let got: Vec<Value> = tiles.iter().map(|t| json!({ "id": t.id, "label": t.label, "value": t.value, "tone": t.tone, "note": t.note })).collect();
        eq(&json!(got), &c["out"], "tiles");
    }
}

// ── token_meter ──

fn rows_json(rows: &[MeterRow]) -> Value {
    json!(rows.iter().map(|r| json!({ "label": r.label, "value": r.value, "hint": r.hint, "measured": r.measured,
        "tone": r.tone.map(|t| match t { Tone::Bad => "danger", Tone::Warn => "warn", _ => "ok" }) })).collect::<Vec<_>>())
}

#[test]
fn token_meter_matches_the_spec() {
    let g = golden();
    let m = &g["meter"];
    for c in m["seqs"].as_array().expect("seqs") {
        let mut st = MeterState::new(1000.0);
        for e in c["evs"].as_array().expect("evs") {
            let a = |i: usize| &e[i];
            match s(a(0)) {
                "usage" => st.on_usage(
                    Some(js_number(&a(1)["used"])),
                    Some(js_number(&a(1)["size"])),
                    Some(js_number(&a(1)["cost"])),
                    f(a(2)).unwrap_or(0.0),
                ),
                "start" => st.on_tool_start(s(a(1)), s(a(2)), s(a(3)), f(a(4)).unwrap_or(0.0)),
                "end" => st.on_tool_end(
                    s(a(1)),
                    f(a(2)).unwrap_or(0.0),
                    if a(3) == &Value::Bool(true) {
                        ToolOutcome::Failed
                    } else {
                        ToolOutcome::Done
                    },
                ),
                "out" => st.on_output(f(a(1)).unwrap_or(f64::NAN), f(a(2)).unwrap_or(0.0)),
                "health" => st.on_health(f(a(1)).unwrap_or(0.0)),
                "turn" => st.on_turn_end(f(a(1)).unwrap_or(0.0)),
                other => panic!("event {other}"),
            }
        }
        let name = s(&c["name"]);
        eq(&rows_json(&meter_rows(&st)), &c["out"]["rows"], name);
        eq(&rows_json(&tool_rows(&st)), &c["out"]["tools"], name);
        let b = meter_badge(&st);
        let tone = match b.tone {
            Tone::Bad => "danger",
            Tone::Warn => "warn",
            _ => "ok",
        };
        eq(
            &json!({ "pct": b.pct, "label": b.label, "tone": tone }),
            &c["out"]["badge"],
            name,
        );
    }
    for c in m["models"].as_array().expect("models") {
        let spend: Vec<ModelSpend> = c["spend"]
            .as_array()
            .expect("s")
            .iter()
            .map(|x| ModelSpend {
                model: s(&x["model"]).to_owned(),
                in_tokens: Some(js_number(&x["inTokens"])),
                out_tokens: Some(js_number(&x["outTokens"])),
                cost_usd: Some(js_number(&x["costUsd"])),
                turns: Some(js_number(&x["turns"])),
            })
            .collect();
        eq(&rows_json(&model_rows(&spend)), &c["out"], "models");
    }
    for c in m["tokens"].as_array().expect("t") {
        assert_eq!(fmt_tokens(f(&c["n"])), s(&c["out"]), "{c}");
    }
    for c in m["usd"].as_array().expect("u") {
        assert_eq!(fmt_usd(f(&c["n"])), s(&c["out"]), "{c}");
    }
    for c in m["ms"].as_array().expect("ms") {
        assert_eq!(fmt_ms(f(&c["n"])), s(&c["out"]), "{c}");
    }
}

// ── widgets ──

/// Which widget a harness draws.
#[derive(Clone, Copy)]
enum Surface {
    Sandbox,
    Net,
    Gov,
    Standby,
}

struct W {
    surface: Surface,
    palette: &'static Palette,
    requests: Requests,
    engine: FakeEngine,
    sandbox: SandboxPanel,
    status: serde_json::Value,
    read_again: bool,
    net: NetMonitor,
    gov: GovSetupDialog,
    gov_out: Option<GovSetupOutcome>,
    standby: StandbyCard,
    standby_ev: Option<StandbyEvent>,
}

fn engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/security", &fixture("secpanels/security.json"))
        .get(
            "/api/net-status?model=claude-opus-4",
            &fixture("secpanels/net-status.json"),
        )
        .post(
            "/api/security/sandbox/mode",
            &fixture("secpanels/sandbox-mode.json"),
        )
        .post(
            "/api/security/sandbox-grant/revoke",
            &fixture("secpanels/grant-revoke.json"),
        )
}

fn harness(surface: Surface, palette: &'static Palette, size: Vec2) -> Harness<'static, W> {
    let st = W {
        surface,
        palette,
        requests: Requests::default(),
        engine: engine(),
        sandbox: SandboxPanel::default(),
        status: serde_json::from_str::<serde_json::Value>(&fixture("secpanels/security.json"))
            .expect("fixture")["data"]["sandbox"]
            .take(),
        read_again: false,
        net: NetMonitor::new(0.0),
        gov: GovSetupDialog::default(),
        gov_out: None,
        standby: StandbyCard::new(
            FailureCause::Network,
            Some("getaddrinfo ENOTFOUND api.anthropic.com".to_owned()),
            0,
            0.0,
        ),
        standby_ev: None,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, w: &mut W| {
            lucid_ui_kit::theme::apply(ui.ctx(), w.palette);
            let ctx = AreaCtx::new(w.palette, &w.requests, &w.engine);
            egui::Frame::new().inner_margin(12).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(720.0));
                match w.surface {
                    Surface::Sandbox => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            w.read_again |= w.sandbox.show(ui, &ctx, Some(&w.status), false);
                        });
                    }
                    Surface::Net => {
                        w.net.poll(
                            &ctx,
                            "claude-opus-4",
                            1000.0,
                            Vis::Visible,
                            OsNet::Online,
                            Probe::WhenDue,
                        );
                        w.net.set_ready(
                            lucid_ui::areas::settings::security::net_monitor::ReadyKey::Models,
                            Landed::Yes,
                            OsNet::Online,
                            1000.0,
                        );
                        w.net.segment_ui(ui, w.palette, OsNet::Online);
                        ui.separator();
                        if w.net.open {
                            w.net.popover_ui(ui, w.palette, OsNet::Online);
                        }
                    }
                    Surface::Gov => {
                        if let Some(o) = w.gov.ui(ui, &ctx) {
                            w.gov_out = Some(o);
                        }
                    }
                    Surface::Standby => {
                        w.net.poll(
                            &ctx,
                            "claude-opus-4",
                            1000.0,
                            Vis::Visible,
                            OsNet::Online,
                            Probe::WhenDue,
                        );
                        let net = lucid_ui::areas::NetSnapshot {
                            view: w.net.view().cloned(),
                            models_ready: w.net.readiness(OsNet::Online).models,
                        };
                        let ticked = w.standby.tick(&net, OsNet::Online, 4000.0);
                        let pressed = w
                            .standby
                            .ui(ui, w.palette, net.view.as_ref(), OsNet::Online);
                        if let Some(e) = pressed.or(ticked) {
                            w.standby_ev = Some(e);
                        }
                    }
                }
            });
        },
        st,
    );
    h.run();
    h
}

/// Expands the accordion (closed by default on an isolated host, as in the original).
fn open_sandbox(h: &mut Harness<'static, W>) {
    h.get_by_label_contains("Runtime sandbox").click();
    h.run();
}

#[test]
fn turn_off_posts_the_mode_and_toasts_the_reply() {
    let mut h = harness(Surface::Sandbox, lucid_dark(), WIDE);
    open_sandbox(&mut h);
    h.get_by_role_and_label(Role::Button, "Turn off").click();
    h.run();
    let calls = h.state().engine.calls_to("/api/security/sandbox/mode");
    assert_eq!(calls.len(), 1, "one mode call");
    assert_eq!(calls[0].body.as_deref(), Some(r#"{"mode":"off"}"#));
    let toasts = h.state().requests.take_toasts();
    assert_eq!(
        toasts.first().map(|t| t.title.as_str()),
        Some("Sandbox off")
    );
    assert!(h.state().read_again, "the caller is told to read again");
}

#[test]
fn a_grant_keeps_its_revoke_when_the_one_above_it_goes() {
    let mut h = harness(Surface::Sandbox, lucid_dark(), WIDE);
    open_sandbox(&mut h);
    let revokes = |h: &Harness<'static, W>| {
        h.get_all_by_role_and_label(Role::Button, "Revoke")
            .map(|n| n.accesskit_node().id())
            .collect::<Vec<_>>()
    };
    let all = revokes(&h);
    assert_eq!(all.len(), 3);
    let grants = h.state_mut().status["grants"].as_array_mut();
    grants.expect("grants").remove(0);
    h.run();
    // A press that began on a button is taken by the button with its id on release.
    assert_eq!(revokes(&h), all[1..], "each folder keeps its own");
}

#[test]
fn a_failed_revoke_warns_and_keeps_the_row() {
    let mut h = harness(Surface::Sandbox, lucid_dark(), WIDE);
    open_sandbox(&mut h);
    h.get_all_by_role_and_label(Role::Button, "Revoke")
        .next()
        .expect("a revoke button")
        .click();
    h.run();
    let calls = h
        .state()
        .engine
        .calls_to("/api/security/sandbox-grant/revoke");
    assert_eq!(
        calls[0].body.as_deref(),
        Some(r#"{"path":"C:\\Users\\a\\Data"}"#)
    );
    let t = h.state().requests.take_toasts();
    assert_eq!(t[0].title, "Revoke failed");
    assert_eq!(
        t[0].desc,
        "the bundled lucid-appcontainer helper is missing - cannot remove the ACE"
    );
    assert!(
        h.query_by_label_contains("C:\\Users\\a\\Data").is_some(),
        "row stays"
    );
}

#[test]
fn the_segment_shows_latency_and_opens_the_popover() {
    let mut h = harness(Surface::Net, lucid_dark(), WIDE);
    assert!(
        h.query_by_label_contains("Loading settings").is_some(),
        "boot standby names what is missing"
    );
    h.get_by_label_contains("Network: online.").click();
    h.run();
    assert!(h.state().net.open, "popover open");
    assert!(h.query_by_label("Getting ready").is_some());
    assert!(h.query_by_label("api.anthropic.com").is_some());
    assert_eq!(
        h.state()
            .engine
            .calls_to("/api/net-status?model=claude-opus-4")
            .len(),
        1
    );
    assert_eq!(
        h.state()
            .engine
            .calls
            .borrow()
            .iter()
            .filter(|c| c.method == Method::Get)
            .count(),
        1
    );
}

#[test]
fn gov_setup_refuses_an_empty_key_then_saves() {
    let mut h = harness(Surface::Gov, lucid_light(), WIDE);
    h.get_by_role_and_label(Role::Button, "Save & turn on Lockdown")
        .click();
    h.run();
    assert!(
        h.state().gov.error_shown() && h.state().gov_out.is_none(),
        "empty key refused"
    );
    h.get_by_role_and_label(Role::PasswordInput, "AskSage API key")
        .click();
    h.get_by_role_and_label(Role::PasswordInput, "AskSage API key")
        .type_text(" k-123 ");
    h.run();
    assert!(!h.state().gov.error_shown(), "typing clears the error");
    h.get_by_role_and_label(Role::Button, "Save & turn on Lockdown")
        .click();
    h.run();
    let Some(GovSetupOutcome::Save(p)) = &h.state().gov_out else {
        panic!("saved")
    };
    assert_eq!(
        (p.key.as_deref(), p.base_url.as_str(), p.enable_lockdown),
        (Some("k-123"), "https://api.civ.asksage.ai/server", true)
    );
    assert_eq!(
        gov_setup_toast(h.state().gov_out.as_ref().expect("outcome")).title,
        "CUI mode on"
    );
}

#[test]
fn debug_output_never_shows_the_asksage_key() {
    let plan = plan_gov_setup("k-secret-123", "");
    assert!(
        !format!("{plan:?}").contains("k-secret-123"),
        "plan Debug redacts the key"
    );
    assert!(
        !format!("{:?}", GovSetupOutcome::Save(plan)).contains("k-secret-123"),
        "outcome Debug redacts the key"
    );
    let mut h = harness(Surface::Gov, lucid_dark(), WIDE);
    h.get_by_role_and_label(Role::PasswordInput, "AskSage API key")
        .click();
    h.get_by_role_and_label(Role::PasswordInput, "AskSage API key")
        .type_text("k-secret-123");
    h.run();
    assert!(
        !format!("{:?}", h.state().gov).contains("k-secret-123"),
        "dialog Debug redacts the key"
    );
}

#[test]
fn standby_resends_once_the_link_is_stable() {
    let h = harness(Surface::Standby, lucid_dark(), WIDE);
    assert!(
        h.query_by_label("Waiting for a stable connection")
            .is_some()
    );
    assert_eq!(
        h.state().standby_ev,
        Some(StandbyEvent::Resend),
        "stable fixture view resends"
    );
}

fn evidence(surface: Surface, palette: &'static Palette, size: Vec2, name: &str) {
    let mut h = harness(surface, palette, size);
    match surface {
        Surface::Net => {
            h.state_mut().net.open = true;
            h.run();
        }
        Surface::Sandbox => open_sandbox(&mut h),
        _ => {}
    }
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

macro_rules! ev {
    ($($t:ident: $s:expr, $p:expr, $z:expr, $n:literal;)*) => { $(#[test] fn $t() { evidence($s, $p, $z, $n); })* };
}

ev! {
    ev_sandbox_dark_wide: Surface::Sandbox, lucid_dark(), WIDE, "SECURITY-090-sandbox-lucid-dark-wide-after";
    ev_sandbox_light_wide: Surface::Sandbox, lucid_light(), WIDE, "SECURITY-090-sandbox-lucid-light-wide-after";
    ev_sandbox_dark_narrow: Surface::Sandbox, lucid_dark(), NARROW, "SECURITY-090-sandbox-lucid-dark-narrow-after";
    ev_sandbox_light_narrow: Surface::Sandbox, lucid_light(), NARROW, "SECURITY-090-sandbox-lucid-light-narrow-after";
    ev_net_dark_wide: Surface::Net, lucid_dark(), WIDE, "SETTINGS-395-netpop-lucid-dark-wide-after";
    ev_net_light_wide: Surface::Net, lucid_light(), WIDE, "SETTINGS-395-netpop-lucid-light-wide-after";
    ev_net_dark_narrow: Surface::Net, lucid_dark(), NARROW, "SETTINGS-395-netpop-lucid-dark-narrow-after";
    ev_net_light_narrow: Surface::Net, lucid_light(), NARROW, "SETTINGS-395-netpop-lucid-light-narrow-after";
    ev_gov_dark_wide: Surface::Gov, lucid_dark(), WIDE, "SECURITY-258-govsetup-lucid-dark-wide-after";
    ev_gov_light_wide: Surface::Gov, lucid_light(), WIDE, "SECURITY-258-govsetup-lucid-light-wide-after";
    ev_gov_dark_narrow: Surface::Gov, lucid_dark(), NARROW, "SECURITY-258-govsetup-lucid-dark-narrow-after";
    ev_gov_light_narrow: Surface::Gov, lucid_light(), NARROW, "SECURITY-258-govsetup-lucid-light-narrow-after";
    ev_standby_dark_wide: Surface::Standby, lucid_dark(), WIDE, "SETTINGS-405-standby-lucid-dark-wide-after";
    ev_standby_light_wide: Surface::Standby, lucid_light(), WIDE, "SETTINGS-405-standby-lucid-light-wide-after";
    ev_standby_dark_narrow: Surface::Standby, lucid_dark(), NARROW, "SETTINGS-405-standby-lucid-dark-narrow-after";
    ev_standby_light_narrow: Surface::Standby, lucid_light(), NARROW, "SETTINGS-405-standby-lucid-light-narrow-after";
}

/// The grants close up when one is revoked.
#[test]
fn a_second_press_revokes_no_second_grant() {
    let mut h = harness(Surface::Sandbox, lucid_dark(), WIDE);
    open_sandbox(&mut h);
    double_press::one_each(&mut h, "Revoke", |h| {
        let engine = &h.state().engine;
        engine.calls_to("/api/security/sandbox-grant/revoke").len()
    });
}
