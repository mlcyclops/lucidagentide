//! Differential check for `relay_auth`: runs the Rust port on every fixture input.
//!
//! `verify` cases replay a scripted JWKS transport (reply i for fetch i, the last reply repeating) and an
//! injected clock; they compare every verdict plus the fetch count after each step and the fetched URLs.
//! A TS reason `verification unavailable: <msg>` is compared by prefix only (the message is runtime text),
//! except `jwks fetch failed: <status>`, which is the module's own string and is compared in full.
use lucid_relay_client::relay_auth::{
    AuthVerdict, FirebaseVerifier, FirebaseVerifierConfig, admission_decision, auth_from_env,
    decode_jwt,
};
use lucid_relay_client::support::{Clock, Fetch, HttpRequest, HttpResponse};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

struct Scripted {
    replies: Vec<Value>,
    calls: Arc<Mutex<Vec<HttpRequest>>>,
}

impl Fetch for Scripted {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        let mut calls = self.calls.lock().expect("calls lock not poisoned");
        calls.push(req.clone());
        let r = &self.replies[(calls.len() - 1).min(self.replies.len() - 1)];
        if let Some(msg) = r.get("throw") {
            return Err(msg.as_str().expect("throw message").to_string());
        }
        let headers = r
            .get("headers")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        (
                            k.to_ascii_lowercase(),
                            v.as_str().expect("header value").to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(HttpResponse {
            status: u16::try_from(r.get("status").and_then(Value::as_u64).unwrap_or(200))
                .expect("HTTP status fits u16"),
            headers,
            body: r
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }
}

fn verdict_json(v: &AuthVerdict) -> Value {
    match v {
        AuthVerdict::Ok {
            uid,
            email,
            premium,
            admin,
        } => {
            json!({ "ok": true, "uid": uid, "email": email, "premium": premium, "admin": admin })
        }
        AuthVerdict::Refused { code, reason } => {
            json!({ "ok": false, "code": code, "reason": reason })
        }
        other => panic!("unknown verdict variant {other:?}"),
    }
}

fn assert_verdict(got: &AuthVerdict, want: &Value, ctx: &str) {
    const UNAVAILABLE: &str = "verification unavailable: ";
    let got = verdict_json(got);
    if let Some(reason) = want["reason"].as_str()
        && reason.starts_with(UNAVAILABLE)
        && !reason.starts_with("verification unavailable: jwks fetch failed: ")
    {
        assert_eq!(
            got["ok"],
            json!(false),
            "{ctx}: want refusal {want}, got {got}"
        );
        assert_eq!(got["code"], want["code"], "{ctx}: code, got {got}");
        let r = got["reason"].as_str().unwrap_or("");
        assert!(
            r.starts_with(UNAVAILABLE),
            "{ctx}: want `{reason}`, got `{r}`"
        );
        return;
    }
    assert_eq!(&got, want, "{ctx}");
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|s| s.as_str().expect("string").to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02x}").expect("writing to a String cannot fail");
        s
    })
}

fn opt_num_eq(got: Option<f64>, want: &Value) -> bool {
    match (got, want.as_f64()) {
        (None, None) => want.is_null(),
        (Some(g), Some(w)) => g == w,
        _ => false,
    }
}

fn check_decode(input: &Value, want: &Value, ctx: &str) {
    let got = decode_jwt(input.as_str().expect("token string"));
    match (got, want.is_null()) {
        (None, true) => {}
        (Some(j), false) => {
            assert_eq!(Value::Object(j.header), want["header"], "{ctx}: header");
            assert_eq!(Value::Object(j.payload), want["payload"], "{ctx}: payload");
            assert_eq!(
                String::from_utf8(j.signed_input).expect("signed input is UTF-8"),
                want["signedInput"].as_str().expect("signedInput"),
                "{ctx}: signedInput"
            );
            assert_eq!(
                hex(&j.signature),
                want["signatureHex"].as_str().expect("signatureHex"),
                "{ctx}: signature"
            );
        }
        (got, _) => panic!("{ctx}: want {want}, got some={}", got.is_some()),
    }
}

fn check_admission(input: &Value, want: &Value, ctx: &str) {
    let payload: &Map<String, Value> = input["payload"].as_object().expect("payload object");
    let allowed = strings(&input["allowed"]);
    assert_verdict(&admission_decision(payload, &allowed), want, ctx);
}

fn check_verify(input: &Value, want: &Value, ctx: &str) {
    let cfg = &input["config"];
    let now = Arc::new(AtomicI64::new(0));
    let clock_now = Arc::clone(&now);
    let clock: Clock = Arc::new(move || clock_now.load(Ordering::SeqCst));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let fetch = Scripted {
        replies: input["responses"].as_array().expect("responses").clone(),
        calls: Arc::clone(&calls),
    };
    let mut verifier = FirebaseVerifier::new(
        FirebaseVerifierConfig {
            project_id: cfg["projectId"].as_str().expect("projectId").to_string(),
            allowed_emails: strings(&cfg["allowedEmails"]),
            jwks_url: cfg["jwksUrl"].as_str().map(str::to_string),
            now: Some(clock),
            jwks_ttl_ms: cfg["jwksTtlMs"].as_i64(),
            clock_skew_sec: cfg["clockSkewSec"].as_i64(),
        },
        Box::new(fetch),
    );
    let verdicts = want["verdicts"].as_array().expect("verdicts");
    let counts = want["fetchCounts"].as_array().expect("fetchCounts");
    for (i, step) in input["steps"].as_array().expect("steps").iter().enumerate() {
        now.store(step["now"].as_i64().expect("step now"), Ordering::SeqCst);
        let got = verifier.verify(step["token"].as_str().expect("step token"));
        assert_verdict(&got, &verdicts[i], &format!("{ctx} step {i}"));
        assert_eq!(
            u64::try_from(calls.lock().expect("calls lock not poisoned").len())
                .expect("count fits u64"),
            counts[i].as_u64().expect("fetch count"),
            "{ctx} step {i}: fetch count"
        );
    }
    let calls = calls.lock().expect("calls lock not poisoned");
    let urls: Vec<&str> = calls.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(urls, strings(&want["fetchUrls"]), "{ctx}: fetch urls");
    assert!(
        calls.iter().all(|r| r.method == "GET"),
        "{ctx}: JWKS fetch is a GET"
    );
}

fn check_auth_from_env(input: &Value, want: &Value, ctx: &str) {
    let env: HashMap<String, String> = input["env"]
        .as_object()
        .expect("env object")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("env value").to_string()))
        .collect();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let fetch = Scripted {
        replies: input["responses"].as_array().expect("responses").clone(),
        calls: Arc::clone(&calls),
    };
    let res = auth_from_env(&env, Box::new(fetch));
    if want.get("error").is_some() {
        let err = res
            .err()
            .unwrap_or_else(|| panic!("{ctx}: want error {}", want["message"]));
        assert_eq!(
            err.to_string(),
            want["message"].as_str().expect("message"),
            "{ctx}: message"
        );
        return;
    }
    let res = res.unwrap_or_else(|e| panic!("{ctx}: unexpected error {e}"));
    assert_eq!(
        res.summary,
        want["summary"].as_str().expect("summary"),
        "{ctx}: summary"
    );
    let Some(mut gate) = res.auth else {
        assert!(want["auth"].is_null(), "{ctx}: want a gate");
        return;
    };
    let w = &want["auth"];
    assert!(w.is_object(), "{ctx}: want no gate");
    assert!(
        opt_num_eq(gate.deadline_ms, &w["deadlineMs"]),
        "{ctx}: deadlineMs {:?} vs {}",
        gate.deadline_ms,
        w["deadlineMs"]
    );
    assert!(
        opt_num_eq(
            gate.max_rooms_per_user.map(f64::from),
            &w["maxRoomsPerUser"]
        ),
        "{ctx}: maxRoomsPerUser {:?} vs {}",
        gate.max_rooms_per_user,
        w["maxRoomsPerUser"]
    );
    assert!(
        opt_num_eq(
            gate.max_connects_per_minute.map(f64::from),
            &w["maxConnectsPerMinute"]
        ),
        "{ctx}: maxConnectsPerMinute {:?} vs {}",
        gate.max_connects_per_minute,
        w["maxConnectsPerMinute"]
    );
    assert!(
        opt_num_eq(gate.reclaim_grace_ms, &w["reclaimGraceMs"]),
        "{ctx}: reclaimGraceMs {:?} vs {}",
        gate.reclaim_grace_ms,
        w["reclaimGraceMs"]
    );
    if let Some(token) = input["token"].as_str() {
        let got = gate.verifier.verify(token);
        assert_verdict(&got, &want["verdict"], ctx);
        let urls: Vec<String> = calls
            .lock()
            .expect("calls lock not poisoned")
            .iter()
            .map(|r| r.url.clone())
            .collect();
        assert_eq!(urls, strings(&want["fetchUrls"]), "{ctx}: fetch urls");
    }
}

/// Replays every case and reports all mismatches together (each mismatch panics inside its own case).
pub(crate) fn run(cases: &[Value]) {
    let mut seen = HashMap::<&str, usize>::new();
    let mut failed = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let f = case["fn"].as_str().expect("fn");
        *seen.entry(f).or_default() += 1;
        let ctx = format!(
            "relay_auth {f} case {i} ({})",
            case["name"].as_str().unwrap_or("")
        );
        let (input, output) = (&case["input"], &case["output"]);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match f {
            "decodeJwt" => check_decode(input, output, &ctx),
            "admissionDecision" => check_admission(input, output, &ctx),
            "verify" => check_verify(input, output, &ctx),
            "authFromEnv" => check_auth_from_env(input, output, &ctx),
            other => panic!("{ctx}: unknown fn {other}"),
        }));
        if outcome.is_err() {
            failed.push(ctx);
        }
    }
    for f in ["decodeJwt", "admissionDecision", "verify", "authFromEnv"] {
        assert!(
            seen.get(f).copied().unwrap_or(0) >= 10,
            "relay_auth: {f} needs at least 10 cases"
        );
    }
    assert!(
        failed.is_empty(),
        "{} relay_auth cases differ from the TS (details above):\n{}",
        failed.len(),
        failed.join("\n")
    );
}
