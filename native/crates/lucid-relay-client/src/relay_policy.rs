// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The managed list of allowed relays: `authorizeRelayConnect` and `authorizeRelayBind` of
//! `desktop/managed_config.ts`, and the hosting check of `desktop/collab/manager.ts` over both (ADR-0847). Reading
//! the managed configuration is not here; the caller passes what it read. A guest's
//! [`crate::relay_client::CollabSocket`] takes a [`RelayUrl`], a host's a [`HostUrl`], which asks again before every
//! dial.

use std::rc::Rc;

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
    if !config.is_object() {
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
    /// Checks `ws_url`, which has to be a ws(s) address without a user name, password, query or fragment. The address
    /// kept is the parsed one, so the socket dials what was checked.
    ///
    /// # Errors
    ///
    /// As [`authorize_relay_connect`], or what is wrong with the address.
    pub fn authorize(ws_url: &str, policy: &RelayPolicy) -> Result<Self, String> {
        authorize_relay_connect(ws_url, policy)?;
        parse_room(ws_url).map(Self)
    }

    /// The address to dial.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The parsed form of a ws(s) address. The scheme has to be spelled out: the check above reads it that way too.
fn parse_room(ws_url: &str) -> Result<String, String> {
    let url = Url::parse(ws_url)
        .ok()
        .filter(|url| has_ws_scheme(ws_url) && is_ws(url))
        .ok_or("a relay address starts with ws:// or wss://")?;
    if !is_bare(ws_url) {
        return Err(NOT_BARE.to_owned());
    }
    Ok(url.into())
}

const NOT_BARE: &str = "a relay address is a scheme, a host and a port, without a user name, password, query or fragment";

/// An address without a user name, password, query or fragment (`isRelayOrigin`).
fn is_bare(url: &str) -> bool {
    !url.contains(['?', '#'])
        && Url::parse(url).is_ok_and(|u| u.username().is_empty() && u.password().is_none())
}

/// What an end of a share dials.
pub trait DialAddress: sealed::Sealed {
    /// The address, and for a host the question asked before every dial.
    #[doc(hidden)]
    fn into_parts(self) -> (String, Option<AskDial>);
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::RelayUrl {}
    impl Sealed for super::HostUrl {}
}

impl DialAddress for RelayUrl {
    fn into_parts(self) -> (String, Option<AskDial>) {
        (self.0, None)
    }
}

/// Whether a host may dial its relay now.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "yes or no")]
pub enum DialAnswer {
    /// It may.
    Approved,
    /// The share is over, for this reason.
    Refused(String),
}

/// A question on its way: polled until it returns the answer. Nothing is dialed before.
pub type DialQuestion = Box<dyn FnMut() -> Option<DialAnswer>>;

/// Asks whether the relay may be dialed now.
pub type AskDial = Rc<dyn Fn() -> DialQuestion>;

/// What the hosting check needs to know, read anew each time.
pub trait HostingFacts {
    /// The managed policy in force right now. One that is there but cannot be read is [`HostingPolicy::unreadable`].
    fn policy(&self) -> HostingPolicy;
    /// The address of the relay this device serves right now.
    fn serving(&self) -> Option<String>;
}

/// A room to host, on a relay that passed the hosting check, with the check itself: the socket asks before each dial
/// and before it presents a sign-in token. The room id is part of the invite, so `Debug` does not print it.
///
/// It is the only address a host takes, so an address that passed the check for joining does not compile:
///
/// ```compile_fail,E0308
/// use lucid_relay_client::crypto::ShareKey;
/// use lucid_relay_client::relay_client::{CollabSocketOptions, WebSocketFactory};
/// use lucid_relay_client::relay_policy::RelayUrl;
/// fn host(joining: RelayUrl, key: ShareKey, factory: WebSocketFactory) {
///     CollabSocketOptions::new(joining, key, factory);
/// }
/// ```
#[derive(Clone)]
pub struct HostUrl {
    url: String,
    ask: AskDial,
}

impl std::fmt::Debug for HostUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostUrl")
    }
}

impl DialAddress for HostUrl {
    fn into_parts(self) -> (String, Option<AskDial>) {
        (self.url, Some(self.ask))
    }
}

impl HostUrl {
    /// The room `room_id` on `relay`, which is checked now and before every dial.
    ///
    /// # Errors
    ///
    /// As [`ApprovedRelay::check`].
    pub fn approve(
        relay: RelayTarget,
        room_id: &str,
        facts: Rc<dyn HostingFacts>,
    ) -> Result<Self, String> {
        let approved = ApprovedRelay::check(relay, facts.serving().as_deref(), &facts.policy())?;
        Ok(approved.room(room_id, ask_facts(approved.target.clone(), facts)))
    }

    /// The address to dial.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.url
    }
}

/// The hosting check of `relay` as the question before a dial.
pub(crate) fn ask_facts(relay: RelayTarget, facts: Rc<dyn HostingFacts>) -> AskDial {
    Rc::new(move || {
        let answer =
            match authorize_relay_host(&relay.ws_base, facts.serving().as_deref(), &facts.policy())
            {
                Ok(()) => DialAnswer::Approved,
                Err(why) => DialAnswer::Refused(why),
            };
        Box::new(move || Some(answer.clone()))
    })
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rules {
    Set {
        relays: RelayPolicy,
        serve: ServePolicy,
    },
    /// There is a policy that is not one, with the reason to show.
    Unreadable(&'static str),
    /// A `collab` setting has the wrong type, with the reason to show.
    WrongSetting(String),
}

/// The managed policy for hosting a share: `collab.allowedRelays` for every relay but this device's own, which
/// `collab.allowServe` and `collab.allowedBinds` govern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostingPolicy(Rules);

impl HostingPolicy {
    /// No managed configuration on this device.
    #[must_use]
    pub fn unmanaged() -> Self {
        Self(Rules::Set {
            relays: RelayPolicy::Open,
            serve: ServePolicy::Unmanaged,
        })
    }

    /// A managed configuration exists but cannot be read: nothing is approved.
    #[must_use]
    pub fn unreadable() -> Self {
        Self(Rules::Unreadable(
            "the organization's policy is present but cannot be read, so sharing is turned off",
        ))
    }

    /// From the parsed managed configuration. One that is not an object, or a `collab` setting of the wrong type,
    /// approves nothing.
    #[must_use]
    pub fn from_config(config: &Value) -> Self {
        if !config.is_object() {
            return Self(Rules::Unreadable(
                "the organization's policy is not a set of settings, so sharing is turned off",
            ));
        }
        let org_name = config.get("orgName").and_then(Value::as_str);
        let wrong = |setting: &str, what: &str| {
            let org = org_or_default(org_name);
            Self(Rules::WrongSetting(format!(
                "the {setting} setting of {org}'s policy is not {what}, so sharing is turned off"
            )))
        };
        let collab = config.get("collab").filter(|c| **c != Value::Null);
        if collab.is_some_and(|c| !c.is_object()) {
            return wrong("collab", "a set of collaboration settings");
        }
        let setting = |key: &str| collab.and_then(|c| c.get(key));
        // Only an absent key is no setting: `null` has the wrong type.
        let list = |key: &str| match (setting(key), entries(setting(key))) {
            (None, _) => Ok(None),
            (Some(_), Ok(Some(list))) => Ok(Some(list).filter(|l| !l.is_empty())),
            _ => Err(WrongType),
        };
        let Ok(relays) = list("allowedRelays") else {
            return wrong("allowedRelays", "a list of relay addresses");
        };
        let Ok(binds) = list("allowedBinds") else {
            return wrong("allowedBinds", "a list of addresses");
        };
        let org_name = org_name.map(str::to_owned);
        let serve = match setting("allowServe") {
            None | Some(Value::Bool(true)) => ServePolicy::Binds {
                org_name: org_name.clone(),
                binds,
            },
            Some(Value::Bool(false)) => ServePolicy::Off {
                org_name: org_name.clone(),
            },
            Some(_) => return wrong("allowServe", "true or false"),
        };
        let relays = match relays {
            Some(relays) => RelayPolicy::Allow { org_name, relays },
            None => RelayPolicy::Open,
        };
        Self(Rules::Set { relays, serve })
    }

    /// Whether an organization manages this device; true also when its configuration cannot be read.
    #[must_use]
    pub fn is_managed(&self) -> bool {
        !matches!(
            self.0,
            Rules::Set {
                serve: ServePolicy::Unmanaged,
                ..
            }
        )
    }
}

impl ServePolicy {
    fn authorize(&self, host: &str, port: u16) -> Result<(), String> {
        let (org_name, binds) = match self {
            Self::Unmanaged => return Ok(()),
            Self::Off { org_name } => {
                return Err(format!(
                    "hosting a collaboration relay is disabled by {}",
                    org_or_default(org_name.as_deref())
                ));
            }
            Self::Binds { org_name, binds } => (org_name.as_deref(), binds),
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
    if let Rules::Unreadable(why) = &policy.0 {
        return Err((*why).to_owned());
    }
    if !is_bare(ws_base) {
        return Err(NOT_BARE.to_owned());
    }
    let (relays, serve) = match &policy.0 {
        Rules::Set { relays, serve } => (relays, serve),
        Rules::WrongSetting(why) => return Err(why.clone()),
        Rules::Unreadable(why) => return Err((*why).to_owned()),
    };
    if !serving.is_some_and(|own| same_origin(ws_base, own)) {
        return authorize_relay_connect(ws_base, relays);
    }
    let malformed = || "malformed relay endpoint".to_owned();
    let url = Url::parse(ws_base).map_err(|_| malformed())?;
    let (host, port) = host_port(&url).ok_or_else(malformed)?;
    serve.authorize(host, port)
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
    rooms: String,
}

impl ApprovedRelay {
    /// Runs [`authorize_relay_host`] on `target`.
    ///
    /// # Errors
    ///
    /// The refusal text, or what is wrong with the address.
    pub fn check(
        target: RelayTarget,
        serving: Option<&str>,
        policy: &HostingPolicy,
    ) -> Result<Self, String> {
        authorize_relay_host(&target.ws_base, serving, policy)?;
        parse_room(&target.ws_base)?;
        let rooms = format!("{}/r/", target.ws_base.trim_end_matches('/'));
        if !same_origin(&target.ws_base, &rooms) {
            return Err("malformed relay endpoint".to_owned());
        }
        Ok(Self {
            target,
            rooms: parse_room(&rooms)?,
        })
    }

    /// The relay.
    #[must_use]
    pub fn target(&self) -> &RelayTarget {
        &self.target
    }

    /// The address of a room, with the question asked before each dial.
    pub(crate) fn room(&self, room_id: &str, ask: AskDial) -> HostUrl {
        HostUrl {
            url: format!("{}{room_id}", self.rooms),
            ask,
        }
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

/// A relay address a socket can dial: ws or wss with a host, and nothing but the scheme, host and port before a path.
#[must_use]
pub fn is_relay_ws_url(url: &str) -> bool {
    is_bare(url) && Url::parse(url).is_ok_and(|u| is_ws(&u))
}
