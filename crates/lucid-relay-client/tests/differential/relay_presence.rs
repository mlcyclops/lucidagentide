//! Differential check for `relay_presence`: runs the Rust port on every fixture input.
//!
//! `presenceScript` cases replay a hook sequence (each hook followed by `flush()`, as the TS generator does)
//! against an injected clock and a recording transport, then compare the exact request sequence (url,
//! method, sorted lowercase headers, parsed JSON body, timeout) and every `on_log` call. Bodies are compared
//! as parsed JSON (object key order is not part of the contract). `relayPresenceFromEnv` cases use the
//! system clock (the Rust API takes none), so their timestamp values are masked and only the
//! `expireAt - lastSeenAt` delta is compared.
use lucid_relay_client::relay_presence::{
    FirestoreRelayPresence, FirestoreRelayPresenceConfig, OnLog, RelayPresenceActivity,
    RelayPresenceHooks, RelayPresencePrincipal, RelayPresenceRole, hash_relay_room_id,
    relay_presence_from_env,
};
use lucid_relay_client::support::{Clock, Fetch, HttpRequest, HttpResponse};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

struct Recorder {
    metadata: Vec<Value>,
    firestore: Vec<Value>,
    next: Mutex<(usize, usize)>,
    calls: Arc<Mutex<Vec<HttpRequest>>>,
}

impl Recorder {
    fn new(responses: &Value, calls: Arc<Mutex<Vec<HttpRequest>>>) -> Self {
        let list = |k: &str| {
            responses
                .get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Recorder {
            metadata: list("metadata"),
            firestore: list("firestore"),
            next: Mutex::new((0, 0)),
            calls,
        }
    }
}

impl Fetch for Recorder {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        self.calls.lock().unwrap().push(req.clone());
        let mut next = self.next.lock().unwrap();
        let reply = if req.method == "PATCH" {
            next.1 += 1;
            self.firestore
                .get(next.1 - 1)
                .cloned()
                .unwrap_or(json!({ "status": 200, "body": "{}" }))
        } else {
            next.0 += 1;
            self.metadata.get(next.0 - 1).cloned().unwrap_or(json!({
                "status": 200,
                "body": "{\"access_token\":\"tok-default\",\"expires_in\":3600}"
            }))
        };
        if let Some(msg) = reply.get("throw") {
            return Err(msg.as_str().unwrap().to_string());
        }
        Ok(HttpResponse {
            status: reply.get("status").and_then(Value::as_u64).unwrap_or(200) as u16,
            headers: Vec::new(),
            body: reply
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }
}

fn log_sink() -> (Arc<Mutex<Vec<Value>>>, OnLog) {
    let logs = Arc::new(Mutex::new(Vec::new()));
    let sink = logs.clone();
    let on_log: OnLog = Box::new(move |message: &str, detail: Option<&Value>| {
        sink.lock()
            .unwrap()
            .push(json!({ "message": message, "detail": detail.cloned().unwrap_or(Value::Null) }));
    });
    (logs, on_log)
}

/// ISO 8601 `[+-YY]YYYY-MM-DDTHH:MM:SS.mmmZ` to epoch ms (days-from-civil).
fn iso_ms(s: &str) -> i64 {
    let (date, time) = s.split_once('T').expect("ISO timestamp");
    let (sign, date) = match date.as_bytes()[0] {
        b'+' => (1, &date[1..]),
        b'-' => (-1, &date[1..]),
        _ => (1, date),
    };
    let mut d = date.split('-').map(|p| p.parse::<i64>().unwrap());
    let (y, m, day) = (
        sign * d.next().unwrap(),
        d.next().unwrap(),
        d.next().unwrap(),
    );
    let t = time.trim_end_matches('Z');
    let (hms, ms) = t.split_once('.').unwrap_or((t, "0"));
    let mut h = hms.split(':').map(|p| p.parse::<i64>().unwrap());
    let (hh, mm, ss) = (h.next().unwrap(), h.next().unwrap(), h.next().unwrap());
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + hh) * 60 + mm) * 60_000 + ss * 1000 + ms.parse::<i64>().unwrap()
}

fn mask(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(mask).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, e)| {
                    (
                        k.clone(),
                        if k == "timestampValue" {
                            json!("<ts>")
                        } else {
                            mask(e)
                        },
                    )
                })
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

fn request_json(r: &HttpRequest, masked: bool) -> Value {
    let mut headers: Vec<(String, String)> = r
        .headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect();
    headers.sort();
    let body: Value = match &r.body {
        Some(b) => serde_json::from_str(b).expect("request body is JSON"),
        None => Value::Null,
    };
    let mut out = json!({
        "url": r.url,
        "method": r.method,
        "headers": headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "body": if masked { mask(&body) } else { body.clone() },
        "timeoutMs": r.timeout_ms,
    });
    if masked && !body.is_null() {
        let f = &body["fields"];
        let ts = |k: &str| iso_ms(f[k]["timestampValue"].as_str().unwrap());
        out["expireDeltaMs"] = json!(ts("expireAt") - ts("lastSeenAt"));
    }
    out
}

fn assert_requests(calls: &[HttpRequest], want: &Value, masked: bool, ctx: &str) {
    let want = want.as_array().unwrap();
    for (i, (got, w)) in calls.iter().zip(want).enumerate() {
        let got = request_json(got, masked);
        // TS records whole numbers in JSON; compare expireDeltaMs and timeoutMs numerically.
        for k in ["expireDeltaMs", "timeoutMs"] {
            assert_eq!(got[k].as_f64(), w[k].as_f64(), "{ctx}: request {i} {k}");
        }
        for k in ["url", "method", "headers", "body"] {
            assert_eq!(got[k], w[k], "{ctx}: request {i} {k}");
        }
    }
    assert_eq!(calls.len(), want.len(), "{ctx}: request count");
}

fn principal(p: &Value) -> RelayPresencePrincipal {
    RelayPresencePrincipal {
        uid: p["uid"].as_str().unwrap().to_string(),
        email: p["email"].as_str().unwrap().to_string(),
        admin: p["admin"].as_bool().unwrap(),
        premium: p["premium"].as_bool().unwrap(),
        effective_premium: p["effectivePremium"].as_bool().unwrap(),
        user_agent: p["userAgent"].as_str().unwrap().to_string(),
    }
}

/// Config numbers may be `{ "$num": "NaN" | "Infinity" | "-Infinity" }`.
fn num(v: &Value) -> Option<f64> {
    if let Some(tag) = v.get("$num").and_then(Value::as_str) {
        return Some(match tag {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            other => panic!("unknown $num {other}"),
        });
    }
    v.as_f64()
}

fn check_script(input: &Value, want: &Value, ctx: &str) {
    let c = &input["config"];
    let now = Arc::new(AtomicI64::new(input["start"].as_i64().unwrap()));
    let clock_now = now.clone();
    let clock: Clock = Arc::new(move || clock_now.load(Ordering::SeqCst));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (logs, on_log) = log_sink();
    let s = |k: &str| c[k].as_str().map(str::to_string);
    let config = FirestoreRelayPresenceConfig {
        project_id: c["projectId"].as_str().unwrap().to_string(),
        database_id: s("databaseId"),
        retention_days: num(&c["retentionDays"]),
        max_pending_rooms: c["maxPendingRooms"].as_u64().map(|n| n as usize),
        activity_throttle_ms: num(&c["activityThrottleMs"]),
        request_timeout_ms: num(&c["requestTimeoutMs"]),
        metadata_token_url: s("metadataTokenUrl"),
        firestore_url: s("firestoreUrl"),
        now: Some(clock),
        on_log: Some(on_log),
    };
    let presence = FirestoreRelayPresence::new(
        config,
        Box::new(Recorder::new(&input["responses"], calls.clone())),
    );
    let mut p = match (presence, want.get("error").is_some()) {
        (Err(e), true) => {
            assert_eq!(
                e.to_string(),
                want["message"].as_str().unwrap(),
                "{ctx}: message"
            );
            return;
        }
        (Ok(_), true) => panic!("{ctx}: want error {}", want["message"]),
        (Err(e), false) => panic!("{ctx}: unexpected error {e}"),
        (Ok(p), false) => p,
    };
    for op in input["script"].as_array().unwrap() {
        let room = op["room"].as_str().unwrap_or("");
        let peer = op["peer"].as_u64().unwrap_or(0) as u32;
        match op["op"].as_str().unwrap() {
            "advance" => {
                now.fetch_add(op["ms"].as_i64().unwrap(), Ordering::SeqCst);
                continue;
            }
            "hostStarted" => p.host_started(room, &principal(&op["principal"])),
            "hostReclaimed" => p.host_reclaimed(room, &principal(&op["principal"])),
            "hostGrace" => p.host_grace(room),
            "hostClosed" => p.host_closed(room),
            "guestJoined" => p.guest_joined(room, peer, &principal(&op["principal"])),
            "guestLeft" => p.guest_left(room, peer),
            "activity" => {
                let role = match op["role"].as_str().unwrap() {
                    "host" => RelayPresenceRole::Host,
                    _ => RelayPresenceRole::Guest,
                };
                let kind = match op["kind"].as_str().unwrap() {
                    "heartbeat" => RelayPresenceActivity::Heartbeat,
                    _ => RelayPresenceActivity::Binary,
                };
                p.activity(room, role, peer, kind);
            }
            other => panic!("{ctx}: unknown op {other}"),
        }
        p.flush();
    }
    assert_requests(&calls.lock().unwrap(), &want["requests"], false, ctx);
    assert_eq!(
        Value::Array(logs.lock().unwrap().clone()),
        want["logs"],
        "{ctx}: logs"
    );
}

fn check_env(input: &Value, want: &Value, ctx: &str) {
    let env: HashMap<String, String> = input["env"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (logs, on_log) = log_sink();
    let res = relay_presence_from_env(
        &env,
        Box::new(Recorder::new(&json!({}), calls.clone())),
        Some(on_log),
    );
    if want.get("error").is_some() {
        let err = res
            .err()
            .unwrap_or_else(|| panic!("{ctx}: want error {}", want["message"]));
        assert_eq!(
            err.to_string(),
            want["message"].as_str().unwrap(),
            "{ctx}: message"
        );
        return;
    }
    let res = res.unwrap_or_else(|e| panic!("{ctx}: unexpected error {e}"));
    assert_eq!(
        res.summary,
        want["summary"].as_str().unwrap(),
        "{ctx}: summary"
    );
    assert_eq!(
        res.presence.is_some(),
        want["presence"].as_bool().unwrap(),
        "{ctx}: presence"
    );
    if let (Some(mut p), true) = (res.presence, input["run"].as_bool().unwrap()) {
        let host = json!({
            "uid": "host-uid", "email": "host@example.test", "admin": true, "premium": false,
            "effectivePremium": true, "userAgent": "HostAgent raw-secret-user-agent"
        });
        p.host_started("env-room", &principal(&host));
        p.flush();
        assert_requests(&calls.lock().unwrap(), &want["requests"], true, ctx);
        assert_eq!(
            Value::Array(logs.lock().unwrap().clone()),
            want["logs"],
            "{ctx}: logs"
        );
    }
}

/// Replays every case and reports all mismatches together (each mismatch panics inside its own case).
pub fn run(cases: &[Value]) {
    let mut seen = HashMap::<&str, usize>::new();
    let mut failed = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let f = case["fn"].as_str().expect("fn");
        *seen.entry(f).or_default() += 1;
        let ctx = format!(
            "relay_presence {f} case {i} ({})",
            case["name"].as_str().unwrap_or("")
        );
        let (input, output) = (&case["input"], &case["output"]);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match f {
            "hashRelayRoomId" => assert_eq!(
                hash_relay_room_id(input.as_str().unwrap()),
                output.as_str().unwrap(),
                "{ctx}"
            ),
            "relayPresenceFromEnv" => check_env(input, output, &ctx),
            "presenceScript" => check_script(input, output, &ctx),
            other => panic!("{ctx}: unknown fn {other}"),
        }));
        if outcome.is_err() {
            failed.push(ctx);
        }
    }
    for f in ["hashRelayRoomId", "relayPresenceFromEnv", "presenceScript"] {
        assert!(
            seen.get(f).copied().unwrap_or(0) >= 10,
            "relay_presence: {f} needs at least 10 cases"
        );
    }
    assert!(
        failed.is_empty(),
        "{} relay_presence cases differ from the TS (details above):\n{}",
        failed.len(),
        failed.join("\n")
    );
}
