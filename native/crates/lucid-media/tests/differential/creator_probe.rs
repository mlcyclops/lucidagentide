// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_probe (see tests/differential.rs).
use std::ffi::OsString;
use std::io;

use lucid_media::creator_drift::{DriftSession, DriftSessionState};
use lucid_media::creator_image::{ComfyRequest, ComfyResponse, ComfyTransport};
use lucid_media::creator_probe::*;
use lucid_policy::creator_registry::{CREATOR_PROVIDER_IDS, CreatorEndpointDef, CreatorProviderId};
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_probe"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

struct Host {
    status: u16,
    body: Vec<u8>,
    i: u64,
    env: Vec<(OsString, OsString)>,
}

impl ComfyTransport for Host {
    fn send(&mut self, _request: &ComfyRequest<'_>) -> io::Result<ComfyResponse> {
        if self.status == 0 {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        Ok(ComfyResponse {
            status: self.status,
            content_type: None,
            content_disposition: None,
            body: self.body.clone(),
        })
    }
}

impl ProbeHost for Host {
    fn exec(&mut self, _argv: &[String]) -> Result<String, String> {
        match self.i % 3 {
            1 => Err("exit 1".into()),
            2 => Ok(String::new()),
            _ => Ok(format!("  v{}  \nmore", self.i)),
        }
    }
    fn exists(&self, _path: &str) -> bool {
        self.i % 4 != 3
    }
    fn now(&mut self) -> i64 {
        5000
    }
    fn secret(&mut self, _provider: CreatorProviderId) -> String {
        if self.i % 5 == 4 { "" } else { "k" }.to_string()
    }
    fn drift_session(&mut self) -> Option<DriftSessionState> {
        let session = (self.i % 2 == 1).then(|| DriftSession {
            port: 7,
            url: String::new(),
            token: if self.i.is_multiple_of(3) { "" } else { "t" }.into(),
            pid: 1,
        });
        Some(DriftSessionState {
            path: "/s.json".into(),
            session,
            error: String::new(),
        })
    }
    fn whistle(&mut self) -> Option<Result<WhistleProbeAnswer, String>> {
        (self.i % 2 == 1).then(|| {
            Ok(WhistleProbeAnswer {
                state: WhistleState::Unreachable,
                detail: "why".into(),
                version: "w".into(),
            })
        })
    }
    fn platform(&self) -> &str {
        if self.i % 2 == 1 { "linux" } else { "win32" }
    }
    fn env(&self) -> &[(OsString, OsString)] {
        &self.env
    }
}

pub(super) fn run(f: &Value) {
    for case in cases(f, "probes") {
        let input = &case["input"];
        let id = CREATOR_PROVIDER_IDS
            .into_iter()
            .find(|id| input["id"] == id.as_str())
            .expect("a provider");
        let status = input["reply"]["status"].as_u64().expect("a status");
        let mut host = Host {
            status: u16::try_from(status).expect("a status"),
            body: input["reply"]["body"].as_str().expect("a body").into(),
            i: input["i"].as_u64().expect("an index"),
            env: vec![("HOME".into(), "/h".into())],
        };
        let endpoints: Vec<CreatorEndpointDef> = if input["declared"] == true {
            vec![CreatorEndpointDef {
                id: "e".into(),
                provider_id: id.as_str().into(),
                label: "L".into(),
                base_url: Some("http://h:1//".into()),
                command: Some("/bin/tool".into()),
                zone: "local".into(),
                enabled: true,
                ..CreatorEndpointDef::default()
            }]
        } else {
            Vec::new()
        };
        let got = json!(probe_provider(&mut host, id, &endpoints));
        // Stricter here: Drift's 2xx without a JSON-RPC `result` is not an answer; TS reads it as success.
        let answered = input["reply"]["body"]
            .as_str()
            .is_some_and(|b| b.contains("\"result\""));
        if id == CreatorProviderId::Drift
            && status == 200
            && case["output"]["state"] == "ready"
            && !answered
        {
            assert_eq!(got["state"], "unreachable", "probe {input}");
            continue;
        }
        assert_eq!(got, case["output"], "probe {input}");
    }
    for case in cases(f, "comfy") {
        let got = json!(attest_comfy_capabilities(&case["input"]));
        assert_eq!(got, case["output"], "comfy {}", case["input"]);
    }
    for case in cases(f, "eleven") {
        let got = json!(attest_eleven_capabilities(&case["input"]));
        assert_eq!(got, case["output"], "eleven {}", case["input"]);
    }
    for case in cases(f, "freshness") {
        let at = case["input"]["at"].as_i64().expect("at");
        let now = case["input"]["now"].as_i64().expect("now");
        let got = json!(probe_freshness(at, now));
        assert_eq!(got, case["output"], "freshness {at} {now}");
    }
}
