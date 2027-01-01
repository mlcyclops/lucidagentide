// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Sharing a session: the groups `share-guest` ([`ShareGuest`]: this device watches or drives another one's session)
//! and `share-host` ([`ShareHost`]: others watch or drive this one's). The protocol, the crypto and the rules are
//! `lucid-relay-client`'s; here are the socket, the routes and the threads a share runs on.

mod app;
mod feed;
mod guest;
mod host;
mod socket;

pub use feed::{Feed, FeedBody};
pub use guest::ShareGuest;
pub use host::ShareHost;

use hyper::StatusCode;
use lucid_policy::json::Value as PolicyValue;
use lucid_policy::managed_config::managed_policy_now;
use lucid_relay_client::frames::{Frame, HostFrame};
use lucid_settings::change::Object;
use serde_json::Value;

use crate::local::Asker;
use crate::settings::host_name;

/// `DEFAULT_RELAY_URL` of `@oh-my-pi/pi-wire`, without its trailing slash.
const PUBLIC_RELAY: &str = "wss://my.omp.sh";

/// The sections of the managed policy that a relay check reads, as the policy is now. One that cannot be used closes
/// every list.
fn managed_sections() -> PolicyValue {
    let loaded = managed_policy_now();
    let mut sections = Vec::new();
    if let Some(policy) = loaded.policy.config() {
        for key in ["collab", "orgName"] {
            if let Some(value) = policy.get(&[key]) {
                sections.push((key.to_owned(), value.clone()));
            }
        }
    }
    PolicyValue::Object(sections)
}

/// A setting that is text, trimmed; empty when it is no text.
fn text<'a>(values: &'a Object, key: &str) -> &'a str {
    values
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
}

/// The name a share shows for this device.
fn display_name(values: &Object) -> String {
    let name = text(values, "username");
    if name.is_empty() {
        host_name()
    } else {
        name.to_owned()
    }
}

/// The address of the relay this device serves now. That relay is the TypeScript engine's.
fn serving_base(asker: &Asker) -> Option<String> {
    match relay_served(asker)? {
        Served::At(base) => Some(base),
        Served::Nothing => None,
    }
}

/// What that engine says it serves.
enum Served {
    Nothing,
    At(String),
}

/// `None` when it does not say.
fn relay_served(asker: &Asker) -> Option<Served> {
    let (status, body) = asker.get("/api/collab/relay/status")?;
    if status != StatusCode::OK {
        return None;
    }
    let answer: Value = lucid_base::json::from_slice(&body).ok()?;
    let relay = &answer["data"];
    let running = relay["running"].as_bool()?;
    let base = running.then(|| relay["wsBase"].as_str()).flatten();
    Some(base.map_or(Served::Nothing, |base| Served::At(base.to_owned())))
}

/// The wire object of a host frame, as `kind` of a stream or a status, with its `keys`.
fn as_kind(kind: &str, frame: HostFrame, keys: &[&str]) -> Value {
    let wire = Frame::Host(frame).to_json();
    let mut event = serde_json::Map::new();
    event.insert("kind".to_owned(), kind.into());
    for key in keys {
        if let Some(value) = wire.get(key) {
            event.insert((*key).to_owned(), value.clone());
        }
    }
    Value::Object(event)
}

/// The start of `text` of at most `units` UTF-16 units, as `slice(0, units)` without half a character.
fn utf16_prefix(text: &str, units: usize) -> &str {
    let mut left = units;
    for (at, c) in text.char_indices() {
        let Some(rest) = left.checked_sub(c.len_utf16()) else {
            return text.get(..at).unwrap_or(text);
        };
        left = rest;
    }
    text
}

/// A relay the settings name.
struct Configured {
    ws_base: String,
    http_base: String,
    label: String,
    source: &'static str,
}

/// `collabRelayConfig()` of `desktop/settings_store.ts`: the self-hosted relay, or the public one when the user opted
/// in.
fn configured_relay(values: &Object) -> Option<Configured> {
    let own = text(values, "collabRelayUrl").trim_end_matches('/');
    let public = values
        .get("collabPublicRelayOptIn")
        .and_then(Value::as_bool)
        == Some(true);
    let (base, source) = if !own.is_empty() {
        (own, "self-hosted")
    } else if public {
        (PUBLIC_RELAY, "public")
    } else {
        return None;
    };
    let scheme = |prefix: &str| {
        let start = base.get(..prefix.len())?;
        let rest = base.get(prefix.len()..)?;
        start.eq_ignore_ascii_case(prefix).then_some(rest)
    };
    let http_base = if let Some(rest) = scheme("wss:") {
        format!("https:{rest}")
    } else if let Some(rest) = scheme("ws:") {
        format!("http:{rest}")
    } else {
        base.to_owned()
    };
    // `new URL(u).host`: the port only when it is not the scheme's own.
    let host = url::Url::parse(base).ok().and_then(|u| {
        let host = u.host_str()?.to_owned();
        Some(
            u.port()
                .map_or(host.clone(), |port| format!("{host}:{port}")),
        )
    });
    let mut label = host.unwrap_or_else(|| base.to_owned());
    if source == "public" {
        label.push_str(" (public)");
    }
    Some(Configured {
        ws_base: base.to_owned(),
        http_base,
        label,
        source,
    })
}
