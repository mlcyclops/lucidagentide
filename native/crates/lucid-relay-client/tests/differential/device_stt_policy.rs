//! Differential check for `device_stt_policy`: runs the Rust port on every fixture input.
use lucid_relay_client::device_stt_policy::{
    HostPosture, LocalStatus, SttCapability, SttDecision, decide_stt_mode, is_strict,
};
use serde_json::{Value, json};

fn posture(v: &Value) -> HostPosture {
    HostPosture {
        cui: v["cui"].as_bool().expect("cui"),
        lockdown: v["lockdown"].as_bool().expect("lockdown"),
    }
}

fn status(s: &str) -> LocalStatus {
    match s {
        "available" => LocalStatus::Available,
        "downloadable" => LocalStatus::Downloadable,
        "downloading" => LocalStatus::Downloading,
        "unavailable" => LocalStatus::Unavailable,
        "unknown" => LocalStatus::Unknown,
        other => panic!("unknown status {other}"),
    }
}

fn decision(d: &SttDecision) -> Value {
    match d {
        SttDecision::DeviceLocal { note } | SttDecision::InstallFirst { note } => {
            json!({ "mode": d.mode(), "note": note })
        }
        SttDecision::DeviceCloud { warn } => json!({ "mode": d.mode(), "warn": warn }),
        SttDecision::Host { reason } => json!({ "mode": d.mode(), "reason": reason }),
        other => panic!("unmapped decision {other:?}"),
    }
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fn");
        let input = &c["input"];
        let got = match f {
            "isStrict" => json!(is_strict(posture(input))),
            "decideSttMode" => {
                let cap = &input["cap"];
                let cap = SttCapability {
                    supported: cap["supported"].as_bool().expect("supported"),
                    local_provable: cap["localProvable"].as_bool().expect("localProvable"),
                    local_status: status(cap["localStatus"].as_str().expect("localStatus")),
                    reason: cap["reason"].as_str().map(String::from),
                };
                decision(&decide_stt_mode(&cap, posture(&input["posture"])))
            }
            other => panic!("device_stt_policy case {i}: unknown fn {other}"),
        };
        assert_eq!(
            got, c["output"],
            "device_stt_policy {f} case {i} input {input}"
        );
    }
}
