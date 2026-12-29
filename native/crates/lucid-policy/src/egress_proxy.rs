// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The mediated egress proxy of a sandboxed child (`harness/runs/egress_proxy.ts`, ADR-0166, ADR-0445, ADR-0857): a
//! loopback DNS resolver and an HTTP proxy (CONNECT tunnels and absolute-form `http://` requests). Every query, tunnel
//! and forward is decided by the rules of the browser tools, and only an `allow` passes: a child cannot be asked in
//! the middle of a system call.
//!
//! A name that is allowed by itself is looked up once and decided again with its addresses, and the proxy dials
//! exactly those addresses. It runs as tasks on the caller's tokio runtime. Dropping the [`EgressProxy`] ends it, and
//! a child steered at it can then neither resolve nor connect.
//!
//! [`ensure_egress_proxy`] keeps the one proxy of a process (`ensureEgressProxy`), and [`audit_sink`] reports the
//! first refusal of each host to a callback (`desktop/egress_audit.ts`).

pub mod dns;
mod shared;

pub use shared::{audit_sink, ensure_egress_proxy, running_egress_proxy_url, stop_egress_proxy};

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use crate::egress_policy::{
    EgressDecision, EgressStore, EgressVerdict, EgressVia, always_asks, clamp_egress, extract_host,
    is_ip_literal,
};
use crate::jsutil::js_trim;
use crate::managed_config::PolicyList;
use crate::network_whitelist::{
    EntryKind, MAX_AUTHORITY, WhitelistContext, WhitelistEntry, entry_applies, ipv4_to_int,
};
use crate::resolved::{
    Lists, Resolver, decide_resolved, look_up, org_denies, system_resolver, texts, with_live_lists,
};

/// The longest DNS name, without its trailing dot.
const MAX_NAME: usize = 253;
/// The longest buffered request head (bodies are never buffered).
const MAX_HEAD: usize = 64 * 1024;
/// The longest CONNECT line, refused before the target is read.
const MAX_CONNECT_LINE: usize = 8 * 1024;
/// The longest a refused client is waited for to read its answer.
const DRAIN: Duration = Duration::from_secs(2);

const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection Established\r\nConnection: close\r\n\r\n";
const BAD_GATEWAY: &[u8] = b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n";
const BUSY: &[u8] = b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\nLUCID egress proxy: too many connections.\r\n";
const LINE_TOO_LONG: &[u8] = b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\nLUCID egress proxy: the CONNECT line is too long.\r\n";

/// Through or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum Action {
    /// The request goes on.
    Allow,
    /// It is refused.
    Deny,
}

/// Which listener saw the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum Channel {
    /// A DNS query.
    Dns,
    /// A CONNECT tunnel or a plain HTTP forward.
    Connect,
}

/// Why a request was allowed or refused: the audit record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `EgressProxyDecision` object"
)]
pub struct ProxyDecision {
    /// Through or not.
    pub action: Action,
    /// The host that was decided on, at most 253 characters.
    pub host: String,
    /// `allowed`, `prompt-not-auto-allowed` (with the sentence after a colon), `refused: ...`, `unparseable-host`,
    /// `decision-error`, `lookup-failed` or `unsupported-request`.
    pub reason: String,
    /// The layer of the rules that decided; `None`: the proxy refused by itself.
    pub via: Option<EgressVia>,
}

impl ProxyDecision {
    /// The TS string of `via`.
    pub fn via_str(&self) -> &'static str {
        self.via.map_or("fail-closed", EgressVia::as_str)
    }

    fn refused(host: &str, reason: &str) -> Self {
        Self {
            action: Action::Deny,
            host: host.to_owned(),
            reason: reason.to_owned(),
            via: None,
        }
    }
}

/// One mediated request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `ProxyEvent` object")]
pub struct ProxyEvent {
    /// Which listener.
    pub channel: Channel,
    /// What was decided.
    pub decision: ProxyDecision,
}

/// The audit fields of a refused request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS audit object")]
pub struct BlockAudit {
    /// `dns_query_blocked` or `subprocess_egress_blocked`.
    pub kind: &'static str,
    /// `subprocess-dns` or `subprocess-connect`.
    pub tool: &'static str,
    /// The listener that refused.
    pub channel: Channel,
    /// The host, `(unparsed)` when there is none.
    pub host: String,
    /// The sentence.
    pub reason: String,
}

/// The audit fields for a refused request, `None` for an allowed one (the trail records refusals).
pub fn block_audit(event: &ProxyEvent) -> Option<BlockAudit> {
    let d = &event.decision;
    if d.action != Action::Deny {
        return None;
    }
    let host = if d.host.is_empty() {
        "(unparsed)"
    } else {
        &d.host
    };
    let (kind, tool, what) = match event.channel {
        Channel::Dns => ("dns_query_blocked", "subprocess-dns", "DNS"),
        Channel::Connect => ("subprocess_egress_blocked", "subprocess-connect", "CONNECT"),
    };
    Some(BlockAudit {
        kind,
        tool,
        channel: event.channel,
        host: host.to_owned(),
        reason: format!("subprocess {what} to {host} denied ({})", d.reason),
    })
}

/// The bare host of a DNS name or a CONNECT `host[:port]` target: lowercased, port and brackets and trailing dot
/// dropped. A name that is not its own parsed host, case and one trailing dot aside, is `None` and refused: the name
/// decided on is the name resolved and dialed.
pub fn target_host(raw: &str) -> Option<String> {
    let h = raw.to_lowercase();
    let without_port = match h.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => &h,
    };
    let name = without_port.strip_suffix('.').unwrap_or(without_port);
    if h.is_empty() || name.len() > MAX_NAME {
        return None;
    }
    let v6_text = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b":.".contains(&b))
    };
    let bare_v6 = v6_text(&h) && h.bytes().filter(|&b| b == b':').nth(1).is_some();
    // A port out of range has no host.
    let host = if bare_v6 {
        extract_host(&h)
    } else {
        extract_host(&format!("https://{h}"))
    }?;
    let written_as_host = if host.contains(':') {
        bare_v6
            || h.strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                .is_some_and(|(inside, after)| {
                    v6_text(inside)
                        && (after.is_empty()
                            || after.strip_prefix(':').is_some_and(|p| {
                                !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())
                            }))
                })
    } else {
        name == host
    };
    written_as_host.then_some(host)
}

/// The rules the proxy asks: a normalized host, and the addresses it resolved to (none: decided by name).
pub type Decide = Arc<dyn Fn(&str, &[String]) -> EgressDecision + Send + Sync>;

/// Told of every decision.
pub type Observer = Arc<dyn Fn(&ProxyEvent) + Send + Sync>;

/// The rules of the browser and web tools over the live policy and the user's files (`defaultDecide`).
pub fn live_decide(ctx: WhitelistContext) -> Decide {
    Arc::new(move |host, addresses| {
        with_live_lists(&ctx, |lists| decide_for_child(host, lists, addresses))
    })
}

/// The decision for a normalized `host` a child asks for, over the given lists: [`decide_resolved`], and an allow
/// stands only when `desktop/egress_policy.ts`, the gate of the session's own tools, allows the host too. That file
/// takes a list entry as written: an entry of `allowHosts` or of the organization's `allowedHosts` opens the host it
/// spells out, and a whitelist entry is an IPv4 address or block, a name or `*.name`. A whitelist entry that names the
/// host only when read more loosely is left out, so the decision goes on to the next rule, as it does there.
///
/// A name that `allowHosts` spells out is decided by the name, whatever address it has, unless the organization's
/// denied list holds one of its addresses. An address typed as is, or one that carries a denied IPv4 address, is
/// refused the same way.
pub fn decide_for_child(host: &str, lists: Lists<'_>, addresses: &[String]) -> EgressDecision {
    let url = if host.contains(':') {
        format!("https://[{host}]/")
    } else {
        format!("https://{host}/")
    };
    let loose =
        |e: &WhitelistEntry| entry_applies(e, host, lists.ctx) && !matches_as_written(e, host);
    let kept;
    let lists = if lists.whitelist.entries.iter().any(loose) {
        let mut whitelist = lists.whitelist.clone();
        whitelist.entries.retain(|e| !loose(e));
        kept = whitelist;
        Lists {
            whitelist: &kept,
            ..lists
        }
    } else {
        lists
    };
    let listed = listed_name(host, lists);
    if lists.managed.is_some_and(|m| {
        (is_ip_literal(host) && org_denies(m, host))
            || (listed && addresses.iter().any(|a| org_denies(m, a)))
    }) {
        return EgressDecision::new(EgressVerdict::Prompt, EgressVia::Host);
    }
    let judged = if listed { &[] } else { addresses };
    let decision = decide_resolved(&url, lists, judged);
    if decision.verdict == EgressVerdict::Allow && !tools_gate_allows(host, decision.via, lists) {
        return EgressDecision::new(EgressVerdict::Prompt, EgressVia::Host);
    }
    decision
}

/// Whether `allowHosts` holds `host` as it is spelled, and neither the always-ask list nor the organization takes it
/// back. A subdomain, another spelling of an entry and an address a listed name has are not that name.
fn listed_name(host: &str, lists: Lists<'_>) -> bool {
    let held = |store: &EgressStore| store.allow_hosts.iter().any(|h| h == host);
    if !held(lists.egress) {
        return false;
    }
    let egress = clamp_egress(lists.egress, lists.managed);
    held(&egress) && !always_asks(&egress, host)
}

/// Whether `desktop/egress_policy.ts` allows `host` too. The tools of a session the lucid CLI starts are gated by that
/// file, and a child reaches no host its session's tools would be asked about. Called for a host [`decide_resolved`]
/// allows, so only the entries that file reads more narrowly are looked at again: it takes a list entry as written.
fn tools_gate_allows(host: &str, via: EgressVia, lists: Lists<'_>) -> bool {
    // The host as that file names it: an IPv6 address keeps its brackets.
    let written = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    // A non-empty allow list of the organization holds the host itself.
    if let Some(PolicyList::Strings(allowed)) = lists.managed.map(|m| &m.allowed_hosts) {
        let mut names = allowed
            .iter()
            .map(|h| js_trim(h).to_lowercase())
            .filter(|h| !h.is_empty())
            .peekable();
        if names.peek().is_some() && !names.any(|h| h == written) {
            return false;
        }
    }
    match via {
        EgressVia::AllowAll => true,
        EgressVia::Whitelist => lists
            .whitelist
            .entries
            .iter()
            .any(|e| entry_applies(e, host, lists.ctx) && matches_as_written(e, host)),
        EgressVia::Host => {
            lists.egress.allow_hosts.contains(&written)
                || clamp_egress(lists.egress, lists.managed).danger_mode
        }
    }
}

/// A whitelist entry read as written: an IPv4 address or block for a dotted address, a name or `*.name` for a name.
fn matches_as_written(e: &WhitelistEntry, host: &str) -> bool {
    let pattern = js_trim(&e.pattern).to_lowercase();
    if e.kind == EntryKind::Ip {
        // Every number is decimal: `010` is ten.
        let Some(address) = ipv4_to_int(host) else {
            return false;
        };
        return match pattern.split_once('/') {
            None => ipv4_to_int(&pattern) == Some(address),
            Some((base, bits)) => match (ipv4_to_int(base), bits.parse::<u32>()) {
                (Some(_), Ok(0)) => true,
                (Some(base), Ok(bits @ 1..=32)) => {
                    let mask = u32::MAX << (32 - bits);
                    base & mask == address & mask
                }
                _ => false,
            },
        };
    }
    let name = pattern.strip_prefix('.').unwrap_or(&pattern);
    match name.strip_prefix("*.") {
        Some(suffix) => {
            !suffix.is_empty()
                && host
                    .strip_suffix(suffix)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        }
        None => host == name,
    }
}

/// Decides one target. Only an `allow` passes: a question for the user refuses, and so does a decision that panics.
pub fn judge_target(target: &str, decide: &Decide, addresses: &[String]) -> ProxyDecision {
    let Some(host) = target_host(target) else {
        return ProxyDecision::refused(target.trim(), "unparseable-host");
    };
    let Ok(d) = catch_unwind(AssertUnwindSafe(|| decide(&host, addresses))) else {
        return ProxyDecision::refused(&host, "decision-error");
    };
    let (action, reason) = match (d.verdict, d.refused, d.question) {
        (EgressVerdict::Allow, ..) => (Action::Allow, "allowed".to_owned()),
        (_, Some(refused), _) => (Action::Deny, format!("refused: {refused}")),
        (_, None, Some(question)) => (Action::Deny, format!("prompt-not-auto-allowed: {question}")),
        (_, None, None) => (Action::Deny, "prompt-not-auto-allowed".to_owned()),
    };
    ProxyDecision {
        action,
        host,
        reason,
        via: Some(d.via),
    }
}

/// The time and size limits of a proxy.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "plain settings with a default")]
pub struct Limits {
    /// Connections served at once; one more is answered 503.
    pub connections: usize,
    /// Allowed DNS queries waiting for the upstream at once; one more is refused.
    pub queries: usize,
    /// For a client to send its whole request head.
    pub head: Duration,
    /// For one address to answer a dial.
    pub dial: Duration,
    /// For the upstream resolver to answer.
    pub upstream: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 512,
            queries: 256,
            head: Duration::from_secs(30),
            dial: Duration::from_secs(5),
            upstream: Duration::from_secs(4),
        }
    }
}

/// What a proxy is started with.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "plain settings built by `new`")]
pub struct Options {
    /// The rules.
    pub decide: Decide,
    /// Looks up the addresses to dial; asked once per request.
    pub resolve: Resolver,
    /// The DNS server allowed queries go to; `None`: none is known, and they are refused.
    pub upstream: Option<SocketAddr>,
    /// The events kept in memory, the oldest dropped.
    pub max_events: usize,
    /// Told of every decision.
    pub on_event: Option<Observer>,
    /// Time and size limits.
    pub limits: Limits,
}

impl Options {
    /// [`Options::new`] over the live rules ([`live_decide`]) with `on_event` told of every decision: what
    /// [`ensure_egress_proxy`] starts the proxy of the process with.
    pub fn live(on_event: Option<Observer>) -> Self {
        Self {
            on_event,
            ..Self::new(live_decide(WhitelistContext::default()))
        }
    }

    /// The system resolver and its first DNS server, and the default limits.
    pub fn new(decide: Decide) -> Self {
        Self {
            decide,
            resolve: system_resolver(),
            upstream: system_upstream(Path::new("/etc/resolv.conf")),
            max_events: 500,
            on_event: None,
            limits: Limits::default(),
        }
    }
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("upstream", &self.upstream)
            .field("max_events", &self.max_events)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// The first DNS server of a `resolv.conf`, IPv6 link-local (`fe80::/10`) ones left out (IPv4 `169.254.x` is kept,
/// as cloud resolvers live there): a name the child asks for goes to the machine's
/// own resolver, and with none it is refused.
fn system_upstream(resolv_conf: &Path) -> Option<SocketAddr> {
    let text = fs::read_to_string(resolv_conf).ok()?;
    text.lines().find_map(|line| {
        let server = line.strip_prefix("nameserver")?.trim();
        let ip: IpAddr = server.parse().ok()?;
        let link_local = matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local());
        (!link_local).then(|| SocketAddr::new(ip, 53))
    })
}

/// Where a running proxy listens.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `EgressProxyEndpoint` object"
)]
pub struct Endpoint {
    /// The listening address.
    pub host: IpAddr,
    /// The DNS port; not 53 when 53 could not be bound, and then `resolv.conf` must not be bound over the child's.
    pub dns_port: u16,
    /// The HTTP proxy port.
    pub http_port: u16,
    /// A `resolv.conf` naming the proxy, to bind over the child's.
    pub resolv_conf: PathBuf,
    /// The value of `HTTP_PROXY` and `HTTPS_PROXY` for the child.
    pub http_proxy_url: String,
}

impl Endpoint {
    /// The `resolv.conf` to bind over the child's: only when the DNS listener has port 53, the one a stub resolver
    /// asks. `None`: the child keeps its own resolver, and HTTP and HTTPS are still mediated.
    pub fn resolv_conf_to_bind(&self) -> Option<&Path> {
        (self.dns_port == 53).then_some(self.resolv_conf.as_path())
    }
}

/// Where to listen; port 0 takes a free one.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the TS `start` options")]
pub struct Bind {
    /// The address, loopback by default.
    pub host: IpAddr,
    /// The DNS port wanted.
    pub dns_port: u16,
    /// The HTTP port wanted.
    pub http_port: u16,
}

impl Default for Bind {
    fn default() -> Self {
        Self {
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            dns_port: 0,
            http_port: 0,
        }
    }
}

struct Shared {
    options: Options,
    events: Mutex<VecDeque<ProxyEvent>>,
}

impl Shared {
    /// Every decision is logged here. A refused name can be any text: only its start is kept.
    fn record(&self, channel: Channel, mut decision: ProxyDecision) -> ProxyDecision {
        if let Some((end, _)) = decision.host.char_indices().nth(MAX_NAME) {
            decision.host.truncate(end);
        }
        let event = ProxyEvent { channel, decision };
        {
            let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
            events.push_back(event.clone());
            while events.len() > self.options.max_events {
                events.pop_front();
            }
        }
        if let Some(observer) = &self.options.on_event {
            // An observer that panics does not end mediation.
            let _ = catch_unwind(AssertUnwindSafe(|| observer(&event)));
        }
        event.decision
    }

    /// Decides a target to dial. A name allowed by itself is looked up once, in time, and decided again with its
    /// addresses, which are the ones to dial, in order. A name refused by itself or an address is not looked up. Only
    /// the final decision is logged. `None`: refused.
    async fn decide_dial(&self, target: &str, port: u16) -> (ProxyDecision, Vec<SocketAddr>) {
        let decide = &self.options.decide;
        let first = judge_target(target, decide, &[]);
        let (decision, mut addresses) = if first.action == Action::Deny {
            (first, Vec::new())
        } else if is_ip_literal(&first.host) {
            let literal = first.host.parse::<IpAddr>().ok();
            let addresses = literal.map(|ip| SocketAddr::new(ip, 0));
            (first, addresses.into_iter().collect())
        } else {
            match look_up(&self.options.resolve, &first.host).await {
                Ok(found) => (judge_target(&first.host, decide, &texts(&found)), found),
                Err(_) => (
                    ProxyDecision::refused(&first.host, "lookup-failed"),
                    Vec::new(),
                ),
            }
        };
        if decision.action == Action::Deny {
            addresses.clear();
        }
        for address in &mut addresses {
            address.set_port(port);
        }
        (self.record(Channel::Connect, decision), addresses)
    }
}

/// A running proxy. Dropping it ends both listeners and every connection.
pub struct EgressProxy {
    shared: Arc<Shared>,
    endpoint: Endpoint,
    stop: watch::Sender<()>,
    tasks: Vec<JoinHandle<()>>,
}

impl fmt::Debug for EgressProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EgressProxy")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl EgressProxy {
    /// Binds both listeners, writes the `resolv.conf` and starts serving on the current runtime. A DNS port that
    /// cannot be bound (53 without privilege, or taken) falls back to a free one; the caller reads the result.
    ///
    /// # Errors
    /// A listener or the `resolv.conf` could not be made; nothing stays bound.
    pub async fn start(options: Options, bind: Bind) -> io::Result<Self> {
        let dns = match UdpSocket::bind((bind.host, bind.dns_port)).await {
            Err(_) if bind.dns_port != 0 => UdpSocket::bind((bind.host, 0)).await?,
            bound => bound?,
        };
        let http = TcpListener::bind((bind.host, bind.http_port)).await?;
        let (dns_port, http_port) = (dns.local_addr()?.port(), http.local_addr()?.port());
        let endpoint = Endpoint {
            host: bind.host,
            dns_port,
            http_port,
            resolv_conf: write_resolv_conf(bind.host)?,
            http_proxy_url: format!("http://{}", SocketAddr::new(bind.host, http_port)),
        };
        let shared = Arc::new(Shared {
            options,
            events: Mutex::new(VecDeque::new()),
        });
        let (stop, stopped) = watch::channel(());
        let tasks = vec![
            tokio::spawn(serve_http(Arc::clone(&shared), http, stopped.clone())),
            tokio::spawn(serve_dns(Arc::clone(&shared), Arc::new(dns), stopped)),
        ];
        Ok(Self {
            shared,
            endpoint,
            stop,
            tasks,
        })
    }

    /// Where it listens.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Whether both listeners are still served. They end with the runtime that started them.
    pub fn running(&self) -> bool {
        !self.tasks.iter().any(JoinHandle::is_finished)
    }

    /// The kept events, oldest first.
    pub fn events(&self) -> Vec<ProxyEvent> {
        let events = self
            .shared
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        events.iter().cloned().collect()
    }

    /// Ends both listeners and every connection, and returns when they are closed.
    pub async fn stop(mut self) {
        // The receivers are only gone when their tasks already ended.
        let _ = self.stop.send(());
        for task in self.tasks.drain(..) {
            // A task that panicked has closed its sockets too.
            let _ = task.await;
        }
    }
}

/// Dropping the stop sender ends both accept tasks, and each drops its set of connections, which ends them.
impl Drop for EgressProxy {
    fn drop(&mut self) {
        if let Some(folder) = self.endpoint.resolv_conf.parent() {
            // Only the temp folder this proxy made.
            let _ = fs::remove_dir_all(folder);
        }
    }
}

fn write_resolv_conf(host: IpAddr) -> io::Result<PathBuf> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let folder = std::env::temp_dir().join(format!(
        "lucid-egress-{}-{nanos:x}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    // Fails when the folder is there already: nobody else's folder is written into.
    private_folder().create(&folder)?;
    let path = folder.join("resolv.conf");
    // A stub resolver reads only `nameserver`; the port is 53 in the child's namespace.
    fs::write(
        &path,
        format!(
            "# LUCID mediated egress (P-SANDBOX.2, ADR-0166)\nnameserver {host}\noptions timeout:2 attempts:1\n"
        ),
    )?;
    Ok(path)
}

#[cfg(unix)]
fn private_folder() -> fs::DirBuilder {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder
}

/// A temp folder of a Windows user is that user's own.
#[cfg(not(unix))]
fn private_folder() -> fs::DirBuilder {
    fs::DirBuilder::new()
}

// ---- HTTP --------------------------------------------------------------------------------------

async fn serve_http(shared: Arc<Shared>, listener: TcpListener, mut stop: watch::Receiver<()>) {
    let free = Arc::new(Semaphore::new(shared.options.limits.connections));
    let mut connections = JoinSet::new();
    loop {
        let accepted = tokio::select! {
            _ = stop.changed() => break,
            accepted = listener.accept() => accepted,
        };
        while connections.try_join_next().is_some() {}
        let Ok((mut client, _)) = accepted else {
            // Out of descriptors, say: wait, do not spin.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if let Ok(permit) = Arc::clone(&free).try_acquire_owned() {
            connections.spawn(serve_client(Arc::clone(&shared), client, permit));
        } else {
            // A small answer fits the socket buffer: this does not wait for the client.
            let _ = client.try_write(BUSY);
            let _ = client.shutdown().await;
        }
    }
    connections.shutdown().await;
}

/// Sends a last answer and waits a little for the client to close, so that unread request bytes do not reset the
/// connection before the answer arrives.
async fn answer(mut client: TcpStream, reply: &[u8]) {
    if client.write_all(reply).await.is_err() || client.shutdown().await.is_err() {
        return;
    }
    let mut rest = [0; 1024];
    let _ = timeout(DRAIN, async {
        while client.read(&mut rest).await.is_ok_and(|n| n > 0) {}
    })
    .await;
}

/// The request head: what was read, and where the bytes after the blank line start.
enum Head {
    Complete(Vec<u8>, usize),
    TooLong(Vec<u8>),
    Cut,
}

fn is_connect(buf: &[u8]) -> bool {
    buf.get(..8).is_some_and(|start| {
        start[..7].eq_ignore_ascii_case(b"CONNECT") && start[7].is_ascii_whitespace()
    })
}

fn first_line(buf: &[u8]) -> &[u8] {
    let end = buf.windows(2).position(|w| w == b"\r\n");
    &buf[..end.unwrap_or(buf.len())]
}

async fn read_head(client: &mut TcpStream) -> Head {
    let mut buf = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let Ok(n) = client.read(&mut chunk).await else {
            return Head::Cut;
        };
        if n == 0 {
            return Head::Cut;
        }
        // The blank line may start in what was there already.
        let from = buf.len().saturating_sub(3);
        buf.extend_from_slice(&chunk[..n]);
        if is_connect(&buf) && first_line(&buf).len() > MAX_CONNECT_LINE {
            return Head::TooLong(buf);
        }
        if let Some(at) = buf[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            let body = from + at + 4;
            if body > MAX_HEAD + 4 {
                return Head::TooLong(buf);
            }
            return Head::Complete(buf, body);
        }
        if buf.len() > MAX_HEAD {
            return Head::TooLong(buf);
        }
    }
}

/// The host of an absolute-form request line, so a refusal is logged with the host that was meant; empty when there is
/// none or the authority is too long.
pub fn host_from_absolute_uri(line: &str) -> String {
    let uri = line.split_ascii_whitespace().nth(1).unwrap_or_default();
    let authority = uri
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    match authority {
        Some(a) if !a.is_empty() && a.len() <= MAX_AUTHORITY => url::Url::parse(uri)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The 403 a child gets: the name and the kind of refusal, never an address (the event keeps the whole reason).
fn forbidden(d: &ProxyDecision) -> Vec<u8> {
    let kind = d.reason.split(':').next().unwrap_or_default();
    format!(
        "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\nLUCID egress proxy: {} denied ({kind}).\r\n",
        d.host
    )
    .into_bytes()
}

async fn serve_client(shared: Arc<Shared>, mut client: TcpStream, _permit: OwnedSemaphorePermit) {
    let limit = shared.options.limits.head;
    let Ok(head) = timeout(limit, read_head(&mut client)).await else {
        return;
    };
    match head {
        Head::Cut => {}
        Head::TooLong(buf) if is_connect(&buf) && first_line(&buf).len() > MAX_CONNECT_LINE => {
            shared.record(
                Channel::Connect,
                ProxyDecision::refused("", "unsupported-request"),
            );
            answer(client, LINE_TOO_LONG).await;
        }
        Head::TooLong(buf) => {
            unsupported(&shared, client, &buf, "431 Request Header Fields Too Large").await;
        }
        Head::Complete(buf, body) => {
            if is_connect(&buf) && first_line(&buf).len() > MAX_CONNECT_LINE {
                shared.record(
                    Channel::Connect,
                    ProxyDecision::refused("", "unsupported-request"),
                );
                answer(client, LINE_TOO_LONG).await;
            } else if let Some(target) = connect_target(&buf) {
                tunnel(&shared, client, &target, &buf[body..]).await;
            } else {
                forward(&shared, client, &buf, body).await;
            }
        }
    }
}

/// The target of a `CONNECT target HTTP/1.x` request line.
fn connect_target(buf: &[u8]) -> Option<String> {
    let mut words = first_line(buf)
        .split(u8::is_ascii_whitespace)
        .filter(|w| !w.is_empty());
    let (method, target, version) = (words.next()?, words.next()?, words.next()?);
    let http1 = version.get(..8).is_some_and(|v| {
        v.eq_ignore_ascii_case(b"HTTP/1.0") || v.eq_ignore_ascii_case(b"HTTP/1.1")
    });
    (method.eq_ignore_ascii_case(b"CONNECT") && http1)
        .then(|| target.iter().map(|&b| char::from(b)).collect())
}

async fn tunnel(shared: &Shared, client: TcpStream, target: &str, early: &[u8]) {
    let port = target
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .unwrap_or(443);
    let (decision, addresses) = shared.decide_dial(target, port).await;
    if decision.action == Action::Deny {
        answer(client, &forbidden(&decision)).await;
        return;
    }
    dial(shared, client, &addresses, ESTABLISHED, early).await;
}

async fn unsupported(shared: &Shared, client: TcpStream, buf: &[u8], status: &str) {
    let line: String = first_line(buf)
        .iter()
        .take(MAX_CONNECT_LINE)
        .map(|&b| char::from(b))
        .collect();
    let decision = ProxyDecision::refused(&host_from_absolute_uri(&line), "unsupported-request");
    shared.record(Channel::Connect, decision);
    let reply = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\n\r\nLUCID egress proxy: only CONNECT tunnels and absolute-form http:// requests are mediated (ADR-0166, ADR-0445).\r\n"
    );
    answer(client, reply.as_bytes()).await;
}

/// Headers that belong to the hop to the proxy, or that the proxy writes itself.
fn is_hop_header(line: &[u8]) -> bool {
    let Some(colon) = line.iter().position(|&b| b == b':') else {
        return false;
    };
    let name = line[..colon].trim_ascii_end();
    [
        "host",
        "connection",
        "proxy-connection",
        "keep-alive",
        "proxy-authorization",
    ]
    .iter()
    .any(|h| name.eq_ignore_ascii_case(h.as_bytes()))
}

/// One absolute-form plain HTTP request (`GET http://host:port/path HTTP/1.1`), the shape local model servers get from
/// a client under `HTTP_PROXY`. The head is rewritten to origin form with `Connection: close`; bodies pass unbuffered.
async fn forward(shared: &Shared, client: TcpStream, buf: &[u8], body: usize) {
    let head = &buf[..body - 4];
    let line = first_line(head);
    let mut words = std::str::from_utf8(line).unwrap_or_default().split(' ');
    let request = match (words.next(), words.next(), words.next(), words.next()) {
        (Some(method), Some(uri), Some(version), None)
            if !method.is_empty()
                && method.bytes().all(|b| b.is_ascii_alphabetic())
                && uri
                    .get(..7)
                    .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
                && !uri.contains(|c: char| c.is_whitespace())
                && (version.eq_ignore_ascii_case("HTTP/1.0")
                    || version.eq_ignore_ascii_case("HTTP/1.1")) =>
        {
            Some((method, uri, version))
        }
        _ => None,
    };
    let Some((method, uri, version)) = request else {
        unsupported(shared, client, buf, "400 Bad Request").await;
        return;
    };
    // The parser skips any number of slashes before the authority, and reads a backslash as one.
    let authority = uri[5..]
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.len() > MAX_AUTHORITY {
        unsupported(shared, client, buf, "431 Request Header Fields Too Large").await;
        return;
    }
    let Some(url) = url::Url::parse(uri).ok().filter(url::Url::has_host) else {
        unsupported(shared, client, buf, "400 Bad Request").await;
        return;
    };
    let host = url.host_str().unwrap_or_default();
    let host_port = url
        .port()
        .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
    let (decision, addresses) = shared
        .decide_dial(&host_port, url.port().unwrap_or(80))
        .await;
    if decision.action == Action::Deny {
        answer(client, &forbidden(&decision)).await;
        return;
    }
    let query = url.query().filter(|q| !q.is_empty());
    let mut out = Vec::with_capacity(head.len() + 64 + buf.len() - body);
    for part in [method, " ", url.path()] {
        out.extend_from_slice(part.as_bytes());
    }
    if let Some(query) = query {
        out.push(b'?');
        out.extend_from_slice(query.as_bytes());
    }
    for part in [" ", version, "\r\nHost: ", &host_port, "\r\n"] {
        out.extend_from_slice(part.as_bytes());
    }
    let mut headers = &head[line.len()..];
    while let Some(rest) = headers.strip_prefix(b"\r\n") {
        let header = first_line(rest);
        if !is_hop_header(header) {
            out.extend_from_slice(header);
            out.extend_from_slice(b"\r\n");
        }
        headers = &rest[header.len()..];
    }
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    out.extend_from_slice(&buf[body..]);
    dial(shared, client, &addresses, b"", &out).await;
}

/// Dials the checked `addresses` in order, each within the time limit, and joins the client to the first that answers.
/// `to_client` and `to_upstream` are written first. None answers: 502.
async fn dial(
    shared: &Shared,
    mut client: TcpStream,
    addresses: &[SocketAddr],
    to_client: &[u8],
    to_upstream: &[u8],
) {
    let mut upstream = None;
    for &address in addresses {
        if let Ok(Ok(stream)) =
            timeout(shared.options.limits.dial, TcpStream::connect(address)).await
        {
            upstream = Some(stream);
            break;
        }
    }
    let Some(mut upstream) = upstream else {
        answer(client, BAD_GATEWAY).await;
        return;
    };
    if upstream.write_all(to_upstream).await.is_err() || client.write_all(to_client).await.is_err()
    {
        return;
    }
    let (mut from_client, mut back) = client.split();
    let (mut from_upstream, mut onward) = upstream.split();
    // Either side ending ends both, as in the original.
    tokio::select! {
        _ = tokio::io::copy(&mut from_client, &mut onward) => {}
        _ = tokio::io::copy(&mut from_upstream, &mut back) => {
            let _ = back.shutdown().await;
        }
    }
}

// ---- DNS ---------------------------------------------------------------------------------------

async fn serve_dns(shared: Arc<Shared>, socket: Arc<UdpSocket>, mut stop: watch::Receiver<()>) {
    let free = Arc::new(Semaphore::new(shared.options.limits.queries));
    let mut relays = JoinSet::new();
    let mut buf = [0; 4096];
    loop {
        let received = tokio::select! {
            _ = stop.changed() => break,
            received = socket.recv_from(&mut buf) => received,
        };
        while relays.try_join_next().is_some() {}
        let Ok((len, from)) = received else {
            tokio::time::sleep(Duration::from_millis(10)).await;
            continue;
        };
        let packet = &buf[..len];
        let Some(query) = dns::parse_query(packet) else {
            let name = dns::question_name(packet);
            shared.record(
                Channel::Dns,
                ProxyDecision::refused(&name, "unparseable-host"),
            );
            let _ = socket.send_to(&dns::refusal(packet), from).await;
            continue;
        };
        // A DNS name has no port.
        let decision = if query.name.contains(':') {
            ProxyDecision::refused(&query.name, "unparseable-host")
        } else {
            judge_target(&query.name, &shared.options.decide, &[])
        };
        let decision = shared.record(Channel::Dns, decision);
        // SVCB and HTTPS records carry address hints, and a question for every type could bring them: every name gets
        // an empty answer, never asked upstream, and clients use A and AAAA.
        let reply = if matches!(query.kind, 64 | 65 | 255) {
            dns::empty_answer(packet)
        } else {
            let permit = Arc::clone(&free).try_acquire_owned();
            match (decision.action, shared.options.upstream, permit) {
                (Action::Allow, Some(upstream), Ok(permit)) => {
                    let sent = dns::build_query(packet, &query, &decision.host);
                    let relay = Relay {
                        shared: Arc::clone(&shared),
                        socket: Arc::clone(&socket),
                        from,
                        host: decision.host,
                        limit: usize::from(query.edns_size.unwrap_or(0).max(512)),
                    };
                    let refused = dns::refusal(packet);
                    relays.spawn(relay.run(upstream, sent, refused, permit));
                    continue;
                }
                _ => dns::refusal(packet),
            }
        };
        let _ = socket.send_to(&reply, from).await;
    }
    relays.shutdown().await;
}

/// One allowed query on its way to the upstream resolver and back.
struct Relay {
    shared: Arc<Shared>,
    socket: Arc<UdpSocket>,
    from: SocketAddr,
    host: String,
    limit: usize,
}

impl Relay {
    async fn run(
        self,
        upstream: SocketAddr,
        sent: Vec<u8>,
        refused: Vec<u8>,
        _permit: OwnedSemaphorePermit,
    ) {
        let waited = timeout(
            self.shared.options.limits.upstream,
            ask(upstream, &sent, self.limit),
        );
        let reply = match waited.await {
            Ok(Ok(answer)) => {
                // Addresses the decision refuses for this name are left out of the answer.
                let mut ok = |address: IpAddr| {
                    let text = [address.to_string()];
                    judge_target(&self.host, &self.shared.options.decide, &text).action
                        == Action::Allow
                };
                dns::filter_answer(&answer, &mut ok, self.limit).unwrap_or(refused)
            }
            // No answer in time, or the upstream cannot be reached: refused, not left hanging.
            _ => refused,
        };
        let _ = self.socket.send_to(&reply, self.from).await;
    }
}

/// Sends `sent` to `upstream` and waits for the answer to it: a datagram of that server only (the socket is
/// connected), with the id and the question that were sent.
async fn ask(upstream: SocketAddr, sent: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    let any: IpAddr = if upstream.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let socket = UdpSocket::bind((any, 0)).await?;
    socket.connect(upstream).await?;
    socket.send(sent).await?;
    // The size the client offered, and room for a resolver that sends more than asked.
    let mut buf = vec![0; limit.max(4096)];
    loop {
        let len = socket.recv(&mut buf).await?;
        if dns::answers_query(&buf[..len], sent) {
            buf.truncate(len);
            return Ok(buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_upstream_is_the_first_dns_server_of_resolv_conf() {
        let dir = std::env::temp_dir().join(format!("lucid-resolvconf-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("resolv.conf");
        fs::write(&file, "search x\n# nameserver 9.9.9.9\nnameserver fe80::1%eth0\nnameserver fe80::1\nnameserver 10.0.0.2\nnameserver 10.0.0.3\n")
            .expect("write");
        assert_eq!(
            system_upstream(&file),
            Some("10.0.0.2:53".parse().expect("address"))
        );
        fs::write(&file, "nameserver fe80::1\nnameserver 169.254.169.253\n").expect("write");
        assert_eq!(
            system_upstream(&file),
            Some("169.254.169.253:53".parse().expect("address"))
        );
        fs::write(&file, "search x\n").expect("write");
        assert_eq!(system_upstream(&file), None);
        assert_eq!(system_upstream(&dir.join("missing")), None);
        fs::remove_dir_all(&dir).expect("cleanup");
    }
}
