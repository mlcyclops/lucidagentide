// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Sharing a session: the group `share-guest` ([`ShareGuest`]: this device watches or drives another one's session).
//! The protocol, the crypto and the rules are `lucid-relay-client`'s; here are the socket, the routes and the thread
//! a share runs on.

mod feed;
mod guest;
mod socket;

pub use feed::{Feed, FeedBody};
pub use guest::ShareGuest;

use hyper::StatusCode;
use lucid_policy::json::Value as PolicyValue;
use lucid_policy::managed_config::managed_policy_now;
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
    let (status, body) = asker.get("/api/collab/relay/status")?;
    if status != StatusCode::OK {
        return None;
    }
    let answer: Value = lucid_base::json::from_slice(&body).ok()?;
    let relay = &answer["data"];
    (relay["running"] == true)
        .then(|| relay["wsBase"].as_str().map(str::to_owned))
        .flatten()
}
