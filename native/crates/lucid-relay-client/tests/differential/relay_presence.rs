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
        self.calls
            .lock()
            .expect("calls lock poisoned")
            .push(req.clone());
        let mut next = self.next.lock().expect("reply cursor lock poisoned");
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
            return Err(msg.as_str().expect("fixture throw is a string").to_string());
        }
        let status = reply.get("status").and_then(Value::as_u64).unwrap_or(200);
        Ok(HttpResponse {
            status: u16::try_from(status).expect("fixture status fits in u16"),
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
    let sink = Arc::clone(&logs);
    let on_log: OnLog = Box::new(move |message: &str, detail: Option<&Value>| {
        sink.lock()
            .expect("log sink lock poisoned")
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
    let num = |p: &str| {
        p.parse::<i64>()
            .unwrap_or_else(|_| panic!("ISO timestamp {s}: bad number {p}"))
    };
    let mut date_parts = date.split('-').map(num);
    let next = |parts: &mut dyn Iterator<Item = i64>| {
        parts
            .next()
            .unwrap_or_else(|| panic!("ISO timestamp {s}: missing field"))
    };
    let (y, m, day) = (
        sign * next(&mut date_parts),
        next(&mut date_parts),
        next(&mut date_parts),
    );
    let clock = time.trim_end_matches('Z');
    let (hms, ms) = clock.split_once('.').unwrap_or((clock, "0"));
    let mut time_parts = hms.split(':').map(num);
    let (hh, mm, ss) = (
        next(&mut time_parts),
        next(&mut time_parts),
        next(&mut time_parts),
    );
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + hh) * 60 + mm) * 60_000 + ss * 1000 + num(ms)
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

/// How request bodies are compared: exactly, or with every `timestampValue` masked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Timestamps {
    Exact,
    Masked,
}

fn request_json(r: &HttpRequest, timestamps: Timestamps) -> Value {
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
    let expire_delta = (timestamps == Timestamps::Masked && !body.is_null()).then(|| {
        let f = &body["fields"];
        let ts = |k: &str| {
            iso_ms(
                f[k]["timestampValue"]
                    .as_str()
                    .unwrap_or_else(|| panic!("request body field {k} has no timestampValue")),
            )
        };
        ts("expireAt") - ts("lastSeenAt")
    });
    let mut out = json!({
        "url": r.url,
        "method": r.method,
        "headers": headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "body": match timestamps { Timestamps::Masked => mask(&body), Timestamps::Exact => body },
        "timeoutMs": r.timeout_ms,
    });
    if let Some(delta) = expire_delta {
        out["expireDeltaMs"] = json!(delta);
    }
    out
}

fn assert_requests(calls: &[HttpRequest], want: &Value, timestamps: Timestamps, ctx: &str) {
    let want = want
        .as_array()
        .unwrap_or_else(|| panic!("{ctx}: want.requests is not an array"));
    for (i, (got, w)) in calls.iter().zip(want).enumerate() {
        let got = request_json(got, timestamps);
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
    let text = |k: &str| {
        p[k].as_str()
            .unwrap_or_else(|| panic!("principal.{k} is not a string: {p}"))
            .to_string()
    };
    let flag = |k: &str| {
        p[k].as_bool()
            .unwrap_or_else(|| panic!("principal.{k} is not a bool: {p}"))
    };
    RelayPresencePrincipal {
        uid: text("uid"),
        email: text("email"),
        admin: flag("admin"),
        premium: flag("premium"),
        effective_premium: flag("effectivePremium"),
        user_agent: text("userAgent"),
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

/// The `FirestoreRelayPresenceConfig` a `presenceScript` case describes.
fn script_config(
    c: &Value,
    clock: Clock,
    on_log: OnLog,
    ctx: &str,
) -> FirestoreRelayPresenceConfig {
    let s = |k: &str| c[k].as_str().map(str::to_string);
    FirestoreRelayPresenceConfig {
        project_id: c["projectId"]
            .as_str()
            .unwrap_or_else(|| panic!("{ctx}: config.projectId is not a string"))
            .to_string(),
        database_id: s("databaseId"),
        retention_days: num(&c["retentionDays"]),
        max_pending_rooms: c["maxPendingRooms"].as_u64().map(|n| {
            usize::try_from(n)
                .unwrap_or_else(|_| panic!("{ctx}: maxPendingRooms {n} overflows usize"))
        }),
        activity_throttle_ms: num(&c["activityThrottleMs"]),
        request_timeout_ms: num(&c["requestTimeoutMs"]),
        metadata_token_url: s("metadataTokenUrl"),
        firestore_url: s("firestoreUrl"),
        now: Some(clock),
        on_log: Some(on_log),
    }
}

fn check_script(input: &Value, want: &Value, ctx: &str) {
    let now =
        Arc::new(AtomicI64::new(input["start"].as_i64().unwrap_or_else(
            || panic!("{ctx}: input.start is not an integer"),
        )));
    let clock_now = Arc::clone(&now);
    let clock: Clock = Arc::new(move || clock_now.load(Ordering::SeqCst));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (logs, on_log) = log_sink();
    let config = script_config(&input["config"], clock, on_log, ctx);
    let presence = FirestoreRelayPresence::new(
        config,
        Box::new(Recorder::new(&input["responses"], Arc::clone(&calls))),
    );
    let mut p = match (presence, want.get("error").is_some()) {
        (Err(e), true) => {
            assert_eq!(
                e.to_string(),
                want["message"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{ctx}: want.message missing")),
                "{ctx}: message"
            );
            return;
        }
        (Ok(_), true) => panic!("{ctx}: want error {}", want["message"]),
        (Err(e), false) => panic!("{ctx}: unexpected error {e}"),
        (Ok(p), false) => p,
    };
    let script = input["script"]
        .as_array()
        .unwrap_or_else(|| panic!("{ctx}: input.script is not an array"));
    for op in script {
        let room = op["room"].as_str().unwrap_or("");
        let peer = op["peer"].as_u64().unwrap_or(0);
        let peer =
            u32::try_from(peer).unwrap_or_else(|_| panic!("{ctx}: peer {peer} overflows u32"));
        let field = |k: &str| {
            op[k]
                .as_str()
                .unwrap_or_else(|| panic!("{ctx}: op.{k} is not a string: {op}"))
        };
        match field("op") {
            "advance" => {
                now.fetch_add(
                    op["ms"]
                        .as_i64()
                        .unwrap_or_else(|| panic!("{ctx}: advance.ms is not an integer: {op}")),
                    Ordering::SeqCst,
                );
                continue;
            }
            "hostStarted" => p.host_started(room, &principal(&op["principal"])),
            "hostReclaimed" => p.host_reclaimed(room, &principal(&op["principal"])),
            "hostGrace" => p.host_grace(room),
            "hostClosed" => p.host_closed(room),
            "guestJoined" => p.guest_joined(room, peer, &principal(&op["principal"])),
            "guestLeft" => p.guest_left(room, peer),
            "activity" => {
                let role = match field("role") {
                    "host" => RelayPresenceRole::Host,
                    _ => RelayPresenceRole::Guest,
                };
                let kind = match field("kind") {
                    "heartbeat" => RelayPresenceActivity::Heartbeat,
                    _ => RelayPresenceActivity::Binary,
                };
                p.activity(room, role, peer, kind);
            }
            other => panic!("{ctx}: unknown op {other}"),
        }
        p.flush();
    }
    assert_requests(
        &calls.lock().expect("calls lock poisoned"),
        &want["requests"],
        Timestamps::Exact,
        ctx,
    );
    assert_eq!(
        Value::Array(logs.lock().expect("log sink lock poisoned").clone()),
        want["logs"],
        "{ctx}: logs"
    );
}

fn check_env(input: &Value, want: &Value, ctx: &str) {
    let env: HashMap<String, String> = input["env"]
        .as_object()
        .unwrap_or_else(|| panic!("{ctx}: input.env is not an object"))
        .iter()
        .map(|(k, v)| {
            let v = v
                .as_str()
                .unwrap_or_else(|| panic!("{ctx}: env {k} is not a string"));
            (k.clone(), v.to_string())
        })
        .collect();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (logs, on_log) = log_sink();
    let res = relay_presence_from_env(
        &env,
        Box::new(Recorder::new(&json!({}), Arc::clone(&calls))),
        Some(on_log),
    );
    if want.get("error").is_some() {
        let err = res
            .err()
            .unwrap_or_else(|| panic!("{ctx}: want error {}", want["message"]));
        assert_eq!(
            err.to_string(),
            want["message"]
                .as_str()
                .unwrap_or_else(|| panic!("{ctx}: want.message missing")),
            "{ctx}: message"
        );
        return;
    }
    let res = res.unwrap_or_else(|e| panic!("{ctx}: unexpected error {e}"));
    assert_eq!(
        res.summary,
        want["summary"]
            .as_str()
            .unwrap_or_else(|| panic!("{ctx}: want.summary missing")),
        "{ctx}: summary"
    );
    assert_eq!(
        res.presence.is_some(),
        want["presence"]
            .as_bool()
            .unwrap_or_else(|| panic!("{ctx}: want.presence missing")),
        "{ctx}: presence"
    );
    let run = input["run"]
        .as_bool()
        .unwrap_or_else(|| panic!("{ctx}: input.run is not a bool"));
    if let (Some(mut p), true) = (res.presence, run) {
        let host = json!({
            "uid": "host-uid", "email": "host@example.test", "admin": true, "premium": false,
            "effectivePremium": true, "userAgent": "HostAgent raw-secret-user-agent"
        });
        p.host_started("env-room", &principal(&host));
        p.flush();
        assert_requests(
            &calls.lock().expect("calls lock poisoned"),
            &want["requests"],
            Timestamps::Masked,
            ctx,
        );
        assert_eq!(
            Value::Array(logs.lock().expect("log sink lock poisoned").clone()),
            want["logs"],
            "{ctx}: logs"
        );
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
            "relay_presence {f} case {i} ({})",
            case["name"].as_str().unwrap_or("")
        );
        let (input, output) = (&case["input"], &case["output"]);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match f {
            "hashRelayRoomId" => assert_eq!(
                hash_relay_room_id(
                    input
                        .as_str()
                        .unwrap_or_else(|| panic!("{ctx}: input is not a string"))
                ),
                output
                    .as_str()
                    .unwrap_or_else(|| panic!("{ctx}: output is not a string")),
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
