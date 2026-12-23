// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/meetings_hub.test.ts`, plus the port's own edge cases (`char_*`). Fake tokens only.
//! The TS file runs a `Bun.serve` fake Hub; here the same routes answer through the `HubTransport` seam.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hmac::{Hmac, Mac};
use lucid_vault::meetings_hub::*;
use lucid_vault::secret_fallback::HostEnv;
use serde_json::{Value, json};
use sha2::Sha256;

const PORT: u16 = 6123;
const FILE: &str = "2026-09-18_14-05_zoom.json.enc";

fn row() -> Value {
    json!({"filename": FILE, "date": "2026-09-18 14:05", "app": "zoom", "title": "Pricing sync",
        "duration": "42m", "todos": 2, "has_video": true})
}

fn todo_id() -> String {
    "a".repeat(40)
}

fn todo() -> Value {
    json!({"todo": "Operator to draft the pricing page", "meeting_date": "2026-09-18 14:05", "app": "zoom",
        "meeting_file": FILE, "id": todo_id(), "done": false})
}

/// What the fake Hub does, and what it saw.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches of the fake"
)]
struct State {
    locked: bool,
    revoked: bool,
    todos_fail: bool,
    hits: u32,
    seen_auth: Vec<String>,
    claim_auth: Option<String>,
    claimed: bool,
    marked: Option<(String, bool)>,
    hello_key: String,
    hello_status: u16,
    timeouts: Vec<Duration>,
    /// A second listener that only proves itself.
    replacement: Option<(u16, String)>,
}

impl Default for State {
    fn default() -> Self {
        State {
            locked: false,
            revoked: false,
            todos_fail: false,
            hits: 0,
            seen_auth: Vec::new(),
            claim_auth: None,
            claimed: false,
            marked: None,
            hello_key: "f".repeat(64),
            hello_status: 200,
            timeouts: Vec::new(),
            replacement: None,
        }
    }
}

struct FakeHub {
    port: u16,
    state: Mutex<State>,
}

impl FakeHub {
    fn new(port: u16) -> Arc<FakeHub> {
        Arc::new(FakeHub {
            port,
            state: Mutex::default(),
        })
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().expect("state"));
    }
    fn get<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        f(&self.state.lock().expect("state"))
    }
}

fn origin(port: u16) -> String {
    if port == 80 {
        "http://127.0.0.1".into()
    } else {
        format!("http://127.0.0.1:{port}")
    }
}

fn proof(key: &str, port: u16, nonce: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("any key length");
    mac.update(format!("lucid-hub-hello|{port}|{nonce}").as_bytes());
    let mut hex = String::new();
    for b in mac.finalize().into_bytes() {
        write!(hex, "{b:02x}").expect("writing to a String");
    }
    hex
}

#[expect(clippy::unnecessary_wraps, reason = "the transport's signature")]
fn reply(status: u16, body: &Value) -> Result<HubResponse, HubTransportError> {
    Ok(HubResponse {
        status,
        body: body.to_string().into_bytes(),
    })
}

impl HubTransport for FakeHub {
    fn send(&self, req: &HubRequest) -> Result<HubResponse, HubTransportError> {
        let mut s = self.state.lock().expect("state");
        s.timeouts.push(req.timeout);
        // An HTTP client sends `:80` and no port to the same listener.
        let url = req.url.replacen("127.0.0.1:80/", "127.0.0.1/", 1);
        if let Some((port, key)) = &s.replacement
            && let Some(nonce) = url.strip_prefix(&format!("{}/ext/hello?nonce=", origin(*port)))
        {
            return reply(200, &json!({"proof": proof(key, *port, nonce)}));
        }
        let Some(path) = url
            .strip_prefix(&origin(self.port))
            .filter(|p| p.starts_with('/'))
        else {
            return Err(HubTransportError);
        };
        let path = path.split_once('?').map_or(path, |(p, _)| p);
        let auth = req
            .headers
            .iter()
            .find(|(name, _)| *name == "authorization")
            .map(|(_, v)| v.clone());
        s.hits += 1;
        if req.method == HubMethod::Head && path == "/" {
            return reply(501, &Value::Null); // the real Hub has no do_HEAD
        }
        if path == "/ext/hello" {
            let nonce = req.url.split_once("nonce=").expect("nonce").1;
            return reply(
                s.hello_status,
                &json!({"v": 1, "proof": proof(&s.hello_key, self.port, nonce)}),
            );
        }
        if path == "/ext/pair/claim" {
            s.claimed = true;
            s.claim_auth = auth;
            return reply(
                200,
                &json!({"token": "hub-bearer-token", "token_id": "abcd1234"}),
            );
        }
        if let Some(auth) = &auth {
            s.seen_auth.push(format!("{path}:{auth}"));
        }
        if s.revoked {
            return reply(401, &json!({"error": "not paired"}));
        }
        let locked = s.locked;
        match path {
            "/ext/meetings" => {
                let mut r = row();
                if locked {
                    r["title"] = json!("Zoom Meeting");
                    r["duration"] = Value::Null;
                    r["todos"] = json!(0);
                }
                reply(
                    200,
                    &json!({"locked": locked, "total": 1, "limit": 50, "offset": 0, "rows": [r]}),
                )
            }
            "/ext/todos" if s.todos_fail => {
                reply(500, &json!({"error": "todo ledger unavailable"}))
            }
            "/ext/todos" => {
                let todos = if locked { vec![] } else { vec![todo()] };
                reply(200, &json!({"locked": locked, "todos": todos}))
            }
            "/ext/premeeting" => {
                let next = if locked {
                    Value::Null
                } else {
                    json!({"subject": "Board review", "start": "2026-09-22T09:00:00"})
                };
                reply(
                    200,
                    &json!({"enabled": true, "vault_unlocked": !locked, "next_event": next}),
                )
            }
            "/ext/meeting/locked.json.enc" => reply(403, &json!({"error": "vault locked"})),
            "/ext/meeting/missing.json.enc" => reply(404, &json!({"error": "meeting not found"})),
            "/ext/todos/mark" if req.method == HubMethod::Post => {
                let body: Value =
                    serde_json::from_str(req.body.as_deref().expect("body")).expect("json");
                let done = body["done"].as_bool().expect("done");
                s.marked = Some((body["id"].as_str().expect("id").to_owned(), done));
                let mut t = todo();
                t["done"] = json!(done);
                reply(200, &json!({"ok": true, "todo": t}))
            }
            p if p == format!("/ext/meeting/{FILE}") => {
                // The real Hub's record carries no filename key: the requested name is the id.
                let meeting = if locked {
                    Value::Null
                } else {
                    json!({"app": "zoom", "start_time": "2026-09-18T14:05:00", "end_time": "2026-09-18T14:47:00",
                        "notes": "## Decisions\n- Ship it\n", "todos": ["Operator to draft the pricing page"],
                        "metadata": {"window_title": "Pricing sync"}, "has_video": true})
                };
                reply(200, &json!({"locked": locked, "meeting": meeting}))
            }
            _ => reply(404, &json!({"error": "not found"})),
        }
    }
}

/// An endpoint file path of this test's own, removed afterwards.
struct Endpoint(PathBuf);

impl Endpoint {
    fn new() -> Endpoint {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("meetings-hub-{}-{n}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Endpoint(path)
    }
    fn write(&self, port: u16, key: &str) {
        let body = json!({"v": 1, "port": port, "pid": 4242, "key": key, "started": "2026-12-03T21:00:00Z"});
        std::fs::write(&self.0, body.to_string()).expect("endpoint file");
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The environment: `LUCID_MEETING_HUB_URL` when given, and never the real endpoint file of this machine.
fn env(url: Option<&str>, endpoint: &Endpoint) -> HostEnv {
    let mut env = HashMap::new();
    env.insert(
        "LUCID_MEETING_HUB_ENDPOINT".into(),
        endpoint.0.to_str().expect("utf-8").into(),
    );
    if let Some(url) = url {
        env.insert("LUCID_MEETING_HUB_URL".into(), url.into());
    }
    HostEnv {
        env,
        home: "/nonexistent".into(),
        platform: "linux".into(),
    }
}

/// A fake Hub addressed by URL, and the client for it.
struct Setup {
    fake: Arc<FakeHub>,
    hub: MeetingHub,
    _endpoint: Endpoint,
}

fn setup_url(url: &str, token: &str) -> Setup {
    let fake = FakeHub::new(PORT);
    let endpoint = Endpoint::new();
    let hub = MeetingHub::new(
        Arc::<FakeHub>::clone(&fake),
        env(Some(url), &endpoint),
        token,
    );
    Setup {
        fake,
        hub,
        _endpoint: endpoint,
    }
}

fn setup(token: &str) -> Setup {
    setup_url(&origin(PORT), token)
}

fn paired() -> Setup {
    setup("hub-bearer-token")
}

fn query() -> MeetingsQuery {
    MeetingsQuery::default()
}

#[test]
fn ts_meetings_hub_normalizers_a_row_with_no_filename_is_dropped() {
    let mut blank = row();
    blank["filename"] = json!("");
    let page = normalize_meetings_page(
        &json!({"locked": false, "total": 2, "limit": 50, "offset": 0, "rows": [row(), blank]}),
    );
    assert_eq!(page.rows.len(), 1);
    assert_eq!(
        serde_json::to_value(&page.rows[0]).expect("json"),
        json!({"filename": FILE, "date": "2026-09-18 14:05", "app": "zoom", "title": "Pricing sync",
            "duration": "42m", "todos": 2, "hasVideo": true})
    );
}

#[test]
fn ts_meetings_hub_normalizers_junk_in_place_of_a_page_yields_an_empty_unlocked_page() {
    assert_eq!(
        serde_json::to_value(normalize_meetings_page(&Value::Null)).expect("json"),
        json!({"locked": false, "total": 0, "limit": 0, "offset": 0, "rows": []})
    );
    assert_eq!(
        normalize_meetings_page(&json!({"rows": "nope"})).rows.len(),
        0
    );
}

#[test]
fn ts_meetings_hub_normalizers_the_detail_record_has_no_filename_key_so_the_requested_name_is_the_id()
 {
    let d = normalize_meeting_detail(
        &json!({"locked": false, "meeting": {"app": "zoom", "metadata": {"window_title": "Pricing sync"}, "todos": ["x"]}}),
        "asked-for.json.enc",
    );
    let m = d.meeting.expect("meeting");
    assert_eq!(m.filename, "asked-for.json.enc");
    assert_eq!(m.title, "Pricing sync");
}

#[test]
fn ts_meetings_hub_normalizers_a_record_with_no_window_title_falls_back_to_the_app() {
    let d = normalize_meeting_detail(
        &json!({"locked": false, "meeting": {"app": "teams"}}),
        "f.json.enc",
    );
    let m = d.meeting.expect("meeting");
    assert_eq!(m.title, "teams Meeting");
    assert_eq!(m.todos.len(), 0);
}

#[test]
fn ts_meetings_hub_normalizers_a_todo_with_no_stable_id_is_dropped() {
    let mut blank = todo();
    blank["id"] = json!("");
    let t = normalize_todos(&json!({"locked": false, "todos": [todo(), blank]}));
    assert_eq!(t.todos.len(), 1);
}

#[test]
fn ts_meetings_hub_normalizers_an_upcoming_event_with_no_subject_is_not_an_upcoming_event() {
    assert_eq!(
        normalize_upcoming(&json!({"next_event": {"subject": "", "start": "x"}})),
        None
    );
    assert_eq!(normalize_upcoming(&json!({"next_event": null})), None);
    let up = normalize_upcoming(
        &json!({"next_event": {"subject": "Board review", "start": "2026-09-22T09:00:00"}}),
    )
    .expect("event");
    assert_eq!(
        (up.subject.as_str(), up.start.as_str()),
        ("Board review", "2026-09-22T09:00:00")
    );
}

#[test]
fn ts_meetings_hub_probe_a_live_hub_answers_even_though_it_has_no_do_head() {
    assert!(setup("").hub.probe_hub(HUB_PROBE_TIMEOUT));
}

#[test]
fn ts_meetings_hub_probe_a_closed_port_reports_not_installed_with_the_probe_budget() {
    let s = setup_url("http://127.0.0.1:1", "");
    let endpoint = Endpoint::new();
    let resolved = resolve_hub(&env(Some("http://127.0.0.1:1"), &endpoint));
    let HubResolution::Hub(target) = resolved else {
        panic!("a target, got {resolved:?}");
    };
    assert_eq!(
        (target.origin.as_str(), target.port, target.key),
        ("http://127.0.0.1:1", 1, None)
    );
    assert!(!s.hub.probe_hub(HUB_PROBE_TIMEOUT));
    assert_eq!(
        s.fake.get(|f| f.timeouts.clone()),
        [Duration::from_millis(300)]
    );
}

#[test]
fn ts_meetings_hub_origin_unset_means_the_default_hub_and_loopback_http_is_accepted_on_any_port() {
    let endpoint = Endpoint::new();
    let target = |url: Option<&str>| match resolve_hub(&env(url, &endpoint)) {
        HubResolution::Hub(t) => (t.origin, t.port, t.key),
        other => panic!("{url:?}: {other:?}"),
    };
    assert_eq!(target(None), ("http://127.0.0.1:5123".into(), 5123, None));
    for (raw, origin, port) in [
        ("http://127.0.0.1:6123", "http://127.0.0.1:6123", 6123),
        ("http://localhost:6123/", "http://localhost:6123", 6123),
        ("http://[::1]:6123", "http://[::1]:6123", 6123),
        ("http://127.0.0.1", "http://127.0.0.1", 80),
    ] {
        assert_eq!(target(Some(raw)), (origin.into(), port, None), "{raw}");
    }
}

#[test]
fn ts_meetings_hub_origin_any_other_scheme_host_credentials_or_path_is_refused() {
    let endpoint = Endpoint::new();
    for raw in [
        "https://127.0.0.1:5123",
        "http://meetings.example.com:5123",
        "http://127.0.0.2:5123",
        "http://127.0.0.1.example.com:5123",
        "http://user:pw@127.0.0.1:5123",
        "http://127.0.0.1:5123/hub",
        "file:///C:/hub",
        "not a url",
    ] {
        let resolved = resolve_hub(&env(Some(raw), &endpoint));
        assert!(
            matches!(resolved, HubResolution::Refused),
            "{raw}: {resolved:?}"
        );
    }
}

#[test]
fn ts_meetings_hub_origin_a_refused_origin_is_contacted_by_nothing() {
    let s = setup_url(&format!("{}/prefix", origin(PORT)), "hub-bearer-token");
    let v = s.hub.meetings_view(&query());
    assert!(!v.installed);
    assert_eq!(v.rows.len(), 0);
    assert_eq!(v.error.as_deref(), Some(HUB_URL_REFUSED));
    assert_eq!(v.dashboard_url, None);
    assert!(!s.hub.probe_hub(HUB_PROBE_TIMEOUT));
    let mark = s.hub.mark_todo(&todo_id(), true);
    assert_eq!(
        (mark.ok, mark.error.as_deref()),
        (false, Some(HUB_URL_REFUSED))
    );
    let detail = s.hub.meeting_detail(FILE);
    assert_eq!(
        (detail.ok, detail.error.as_deref()),
        (false, Some(HUB_URL_REFUSED))
    );
    let claim = s.hub.claim_pairing("123456");
    assert_eq!(
        (claim.ok, claim.error.as_deref()),
        (false, Some(HUB_URL_REFUSED))
    );
    assert_eq!(s.fake.get(|f| (f.hits, f.timeouts.len())), (0, 0));
}

const KEY: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

#[test]
fn ts_meetings_hub_endpoint_the_file_names_the_port_and_key_and_anything_malformed_is_no_file() {
    let good =
        parse_hub_endpoint(&json!({"v": 1, "port": 50123, "pid": 1, "key": KEY}).to_string())
            .expect("parses");
    assert_eq!((good.port, good.key.as_str()), (50123, KEY));
    for bad in [
        "not json".to_owned(),
        "null".to_owned(),
        json!({"v": 2, "port": 50123, "key": KEY}).to_string(),
        json!({"v": 1, "port": 0, "key": KEY}).to_string(),
        json!({"v": 1, "port": 70000, "key": KEY}).to_string(),
        json!({"v": 1, "port": 50123, "key": "short"}).to_string(),
        json!({"v": 1, "port": "50123", "key": KEY}).to_string(),
    ] {
        assert!(parse_hub_endpoint(&bad).is_none(), "{bad}");
    }
}

/// A client with no URL set, so the endpoint file decides.
fn by_endpoint(fake: &Arc<FakeHub>, endpoint: &Endpoint, token: &str) -> MeetingHub {
    MeetingHub::new(Arc::<FakeHub>::clone(fake), env(None, endpoint), token)
}

#[test]
fn ts_meetings_hub_endpoint_a_hub_that_proves_the_key_gets_the_bearer_on_the_port_its_file_names() {
    let fake = FakeHub::new(PORT);
    fake.set(|f| f.hello_key = KEY.into());
    let endpoint = Endpoint::new();
    endpoint.write(PORT, KEY);
    let HubResolution::Hub(t) = resolve_hub(&env(None, &endpoint)) else {
        panic!("a target");
    };
    assert_eq!(
        (t.origin, t.port, t.key.as_deref()),
        (origin(PORT), PORT, Some(KEY))
    );
    let v = by_endpoint(&fake, &endpoint, "hub-bearer-token").meetings_view(&query());
    assert_eq!((v.installed, v.paired, v.total), (true, true, 1.0));
    assert!(fake.get(|f| {
        f.seen_auth
            .contains(&"/ext/meetings:Bearer hub-bearer-token".to_owned())
    }));
}

#[test]
fn ts_meetings_hub_endpoint_port_80_proof_authorizes_reads_writes_pairing_and_probes() {
    let fake = FakeHub::new(80);
    fake.set(|f| f.hello_key = KEY.into());
    let endpoint = Endpoint::new();
    endpoint.write(80, KEY);
    let hub = by_endpoint(&fake, &endpoint, "hub-bearer-token");
    assert!(hub.probe_hub(HUB_PROBE_TIMEOUT));
    let v = hub.meetings_view(&query());
    assert_eq!((v.installed, v.paired, v.total), (true, true, 1.0));
    fake.set(|f| f.locked = true);
    let detail = hub.meeting_detail(FILE);
    assert_eq!((detail.ok, detail.locked), (true, true));
    assert!(hub.mark_todo(&todo_id(), true).ok);
    assert!(hub.claim_pairing("123456").ok);
    assert_eq!(fake.get(|f| f.claim_auth.clone()), None);
    let seen = fake.get(|f| f.seen_auth.clone());
    assert_eq!(seen.len(), 5);
    assert!(
        seen.iter().all(|s| s.ends_with(":Bearer hub-bearer-token")),
        "{seen:?}"
    );
}

#[test]
fn ts_meetings_hub_endpoint_replacement_after_resolution_cannot_prove_a_different_origin() {
    // The initially resolved listener cannot prove KEY; the replacement can. Resolving again for the
    // probe would vouch for the replacement and send the bearer to the unproven original.
    let fake = FakeHub::new(PORT);
    fake.set(|f| f.replacement = Some((PORT + 1, KEY.into())));
    let endpoint = Endpoint::new();
    endpoint.write(PORT, KEY);
    let reads = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&reads);
    let hub = by_endpoint(&fake, &endpoint, "hub-bearer-token").with_endpoint_reader(move |path| {
        let text = std::fs::read_to_string(path).ok();
        counted.fetch_add(1, Ordering::SeqCst);
        let body = json!({"v": 1, "port": PORT + 1, "key": KEY});
        std::fs::write(path, body.to_string()).expect("rewrite");
        text
    });
    let v = hub.meetings_view(&query());
    assert_eq!((v.installed, v.rows.len()), (false, 0));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(fake.get(|f| f.seen_auth.len()), 0);
}

#[test]
fn ts_meetings_hub_endpoint_a_listener_without_the_key_gets_no_bearer_and_no_pairing_code() {
    let fake = FakeHub::new(PORT);
    let endpoint = Endpoint::new();
    endpoint.write(PORT, KEY); // the fake holds a different key: the proof fails
    let hub = by_endpoint(&fake, &endpoint, "hub-bearer-token");
    assert!(!hub.probe_hub(HUB_PROBE_TIMEOUT));
    let v = hub.meetings_view(&query());
    assert_eq!((v.installed, v.rows.len()), (false, 0));
    assert_eq!(
        hub.meeting_detail(FILE).error.as_deref(),
        Some("unreachable")
    );
    assert_eq!(
        hub.mark_todo(&todo_id(), true).error.as_deref(),
        Some("unreachable")
    );
    assert_eq!(
        hub.claim_pairing("123456").error.as_deref(),
        Some("The Meeting Hub did not answer.")
    );
    assert_eq!(
        fake.get(|f| (f.seen_auth.len(), f.claimed, f.marked.clone())),
        (0, false, None)
    );
}

#[test]
fn ts_meetings_hub_endpoint_on_a_multi_session_host_with_no_file_nothing_is_contacted() {
    let fake = FakeHub::new(PORT);
    let endpoint = Endpoint::new();
    let mut host = env(None, &endpoint);
    host.env.insert("LUCID_SHARED_HOST".into(), "1".into());
    assert!(matches!(resolve_hub(&host), HubResolution::Absent));
    let hub = MeetingHub::new(Arc::<FakeHub>::clone(&fake), host, "hub-bearer-token");
    let v = hub.meetings_view(&query());
    assert_eq!((v.installed, v.error, v.dashboard_url), (false, None, None));
    assert!(!hub.probe_hub(HUB_PROBE_TIMEOUT));
    assert_eq!(
        hub.claim_pairing("123456").error.as_deref(),
        Some(HUB_NOT_FOUND)
    );
    assert_eq!(fake.get(|f| f.timeouts.len()), 0);
}

#[test]
fn ts_meetings_hub_states_no_hub_is_not_installed_and_not_an_error() {
    let v = setup_url("http://127.0.0.1:1", "")
        .hub
        .meetings_view(&query());
    assert_eq!((v.installed, v.rows.len(), v.error), (false, 0, None));
}

#[test]
fn ts_meetings_hub_states_hub_up_never_paired_is_unpaired_and_nothing_is_requested() {
    let s = setup("");
    let v = s.hub.meetings_view(&query());
    assert_eq!(
        (v.installed, v.paired, v.rows.len(), v.error),
        (true, false, 0, None)
    );
    assert_eq!(s.fake.get(|f| f.seen_auth.len()), 0);
    assert_eq!(v.dashboard_url, Some(format!("{}/", origin(PORT))));
}

#[test]
fn ts_meetings_hub_states_paired_but_locked_keeps_rows_and_reports_locked() {
    let s = paired();
    s.fake.set(|f| f.locked = true);
    let v = s.hub.meetings_view(&query());
    assert_eq!((v.installed, v.paired, v.locked), (true, true, true));
    assert_eq!(v.rows.len(), 1);
    assert_eq!(v.rows[0].title, "Zoom Meeting");
    assert_eq!(v.open_todos, Some(vec![]));
    assert_eq!(v.upcoming, None);
}

#[test]
fn ts_meetings_hub_reads_the_full_view_carries_rows_open_items_and_the_upcoming_event() {
    let s = paired();
    let v = s.hub.meetings_view(&MeetingsQuery {
        q: Some("pricing".into()),
        limit: Some(10.0),
        offset: Some(0.0),
    });
    assert_eq!(
        (v.installed, v.paired, v.locked, v.total),
        (true, true, false, 1.0)
    );
    assert_eq!(v.rows[0].filename, FILE);
    assert_eq!(v.open_todos.expect("todos")[0].id, todo_id());
    let up = v.upcoming.expect("event");
    assert_eq!(up.subject, "Board review");
    assert_eq!(v.dashboard_url, Some(format!("{}/", origin(PORT))));
}

#[test]
fn ts_meetings_hub_reads_a_failed_open_item_read_is_unknown_never_an_empty_list() {
    let s = paired();
    s.fake.set(|f| f.todos_fail = true);
    let v = s.hub.meetings_view(&query());
    assert_eq!(
        (v.installed, v.paired, v.locked, v.error),
        (true, true, false, None)
    );
    assert_eq!(v.rows.len(), 1);
    assert_eq!(v.open_todos, None);
}

#[test]
fn ts_meetings_hub_reads_every_content_route_presents_the_bearer() {
    let s = paired();
    s.hub.meetings_view(&query());
    let mut seen = s.fake.get(|f| f.seen_auth.clone());
    seen.sort();
    assert_eq!(
        seen,
        [
            "/ext/meetings:Bearer hub-bearer-token",
            "/ext/premeeting:Bearer hub-bearer-token",
            "/ext/todos:Bearer hub-bearer-token",
        ]
    );
}

#[test]
fn ts_meetings_hub_reads_a_revoked_token_reads_as_pair_again() {
    let s = setup("stale-token");
    s.fake.set(|f| f.revoked = true);
    let v = s.hub.meetings_view(&query());
    assert_eq!((v.installed, v.paired, v.error), (true, false, None));
}

/// The engine side of the next test, run in a process of its own.
#[cfg(unix)]
fn engine_like_child() {
    // SAFETY: this process runs one test on one thread (`--test-threads=1`); the harness's own thread only
    // waits for it, so nothing else reads or writes the environment.
    let token = unsafe { take_env_token() };
    let child = std::process::Command::new("sh")
        .args(["-c", "printf %s \"${LUCID_MEETING_HUB_TOKEN-undefined}\""])
        .output()
        .expect("sh");
    let fake = FakeHub::new(PORT);
    let endpoint = Endpoint::new();
    let v = MeetingHub::new(
        Arc::<FakeHub>::clone(&fake),
        env(Some(&origin(PORT)), &endpoint),
        &token,
    )
    .meetings_view(&query());
    let report = json!({
        "inEnv": std::env::var_os("LUCID_MEETING_HUB_TOKEN").is_some(),
        "child": String::from_utf8_lossy(&child.stdout),
        "paired": v.paired,
        "rows": v.rows.len(),
        "sent": fake.get(|f| f.seen_auth.contains(&"/ext/meetings:Bearer from-the-os-vault".to_owned())),
    });
    #[expect(clippy::print_stdout, reason = "the parent test reads this line")]
    {
        println!("ENGINE {report}");
    }
}

#[cfg(unix)]
#[test]
fn ts_meetings_hub_reads_the_vault_injected_bearer_authenticates_but_no_child_can_see_it() {
    const NAME: &str =
        "ts_meetings_hub_reads_the_vault_injected_bearer_authenticates_but_no_child_can_see_it";
    if std::env::var_os("LUCID_TEST_ENGINE_CHILD").is_some() {
        return engine_like_child();
    }
    let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args([NAME, "--exact", "--nocapture", "--test-threads=1"])
        .env("LUCID_TEST_ENGINE_CHILD", "1")
        .env("LUCID_MEETING_HUB_TOKEN", "from-the-os-vault")
        .output()
        .expect("child runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let report = stdout
        .split_once("ENGINE ")
        .expect("report")
        .1
        .lines()
        .next()
        .expect("line");
    assert_eq!(
        serde_json::from_str::<Value>(report).expect("json"),
        json!({"inEnv": false, "child": "undefined", "paired": true, "rows": 1, "sent": true})
    );
}

#[test]
fn ts_meetings_hub_reads_a_detail_fetch_resolves_notes_and_action_items() {
    let r = paired().hub.meeting_detail(FILE);
    assert!(r.ok);
    let m = r.meeting.expect("meeting");
    assert_eq!(m.filename, FILE);
    assert!(m.notes.contains("Ship it"));
    assert_eq!(m.todos, ["Operator to draft the pricing page"]);
}

#[test]
fn ts_meetings_hub_reads_a_locked_detail_is_reported_as_locked_with_no_meeting() {
    let s = paired();
    s.fake.set(|f| f.locked = true);
    let r = s.hub.meeting_detail(FILE);
    assert_eq!((r.ok, r.locked, r.meeting), (true, true, None));
}

#[test]
fn ts_meetings_hub_reads_an_unknown_meeting_surfaces_the_hubs_own_reason() {
    let r = paired().hub.meeting_detail("missing.json.enc");
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("meeting not found"))
    );
}

#[test]
fn ts_meetings_hub_reads_a_path_traversal_id_is_refused_before_it_reaches_the_hub() {
    let s = paired();
    let r = s.hub.meeting_detail("../../etc/passwd");
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("invalid meeting id"))
    );
    assert_eq!(s.fake.get(|f| f.seen_auth.len()), 0);
}

#[test]
fn ts_meetings_hub_write_marking_an_item_done_sends_its_id_and_reports_the_new_state() {
    let s = paired();
    let r = s.hub.mark_todo(&todo_id(), true);
    assert_eq!(s.fake.get(|f| f.marked.clone()), Some((todo_id(), true)));
    assert!(r.ok);
    assert!(r.todo.expect("todo").done);
}

#[test]
fn ts_meetings_hub_write_an_empty_id_never_reaches_the_hub() {
    let s = paired();
    let r = s.hub.mark_todo("  ", true);
    assert_eq!((r.ok, r.error.as_deref()), (false, Some("id required")));
    assert_eq!(s.fake.get(|f| f.timeouts.len()), 0);
}

#[test]
fn ts_meetings_hub_pairing_a_claimed_code_mints_a_token_adopts_it_and_sends_no_bearer() {
    let s = setup("");
    let r = s.hub.claim_pairing("123 456");
    assert_eq!(
        (r.ok, r.token.as_str(), r.error),
        (true, "hub-bearer-token", None)
    );
    assert_eq!(s.fake.get(|f| f.claim_auth.clone()), None);
    assert!(s.hub.paired());
}

#[test]
fn ts_meetings_hub_pairing_a_code_that_is_not_six_digits_is_refused_locally() {
    let s = setup("");
    assert!(!s.hub.claim_pairing("12345").ok);
    assert_eq!(s.fake.get(|f| f.timeouts.len()), 0);
    assert!(!s.hub.paired());
}

/// A transport that gives every request the same answer.
struct Fixed(u16, Vec<u8>);

impl HubTransport for Fixed {
    fn send(&self, req: &HubRequest) -> Result<HubResponse, HubTransportError> {
        // A HEAD reply has no body.
        let body = if req.method == HubMethod::Head {
            Vec::new()
        } else {
            self.1.clone()
        };
        Ok(HubResponse {
            status: self.0,
            body,
        })
    }
}

fn fixed(status: u16, body: &[u8]) -> MeetingHub {
    let endpoint = Endpoint::new();
    MeetingHub::new(
        Arc::new(Fixed(status, body.to_vec())),
        env(Some(&origin(PORT)), &endpoint),
        "hub-bearer-token",
    )
}

#[test]
fn char_meetings_hub_a_redirect_or_an_oversized_reply_is_unreachable() {
    let v = fixed(302, b"{}").meetings_view(&query());
    assert_eq!(v.error.as_deref(), Some("unreachable"));
    let big = vec![b' '; MAX_HUB_BODY + 1];
    assert_eq!(
        fixed(200, &big).meetings_view(&query()).error.as_deref(),
        Some("unreachable")
    );
}

#[test]
fn char_meetings_hub_the_error_text_follows_js_string() {
    for (body, expected) in [
        (&br#"{"error":5}"#[..], "5"),
        (br#"{"error":{"a":1}}"#, "[object Object]"),
        (br#"{"error":[1,null,"x"]}"#, "1,,x"),
        (br#"{"error":null}"#, "hub error 500"),
        (b"not json", "hub error 500"),
    ] {
        let v = fixed(500, body).meetings_view(&query());
        assert_eq!(v.error.as_deref(), Some(expected));
    }
}

#[test]
fn char_meetings_hub_a_lone_surrogate_in_a_title_does_not_fail_the_reply() {
    let body = br#"{"rows":[{"filename":"f","title":"a\ud800b"}]}"#;
    let v = fixed(200, body).meetings_view(&query());
    assert_eq!(v.rows.len(), 1);
    assert_eq!(v.rows[0].title, "a\u{fffd}b");
}

#[test]
fn char_meetings_hub_the_query_is_clamped_encoded_and_cut() {
    struct Urls(Mutex<Vec<String>>);
    impl HubTransport for Urls {
        fn send(&self, req: &HubRequest) -> Result<HubResponse, HubTransportError> {
            self.0.lock().expect("urls").push(req.url.clone());
            reply(200, &json!({}))
        }
    }
    let urls = Arc::new(Urls(Mutex::default()));
    let endpoint = Endpoint::new();
    let hub = MeetingHub::new(
        Arc::<Urls>::clone(&urls),
        env(Some(&origin(PORT)), &endpoint),
        "t",
    );
    let long = format!("  a b&c{} ", "x".repeat(300));
    for (limit, offset) in [
        (Some(999.0), Some(-3.0)),
        (Some(0.0), Some(2.9)),
        (Some(f64::NAN), None),
    ] {
        hub.meetings_view(&MeetingsQuery {
            limit,
            offset,
            q: Some(long.clone()),
        });
    }
    hub.meeting_detail("a b#%?.enc");
    let seen = urls.0.lock().expect("urls").clone();
    let q = format!("q=a+b%26c{}", "x".repeat(195));
    for expected in [
        "limit=200&offset=0",
        "limit=1&offset=2",
        "limit=NaN&offset=0",
    ] {
        let url = format!("{}/ext/meetings?{expected}&{q}", origin(PORT));
        assert!(seen.contains(&url), "{expected}: {seen:?}");
    }
    assert!(seen.contains(&format!("{}/ext/meeting/a%20b%23%25%3F.enc", origin(PORT))));
}

#[test]
fn char_meetings_hub_dot_segments_are_not_a_meeting_id() {
    let s = paired();
    for name in ["", "  ", ".", "..", "a\\b"] {
        assert_eq!(
            s.hub.meeting_detail(name).error.as_deref(),
            Some("invalid meeting id"),
            "{name:?}"
        );
    }
    assert_eq!(s.fake.get(|f| f.timeouts.len()), 0);
}

#[test]
fn char_meetings_hub_debug_never_prints_a_token_key_code_or_meeting_content() {
    let s = setup("sk-fake-PRINTME");
    let request = HubRequest {
        method: HubMethod::Post,
        url: "http://127.0.0.1/ext/pair/claim".into(),
        headers: vec![("authorization", "Bearer sk-fake-PRINTME".into())],
        body: Some("{\"code\":\"PRINTME\"}".into()),
        timeout: HUB_PROBE_TIMEOUT,
        max_body: MAX_HUB_BODY,
    };
    let response = HubResponse {
        status: 200,
        body: b"PRINTME".to_vec(),
    };
    let claim = s.hub.claim_pairing("123456");
    let endpoint = parse_hub_endpoint(&json!({"v": 1, "port": 1, "key": KEY}).to_string());
    let detail = normalize_meeting_detail(
        &json!({"meeting": {"notes": "PRINTME", "todos": ["PRINTME"], "metadata": {"window_title": "PRINTME"}}}),
        "f",
    );
    let shown = format!(
        "{:?} {request:?} {response:?} {claim:?} {endpoint:?} {detail:?}",
        s.hub
    );
    for secret in ["PRINTME", "hub-bearer-token", KEY] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

/// Runs the test `name` again in a process of its own with `envs` set, marked by `LUCID_TEST_ENV_CHILD`.
#[cfg(unix)]
fn run_alone(name: &str, envs: &[(&str, &std::ffi::OsStr)]) {
    let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env("LUCID_TEST_ENV_CHILD", "1")
        .envs(envs.iter().copied())
        .output()
        .expect("child runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{stdout}{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn char_meetings_hub_a_url_that_is_not_utf8_is_refused_not_unset() {
    use std::os::unix::ffi::OsStrExt as _;
    if std::env::var_os("LUCID_TEST_ENV_CHILD").is_some() {
        assert_eq!(resolve_hub(&HostEnv::current()), HubResolution::Refused);
        return;
    }
    run_alone(
        "char_meetings_hub_a_url_that_is_not_utf8_is_refused_not_unset",
        &[
            (
                "LUCID_MEETING_HUB_URL",
                std::ffi::OsStr::from_bytes(b"http://127.0.0.1:6123/\xff"),
            ),
            (
                "LUCID_MEETING_HUB_ENDPOINT",
                "/nonexistent/hub.json".as_ref(),
            ),
        ],
    );
}

#[cfg(unix)]
#[test]
fn char_meetings_hub_an_environment_snapshot_never_holds_the_bearer() {
    if std::env::var_os("LUCID_TEST_ENV_CHILD").is_some() {
        // Without `take_env_token` first: the wrong order.
        let host = HostEnv::current();
        assert!(!host.env.contains_key(MEETING_HUB_TOKEN_ENV));
        assert!(host.env.contains_key("LUCID_TEST_ENV_CHILD"));
        return;
    }
    run_alone(
        "char_meetings_hub_an_environment_snapshot_never_holds_the_bearer",
        &[(MEETING_HUB_TOKEN_ENV, "from-the-os-vault".as_ref())],
    );
}

#[test]
fn char_meetings_hub_windows_reads_the_guard_variables_in_any_case() {
    let endpoint = Endpoint::new();
    let windows = |name: &str, value: &str| {
        let mut host = env(None, &endpoint);
        host.platform = "win32".into();
        host.env.insert(name.into(), value.into());
        host
    };
    assert_eq!(
        resolve_hub(&windows("Lucid_Shared_Host", "1")),
        HubResolution::Absent
    );
    assert_eq!(
        resolve_hub(&windows("lucid_meeting_hub_url", "http://evil.example")),
        HubResolution::Refused
    );
    let mut moved = windows("Lucid_Meeting_Hub_Endpoint", "elsewhere.json");
    moved.env.remove("LUCID_MEETING_HUB_ENDPOINT");
    assert_eq!(hub_endpoint_path(&moved), PathBuf::from("elsewhere.json"));
}

#[test]
fn char_meetings_hub_a_proof_on_an_error_status_proves_nothing() {
    let fake = FakeHub::new(PORT);
    let endpoint = Endpoint::new();
    endpoint.write(PORT, &"f".repeat(64));
    fake.set(|s| s.hello_status = 500);
    let hub = by_endpoint(&fake, &endpoint, "hub-bearer-token");
    assert_eq!(
        hub.meeting_detail(FILE).error.as_deref(),
        Some("unreachable")
    );
    assert!(fake.get(|s| s.seen_auth.is_empty()));
}

#[cfg(unix)]
fn mkfifo(path: &std::path::Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "mkfifo failed");
}

/// [`resolve_hub`] on another thread: an open that blocks fails the test instead of hanging it.
#[cfg(unix)]
fn resolve_within_limit(host: HostEnv) -> HubResolution {
    let (done, waited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        done.send(resolve_hub(&host)).expect("the test is waiting");
    });
    // The limit only runs out when the open blocks.
    waited
        .recv_timeout(Duration::from_secs(10))
        .expect("the lookup returned")
}

#[cfg(unix)]
#[test]
fn char_meetings_hub_a_fifo_for_an_endpoint_file_does_not_hang_the_lookup() {
    let endpoint = Endpoint::new();
    mkfifo(&endpoint.0);
    let found = resolve_within_limit(env(None, &endpoint));
    assert!(matches!(found, HubResolution::Hub(t) if t.port == 5123 && t.key.is_none()));
}

#[cfg(unix)]
#[test]
fn char_meetings_hub_an_endpoint_file_that_is_not_a_regular_file_is_no_file() {
    use std::io::Write as _;
    let endpoint = Endpoint::new();
    mkfifo(&endpoint.0);
    // A reader stays open, so a well-formed endpoint waits in the pipe with no writer left.
    let both = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&endpoint.0)
        .expect("both ends");
    let _reader = std::fs::File::open(&endpoint.0).expect("reader");
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&endpoint.0)
        .expect("writer");
    let body = json!({"v": 1, "port": PORT, "key": "f".repeat(64)}).to_string();
    writer.write_all(body.as_bytes()).expect("write");
    drop((writer, both));
    let found = resolve_within_limit(env(None, &endpoint));
    assert!(matches!(found, HubResolution::Hub(t) if t.port == 5123 && t.key.is_none()));
}

#[test]
fn char_meetings_hub_a_403_detail_is_locked() {
    let r = paired().hub.meeting_detail("locked.json.enc");
    assert!(!r.ok);
    assert!(r.locked);
    assert_eq!(r.error.as_deref(), Some("vault locked"));
}

#[test]
fn char_meetings_hub_an_unparsable_open_items_body_is_unknown_never_all_done() {
    for body in [
        &b"<html>"[..],
        // JSON.parse reads this one as Infinity; serde_json rejects it.
        br#"{"todos":[{"id":"1","todo":"t"}],"total":1e999}"#,
    ] {
        let v = fixed(200, body).meetings_view(&query());
        assert_eq!((v.error, v.open_todos), (None, None));
    }
}

#[test]
fn char_meetings_hub_debug_never_prints_the_search_text() {
    let query = MeetingsQuery {
        q: Some("PRINTME".into()),
        ..query()
    };
    let shown = format!("{query:?}");
    assert!(!shown.contains("PRINTME"), "{shown}");
}

#[test]
fn char_meetings_hub_a_panicking_listing_call_is_unreachable() {
    struct Panics;
    impl HubTransport for Panics {
        #[expect(clippy::panic_in_result_fn, reason = "a transport that panics")]
        fn send(&self, req: &HubRequest) -> Result<HubResponse, HubTransportError> {
            assert!(!req.url.contains("/ext/meetings"), "transport panic");
            reply(200, &json!({}))
        }
    }
    let endpoint = Endpoint::new();
    let hub = MeetingHub::new(Arc::new(Panics), env(Some(&origin(PORT)), &endpoint), "t");
    assert_eq!(
        hub.meetings_view(&query()).error.as_deref(),
        Some("unreachable")
    );
}
