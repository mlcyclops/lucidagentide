// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the hub and its spokes send, as the IDE shows it: the parts of `desktop/renderer/remote_spokes_model.ts`
//! that `desktop/remote_spokes.ts` uses. Everything a spoke wrote is untrusted: validated and clipped here.

use std::sync::LazyLock;

use lucid_session::util::slice_utf16;
use regex::Regex;
use serde_json::{Map, Value, json};

const MODEL_LIST_MAX: usize = 200;
const PROVIDER_MAX: usize = 32;
const GPU_MAX: usize = 8;
const ALERTS_MAX: usize = 20;
const ALERT_TASKS_MAX: usize = 8;
const WORKLOAD_JOBS_MAX: usize = 20;
const WORKLOAD_SERVES_MAX: usize = 16;
const WORKLOADS_SCHEMA: &str = "tl187-spoke-workloads/1";
/// `Number.MAX_SAFE_INTEGER`.
const SAFE_MAX: f64 = 9_007_199_254_740_991.0;
/// The last time a JavaScript `Date` holds.
const DATE_MAX: i64 = 8_640_000_000_000_000;

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a constant pattern")
}

static MODEL_ID: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z0-9._:@/-]{1,128}$"));
static WORKLOAD_ID: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z0-9._:-]{1,64}$"));
static GPUS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(all|[0-9]{1,3}(,[0-9]{1,3}){0,15})$"));
static ISO_UTC: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\.([0-9]{1,9}))?)?(?:Z|([+-])([0-9]{2}):([0-9]{2}))$",
    )
});

/// A string of exactly `len` lower-case hex digits.
pub(super) fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `NODE_RE`.
pub(super) fn is_node(s: &str) -> bool {
    s.strip_prefix("n_").is_some_and(|id| is_hex(id, 32))
}

/// `TASK_RE`.
pub(super) fn is_task(s: &str) -> bool {
    s.strip_prefix("t_").is_some_and(|id| is_hex(id, 16))
}

/// `MODEL_ID_RE`.
pub(super) fn is_model(s: &str) -> bool {
    MODEL_ID.is_match(s)
}

/// What `\s` and `trim` of JavaScript take as white space.
fn space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

/// `s.trim()`.
pub(super) fn trim(s: &str) -> &str {
    s.trim_matches(space)
}

fn clip_text(s: &str, max: usize) -> Option<&str> {
    let s = trim(s);
    (!s.is_empty()).then(|| slice_utf16(s, max))
}

fn clip(v: &Value, max: usize) -> Option<&str> {
    clip_text(v.as_str()?, max)
}

/// `Number.isSafeInteger(v)`: `2.0` and `1e3` are whole numbers too.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "a whole number in range"
)]
pub(super) fn safe_int(v: &Value) -> Option<i64> {
    let x = v.as_f64()?;
    (x.fract() == 0.0 && x.abs() <= SAFE_MAX).then_some(x as i64)
}

fn count(v: &Value) -> Option<i64> {
    safe_int(v).filter(|n| *n >= 0)
}

/// A string field, clipped; "" when absent or not a string.
pub(super) fn field<'a>(o: &'a Value, k: &str, max: usize) -> &'a str {
    o[k].as_str().map_or("", |s| slice_utf16(s, max))
}

fn one_of<'a>(v: &Value, set: &[&'a str]) -> Option<&'a str> {
    let s = v.as_str()?;
    set.iter().copied().find(|x| *x == s)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The key of an array index, which JavaScript lists before the others.
fn index(key: &str) -> Option<u32> {
    let n: u32 = key.parse().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `value` with its keys and numbers as `JSON.parse` holds them, so that it is written as `JSON.stringify` does.
pub(super) fn as_parsed(value: &Value) -> Value {
    match value {
        Value::Array(items) => items.iter().map(as_parsed).collect(),
        Value::Object(map) => {
            let mut keys: Vec<(&String, &Value)> = map.iter().collect();
            // Stable: the other keys stay as they came.
            keys.sort_by_key(|(k, _)| index(k).map_or((true, 0), |n| (false, n)));
            Value::Object(
                keys.iter()
                    .map(|(k, v)| ((*k).clone(), as_parsed(v)))
                    .collect(),
            )
        }
        Value::Number(n) => match (safe_int(value), n.as_f64()) {
            (Some(whole), _) => whole.into(),
            (None, Some(x)) => x.into(),
            (None, None) => value.clone(),
        },
        _ => value.clone(),
    }
}

fn put(out: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    out.insert(key.to_owned(), value.into());
}

fn map_task(t: &Value) -> Option<Value> {
    let id = t["id"].as_str().filter(|id| is_task(id))?;
    let state = one_of(
        &t["state"],
        &[
            "working",
            "awaiting_approval",
            "idle",
            "error",
            "stopped",
            "closed",
        ],
    )?;
    let name = clip(&t["name"], 48)?;
    let (turns, updated) = (count(&t["turns"])?, count(&t["updatedAt"])?);
    let mut out = Map::new();
    put(&mut out, "id", id);
    put(&mut out, "name", name);
    put(&mut out, "state", state);
    put(&mut out, "turns", turns);
    put(&mut out, "updatedAt", updated);
    if let Some(awaiting) = clip(&t["awaiting"], 64) {
        put(&mut out, "awaiting", awaiting);
    }
    if let Some(branch) = clip(&t["reviewBranch"], 128) {
        put(&mut out, "reviewBranch", branch);
    }
    if let Some(at) = count(&t["interrupted"]) {
        put(&mut out, "interrupted", at);
    }
    if t["shadow"] == true {
        put(&mut out, "shadow", true);
    }
    Some(out.into())
}

/// `mapTasks`.
pub(super) fn map_tasks(raw: &Value) -> Vec<Value> {
    list(raw).iter().filter_map(map_task).collect()
}

fn unique(ids: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if out.len() == MODEL_LIST_MAX {
            break;
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn model_ids(v: &Value) -> Vec<String> {
    let ids = list(v).iter().filter_map(Value::as_str);
    unique(ids.filter(|m| is_model(m)).map(str::to_owned))
}

fn local_models(v: &Value) -> Vec<String> {
    let Value::Object(by_provider) = as_parsed(v) else {
        return model_ids(v);
    };
    let ids = by_provider
        .iter()
        .filter(|(provider, _)| is_model(provider))
        .flat_map(|(provider, ids)| {
            let prefix = format!("{provider}/");
            model_ids(ids).into_iter().map(move |m| {
                if m.starts_with(&prefix) {
                    m
                } else {
                    format!("{prefix}{m}")
                }
            })
        });
    unique(ids.filter(|m| is_model(m)))
}

fn frontier_row(raw: &Value) -> Option<Value> {
    if let Some(id) = raw.as_str() {
        return is_model(id)
            .then(|| json!({ "provider": id, "name": id, "account": null, "models": [] }));
    }
    let provider = raw["provider"].as_str().filter(|p| is_model(p))?;
    if raw["signedIn"] != true {
        return None;
    }
    let accounts: Vec<&str> = list(&raw["accounts"])
        .iter()
        .filter_map(|a| clip(&a["label"], 64))
        .collect();
    let account = (!accounts.is_empty()).then(|| slice_utf16(&accounts.join(", "), 160).to_owned());
    Some(json!({
        "provider": provider,
        "name": clip(&raw["name"], 64).unwrap_or(provider),
        "account": account,
        "models": model_ids(&raw["models"]),
    }))
}

fn frontier_rows(v: &Value) -> Vec<Value> {
    let rows = list(v).iter().filter_map(frontier_row);
    rows.take(PROVIDER_MAX).collect()
}

fn map_models(caps: &Value, answer: &Value) -> Value {
    let default = [&caps["default"], &answer["default"]]
        .into_iter()
        .filter_map(|v| clip(v, 128))
        .find(|m| is_model(m));
    let (local, frontier) = if answer.is_object() {
        (&answer["local"], &answer["providers"])
    } else {
        (&caps["local"], &caps["signedIn"])
    };
    json!({ "default": default, "local": local_models(local), "frontier": frontier_rows(frontier) })
}

fn map_host(h: &Value) -> Value {
    if !h.is_object() {
        return Value::Null;
    }
    let gpus: Vec<Value> = list(&h["gpus"])
        .iter()
        .filter_map(|g| {
            let name = clip(&g["name"], 64)?;
            Some(json!({ "name": name, "vramMiB": count(&g["vramMiB"]) }))
        })
        .take(GPU_MAX)
        .collect();
    let local = &h["localModel"];
    let local = match (clip(&local["host"], 128), local["reachable"].as_bool()) {
        (Some(host), Some(reachable)) => json!({ "host": host, "reachable": reachable }),
        _ => Value::Null,
    };
    json!({
        "os": clip(&h["os"], 32),
        "arch": clip(&h["arch"], 16),
        "cpus": count(&h["cpus"]).filter(|n| *n != 0),
        "memMiB": count(&h["memMiB"]),
        "diskFreeMiB": count(&h["diskFreeMiB"]),
        "gpus": gpus,
        "localModel": local,
    })
}

fn map_lane_policy(p: &Value) -> Value {
    let max = count(&p["max"]).filter(|n| *n != 0);
    let limit = one_of(
        &p["limitedBy"],
        &[
            "engine", "memory", "cpu", "gpu", "target", "config", "laptop",
        ],
    );
    match (max, limit) {
        (Some(max), Some(limit)) => {
            json!({ "max": max, "limitedBy": limit, "why": clip(&p["why"], 200) })
        }
        _ => Value::Null,
    }
}

fn map_alerts(v: &Value) -> Vec<Value> {
    let kinds = [
        "engine-restarted",
        "agent-restarted",
        "crashed",
        "turn-interrupted",
        "crl-stale",
        "cert-expiring",
    ];
    let mut out: Vec<(i64, Value)> = list(v)
        .iter()
        .filter_map(|a| {
            let kind = one_of(&a["kind"], &kinds)?;
            let at = count(&a["at"])?;
            let tasks: Vec<Value> = list(&a["tasks"])
                .iter()
                .filter_map(|t| {
                    let id = t["id"].as_str().filter(|id| is_task(id))?;
                    Some(json!({ "id": id, "name": clip(&t["name"], 48)? }))
                })
                .take(ALERT_TASKS_MAX)
                .collect();
            let detail = clip(&a["detail"], 300).unwrap_or_default();
            Some((
                at,
                json!({ "kind": kind, "at": at, "detail": detail, "tasks": tasks }),
            ))
        })
        .collect();
    out.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    out.into_iter().take(ALERTS_MAX).map(|(_, a)| a).collect()
}

fn state_of(
    reachable: Option<bool>,
    tasks: Option<&[Value]>,
    silent: Option<i64>,
    deactivated: Option<&Value>,
    at_rest: &'static str,
) -> &'static str {
    let any = |state: &str| tasks.is_some_and(|t| t.iter().any(|t| t["state"] == state));
    match reachable {
        _ if deactivated.is_some() => "deactivated",
        _ if silent.is_some() => "silent",
        None => "checking",
        Some(false) => "offline",
        Some(true) if tasks.is_none() => "error",
        Some(true) if any("awaiting_approval") => "approval",
        Some(true) if any("working") => "busy",
        Some(true) if any("error") => "error",
        Some(true) => at_rest,
    }
}

/// `Date.parse` of a UTC ISO string, as Bun reads one: a day past the end of its month rolls over.
fn iso_ms(v: &Value) -> Option<i64> {
    let c = ISO_UTC.captures(v.as_str()?)?;
    let n = |i: usize| c.get(i).map_or(Some(0), |m| m.as_str().parse::<i64>().ok());
    let (year, month, day) = (n(1)?, n(2)?, n(3)?);
    let (hour, minute, second) = (n(4)?, n(5)?, n(6)?);
    let fraction = c.get(7).map_or("", |m| m.as_str());
    let milli: i64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    let (off_hour, off_minute) = (n(9)?, n(10)?);
    let midnight = minute == 0 && second == 0 && milli == 0;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(hour < 24 || hour == 24 && midnight)
        || minute > 59
        || second > 59
        || off_hour > 23
        || off_minute > 59
    {
        return None;
    }
    // Days since 1970-01-01 of a date of the Gregorian calendar, its year taken to start in March.
    let y = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era = y.rem_euclid(400);
    let days =
        y.div_euclid(400) * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    let offset = (off_hour * 60 + off_minute)
        * if c.get(8).is_some_and(|s| s.as_str() == "-") {
            -1
        } else {
            1
        };
    Some(((days * 24 + hour) * 60 + minute - offset) * 60_000 + second * 1000 + milli)
}

/// Control, zero-width and bidirectional-override characters.
fn unprintable(c: char) -> bool {
    matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

fn printable(v: &Value, max: usize) -> Option<String> {
    let mut out = String::new();
    for c in v.as_str()?.chars() {
        if !(unprintable(c) || space(c)) {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    clip_text(&out, max).map(str::to_owned)
}

fn workload_job(j: &Value) -> Option<(bool, Value)> {
    let state = one_of(&j["state"], &["running", "queued"])?;
    let id = j["id"].as_str().filter(|id| WORKLOAD_ID.is_match(id))?;
    let job = json!({
        "id": id,
        "label": printable(&j["label"], 80).unwrap_or_else(|| id.to_owned()),
        "state": state,
        "trigger": one_of(&j["trigger"], &["asap", "at", "low_volume"]),
        "startAt": iso_ms(&j["startAt"]),
        "windowEnd": iso_ms(&j["windowEnd"]),
        "finishBy": iso_ms(&j["finishBy"]),
        "pausesModel": j["pausesModel"] == true,
        "gpus": j["gpus"].as_str().filter(|g| GPUS.is_match(g)),
    });
    Some((state == "queued", job))
}

fn workload_serve(s: &Value) -> Option<Value> {
    let name = printable(&s["name"], 64)?;
    let port = count(&s["port"]).filter(|p| (1..=65_535).contains(p));
    Some(
        json!({ "name": name, "kind": printable(&s["kind"], 24), "port": port, "paused": s["paused"] == true }),
    )
}

fn map_gate(g: &Value) -> Value {
    one_of(
        &g["mode"],
        &["serving", "draining", "paused", "resuming", "failed"],
    )
    .map_or(Value::Null, |mode| {
        json!({
            "mode": mode,
            "lastRequestAt": iso_ms(&g["lastRequestAt"]),
            "requestsLastHour": count(&g["requestsLastHour"]),
        })
    })
}

/// `mapWorkloads` with `workloadsBusy`.
fn map_workloads(w: &Value) -> (Value, bool) {
    let at = count(&w["at"]).filter(|n| *n != 0);
    let (Some(at), Some(queued), Some(running)) = (at, count(&w["queued"]), count(&w["running"]))
    else {
        return (Value::Null, false);
    };
    if w["schema"] != WORKLOADS_SCHEMA {
        return (Value::Null, false);
    }
    let mut jobs: Vec<(bool, Value)> = list(&w["jobs"]).iter().filter_map(workload_job).collect();
    jobs.sort_by_key(|(queued, _)| *queued);
    let jobs: Vec<Value> = jobs
        .into_iter()
        .take(WORKLOAD_JOBS_MAX)
        .map(|(_, j)| j)
        .collect();
    let serves: Vec<Value> = list(&w["serves"])
        .iter()
        .filter_map(workload_serve)
        .take(WORKLOAD_SERVES_MAX)
        .collect();
    let busy = running > 0 || serves.iter().any(|s| s["paused"] == true);
    let view = json!({
        "source": printable(&w["source"], 32),
        "at": at,
        "queued": queued,
        "running": running,
        "jobs": jobs,
        "serves": serves,
        "gate": map_gate(&w["gate"]),
    });
    (view, busy)
}

fn map_spoke(r: &Value) -> Option<Value> {
    let node = r["node"].as_str().filter(|n| is_node(n))?;
    let reachable = r["reachable"].as_bool();
    let mut tasks = r["tasks"].as_array().map(|_| map_tasks(&r["tasks"]));
    let (caps, cert) = (&r["caps"], &r["cert"]);
    let lanes = match (
        count(&caps["maxLanes"]),
        count(&caps["liveLanes"]),
        count(&caps["freeLanes"]),
    ) {
        (Some(max), Some(live), Some(free)) => json!({ "live": live, "max": max, "free": free }),
        _ => Value::Null,
    };
    let mark = &r["deactivated"];
    let deactivated = count(&mark["since"]).filter(|n| *n != 0).map(|since| {
        json!({ "since": since, "reason": clip(&mark["reason"], 200).unwrap_or("no reason given") })
    });
    let silent = count(&r["silentSince"]).filter(|n| *n != 0 && deactivated.is_none());
    let (workloads, busy) = if deactivated.is_some() {
        (Value::Null, false)
    } else {
        map_workloads(&caps["workloads"])
    };
    let state = state_of(
        reachable,
        tasks.as_deref(),
        silent,
        deactivated.as_ref(),
        if busy { "busy" } else { "idle" },
    );
    let read = tasks.is_some();
    if let Some(tasks) = &mut tasks {
        tasks.sort_by_key(|t| std::cmp::Reverse(t["updatedAt"].as_i64()));
    }
    let mut view = json!({
        "node": node,
        "label": clip(&r["label"], 64).unwrap_or_else(|| slice_utf16(node, 12)),
        "state": state,
        "lanes": lanes,
        "tasks": tasks.unwrap_or_default(),
        "tasksRead": read,
        "checkedAt": count(&r["checkedAt"]),
        "latencyMs": count(&r["latencyMs"]),
        "via": one_of(&r["via"]["kind"], &["lan", "relay"]),
        "region": clip(&cert["region"], 48),
        "classification": one_of(&cert["classification"], &["private", "shareable", "cui"]),
        "certExpires": count(&cert["expires"]),
        "engineVersion": clip(&caps["engineVersion"], 32),
        "models": map_models(&caps["models"], &r["models"]),
        "host": map_host(&caps["host"]),
        "lanePolicy": map_lane_policy(&caps["lanePolicy"]),
        "lastSeen": count(&r["lastSeen"]),
        "silentSince": silent,
        "alerts": map_alerts(&r["alerts"]),
        "deactivated": deactivated,
        "workloads": workloads,
    });
    if let Some(error) = clip(&r["error"], 300) {
        view["error"] = error.into();
    }
    Some(view)
}

/// A hub that cannot be shown.
pub(super) fn unavailable(plugin: &str, reason: &str) -> Value {
    json!({ "available": false, "plugin": plugin, "reason": reason })
}

/// `mapHubSnapshot`.
pub(super) fn map_hub(r: &Value) -> Value {
    if !r.is_object() {
        return unavailable(
            "running",
            "The Remote Agents plugin sent an answer the IDE cannot read.",
        );
    }
    let hub = &r["hub"];
    let Some(node) = hub["node"].as_str().filter(|n| is_node(n)) else {
        return unavailable(
            "running",
            &clip(&r["error"], 300).map_or_else(
                || {
                    "This hub is not set up yet. Finish setup in the Remote Agents panel."
                        .to_owned()
                },
                |why| format!("The Remote Agents hub did not open: {why}"),
            ),
        );
    };
    let granted = list(&hub["scopes"]);
    let has = |scope: &str| granted.iter().any(|g| g == scope);
    let scopes: Vec<&str> = ["recall", "drive", "approve"]
        .into_iter()
        .filter(|s| has(s))
        .collect();
    let presence = one_of(
        &hub["presence"],
        &["password", "windows-hello", "macos-secure-enclave", "none"],
    );
    let spokes: Vec<Value> = list(&r["spokes"]).iter().filter_map(map_spoke).collect();
    json!({
        "available": true,
        "hub": {
            "node": node,
            "label": clip(&hub["label"], 64).unwrap_or_else(|| slice_utf16(node, 12)),
            "scopes": scopes,
            "presence": presence,
            "presenceUnlocked": hub["presenceUnlocked"] == true,
        },
        "actions": {
            "recall": has("recall"),
            "drive": has("drive"),
            "approve": has("approve"),
            "deny": has("drive") || has("approve"),
        },
        "spokes": spokes,
    })
}

/// `deactivatedLabel`, with the day of this machine's time zone.
pub(super) fn deactivated_label(mark: &Value) -> String {
    let since = mark["since"].as_i64().filter(|ms| *ms <= DATE_MAX);
    let day = since
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(
            || "NaN-NaN-NaN".to_owned(),
            |t| {
                let t = t.to_zoned(jiff::tz::TimeZone::system());
                format!("{}-{:02}-{:02}", t.year(), t.month(), t.day())
            },
        );
    format!(
        "Deactivated since {day}: {}",
        mark["reason"].as_str().unwrap_or_default()
    )
}
