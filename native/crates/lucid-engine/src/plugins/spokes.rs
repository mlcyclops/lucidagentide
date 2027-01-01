// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/remote-spokes*`: the port of `desktop/remote_spokes.ts`. The add-on hub runs as the `remote-spokes`
//! plugin, on the loopback, and is called with the token the runtime made for it.
//!
//! Recalled journal text and parked actions are untrusted model output from another machine (invariant 5). Each
//! passes the fail-closed scan before it is answered; what is flagged is withheld and recorded as a block.
//!
//! No reply is awaited past its time, no redirect is followed, no proxy is used and a reply over [`REPLY_MAX`] is
//! refused. The presence password of a `decide` goes to the plugin once and is kept, logged and recorded nowhere.

use std::fmt::Write as _;
use std::time::Duration;

use http_body_util::{BodyExt as _, Full, LengthLimitError, Limited};
use hyper::body::Bytes;
use hyper::header::{ACCEPT, CONTENT_TYPE, HOST, USER_AGENT};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use lucid_base::scanner_sidecar::{GateDecision, TrustLabel};
use lucid_skills::host::Block;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::time::{Instant, timeout_at};

use super::spokes_model::{
    as_parsed, deactivated_label, field, is_hex, is_model, is_node, is_task, map_hub, map_tasks,
    safe_int, trim, unavailable,
};
use crate::local::{Asked, Outcome, js_string};
use crate::usage::js;

/// The plugin's id.
pub(super) const PLUGIN: &str = "remote-spokes";
/// The most recent entries a recall returns; older ones are counted in `omitted`.
const MAX_RECALL_ENTRIES: usize = 200;
/// The longest text of a task or follow-up, and the longest presence password, in UTF-16 units.
const MAX_TEXT: usize = 32_000;
const MAX_PASSWORD: usize = 1024;
/// `MAX_REMOTE_INPUT` of `desktop/controller/remote_policy.ts`.
const MAX_REMOTE_INPUT: usize = 16 * 1024;
/// The largest reply of the plugin that is read.
const REPLY_MAX: usize = 32 * 1024 * 1024;
/// A decision may wait on the hub's user-presence gesture before it is signed.
const DECIDE_TIMEOUT: Duration = Duration::from_secs(180);
const RECALL_TIMEOUT: Duration = Duration::from_secs(180);
const ACTION_TIMEOUT: Duration = Duration::from_secs(90);
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(10);
/// `harness/prompt/assembler.ts` and `untrusted.ts`.
const UNTRUSTED_START: &str = "UNTRUSTED_CONTENT_START";
const UNTRUSTED_END: &str = "UNTRUSTED_CONTENT_END";
const NEUTRALIZED: &str = "[lucid-neutralized-delimiter]";
/// What `fetch` of the TypeScript engine says.
const NOT_CONNECTED: &str =
    "ECONNREFUSED: Unable to connect. Is the computer able to access the url?";
const TIMED_OUT: &str = "The operation timed out.";
const CLOSED: &str = "The socket connection was closed unexpectedly.";

/// What the routes need from around them (`RemoteSpokesDeps`).
pub(super) trait Around {
    /// The plugin's address and host token, while it runs.
    fn endpoint(&self) -> Option<(String, String)>;
    /// Whether the plugin is installed at all.
    fn installed(&self) -> bool;
    /// The fail-closed scan: a dead scanner is a decision that blocks.
    fn scan(&self, text: &str) -> GateDecision;
    /// The security log's record of a quarantined entry or action.
    fn record(&self, block: &Block);
}

/// The plugin's answer: its status, and its body if that is JSON.
struct Reply {
    status: u16,
    data: Value,
}

/// One request to the loopback port of `url`. The error says why there was no answer.
async fn exchange(
    url: &str,
    token: &str,
    path: &str,
    body: Option<String>,
    wait: Duration,
) -> Result<Reply, String> {
    let deadline = Instant::now() + wait;
    let port = url.rsplit(':').next().and_then(|p| p.parse::<u16>().ok());
    let port = port.ok_or(NOT_CONNECTED)?;
    let stream = timeout_at(deadline, TcpStream::connect(("127.0.0.1", port)))
        .await
        .map_err(|_| TIMED_OUT)?
        .map_err(|_| NOT_CONNECTED)?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| NOT_CONNECTED)?;
    let mut request = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(ACCEPT, "*/*")
        .header(USER_AGENT, "lucid-engine")
        .header("x-lucid-host-token", token);
    if body.is_some() {
        request = request.header(CONTENT_TYPE, "application/json");
    }
    let request = request
        .body(Full::new(Bytes::from(body.unwrap_or_default())))
        .map_err(|_| CLOSED)?;
    let connection = tokio::spawn(connection);
    let answered = async {
        let response = timeout_at(deadline, sender.send_request(request))
            .await
            .map_err(|_| TIMED_OUT.to_owned())?
            .map_err(|_| CLOSED.to_owned())?;
        let status = response.status().as_u16();
        let read = Limited::new(response.into_body(), REPLY_MAX).collect();
        let data = match timeout_at(deadline, read).await {
            Ok(Ok(all)) => {
                let bytes = all.to_bytes();
                let text = String::from_utf8_lossy(&bytes);
                lucid_base::json::parse(text.trim_start_matches('\u{feff}')).unwrap_or_default()
            }
            Ok(Err(e)) if e.is::<LengthLimitError>() => {
                return Err(format!("its reply is over {REPLY_MAX} bytes"));
            }
            // A body that does not come is one that is not JSON.
            _ => Value::Null,
        };
        Ok(Reply { status, data })
    }
    .await;
    connection.abort();
    answered
}

/// A `GET`, or a `POST` of `body`. The error is the refusal in words.
fn call(
    around: &dyn Around,
    path: &str,
    body: Option<&Value>,
    wait: Duration,
) -> Result<Reply, String> {
    let Some((url, token)) = around.endpoint() else {
        return Err(not_there(around).to_owned());
    };
    let body = body.map(|b| String::from_utf8_lossy(&js::stringify(b)).into_owned());
    Handle::current()
        .block_on(exchange(&url, &token, path, body, wait))
        .map_err(|why| format!("The Remote Agents plugin did not answer: {why}"))
}

fn not_there(around: &dyn Around) -> &'static str {
    if around.installed() {
        "The Remote Agents plugin is not running."
    } else {
        "The Remote Agents plugin is not installed."
    }
}

/// The plugin's error text from a non-2xx reply.
fn plugin_error(r: &Reply) -> String {
    match field(&r.data, "error", 500) {
        "" => format!("the Remote Agents plugin answered {}", r.status),
        error => error.to_owned(),
    }
}

/// [`call`], whose answer other than 200 is a refusal too.
fn fetch(
    around: &dyn Around,
    path: &str,
    body: Option<&Value>,
    wait: Duration,
) -> Result<Value, String> {
    let r = call(around, path, body, wait)?;
    if r.status == 200 {
        Ok(r.data)
    } else {
        Err(plugin_error(&r))
    }
}

/// The hub as the IDE shows it (`loadHub`): every failure is an unavailable view with the reason.
fn load_hub(around: &dyn Around) -> Value {
    if around.endpoint().is_none() {
        return if around.installed() {
            unavailable(
                "stopped",
                "The Remote Agents plugin is not running. Start it to see your remote agents here.",
            )
        } else {
            unavailable(
                "missing",
                "Install the Remote Agents plugin to see remote agents here.",
            )
        };
    }
    match fetch(around, "/host/spokes", None, SUMMARY_TIMEOUT) {
        Ok(data) => map_hub(&data),
        Err(why) => unavailable("running", &why),
    }
}

/// `remoteSpokesPanelUrl`: the hub panel's address, with a one-time secret the plugin makes for `origin`.
pub(super) fn panel_url(around: &dyn Around, origin: &str) -> Value {
    let url = || {
        let (url, _) = around.endpoint().ok_or_else(|| not_there(around))?;
        let body = json!({ "origin": origin });
        let data = fetch(
            around,
            "/host/panel/bootstrap",
            Some(&body),
            SUMMARY_TIMEOUT,
        )?;
        let secret = data["secret"].as_str().filter(|s| is_hex(s, 64));
        let secret = secret
            .ok_or("The Remote Agents plugin did not give a panel secret; update the plugin.")?;
        Ok::<_, String>(format!("{url}/#bootstrap={secret}"))
    };
    match url() {
        Ok(url) => json!({ "ok": true, "url": url }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn neutralize(s: &str) -> String {
    s.replace(UNTRUSTED_END, NEUTRALIZED)
        .replace(UNTRUSTED_START, NEUTRALIZED)
}

/// Header fields of the envelope are ours, never free text. One `_` for each UTF-16 unit that is not allowed.
fn safe_attr(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || " ._:@/-".contains(c) {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('_', c.len_utf16()));
        }
    }
    out.truncate(64); // all ASCII
    out
}

/// The types of the findings, as the security log lists them.
fn kinds(decision: &GateDecision) -> String {
    let names: Vec<String> = decision
        .findings()
        .iter()
        .filter_map(|f| {
            serde_json::to_value(f.kind)
                .ok()?
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    names.join(",")
}

fn withheld(seq: i64, ts: i64, reason: &str) -> Value {
    json!({
        "seq": seq, "ts": ts, "task": "-", "kind": "withheld",
        "trust": "quarantined", "text": "", "reason": reason,
    })
}

/// `gateRecall`: every entry scanned, and what passed also in the one delimited envelope.
fn gate_recall(
    around: &dyn Around,
    raw: &Value,
    node: &str,
    label: &str,
    task: Option<&str>,
) -> Value {
    let all = raw.as_array().map_or(&[][..], Vec::as_slice);
    let omitted = all.len().saturating_sub(MAX_RECALL_ENTRIES);
    let mut entries = Vec::new();
    let mut context = String::new();
    let (mut quarantined, mut suspicious) = (0_usize, false);
    for e in &all[omitted..] {
        let seq = safe_int(&e["seq"]).unwrap_or(-1);
        let ts = safe_int(&e["ts"]).unwrap_or(0);
        let or = |s: &str, none: &str| if s.is_empty() { none } else { s }.to_owned();
        let of = or(field(e, "task", 32), "-");
        let kind = or(field(e, "kind", 48), "?");
        let data = &e["data"];
        if seq < 0 || !data.is_object() {
            quarantined += 1;
            entries.push(withheld(seq, ts, "malformed journal entry"));
            continue;
        }
        // A turn is the model's own words; any other entry is its data as JSON. The kind and task travel with it,
        // so they are scanned with it.
        let text = match data["text"].as_str() {
            Some(text) if kind == "task.turn" => text.to_owned(),
            _ => String::from_utf8_lossy(&js::stringify(&as_parsed(data))).into_owned(),
        };
        let d = around.scan(&format!("{kind}\n{of}\n{text}"));
        if d.block() {
            quarantined += 1;
            entries.push(withheld(seq, ts, d.reason()));
            let mut findings = kinds(&d);
            if findings.is_empty() && d.fail_closed() {
                "scanner-unavailable".clone_into(&mut findings);
            }
            around.record(&Block {
                tool: "remote_spoke_recall",
                severity: if d.fail_closed() { "high" } else { "critical" },
                findings,
                reason: format!(
                    "recall from {label} entry {seq} quarantined: {}",
                    d.reason()
                ),
            });
            continue;
        }
        let trust = if d.trust_label() == TrustLabel::Suspicious {
            suspicious = true;
            "suspicious"
        } else {
            "untrusted"
        };
        let (of, kind, text) = (neutralize(&of), neutralize(&kind), neutralize(&text));
        let _ = writeln!(
            context,
            "[entry seq={seq} kind=\"{}\" task=\"{}\" trust=\"{trust}\"]\n{text}",
            safe_attr(&kind),
            safe_attr(&of),
        ); // writing to a String does not fail
        entries.push(
            json!({ "seq": seq, "ts": ts, "task": of, "kind": kind, "trust": trust, "text": text }),
        );
    }
    if !context.is_empty() {
        let about = task.map_or_else(String::new, |t| format!(" task=\"{t}\""));
        let trust = if suspicious {
            "suspicious"
        } else {
            "untrusted"
        };
        context = format!(
            "{UNTRUSTED_START}\n[remote-spoke label=\"{}\" node=\"{node}\"{about} trust=\"{trust}\"]\n{context}{UNTRUSTED_END}",
            safe_attr(label),
        );
    }
    let mut out = json!({ "ok": true, "node": node, "label": label });
    if let Some(task) = task {
        out["task"] = task.into();
    }
    out["entries"] = entries.into();
    out["quarantined"] = quarantined.into();
    out["omitted"] = omitted.into();
    out["context"] = context.into();
    out
}

/// `gateApprovals`: a flagged action keeps its id and digest (Deny still works) and loses its text.
fn gate_approvals(around: &dyn Around, raw: &Value, label: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for a in raw.as_array().map_or(&[][..], Vec::as_slice) {
        let ask = &a["ask"];
        let (task, id) = (field(a, "task", 32), field(ask, "id", 128));
        let digest = field(ask, "digest", 64);
        if !is_task(task) || id.is_empty() || !is_hex(digest, 64) {
            continue;
        }
        let name = field(a, "name", 48);
        let (kind, title) = (field(ask, "kind", 80), field(ask, "title", 500));
        let input = field(ask, "input", MAX_REMOTE_INPUT);
        let reason = field(ask, "reason", 500);
        let mut view = json!({
            "task": task,
            "name": name,
            "ask": {
                "id": id, "digest": digest, "kind": kind, "title": title, "input": input,
                "tier": field(ask, "tier", 32), "reason": reason,
                "expiresAt": safe_int(&ask["expiresAt"]).unwrap_or(0),
            },
        });
        let d = around.scan(&format!("{name}\n{kind}\n{title}\n{input}\n{reason}"));
        if d.block() {
            view["quarantined"] = d.reason().into();
            for hidden in ["title", "input", "reason"] {
                view["ask"][hidden] = "".into();
            }
            let mut findings = kinds(&d);
            if findings.is_empty() {
                "scanner-unavailable".clone_into(&mut findings);
            }
            around.record(&Block {
                tool: "remote_spoke_approval",
                severity: "critical",
                findings,
                reason: format!(
                    "parked action on {label} (task {task}) quarantined: {}",
                    d.reason()
                ),
            });
        }
        out.push(view);
    }
    out
}

/// `askDigest`: sha256 of the canonical JSON of `{input, kind, title}`.
fn ask_digest(kind: &str, title: &str, input: &str) -> String {
    // The keys are written in their sorted order; strings are escaped as `JSON.stringify` does.
    let text = format!(
        "{{\"input\":{},\"kind\":{},\"title\":{}}}",
        Value::from(input),
        Value::from(kind),
        Value::from(title)
    );
    format!("{:x}", Sha256::digest(text))
}

/// `Response.json({ ok: true, data })`.
fn reply(data: &Value) -> Outcome {
    let all = json!({ "ok": true, "data": data });
    let all = String::from_utf8_lossy(&js::stringify(&all)).into_owned();
    Outcome::Status(StatusCode::OK, all)
}

fn refuse(error: &str) -> Outcome {
    reply(&json!({ "ok": false, "error": error }))
}

fn words(status: StatusCode, text: &'static str) -> Outcome {
    Outcome::Words(status, text)
}

fn not_allowed() -> Outcome {
    words(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Flag,
    Number,
}

/// A JSON object with only the `allowed` keys, of their types, and the first `required` of them (`strictBody`).
fn strict_body(
    body: &[u8],
    allowed: &[(&str, Kind)],
    required: usize,
) -> Option<Map<String, Value>> {
    let text = String::from_utf8_lossy(body);
    let Ok(Value::Object(mut body)) = lucid_base::json::parse(&text) else {
        return None;
    };
    for (key, value) in &mut body {
        let (_, kind) = allowed.iter().find(|(name, _)| name == key)?;
        match kind {
            Kind::Text if value.is_string() => {}
            Kind::Flag if value.is_boolean() => {}
            Kind::Number => *value = safe_int(value).filter(|n| *n >= 0)?.into(),
            _ => return None,
        }
    }
    let mut needed = allowed.iter().take(required);
    needed
        .all(|(name, _)| body.contains_key(*name))
        .then_some(body)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Recall,
    Drive,
    /// An allow needs approve (it is signed), a deny needs drive or approve (refusing is always safe).
    Decision,
}

/// The body of an action: its keys, of which the first `usize` are required, and the scope it needs.
type Action = (&'static [(&'static str, Kind)], usize, Scope);

fn action(op: &str) -> Option<Action> {
    use Kind::{Flag, Number, Text};
    Some(match op {
        "recall" => (
            &[("node", Text), ("task", Text), ("since", Number)],
            1,
            Scope::Recall,
        ),
        "submit" => (
            &[
                ("node", Text),
                ("text", Text),
                ("name", Text),
                ("model", Text),
            ],
            2,
            Scope::Drive,
        ),
        "followup" => (
            &[("node", Text), ("task", Text), ("text", Text)],
            3,
            Scope::Drive,
        ),
        "cancel" | "close" => (&[("node", Text), ("task", Text)], 2, Scope::Drive),
        "decide" => (
            &[
                ("node", Text),
                ("task", Text),
                ("ask", Text),
                ("digest", Text),
                ("allow", Flag),
                ("password", Text),
            ],
            5,
            Scope::Decision,
        ),
        _ => return None,
    })
}

/// The spoke of `node`, or why this hub may not act on it with `scope`.
fn check_hub<'a>(hub: &'a Value, node: &str, scope: &str) -> Result<&'a Value, String> {
    if hub["available"] != true {
        return Err(js_string(hub.get("reason")));
    }
    let spoke = hub["spokes"]
        .as_array()
        .filter(|_| is_node(node))
        .and_then(|all| all.iter().find(|s| s["node"] == node))
        .ok_or("this hub does not know that agent")?;
    let mark = &spoke["deactivated"];
    if !mark.is_null() {
        let label = spoke["label"].as_str().unwrap_or_default();
        return Err(format!(
            "{label}: {}. Nothing is sent to a deactivated agent; reactivate it on the hub first (hub reactivate --spoke {node})",
            deactivated_label(mark)
        ));
    }
    if hub["actions"][scope] != true {
        return Err(if scope == "deny" {
            "this hub's certificate carries neither the drive nor the approve scope".to_owned()
        } else {
            format!("this hub's certificate does not carry the {scope} scope")
        });
    }
    Ok(spoke)
}

/// The spoke's parked actions through the plugin, scanned.
fn read_approvals(around: &dyn Around, node: &str, label: &str) -> Result<Vec<Value>, String> {
    let path = format!("/host/spokes/{node}/approvals");
    let data = fetch(around, &path, None, ACTION_TIMEOUT)?;
    Ok(gate_approvals(around, &data["approvals"], label))
}

/// `status` and `approvals`: a read of one spoke.
fn read(around: &dyn Around, op: &str, asked: &Asked<'_>) -> Result<Value, String> {
    let node = asked.param("node").unwrap_or_default();
    let hub = load_hub(around);
    let spoke = check_hub(&hub, &node, "recall")?;
    if op == "approvals" {
        let label = spoke["label"].as_str().unwrap_or_default();
        let approvals = read_approvals(around, &node, label)?;
        return Ok(json!({ "ok": true, "approvals": approvals }));
    }
    // The spoke's own task list now. Nothing else a spoke wrote is returned.
    let path = format!("/host/spokes/{node}/status");
    let data = fetch(around, &path, None, ACTION_TIMEOUT)?;
    let head = safe_int(&data["journalHead"])
        .filter(|h| *h >= 0)
        .unwrap_or(0);
    Ok(json!({ "ok": true, "journalHead": head, "tasks": map_tasks(&data["tasks"]) }))
}

/// A POST of `op`, its body already checked for its keys.
fn act(
    around: &dyn Around,
    op: &str,
    mut body: Map<String, Value>,
    scope: Scope,
) -> Result<Value, String> {
    let text = |name: &str| body.get(name).and_then(Value::as_str);
    let node = text("node").unwrap_or_default().to_owned();
    let task = text("task").map(str::to_owned);
    if task.as_deref().is_some_and(|t| !is_task(t)) {
        return Err("malformed task id".to_owned());
    }
    if text("text").is_some_and(|t| trim(t).is_empty() || t.encode_utf16().count() > MAX_TEXT) {
        return Err(format!("text must be 1 to {MAX_TEXT} characters"));
    }
    let named = |name: &str| {
        let mut bytes = name.bytes();
        name.len() <= 48
            && bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
            && bytes.all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
    };
    if text("name").is_some_and(|n| !named(n)) {
        return Err(
            "name must be 1 to 48 letters, digits, spaces, dot, dash or underscore".to_owned(),
        );
    }
    if text("model").is_some_and(|m| !is_model(m)) {
        return Err("malformed model id".to_owned());
    }

    let hub = load_hub(around);
    let allow = body.get("allow") == Some(&Value::Bool(true));
    let scope = match scope {
        Scope::Recall => "recall",
        Scope::Drive => "drive",
        Scope::Decision if allow => "approve",
        Scope::Decision => "deny",
    };
    let spoke = check_hub(&hub, &node, scope)?;
    let label = spoke["label"].as_str().unwrap_or_default();
    // A `password` hub signs an allow only with its presence password, typed for this one approval. It goes to the
    // plugin once and nowhere else; a deny, or an allow on a hub of another kind, never carries it.
    let needs_password = op == "decide" && allow && hub["hub"]["presence"] == "password";
    body.shift_remove("node");
    let password = body
        .shift_remove("password")
        .filter(|p| needs_password && p.as_str().is_some_and(|p| !p.is_empty()));
    if needs_password && password.is_none() && hub["hub"]["presenceUnlocked"] != true {
        return Err(
            "this hub approves with its presence password: type it to sign the approval".to_owned(),
        );
    }
    let long = |p: &Value| {
        p.as_str()
            .is_some_and(|p| p.encode_utf16().count() > MAX_PASSWORD)
    };
    if password.as_ref().is_some_and(long) {
        return Err(format!(
            "the presence password is at most {MAX_PASSWORD} characters"
        ));
    }

    if op == "recall" {
        let path = format!("/host/spokes/{node}/recall");
        let data = fetch(around, &path, Some(&body.into()), RECALL_TIMEOUT)?;
        let task = task.as_deref();
        return Ok(gate_recall(around, &data["entries"], &node, label, task));
    }

    if op == "decide" && allow {
        // Re-read and re-scan the parked action: an allow is signed only for an action the scanner passed and the
        // human saw.
        let list = read_approvals(around, &node, label)?;
        let item = list
            .iter()
            .find(|a| {
                a["task"].as_str() == task.as_deref() && Some(&a["ask"]["id"]) == body.get("ask")
            })
            .ok_or("that action is no longer waiting")?;
        let ask = &item["ask"];
        if Some(&ask["digest"]) != body.get("digest") {
            return Err(
                "the waiting action changed since it was shown; refresh and look again".to_owned(),
            );
        }
        if let Some(why) = item["quarantined"].as_str() {
            return Err(format!(
                "the scanner flagged this action, so it can only be denied: {why}"
            ));
        }
        // The digest is what the decision signs. It must be that of what was shown and scanned here.
        let part = |name: &str| ask[name].as_str().unwrap_or_default();
        if ask_digest(part("kind"), part("title"), part("input")) != part("digest") {
            return Err("the agent reported an action whose digest does not match what it shows; nothing was signed".to_owned());
        }
    }

    if let Some(password) = password {
        body.insert("password".to_owned(), password);
    }
    let wait = if op == "decide" {
        DECIDE_TIMEOUT
    } else {
        ACTION_TIMEOUT
    };
    let path = format!("/host/spokes/{node}/{op}");
    let data = fetch(around, &path, Some(&body.into()), wait)?;
    Ok(json!({ "ok": true, "data": data }))
}

/// `handleRemoteSpokes`: `/api/remote-spokes` and `/api/remote-spokes/*`. Blocks.
pub(super) fn answer(around: &dyn Around, asked: &Asked<'_>, body: &[u8]) -> Outcome {
    let Some(op) = asked.path.strip_prefix("/api/remote-spokes/") else {
        return if asked.method == "GET" {
            reply(&load_hub(around))
        } else {
            not_allowed()
        };
    };
    let done = if op == "approvals" || op == "status" {
        if asked.method != "GET" {
            return not_allowed();
        }
        read(around, op, asked)
    } else {
        let Some((allowed, required, scope)) = action(op) else {
            return words(StatusCode::NOT_FOUND, "not found");
        };
        if asked.method != "POST" {
            return not_allowed();
        }
        match strict_body(body, allowed, required) {
            Some(body) => act(around, op, body, scope),
            None => Err("malformed request".to_owned()),
        }
    };
    match done {
        Ok(data) => reply(&data),
        Err(error) => refuse(&error),
    }
}
