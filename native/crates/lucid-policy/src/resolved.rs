// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A name is judged together with the addresses it stands for (ADR-0857, `desktop/egress_policy.ts`): the judgement
//! of one resolved address, the decision over all of them, the lookup, the proxy from the environment, and the checked
//! addresses of a request LUCID sends itself.

use std::borrow::Cow;
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use hyper_util::client::proxy::matcher::Matcher;

use crate::address::blocked_address;
use crate::egress_policy::{
    EgressDecision, EgressStore, EgressVerdict, EgressVia, RememberKind, always_asks, clamp_egress,
    clamp_posture, decide_egress, default_egress_path, egress_whitelist_entry, extract_host,
    is_ip_literal, is_private_or_lan_host, load_egress, user_list,
};
use crate::managed_config::{ManagedEgressPolicy, PolicyList, managed_policy_now};
use crate::network_whitelist::{
    EntryKind, HostEntry, WhitelistContext, WhitelistStore, default_whitelist_path, embedded_ipv4,
    entry_allows, entry_applies, entry_covers, is_metadata_host, load_whitelist, managed_entries,
    match_ip, unreadable_store,
};

/// The lists and the context a decision is made with.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the TS input object")]
pub struct Lists<'a> {
    /// The project and whether this is a loop, for scoped entries.
    pub ctx: &'a WhitelistContext,
    /// The organization's lists.
    pub managed: Option<&'a ManagedEgressPolicy>,
    /// The user's whitelist.
    pub whitelist: &'a WhitelistStore,
    /// The user's egress choices.
    pub egress: &'a EgressStore,
}

/// How serious the reason against an address is, so a name with several addresses is asked about the most serious one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum Rank {
    /// An address on the local network, or one set aside for special use.
    Local,
    /// This machine's own address.
    Loopback,
    /// A metadata, denied or always-ask address, or one that cannot be judged.
    Listed,
    /// Refused without a question.
    Refused,
}

/// Why an address may not be reached unasked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `AddressVerdict` object")]
pub struct AddressAsk {
    /// How serious it is.
    pub rank: Rank,
    /// The sentence for the user.
    pub question: Option<String>,
    /// What "allow this site" keeps for it.
    pub remember: Option<RememberKind>,
    /// The reason of a refusal nobody is asked about.
    pub refused: Option<String>,
}

impl AddressAsk {
    fn bare(rank: Rank) -> Self {
        Self {
            rank,
            question: None,
            remember: None,
            refused: None,
        }
    }
}

/// Addresses some proxy programs give out in place of a site's own (set aside for tests).
const BENCHMARK: &str = "198.18.0.0/15";

/// The lists as every address of one name is judged with: the managed lists read and the egress store clamped once.
struct Judge<'a> {
    lists: Lists<'a>,
    egress: Cow<'a, EgressStore>,
    /// `None`: the list cannot be read, so it holds back every address.
    denied: Option<Vec<HostEntry>>,
    allowed: Vec<HostEntry>,
}

impl<'a> Judge<'a> {
    fn new(lists: Lists<'a>) -> Self {
        let (egress, denied, allowed) = match lists.managed {
            None => (Cow::Borrowed(lists.egress), Some(Vec::new()), Vec::new()),
            Some(m) => (
                Cow::Owned(clamp_egress(lists.egress, Some(m))),
                managed_entries(&m.denied_hosts),
                match &m.allowed_hosts {
                    PolicyList::Strings(hosts) => user_list(hosts).collect(),
                    _ => Vec::new(),
                },
            ),
        };
        Self {
            lists,
            egress,
            denied,
            allowed,
        }
    }

    fn judge(&self, host: &str, address: &str) -> Result<(), AddressAsk> {
        let listed = || AddressAsk::bare(Rank::Listed);
        // Only an address as a resolver writes it counts; anything else (another spelling, a name) holds the request
        // back.
        let bare = address.split('%').next().unwrap_or(address);
        if bare.parse::<IpAddr>().is_err() {
            return Err(listed());
        }
        let target: Cow<'_, str> = if bare.contains(':') {
            Cow::Owned(format!("[{bare}]"))
        } else {
            Cow::Borrowed(bare)
        };
        let Some(a) = extract_host(&target).filter(|a| is_ip_literal(a)) else {
            return Err(listed());
        };
        // An IPv6 form that carries an IPv4 address is held back by every rule that holds back that IPv4 address.
        let inner = embedded_ipv4(&a).filter(|inner| *inner != a);
        let both = || [Some(a.as_str()), inner.as_deref()].into_iter().flatten();
        let denied = |x: &str| {
            self.denied
                .as_ref()
                .is_none_or(|list| list.iter().any(|e| entry_covers(e, x, true)))
        };
        if both().any(|x| denied(x) || always_asks(&self.egress, x)) {
            return Err(listed());
        }
        let ctx = self.lists.ctx;
        let whitelist = self.lists.whitelist;
        let entry =
            || egress_whitelist_entry(Some(whitelist), &target, self.lists.managed, ctx).is_some();
        if both().any(is_metadata_host) {
            if entry() {
                return Ok(());
            }
            return Err(AddressAsk {
                question: Some(format!(
                    "{host} is at {a}, the address of a cloud metadata service"
                )),
                ..listed()
            });
        }
        let why = blocked_address(&a);
        if why == Some("an unspecified address") {
            return Err(AddressAsk {
                refused: Some(format!("{host} is blocked by your network's name service")),
                ..AddressAsk::bare(Rank::Refused)
            });
        }
        let lan = is_private_or_lan_host(&a);
        if why.is_none() && !lan {
            return Ok(());
        }
        // While the always-ask list cannot be read, it may hold this address: a request no one is asked about is
        // refused.
        if self.egress.unreadable {
            return Err(listed());
        }
        if lan && !is_ip_literal(host) && is_private_or_lan_host(host) {
            return Ok(());
        }
        let every_site = clamp_posture(whitelist.posture, self.lists.managed).allow_all
            || self.egress.danger_mode;
        if every_site && (lan || match_ip(BENCHMARK, &a)) {
            return Ok(());
        }
        if entry()
            || user_list(&self.egress.allow_hosts).any(|e| entry_allows(&e, &a))
            || self
                .allowed
                .iter()
                .any(|e| e.cidr.is_none() && entry_covers(e, host, false))
        {
            return Ok(());
        }
        let kind = if both().any(is_loopback) {
            RememberKind::Loopback
        } else {
            RememberKind::Local
        };
        if remembered(whitelist, host, ctx, kind) {
            return Ok(());
        }
        Err(AddressAsk {
            rank: if kind == RememberKind::Loopback {
                Rank::Loopback
            } else {
                Rank::Local
            },
            question: Some(if lan {
                format!("{host} is at {a} on your local network")
            } else {
                format!("{host} is at {a}, an address set aside for special use")
            }),
            remember: Some(kind),
            refused: None,
        })
    }
}

/// Whether the organization's denied list holds `address`, a text as a resolver writes an address, or the IPv4 address
/// it carries. A list with at least one address or block holds the unspecified addresses too, as dialing one reaches
/// this machine. A list that cannot be read holds every address, and so does a list with entries for a text that is not
/// an address.
pub(crate) fn org_denies(managed: &ManagedEgressPolicy, address: &str) -> bool {
    let Some(denied) = managed_entries(&managed.denied_hosts) else {
        return true;
    };
    if denied.is_empty() {
        return false;
    }
    let bare = address.split('%').next().unwrap_or(address);
    let Some(a) = extract_host(bare).filter(|_| bare.parse::<IpAddr>().is_ok()) else {
        return true;
    };
    let by_address = denied
        .iter()
        .any(|e| e.cidr.is_some() || is_ip_literal(&e.host));
    let covers = |x: &str| {
        denied.iter().any(|e| entry_covers(e, x, true))
            || (by_address && blocked_address(x) == Some("an unspecified address"))
    };
    covers(&a) || embedded_ipv4(&a).is_some_and(|x| covers(&x))
}

fn is_loopback(a: &str) -> bool {
    a == "::1" || match_ip("127.0.0.0/8", a)
}

/// The user's entry for exactly this name keeps `kind` (in its scope).
fn remembered(
    whitelist: &WhitelistStore,
    host: &str,
    ctx: &WhitelistContext,
    kind: RememberKind,
) -> bool {
    whitelist.entries.iter().any(|e| {
        kind.of(e) == Some(true)
            && e.kind == EntryKind::Domain
            && extract_host(&e.pattern).as_deref() == Some(host)
            && entry_applies(e, host, ctx)
    })
}

/// May the name `host` be reached at `address`, a text as a resolver writes an address? The address gets the rules of
/// a typed address: one on an organization's denied list, or on the user's always-ask list, asks; a metadata address
/// needs an exact entry of the user for it; an unspecified address is refused; a public address is fine. An address on
/// the local network is fine for a name that is local by itself, under Allow all websites or the choice to allow every
/// site, under an entry or range of the user's lists for the address, for a host an organization allows, and for the
/// user's exact entry of the name once the user allowed it there; this machine's own address needs that answer for
/// itself. Otherwise the user is asked.
///
/// # Errors
/// Why the address may not be reached unasked.
pub fn address_verdict(host: &str, address: &str, lists: Lists<'_>) -> Result<(), AddressAsk> {
    Judge::new(lists).judge(host, address)
}

/// [`decide_egress`], with the addresses the name resolved to: an allowed name is allowed only when every address
/// passes [`address_verdict`], and the most serious reason is shown (of equally serious ones the first). No addresses:
/// no lookup was made. An address typed as is is decided by itself.
pub fn decide_resolved<A: AsRef<str>>(
    url: &str,
    lists: Lists<'_>,
    addresses: &[A],
) -> EgressDecision {
    let by_name = decide_egress(url, lists.ctx, lists.managed, lists.whitelist, lists.egress);
    if by_name.verdict != EgressVerdict::Allow || addresses.is_empty() {
        return by_name;
    }
    let Some(host) = extract_host(url).filter(|h| !is_ip_literal(h)) else {
        return by_name;
    };
    let judge = Judge::new(lists);
    let worst = addresses
        .iter()
        .filter_map(|a| judge.judge(&host, a.as_ref()).err())
        .reduce(|worst, next| if next.rank > worst.rank { next } else { worst });
    match worst {
        None => by_name,
        Some(ask) => EgressDecision {
            question: ask.question,
            remember: ask.remember,
            refused: ask.refused,
            ..EgressDecision::new(EgressVerdict::Prompt, EgressVia::Host)
        },
    }
}

// ---- lookup ------------------------------------------------------------------------------------

/// The answer of a lookup under way.
pub type Lookup = Pin<Box<dyn Future<Output = io::Result<Vec<SocketAddr>>> + Send>>;

/// Looks a name up: every address it stands for, in the order to try them (the port is not set).
pub type Resolver = Arc<dyn Fn(String) -> Lookup + Send + Sync>;

/// The longest wait for a lookup.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// The system resolver: all families, in its order.
pub fn system_resolver() -> Resolver {
    Arc::new(|name| {
        Box::pin(async move { Ok(tokio::net::lookup_host((name, 0)).await?.collect()) })
    })
}

/// The addresses of `host`, within [`LOOKUP_TIMEOUT`].
///
/// # Errors
/// The lookup failed, gave no address or took too long.
pub async fn look_up(resolve: &Resolver, host: &str) -> io::Result<Vec<SocketAddr>> {
    let addresses = tokio::time::timeout(LOOKUP_TIMEOUT, resolve(host.to_owned()))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer in time"))??;
    if addresses.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no address"));
    }
    Ok(addresses)
}

/// The text a resolved address is judged as.
pub(crate) fn texts(addresses: &[SocketAddr]) -> Vec<String> {
    addresses.iter().map(|a| a.ip().to_string()).collect()
}

// ---- proxy from the environment ----------------------------------------------------------------

/// The proxy variables as LUCID's HTTP client (reqwest) reads them: the matcher it builds itself, so a request it
/// hands to a proxy is one LUCID did not have to resolve.
pub struct ProxyEnv(Matcher);

impl fmt::Debug for ProxyEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProxyEnv")
    }
}

impl ProxyEnv {
    /// What a client built now would use.
    pub fn from_system() -> Self {
        Self(Matcher::from_system())
    }

    /// The values of the variables, empty for one that is not set.
    pub fn from_values(all: &str, http: &str, https: &str, excluded: &str) -> Self {
        Self(
            Matcher::builder()
                .all(all)
                .http(http)
                .https(https)
                .no(excluded)
                .build(),
        )
    }

    /// Whether a proxy carries a request to `url`. Such a request is sent to that proxy by name.
    pub fn carries(&self, url: &str) -> bool {
        let Ok(mut url) = url::Url::parse(url) else {
            return false;
        };
        // A websocket starts as a request of the scheme below it.
        let scheme = match url.scheme() {
            "http" | "ws" => "http",
            "https" | "wss" => "https",
            _ => return false,
        };
        if url.set_scheme(scheme).is_err() {
            return false;
        }
        http::Uri::try_from(url.as_str()).is_ok_and(|uri| self.0.intercept(&uri).is_some())
    }
}

// ---- the ask path and LUCID's own requests -----------------------------------------------------

/// The addresses to judge `url` with: none when the host is an address typed as is, or a proxy carries the request.
async fn addresses_for(
    host: &str,
    url: &str,
    resolve: &Resolver,
    proxy: &ProxyEnv,
) -> io::Result<Option<Vec<SocketAddr>>> {
    if is_ip_literal(host) || proxy.carries(url) {
        return Ok(None);
    }
    look_up(resolve, host).await.map(Some)
}

/// The decision with the addresses the name stands for. A name refused by itself is not looked up. A name LUCID could
/// not look up asks, saying so, until the user allows it for that name.
pub async fn decide_looked_up(
    url: &str,
    lists: Lists<'_>,
    resolve: &Resolver,
    proxy: &ProxyEnv,
) -> EgressDecision {
    let by_name = decide_egress(url, lists.ctx, lists.managed, lists.whitelist, lists.egress);
    if by_name.verdict != EgressVerdict::Allow {
        return by_name;
    }
    let Some(host) = extract_host(url) else {
        return by_name;
    };
    match addresses_for(&host, url, resolve, proxy).await {
        Ok(None) => by_name,
        Ok(Some(addresses)) => decide_resolved(url, lists, &texts(&addresses)),
        Err(_) => {
            // The choice to allow every site covers it too; a name on the always-ask or denied list never got this
            // far.
            if clamp_egress(lists.egress, lists.managed).danger_mode
                || remembered(lists.whitelist, &host, lists.ctx, RememberKind::NoLookup)
            {
                return by_name;
            }
            EgressDecision {
                question: Some(format!("LUCID could not look up {host}")),
                remember: Some(RememberKind::NoLookup),
                ..EgressDecision::new(EgressVerdict::Prompt, EgressVia::Host)
            }
        }
    }
}

/// Calls `f` with the live policy and the user's files, each read once. A list whose path cannot be known (no home
/// folder) is one that cannot be read.
pub(crate) fn with_live_lists<T>(ctx: &WhitelistContext, f: impl FnOnce(Lists<'_>) -> T) -> T {
    let managed = managed_policy_now()
        .policy
        .config()
        .and_then(crate::managed_config::ManagedConfig::egress_policy);
    let whitelist = default_whitelist_path()
        .as_deref()
        .map_or_else(unreadable_store, load_whitelist);
    let egress = default_egress_path().as_deref().map_or_else(
        || EgressStore {
            unreadable: true,
            ..EgressStore::default()
        },
        load_egress,
    );
    f(Lists {
        ctx,
        managed: managed.as_ref(),
        whitelist: &whitelist,
        egress: &egress,
    })
}

/// [`decide_looked_up`] over the live policy, the user's files, the system resolver and the environment
/// (`egressDecisionResolved`). The lists are read once.
pub async fn egress_decision_resolved(url: &str, ctx: &WhitelistContext) -> EgressDecision {
    // The files are read now; the future that borrows them lives no longer than this call.
    let (managed, whitelist, egress) = with_live_lists(ctx, |l| {
        (l.managed.cloned(), l.whitelist.clone(), l.egress.clone())
    });
    let lists = Lists {
        ctx,
        managed: managed.as_ref(),
        whitelist: &whitelist,
        egress: &egress,
    };
    decide_looked_up(url, lists, &system_resolver(), &ProxyEnv::from_system()).await
}

/// Where a request LUCID sends itself goes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two cases of the TS result")]
pub enum Checked {
    /// As it is: to a proxy from the environment, or to an address typed as is.
    AsIs,
    /// To one of these checked addresses, in order; the name stays the Host and the TLS server name, and no proxy from
    /// the environment is used.
    Pinned(Vec<SocketAddr>),
}

/// Why a request LUCID sends itself is not sent.
#[derive(Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the two failures of the TS function"
)]
pub enum CheckError {
    /// The name did not resolve in time.
    Lookup(io::Error),
    /// The policy refuses the first address named here; one that would ask is refused too.
    Refused {
        /// The address.
        address: String,
        /// The sentence of the judgement, when it has one.
        reason: Option<String>,
    },
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lookup(e) => write!(f, "the name could not be looked up: {e}"),
            Self::Refused { address, reason } => match reason {
                Some(reason) => f.write_str(reason),
                None => write!(f, "the address {address} is not allowed"),
            },
        }
    }
}

impl std::error::Error for CheckError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Lookup(e) => Some(e),
            Self::Refused { .. } => None,
        }
    }
}

/// For a request LUCID sends itself without asking anyone (`checkedAddress`): where to send it.
///
/// # Errors
/// The name does not resolve, or an address is refused.
pub async fn checked_address(
    url: &str,
    lists: Lists<'_>,
    resolve: &Resolver,
    proxy: &ProxyEnv,
) -> Result<Checked, CheckError> {
    let Some(host) = extract_host(url) else {
        return Ok(Checked::AsIs);
    };
    let found = addresses_for(&host, url, resolve, proxy)
        .await
        .map_err(CheckError::Lookup)?;
    let judged = match &found {
        Some(addresses) => texts(addresses),
        // An address typed as is is judged as itself and sent as it is.
        None if is_ip_literal(&host) => vec![host.clone()],
        None => return Ok(Checked::AsIs),
    };
    let judge = Judge::new(lists);
    for address in judged {
        if let Err(ask) = judge.judge(&host, &address) {
            return Err(CheckError::Refused {
                address,
                reason: ask.refused.or(ask.question),
            });
        }
    }
    Ok(found.map_or(Checked::AsIs, Checked::Pinned))
}
