// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The managed list of allowed relays: `authorizeRelayConnect` and `authorizeRelayBind` of
//! `desktop/managed_config.ts`, and the hosting check of `desktop/collab/manager.ts` over both (ADR-0847). Reading
//! the managed configuration is not here; the caller passes what it read. A [`RelayUrl`] is the only address a
//! [`crate::relay_client::CollabSocket`] takes: joining makes one with [`RelayUrl::authorize`], hosting through an
//! [`ApprovedRelay`].

use lucid_policy::json::Value;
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

/// A list of strings, `None` when absent or null; an error for anything else.
fn entries(list: Option<&Value>) -> Result<Option<Vec<String>>, WrongType> {
    match list {
        None | Some(Value::Null) => Ok(None),
        Some(list) => list
            .as_array()
            .and_then(|a| a.iter().map(|e| e.as_str().map(str::to_owned)).collect())
            .map(Some)
            .ok_or(WrongType),
    }
}

/// A key of the managed configuration holds a value of the wrong type.
struct WrongType;

/// `orgName` and the `collab` section.
fn sections(config: &Value) -> Result<(Option<String>, Option<&Value>), WrongType> {
    // A JSON array counts as a configuration with every key absent, as in the original.
    if !config.is_object() && config.as_array().is_none() {
        return Err(WrongType);
    }
    let collab = config.get("collab").filter(|c| **c != Value::Null);
    if collab.is_some_and(|c| !c.is_object()) {
        return Err(WrongType);
    }
    let org_name = config.get("orgName").and_then(Value::as_str);
    Ok((org_name.map(str::to_owned), collab))
}

impl RelayPolicy {
    /// From the parsed managed configuration (`orgName`, `collab.allowedRelays`). An absent or empty list restricts
    /// nothing; a value of the wrong type is [`RelayPolicy::Unreadable`].
    #[must_use]
    pub fn from_config(config: &Value) -> Self {
        let read = || {
            let (org_name, collab) = sections(config)?;
            let relays = entries(collab.and_then(|c| c.get("allowedRelays")))?;
            Ok::<_, WrongType>(match relays {
                Some(relays) if !relays.is_empty() => Self::Allow { org_name, relays },
                _ => Self::Open,
            })
        };
        read().unwrap_or(Self::Unreadable)
    }
}

fn org_or_default(org_name: Option<&str>) -> &str {
    org_name.unwrap_or("your organization")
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
    !want.is_empty()
        && want == host
        && want_port.is_none_or(|p| p.to_bits() == f64::from(port).to_bits())
}

fn has_ws_scheme(endpoint: &str) -> bool {
    ["ws://", "wss://"].iter().any(|scheme| {
        endpoint
            .get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

/// Host without IPv6 brackets, and port, of a ws(s) address.
fn host_port(url: &Url) -> Option<(&str, u16)> {
    let host = url.host_str()?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    Some((bare, url.port_or_known_default()?))
}

/// May this client connect, as host or guest, to `endpoint` (a `ws(s)://` URL or `host[:port]`)?
///
/// # Errors
///
/// The refusal text. It names the host and the organization, never the path.
pub fn authorize_relay_connect(endpoint: &str, policy: &RelayPolicy) -> Result<(), String> {
    let (org_name, relays) = match policy {
        RelayPolicy::Open => return Ok(()),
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
    let (bare, port) = host_port(&url).ok_or_else(malformed)?;
    if relays
        .iter()
        .any(|e| entry_matches(e, &bare.to_lowercase(), port))
    {
        return Ok(());
    }
    let org = org_or_default(org_name.as_deref());
    Err(format!(
        "relay {host} is not in the approved relay list ({org})"
    ))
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
    /// Checks `ws_url`, which has to be a ws(s) address. The address kept is the parsed one, so the socket dials
    /// what was checked.
    ///
    /// # Errors
    ///
    /// As [`authorize_relay_connect`], or that the address is not a ws(s) one.
    pub fn authorize(ws_url: &str, policy: &RelayPolicy) -> Result<Self, String> {
        authorize_relay_connect(ws_url, policy)?;
        Self::parse(ws_url)
    }

    fn parse(ws_url: &str) -> Result<Self, String> {
        Url::parse(ws_url)
            .ok()
            .filter(is_ws)
            .map(|url| Self(url.into()))
            .ok_or_else(|| "a relay address starts with ws:// or wss://".to_owned())
    }

    /// The address to dial.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Listening with this device's own relay.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ServePolicy {
    /// No managed configuration: the user's own machine.
    Unmanaged,
    /// `allowServe` forbids it.
    Off { org_name: Option<String> },
    /// Loopback, and the binds an admin listed (`None`: no list).
    Binds {
        org_name: Option<String>,
        binds: Option<Vec<String>>,
    },
    /// A managed configuration exists but cannot be read.
    Unreadable,
}

/// The managed policy for hosting a share: `collab.allowedRelays` for every relay but this device's own, which
/// `collab.allowServe` and `collab.allowedBinds` govern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostingPolicy {
    relays: RelayPolicy,
    serve: ServePolicy,
}

impl HostingPolicy {
    /// No managed configuration on this device.
    #[must_use]
    pub fn unmanaged() -> Self {
        Self {
            relays: RelayPolicy::Open,
            serve: ServePolicy::Unmanaged,
        }
    }

    /// A managed configuration exists but cannot be read: nothing is approved.
    #[must_use]
    pub fn unreadable() -> Self {
        Self {
            relays: RelayPolicy::Unreadable,
            serve: ServePolicy::Unreadable,
        }
    }

    /// From the parsed managed configuration. A `collab` key of the wrong type makes what it governs unreadable: no
    /// relay it would decide about is approved.
    #[must_use]
    pub fn from_config(config: &Value) -> Self {
        let serve = || {
            let (org_name, collab) = sections(config)?;
            let binds = entries(collab.and_then(|c| c.get("allowedBinds")))?;
            match collab.and_then(|c| c.get("allowServe")) {
                None | Some(Value::Null | Value::Bool(true)) => Ok(ServePolicy::Binds {
                    org_name,
                    binds: binds.filter(|b| !b.is_empty()),
                }),
                Some(Value::Bool(false)) => Ok(ServePolicy::Off { org_name }),
                Some(_) => Err(WrongType),
            }
        };
        Self {
            relays: RelayPolicy::from_config(config),
            serve: serve().unwrap_or(ServePolicy::Unreadable),
        }
    }

    /// Whether an organization manages this device; true also when its configuration cannot be read.
    #[must_use]
    pub fn is_managed(&self) -> bool {
        self.serve != ServePolicy::Unmanaged
    }

    fn authorize_bind(&self, host: &str, port: u16) -> Result<(), String> {
        let (org_name, binds) = match &self.serve {
            ServePolicy::Unmanaged => return Ok(()),
            ServePolicy::Unreadable => {
                return Err("the managed relay policy cannot be read".to_owned());
            }
            ServePolicy::Off { org_name } => {
                return Err(format!(
                    "hosting a collaboration relay is disabled by {}",
                    org_or_default(org_name.as_deref())
                ));
            }
            ServePolicy::Binds { org_name, binds } => (org_name.as_deref(), binds),
        };
        let host = host.to_lowercase();
        if matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost") {
            return Ok(());
        }
        let org = org_or_default(org_name);
        match binds {
            Some(binds) if binds.iter().any(|e| entry_matches(e, &host, port)) => Ok(()),
            Some(_) => Err(format!(
                "bind {host}:{port} is not in the managed relay allowlist ({org})"
            )),
            None => Err(format!(
                "binding the relay to a non-localhost address requires an admin allowlist ({org})"
            )),
        }
    }
}

fn same_origin(a: &str, b: &str) -> bool {
    matches!((Url::parse(a), Url::parse(b)), (Ok(a), Ok(b)) if a.origin() == b.origin())
}

/// May this device host a share through `ws_base`? `serving` is the address of the relay this device serves right
/// now. Only that one is its own, governed by `allowServe` and `allowedBinds`; the same address after it stopped
/// serving is a relay like any other and has to pass `allowedRelays`.
///
/// # Errors
///
/// The refusal text, safe to show; for a relay outside `allowedRelays` the same as when joining.
pub fn authorize_relay_host(
    ws_base: &str,
    serving: Option<&str>,
    policy: &HostingPolicy,
) -> Result<(), String> {
    if !serving.is_some_and(|own| same_origin(ws_base, own)) {
        return authorize_relay_connect(ws_base, &policy.relays);
    }
    let malformed = || "malformed relay endpoint".to_owned();
    let url = Url::parse(ws_base).map_err(|_| malformed())?;
    let (host, port) = host_port(&url).ok_or_else(malformed)?;
    policy.authorize_bind(host, port)
}

/// A relay to host through (`RelayTarget`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct RelayTarget {
    /// The origin a socket dials, `ws(s)://host[:port]`.
    pub ws_base: String,
    /// Its http(s) form, for browser links.
    pub http_base: String,
    /// Shown to the user.
    pub label: String,
    /// Where the address came from, for display and the audit trail. No check reads it.
    pub source: String,
    /// The phone page browser links point at instead of `http_base`.
    pub pwa_base: Option<String>,
    /// The relay asks for the sign-in token.
    pub gated: bool,
}

/// A [`RelayTarget`] that passed the hosting check; both kinds of share take only this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedRelay {
    target: RelayTarget,
    /// The parsed `<wsBase>/r/`, so what is dialed is what was checked.
    rooms: RelayUrl,
}

impl ApprovedRelay {
    /// Runs [`authorize_relay_host`] on `target`.
    ///
    /// # Errors
    ///
    /// The refusal text, or that the address is not a ws(s) one.
    pub fn check(
        target: RelayTarget,
        serving: Option<&str>,
        policy: &HostingPolicy,
    ) -> Result<Self, String> {
        authorize_relay_host(&target.ws_base, serving, policy)?;
        RelayUrl::parse(&target.ws_base)?;
        let rooms = format!("{}/r/", target.ws_base.trim_end_matches('/'));
        if !same_origin(&target.ws_base, &rooms) {
            return Err("malformed relay endpoint".to_owned());
        }
        Ok(Self {
            target,
            rooms: RelayUrl::parse(&rooms)?,
        })
    }

    /// The relay.
    #[must_use]
    pub fn target(&self) -> &RelayTarget {
        &self.target
    }

    /// The address of a room minted by [`crate::link::generate_room_id`].
    #[must_use]
    pub(crate) fn room(&self, room_id: &str) -> RelayUrl {
        RelayUrl(format!("{}{room_id}", self.rooms.as_str()))
    }

    /// Whether the socket presents the sign-in token: the relay asks for it and [`token_transport_ok`].
    #[must_use]
    pub fn sends_token(&self) -> bool {
        self.target.gated && token_transport_ok(&self.target.ws_base)
    }
}

/// The hosted LUCID relay: by its parsed host name, over wss only.
#[must_use]
pub fn is_hosted_relay(ws_base: &str) -> bool {
    Url::parse(ws_base)
        .is_ok_and(|u| u.scheme() == "wss" && u.host_str() == Some("relay.aiworkshopapps.com"))
}

/// Whether the sign-in token may travel to `ws_base`: over wss, or over plain ws to this machine.
#[must_use]
pub fn token_transport_ok(ws_base: &str) -> bool {
    Url::parse(ws_base).is_ok_and(|u| {
        u.scheme() == "wss"
            || (u.scheme() == "ws"
                && matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
    })
}

fn is_ws(url: &Url) -> bool {
    matches!(url.scheme(), "ws" | "wss") && url.host_str().is_some_and(|h| !h.is_empty())
}

/// A relay address a socket can dial: ws or wss with a host.
#[must_use]
pub fn is_relay_ws_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| is_ws(&u))
}
