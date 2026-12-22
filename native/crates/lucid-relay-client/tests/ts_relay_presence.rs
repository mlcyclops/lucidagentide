//! Port of `desktop/collab/relay_presence.test.ts` (4 tests). The Rust port drains on `flush()` (API.md),
//! which every TS test already awaits after each hook. The fourth TS test also starts a real `relay_server`
//! WebSocket broker; that half is not portable here (see `tests/MAPPING_relay_presence.md`).
use lucid_relay_client::relay_presence::{
    FirestoreRelayPresence, FirestoreRelayPresenceConfig, OnLog, RelayPresenceActivity,
    RelayPresenceHooks, RelayPresencePrincipal, RelayPresenceRole, hash_relay_room_id,
    relay_presence_from_env,
};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

/// The TS `recordingTransport`: records every request; metadata answers with an ADC token, Firestore with `{}`.
struct Recording(Arc<Mutex<Vec<HttpRequest>>>);

impl Fetch for Recording {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        self.0
            .lock()
            .expect("request log lock poisoned")
            .push(req.clone());
        if req.url.starts_with("http://metadata.google.internal/") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "application/json".into())],
                body: json!({ "access_token": "ephemeral-adc-token", "expires_in": 3600 })
                    .to_string(),
            });
        }
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: "{}".into(),
        })
    }
}

struct Failing;

impl Fetch for Failing {
    fn fetch(&self, _req: &HttpRequest) -> Result<HttpResponse, String> {
        Err("transport unavailable".into())
    }
}

fn host() -> RelayPresencePrincipal {
    RelayPresencePrincipal {
        uid: "host-uid".into(),
        email: "host@example.test".into(),
        admin: true,
        premium: false,
        effective_premium: true,
        user_agent: "HostAgent raw-secret-user-agent".into(),
    }
}

fn guest() -> RelayPresencePrincipal {
    RelayPresencePrincipal {
        uid: "guest-uid".into(),
        email: "guest@example.test".into(),
        admin: false,
        premium: true,
        effective_premium: true,
        user_agent: "GuestAgent raw-secret-user-agent".into(),
    }
}

fn config(project_id: &str) -> FirestoreRelayPresenceConfig {
    FirestoreRelayPresenceConfig {
        project_id: project_id.into(),
        database_id: None,
        retention_days: None,
        max_pending_rooms: None,
        activity_throttle_ms: None,
        request_timeout_ms: None,
        metadata_token_url: None,
        firestore_url: None,
        now: None,
        on_log: None,
    }
}

fn header<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
    req.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// JS `decodeURIComponent` for well-formed input.
fn decode_uri_component(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("hex escape"));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("UTF-8")
}

/// `Date.parse` for the `YYYY-MM-DDTHH:MM:SS.mmmZ` form `toISOString` produces.
fn iso_ms(s: &str) -> i64 {
    let num = |range: std::ops::Range<usize>| {
        s[range.clone()]
            .parse::<i64>()
            .unwrap_or_else(|_| panic!("ISO timestamp {s}: bad number at {range:?}"))
    };
    let (y, m, day) = (num(0..4), num(5..7), num(8..10));
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    ((days * 24 + num(11..13)) * 60 + num(14..16)) * 60_000 + num(17..19) * 1000 + num(20..23)
}

fn collect_keys(v: &Value, keys: &mut Vec<String>) {
    match v {
        Value::Array(a) => a.iter().for_each(|e| collect_keys(e, keys)),
        Value::Object(o) => {
            for (k, e) in o {
                keys.push(k.clone());
                collect_keys(e, keys);
            }
        }
        _ => {}
    }
}

fn sorted_keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("object").keys().cloned().collect();
    k.sort();
    k
}

#[test]
fn ts_relay_presence_hashes_a_room_id_to_the_stable_prefixed_sha_256_document_id() {
    assert_eq!(
        hash_relay_room_id(""),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "1:1 port of one TS test; splitting it would diverge from the source being pinned"
)]
fn ts_relay_presence_serializes_only_the_exact_schema_and_records_lifecycle_transitions_with() {
    let now = Arc::new(AtomicI64::new(iso_ms("2026-07-17T12:00:00.000Z")));
    let clock_now = Arc::clone(&now);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let mut presence = FirestoreRelayPresence::new(
        FirestoreRelayPresenceConfig {
            database_id: Some("presence-db".into()),
            retention_days: Some(30.0),
            activity_throttle_ms: Some(30_000.0),
            now: Some(Arc::new(move || clock_now.load(Ordering::SeqCst))),
            ..config("test-project")
        },
        Box::new(Recording(Arc::clone(&requests))),
    )
    .expect("valid config");
    let raw_room_id = "raw-room-id-must-never-leave-memory";
    let tick = || {
        now.fetch_add(1_000, Ordering::SeqCst);
    };
    let firestore = |reqs: &[HttpRequest]| -> Vec<HttpRequest> {
        reqs.iter()
            .filter(|r| r.url.starts_with("https://firestore.googleapis.com/"))
            .cloned()
            .collect()
    };

    presence.host_started(raw_room_id, &host());
    presence.flush();
    tick();
    presence.guest_joined(raw_room_id, 7, &guest());
    presence.flush();
    tick();
    presence.activity(
        raw_room_id,
        RelayPresenceRole::Guest,
        7,
        RelayPresenceActivity::Heartbeat,
    );
    presence.flush();
    let writes_after_heartbeat = firestore(&requests.lock().unwrap()).len();
    tick();
    presence.activity(
        raw_room_id,
        RelayPresenceRole::Guest,
        7,
        RelayPresenceActivity::Heartbeat,
    );
    presence.flush();
    assert_eq!(
        firestore(&requests.lock().unwrap()).len(),
        writes_after_heartbeat
    );
    tick();
    presence.activity(
        raw_room_id,
        RelayPresenceRole::Guest,
        7,
        RelayPresenceActivity::Binary,
    );
    presence.flush();
    tick();
    presence.host_grace(raw_room_id);
    presence.flush();
    tick();
    presence.host_reclaimed(raw_room_id, &host());
    presence.flush();
    tick();
    presence.guest_left(raw_room_id, 7);
    presence.flush();
    tick();
    presence.host_closed(raw_room_id);
    presence.flush();

    let all = requests.lock().unwrap().clone();
    let firestore_requests = firestore(&all);
    let bodies: Vec<Value> = firestore_requests
        .iter()
        .map(|r| {
            serde_json::from_str(r.body.as_deref().expect("PATCH has a body")).expect("JSON body")
        })
        .collect();
    let statuses: Vec<&str> = bodies
        .iter()
        .map(|b| b["fields"]["status"]["stringValue"].as_str().unwrap())
        .collect();
    assert!(statuses.contains(&"grace"), "{statuses:?}");
    assert_eq!(statuses[statuses.len() - 2], "active");
    assert_eq!(statuses[statuses.len() - 1], "closed");

    let last_request = firestore_requests.last().unwrap();
    let last_body = bodies.last().unwrap();
    let fields = &last_body["fields"];
    assert_eq!(
        last_body.as_object().unwrap().keys().collect::<Vec<_>>(),
        vec!["fields"]
    );
    assert_eq!(
        sorted_keys(fields),
        [
            "closedAt",
            "createdAt",
            "expireAt",
            "geo",
            "guestActiveCount",
            "guestJoinCount",
            "guestPeakCount",
            "heartbeatCount",
            "host",
            "lastSeenAt",
            "participants",
            "status",
        ]
    );
    assert_eq!(
        sorted_keys(&fields["host"]["mapValue"]["fields"]),
        ["admin", "effectivePremium", "email", "premium", "uid"]
    );
    assert_eq!(
        sorted_keys(&fields["participants"]["arrayValue"]["values"][0]["mapValue"]["fields"]),
        [
            "admin",
            "effectivePremium",
            "email",
            "joinedAt",
            "lastSeenAt",
            "leftAt",
            "premium",
            "role",
            "uid"
        ]
    );
    assert_eq!(fields["status"]["stringValue"], "closed");
    assert_eq!(fields["guestActiveCount"]["integerValue"], "0");
    assert_eq!(fields["guestPeakCount"]["integerValue"], "1");
    assert_eq!(fields["guestJoinCount"]["integerValue"], "1");
    assert_eq!(fields["heartbeatCount"]["integerValue"], "1");
    assert_eq!(
        fields["geo"],
        json!({ "mapValue": { "fields": { "status": { "stringValue": "unavailable" } } } })
    );
    assert_eq!(
        iso_ms(fields["expireAt"]["timestampValue"].as_str().unwrap())
            - iso_ms(fields["closedAt"]["timestampValue"].as_str().unwrap()),
        30 * 24 * 60 * 60 * 1000
    );

    let serialized = last_body.to_string();
    for raw in [
        raw_room_id,
        host().user_agent.as_str(),
        guest().user_agent.as_str(),
    ] {
        assert!(!serialized.contains(raw), "body leaks {raw}");
    }
    let forbidden = [
        "roomId",
        "ip",
        "link",
        "key",
        "writeToken",
        "prompt",
        "content",
        "ciphertext",
    ];
    let mut keys = Vec::new();
    collect_keys(last_body, &mut keys);
    for k in &keys {
        assert!(!forbidden.contains(&k.as_str()), "forbidden key {k}");
    }
    assert!(
        decode_uri_component(&last_request.url).contains(&format!(
            "/remote_sessions/{}",
            hash_relay_room_id(raw_room_id)
        )),
        "{}",
        last_request.url
    );
    assert!(!last_request.url.contains(raw_room_id));
    assert_eq!(last_request.method, "PATCH");
    assert_eq!(
        header(last_request, "authorization"),
        Some("Bearer ephemeral-adc-token")
    );

    let metadata_request = all
        .iter()
        .find(|r| r.url.starts_with("http://metadata.google.internal/"))
        .expect("token fetch");
    assert_eq!(header(metadata_request, "Metadata-Flavor"), Some("Google"));
}

#[test]
fn ts_relay_presence_keeps_telemetry_off_by_default() {
    let r = relay_presence_from_env(&HashMap::new(), Box::new(Failing), None)
        .expect("off is not an error");
    assert!(r.presence.is_none());
    assert_eq!(r.summary, "relay telemetry: off");
}

#[test]
fn ts_relay_presence_swallows_firestore_adc_failures_so_authenticated_admission_and_the_socke() {
    // Portable half: the presence writer behind a dead transport never surfaces the failure to its caller
    // and reports exactly one aggregate after the drain. The relay_server half (a real WebSocket host is
    // admitted with auth-ok and its socket stays OPEN) needs relay_server.ts and is not ported.
    let aggregates = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&aggregates);
    let on_log: OnLog = Box::new(move |_message: &str, detail: Option<&Value>| {
        sink.lock()
            .expect("aggregate sink lock poisoned")
            .push(detail.cloned().unwrap_or(Value::Null));
    });
    let mut presence = FirestoreRelayPresence::new(
        FirestoreRelayPresenceConfig {
            request_timeout_ms: Some(100.0),
            on_log: Some(on_log),
            ..config("test-project")
        },
        Box::new(Failing),
    )
    .expect("valid config");
    // What relay_server does on the host's auth-ok: hostStarted with the verified principal
    // (effectivePremium = premium || admin), then the test awaits flush().
    let principal = RelayPresencePrincipal {
        user_agent: String::new(),
        ..host()
    };
    presence.host_started("fail-soft-room", &principal);
    presence.flush();
    assert_eq!(
        *aggregates.lock().unwrap(),
        vec![json!({ "failedWrites": 1, "droppedWrites": 0 })]
    );
    // The socket close: relay_server reports hostClosed; the TS asserts nothing after it, only that it
    // completes (fail-soft).
    presence.host_closed("fail-soft-room");
    presence.flush();
}
