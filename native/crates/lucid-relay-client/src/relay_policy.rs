// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The managed list of allowed relays: `authorizeRelayConnect` of `desktop/managed_config.ts`. Reading the
//! managed configuration is not here; the caller passes what it read. A [`RelayUrl`] is the only address a
//! [`crate::relay_client::CollabSocket`] takes, so hosting and joining both pass this check.

use url::Url;

/// The part of the managed configuration that governs which relays may be used.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the three states of a managed list"
)]
pub enum RelayPolicy {
    /// No allowlist: any relay.
    Open,
    /// Only the listed relays (`host` or `host:port`).
    Allow {
        /// Named in refusals.
        org_name: Option<String>,
        /// The entries.
        relays: Vec<String>,
    },
    /// A managed configuration exists but cannot be read: no relay.
    Unreadable,
}

impl RelayPolicy {
    /// From `orgName` and `collab.allowedRelays`; an absent or empty list restricts nothing.
    #[must_use]
    pub fn allowlist(org_name: Option<String>, allowed_relays: Option<Vec<String>>) -> Self {
        match allowed_relays {
            Some(relays) if !relays.is_empty() => Self::Allow { org_name, relays },
            _ => Self::Open,
        }
    }
}

/// Splits `host`, `host:port` or `[v6]:port`. `Some(None)` as port: any port; `Some(Some(NaN))`: none.
fn split_host_port(entry: &str) -> (String, Option<f64>) {
    let s = crate::support::js_trim(entry);
    let port = |p: &str| (!p.is_empty()).then(|| crate::support::js_number_from_str(p));
    if let Some(rest) = s.strip_prefix('[')
        && let Some((host, after)) = rest.split_once(']')
        && !host.is_empty()
    {
        let digits = after
            .strip_prefix(':')
            .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if after.is_empty() || digits.is_some() {
            return (host.to_lowercase(), digits.and_then(port));
        }
    }
    match s.split_once(':') {
        Some((host, p)) if !p.contains(':') => (host.to_lowercase(), port(p)),
        _ => (s.to_lowercase(), None),
    }
}

fn entry_matches(entry: &str, host: &str, port: u16) -> bool {
    let (want, want_port) = split_host_port(entry);
    !want.is_empty() && want == host && want_port.is_none_or(|p| (p - f64::from(port)).abs() < 0.5)
}

fn has_ws_scheme(endpoint: &str) -> bool {
    ["ws://", "wss://"].iter().any(|scheme| {
        endpoint
            .get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

/// The parsed endpoint when `policy` admits it; `None` for an open policy.
fn admit(endpoint: &str, policy: &RelayPolicy) -> Result<Option<Url>, String> {
    let (org_name, relays) = match policy {
        RelayPolicy::Open => return Ok(None),
        RelayPolicy::Unreadable => {
            return Err("the managed relay policy cannot be read".to_owned());
        }
        RelayPolicy::Allow { org_name, relays } => (org_name, relays),
    };
    let malformed = || "malformed relay endpoint".to_owned();
    let url = if has_ws_scheme(endpoint) {
        Url::parse(endpoint)
    } else {
        Url::parse(&format!("ws://{endpoint}"))
    }
    .map_err(|_| malformed())?;
    let host = url.host_str().ok_or_else(malformed)?.to_lowercase();
    let port = url.port_or_known_default().ok_or_else(malformed)?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if relays.iter().any(|e| entry_matches(e, bare, port)) {
        Ok(Some(url))
    } else {
        let org = org_name.as_deref().unwrap_or("your organization");
        Err(format!(
            "relay {host} is not in the approved relay list ({org})"
        ))
    }
}

/// May this client connect, as host or guest, to `endpoint` (a `ws(s)://` URL or `host[:port]`)?
///
/// # Errors
///
/// The refusal text. It names the host and the organization, never the path.
pub fn authorize_relay_connect(endpoint: &str, policy: &RelayPolicy) -> Result<(), String> {
    admit(endpoint, policy).map(|_| ())
}

/// A relay room address (`wss://host[:port]/r/<roomId>`) that passed the managed policy. The room id is part of
/// the invite, so `Debug` does not print it.
#[derive(Clone, PartialEq, Eq)]
pub struct RelayUrl(String);

impl std::fmt::Debug for RelayUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelayUrl")
    }
}

impl RelayUrl {
    /// Checks `ws_url`. Under an allowlist the address kept is the parsed one, so the socket dials what was
    /// checked.
    ///
    /// # Errors
    ///
    /// As [`authorize_relay_connect`].
    pub fn authorize(ws_url: &str, policy: &RelayPolicy) -> Result<Self, String> {
        let parsed = admit(ws_url, policy)?;
        Ok(Self(parsed.map_or_else(|| ws_url.to_owned(), String::from)))
    }

    /// The address to dial.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
