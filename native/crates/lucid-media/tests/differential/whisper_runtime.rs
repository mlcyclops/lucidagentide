// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whisper_runtime (see tests/differential.rs). Status and removal run on a fresh
// runtime (nothing started), matching the fresh TS module the generator uses.
use std::collections::HashMap;

use lucid_media::whisper_capability::{MachineSpecs, WhisperTier};
use lucid_media::whisper_manager::{DownloadResult, ResolvedBin};
use lucid_media::whisper_runtime::{
    AutostartVoice, DEFAULT_WHISPER_PORT, WhisperActionResult, WhisperInstallPhase,
    WhisperInstallState, WhisperRuntime, WhisperRuntimeDeps, WhisperStatusView,
    should_autostart_whisper, whisper_model_files,
};
use serde_json::{Value, from_value, to_value};

fn cases<'a>(fx: &'a Value, f: &str) -> &'a Vec<Value> {
    fx["whisper_runtime"][f]
        .as_array()
        .unwrap_or_else(|| panic!("no cases for {f}"))
}

fn strings(v: &Value) -> Vec<String> {
    from_value(v.clone()).expect("string list")
}

fn deps(i: &Value) -> WhisperRuntimeDeps<'static> {
    let specs: Option<MachineSpecs> = i
        .get("specs")
        .map(|s| from_value(s.clone()).expect("specs"));
    let models = strings(&i["models"]);
    let bin: Option<ResolvedBin> = i.get("bin").and_then(|b| from_value(b.clone()).ok());
    let sizes: Option<HashMap<String, Option<f64>>> =
        i.get("sizes").and_then(|s| from_value(s.clone()).ok());
    let remover = i.get("remover").and_then(Value::as_bool);
    WhisperRuntimeDeps {
        specs: Box::new(move || specs.clone().expect("specs")),
        model_dir: i["modelDir"].as_str().expect("modelDir").to_string(),
        list_models: Box::new(move || models.clone()),
        resolve_bin: Box::new(move || bin.clone()),
        download: Box::new(|_, _, _| DownloadResult::Err {
            reason: "not differential".into(),
        }),
        spawn: Box::new(|_, _| Err("not differential".into())),
        health: Box::new(|_| false),
        set_stt_url: Box::new(|_| {}),
        sleep: Box::new(|_| {}),
        reap_port: None,
        remove_model: remover
            .map(|ok| -> Box<dyn Fn(&str) -> bool> { Box::new(move |_: &str| ok) }),
        model_size_mb: sizes
            .map(|m| -> SizeFn { Box::new(move |f: &str| m.get(f).copied().flatten()) }),
    }
}

/// `model_size_mb` callback type.
type SizeFn = Box<dyn Fn(&str) -> Option<f64>>;

/// Struct compare tolerates 466 vs 466.0, but serde would silently drop a fixture field the Rust struct
/// lacks; this asserts both sides carry the same keys at every level.
fn same_keys(a: &Value, b: &Value, ctx: &str) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let (kx, ky): (Vec<_>, Vec<_>) = (x.keys().collect(), y.keys().collect());
            assert_eq!(kx, ky, "key mismatch in {ctx}");
            for k in x.keys() {
                same_keys(&x[k], &y[k], ctx);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            x.iter().zip(y).for_each(|(p, q)| same_keys(p, q, ctx));
        }
        _ => {}
    }
}

/// A status view where only the fields shouldAutostartWhisper reads vary.
fn gate_view(i: &Value) -> WhisperStatusView {
    let b = |k: &str| i[k].as_bool().expect("bool");
    WhisperStatusView {
        capable: b("capable"),
        recommended: None,
        default_tier: WhisperTier::Tiny,
        summary: String::new(),
        bin_available: b("binAvailable"),
        bin_hint: String::new(),
        running: b("running"),
        port: DEFAULT_WHISPER_PORT,
        active_tier: None,
        serve_url: None,
        tiers: Vec::new(),
        install: WhisperInstallState {
            active: b("installActive"),
            tier: None,
            fraction: 0.0,
            phase: WhisperInstallPhase::Idle,
            reason: None,
        },
    }
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "whisperStatus") {
        let want: WhisperStatusView = from_value(c["out"].clone()).expect("status out");
        same_keys(
            &to_value(&want).expect("serialize want"),
            &c["out"],
            "whisperStatus fixture",
        );
        let got = WhisperRuntime::new(DEFAULT_WHISPER_PORT).whisper_status(&deps(&c["in"]));
        assert_eq!(got, want, "whisperStatus({})", c["in"]);
    }
    for c in cases(fixture, "removeWhisperModel") {
        let tier: WhisperTier = from_value(c["in"]["tier"].clone()).expect("tier");
        let want: WhisperActionResult = from_value(c["out"].clone()).expect("remove out");
        same_keys(
            &to_value(&want).expect("serialize want"),
            &c["out"],
            "removeWhisperModel fixture",
        );
        let got =
            WhisperRuntime::new(DEFAULT_WHISPER_PORT).remove_whisper_model(&deps(&c["in"]), tier);
        assert_eq!(got, want, "removeWhisperModel({})", c["in"]);
    }
    for c in cases(fixture, "shouldAutostartWhisper") {
        let i = &c["in"];
        let voice = AutostartVoice {
            stt_provider: i["sttProvider"].as_str().expect("provider").into(),
            stt_url: i["sttUrl"].as_str().expect("url").into(),
        };
        let got = should_autostart_whisper(&gate_view(i), &voice);
        assert_eq!(Value::Bool(got), c["out"], "shouldAutostartWhisper({i})");
    }
    for c in cases(fixture, "whisperModelFiles") {
        assert_eq!(
            to_value(whisper_model_files()).expect("serialize model files"),
            c["out"],
            "whisperModelFiles"
        );
    }
}
