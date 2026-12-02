// SC-1b (contract SC-1 revision 6, sections 2.1 to 2.3, 3.1, 3.4, 8; section 12 P3, P25, P27): the region pools of
// media nodes (LiveKit, one cluster per region through the region's Redis) and TURN nodes (coturn with the relay's
// REST secret) this relay hands out, and the node lifecycle `joining`, `serving`, `draining`, `removed`.
//
// Join (2.3, manual): an admin's Add capacity step-up in the Admin Console makes a join code, `lj1-` and 32 hex:
// single use, bound to one role and one region, valid 24 h, shown once (only its SHA-256 is kept) and also exported as
// a file for air-gapped sites. The node's installer posts the code with a certificate request to `POST
// /v1/nodes/join` on the nodes port; the relay asks the organization's certificate server (`sign_node`) for a node
// certificate carrying the node id, role and region (SAN URIs NODE_URI, ROLE_URI, REGION_URI), checks that the answer
// is exactly that certificate for that key and chains to the organization CA, and answers it with what the node needs
// (a media node: its region's Redis and the LiveKit API key and secret; a TURN node: the REST secret). The node is
// `joining` until its first health report over mutual TLS with that very certificate makes it `serving`: a node
// never serves before it holds a certificate from the organization signer, and the relay hands out only serving
// nodes whose certificate is in date, not revoked, and whose agent reported within HEALTH_STALE (P3 on the relay).
//
// Drain (2.2): a draining node is never handed out again (a draining TURN node leaves every `/v1/ice` list, P27). A
// media node's agent hears `draining` and sends LiveKit its first stop signal, after which LiveKit's own node selector
// gives the node no new room (P25); its rooms end on their own or, after `drain_max_s`, the agent's next report hears
// `stop` and stops LiveKit, whose rooms close, and the relay's media sync moves every call whose room is gone (the
// seats are dropped, and the apps rejoin as MR-1 3.1 has them, landing on a serving node). Remove: only a node that
// is draining or never served; the certificate server revokes its certificate (`revoke_node`) and the node is
// refused from then on.
//
// Capacity (3.1): each node's agent reports its own readings (media: `rooms`, `participants`, `egress_mbps`,
// `cpu_pct` from LiveKit's own metrics; TURN: `allocations`, `relay_mbps`, `cpu_pct`), and `capacity_rows` gives
// each with a `load` from 0 to 1 against the per-node capacity below, for `GET /api/orgs/{org}/v1/capacity` and the
// fleet `capacity` event.
//
// Files: `state_dir/nodes.json` (codes by their SHA-256, never the code; nodes and their certificates). Health readings
// are kept in memory only.

use super::*;
use crate::meet::{address_of, http_date, quiet_end, read_head, reason_phrase, Settings, Tls, SERVER_VERSION};
use crate::meet_tls::RefusalLog;
use std::io::{BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicUsize;

/// The roles a join code may name in SC-1b (relays join through the signed directory, SC-1e).
pub const ROLES: [&str; 2] = ["media", "turn"];
pub const RELAY_ROLE: &str = "relays join through the signed relay directory with the relay installer, not with a join code";
pub const CODE_PREFIX: &str = "lj1-";
/// 2.3: a join code is valid 24 hours.
pub const CODE_TTL: f64 = 24.0 * 3600.0;
/// The agent reports this often (seconds); a node silent for HEALTH_STALE is not handed out.
pub const HEALTH_EVERY: f64 = 15.0;
pub const HEALTH_STALE: f64 = 60.0;
/// 2.2: the default for a manual region (4 h); relay.json `drain_max_s` from 60 s to 24 h.
pub const DRAIN_MAX_DEFAULT: f64 = 4.0 * 3600.0;
pub const DRAIN_MAX_RANGE: (f64, f64) = (60.0, 86_400.0);
/// The certificate's SAN URIs: the node id, its role and its region.
pub const NODE_URI: &str = "urn:lucid-meet:node:";
pub const ROLE_URI: &str = "urn:lucid-meet:node-role:";
pub const REGION_URI: &str = "urn:lucid-meet:region:";
/// What the registry holds at most (a code per pending node, nodes of every region).
const NODES_MAX: usize = 512;
const CODES_MAX: usize = 256;
/// Removed nodes and used or expired codes are kept this long for the record, then pruned.
const KEEP_S: f64 = 30.0 * 86_400.0;
const FILE: &str = "nodes.json";
/// 3.1 per-node capacity until SC-1 measures it: one LiveKit node carries one call of up to 1000 people (sfu_max's
/// ceiling), a TURN node relays up to a 1 Gbit/s link.
pub const MEDIA_PARTICIPANTS: f64 = 1000.0;
pub const TURN_MBPS: f64 = 1000.0;
/// The nodes port: connections at once, a request body's bytes, the read and write timeout.
const CONNECTIONS_MAX: usize = 64;
const BODY_MAX: usize = 64 * 1024;
const PORT_TIMEOUT: f64 = 20.0;

pub const NO_PORT: &str = "this relay has no nodes port (relay.json nodes_port and nodes_public)";
pub const NO_SIGNER: &str = "node certificates come from the certificate server; this relay has none (relay.json signer_url)";
pub const NO_MEDIA: &str = "this relay has no media server key (relay.json sfu_api_key and sfu_secret_file)";
pub const CODE_BAD: &str = "this join code is not valid";
pub const CODE_USED: &str = "this join code was already used";
pub const CODE_EXPIRED: &str = "this join code has expired; make a new one in the Admin Console";
pub const SIGNER_DOWN: &str = "the certificate server cannot be reached; try again";
pub const NOT_A_NODE: &str = "this certificate is not a node certificate of this relay";
pub const NODE_REMOVED: &str = "this node was removed";
pub const DRAIN_FIRST: &str = "drain this node first";
pub const UNKNOWN_NODE: &str = "no such node";

pub type NodeSigner = Arc<dyn Fn(&str, &Obj) -> Result<Obj, SignerErr> + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeState {
    Joining,
    Serving,
    Draining,
    Removed,
}

impl NodeState {
    pub fn name(self) -> &'static str {
        match self {
            NodeState::Joining => "joining",
            NodeState::Serving => "serving",
            NodeState::Draining => "draining",
            NodeState::Removed => "removed",
        }
    }

    fn parse(s: &str) -> Option<NodeState> {
        [NodeState::Joining, NodeState::Serving, NodeState::Draining, NodeState::Removed].into_iter().find(|n| n.name() == s)
    }
}

/// A node's last report (in memory).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    pub rooms: f64,
    pub participants: f64,
    pub egress_mbps: f64,
    pub cpu_pct: f64,
    pub allocations: f64,
    pub relay_mbps: f64,
    /// A media node's LiveKit: "serving", "draining" (stop signal sent) or "stopped".
    pub livekit: String,
    pub at: f64,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: String,
    pub role: String,
    pub region: String,
    /// A media node's signaling address (`wss://host:port`), a TURN node's host name.
    pub address: String,
    pub state: NodeState,
    pub serial: String,
    pub cert_pem: String,
    pub chain_pem: String,
    pub not_before: i64,
    pub not_after: i64,
    pub joined: f64,
    pub changed: f64,
    pub drain_since: f64,
    /// Who made its join code.
    pub by: String,
    pub health: Option<Health>,
}

impl Node {
    /// 3.1: the load from 0 to 1 against the per-node capacity (0 before the first report).
    pub fn load(&self) -> f64 {
        let Some(h) = &self.health else { return 0.0 };
        let l = match self.role.as_str() {
            "media" => (h.cpu_pct / 100.0).max(h.participants / MEDIA_PARTICIPANTS),
            _ => (h.cpu_pct / 100.0).max(h.relay_mbps / TURN_MBPS),
        };
        l.clamp(0.0, 1.0)
    }

    fn to_value(&self) -> Value {
        Value::Object(obj([
            ("id", Value::from(self.id.clone())),
            ("role", Value::from(self.role.clone())),
            ("region", Value::from(self.region.clone())),
            ("address", Value::from(self.address.clone())),
            ("state", Value::from(self.state.name())),
            ("serial", Value::from(self.serial.clone())),
            ("cert_pem", Value::from(self.cert_pem.clone())),
            ("chain_pem", Value::from(self.chain_pem.clone())),
            ("not_before", Value::from(self.not_before)),
            ("not_after", Value::from(self.not_after)),
            ("joined", f(self.joined)),
            ("changed", f(self.changed)),
            ("drain_since", f(self.drain_since)),
            ("by", Value::from(self.by.clone())),
        ]))
    }

    fn from_value(v: &Value) -> Option<Node> {
        let o = v.as_object()?;
        Some(Node {
            id: pj::text_of(o, "id"),
            role: pj::text_of(o, "role"),
            region: pj::text_of(o, "region"),
            address: pj::text_of(o, "address"),
            state: NodeState::parse(&pj::text_of(o, "state"))?,
            serial: pj::text_of(o, "serial"),
            cert_pem: pj::text_of(o, "cert_pem"),
            chain_pem: pj::text_of(o, "chain_pem"),
            not_before: pj::as_int(o.get("not_before")).unwrap_or(0),
            not_after: pj::as_int(o.get("not_after")).unwrap_or(0),
            joined: pj::num(o, "joined"),
            changed: pj::num(o, "changed"),
            drain_since: pj::num(o, "drain_since"),
            by: pj::text_of(o, "by"),
            health: None,
        })
    }

    /// What the console and admins read (no certificate text).
    fn view(&self, now: f64) -> Value {
        let mut o = obj([
            ("id", Value::from(self.id.clone())),
            ("role", Value::from(self.role.clone())),
            ("region", Value::from(self.region.clone())),
            ("address", Value::from(self.address.clone())),
            ("state", Value::from(self.state.name())),
            ("serial", Value::from(self.serial.clone())),
            ("not_after", Value::from(self.not_after)),
            ("joined", f(self.joined)),
            ("load", f(round3(self.load()))),
        ]);
        if self.state == NodeState::Draining {
            o.insert("drain_since".into(), f(self.drain_since));
        }
        o.insert("seen_s".into(), self.health.as_ref().map(|h| f((now - h.at).max(0.0).round())).unwrap_or(Value::Null));
        Value::Object(o)
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

#[derive(Clone, Debug)]
struct Code {
    role: String,
    region: String,
    created: f64,
    expires: f64,
    by: String,
    /// When it was used (0: not yet), and the node it made.
    used: f64,
    node: String,
}

impl Code {
    fn to_value(&self) -> Value {
        Value::Object(obj([
            ("role", Value::from(self.role.clone())),
            ("region", Value::from(self.region.clone())),
            ("created", f(self.created)),
            ("expires", f(self.expires)),
            ("by", Value::from(self.by.clone())),
            ("used", f(self.used)),
            ("node", Value::from(self.node.clone())),
        ]))
    }

    fn from_value(v: &Value) -> Option<Code> {
        let o = v.as_object()?;
        Some(Code {
            role: pj::text_of(o, "role"),
            region: pj::text_of(o, "region"),
            created: pj::num(o, "created"),
            expires: pj::num(o, "expires"),
            by: pj::text_of(o, "by"),
            used: pj::num(o, "used"),
            node: pj::text_of(o, "node"),
        })
    }
}

/// A region name: 1 to 32 of lower-case letters, digits and hyphens, a letter or digit first.
pub fn region_ok(r: &str) -> bool {
    let b = r.as_bytes();
    (1..=32).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// `host:port` with a host name or address and a port.
fn host_port_ok(a: &str) -> bool {
    let Some((h, p)) = a.rsplit_once(':') else { return false };
    let h = h.trim_start_matches('[').trim_end_matches(']');
    !h.is_empty() && h.len() <= 253 && h.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b':')) && p.parse::<u16>().is_ok_and(|p| p > 0)
}

/// A DNS name or address clients reach a TURN node by.
fn host_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && h.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b':')) && !h.starts_with('-')
}

/// A media node's signaling address: `wss://host[:port]` (`ws://` only on this machine, for a lab).
fn media_address_ok(url: &str) -> bool {
    match sfu::parse_url(url) {
        Some((scheme, host, _)) => scheme == "wss" || (scheme == "ws" && ["127.0.0.1", "localhost", "::1"].contains(&host.as_str())),
        None => false,
    }
}

/// relay.json `media_pools` `{region: {address | sentinel_master and sentinel_addresses, password_file}}`: what a
/// media node of that region is told about its Redis (the password read from its file).
fn redis_of(region: &str, v: &Value) -> Result<Obj, String> {
    let shape = format!("relay settings: media_pools.{region} must be {{address}} or {{sentinel_master, sentinel_addresses}}, with an optional password_file");
    let o = v.as_object().ok_or_else(|| shape.clone())?;
    if o.keys().any(|k| !["address", "sentinel_master", "sentinel_addresses", "password_file"].contains(&k.as_str())) {
        return Err(shape);
    }
    let mut out = Obj::new();
    match (o.get("address"), o.get("sentinel_master"), o.get("sentinel_addresses")) {
        (Some(Value::String(a)), None, None) if host_port_ok(a) => {
            out.insert("address".into(), Value::from(a.clone()));
        }
        (None, Some(Value::String(m)), Some(Value::Array(list))) if !m.is_empty() && pj::printable(m) && !m.contains(' ') && !list.is_empty() && list.len() <= 9 && list.iter().all(|x| x.as_str().is_some_and(host_port_ok)) => {
            out.insert("sentinel_master".into(), Value::from(m.clone()));
            out.insert("sentinel_addresses".into(), Value::Array(list.clone()));
        }
        _ => return Err(shape),
    }
    match o.get("password_file") {
        None => {}
        Some(Value::String(p)) => {
            let text = std::fs::read_to_string(p).map_err(|_| format!("relay settings: media_pools.{region}.password_file must be a readable file"))?;
            let pw = text.trim();
            if pw.is_empty() || !pj::printable(pw) {
                return Err(format!("relay settings: media_pools.{region}.password_file is empty"));
            }
            out.insert("password".into(), Value::from(pw));
        }
        Some(_) => return Err(shape),
    }
    Ok(out)
}

/// The node registry (child of the hub's state: one lock).
pub struct Nodes {
    file: Option<PathBuf>,
    /// This relay's tag (6 hex, made once and kept in nodes.json): the first characters of the random part of every
    /// LiveKit room it names, so relays sharing a region's cluster (MR-2) each delete only rooms of their own.
    pub tag: String,
    /// relay.json `region` ("default" when not set): the region this relay places calls in.
    pub region: String,
    /// region -> the Redis a media node of that region joins (with its password).
    pools: HashMap<String, Obj>,
    drain_max: f64,
    /// relay.json `nodes_public` ("" without a nodes port) and the organization CA a node checks the relay with.
    public: String,
    ca_pem: String,
    roots: Vec<Cert>,
    turn_secret: Vec<u8>,
    signer: Option<NodeSigner>,
    codes: IndexMap<String, Code>,
    pub(super) nodes: IndexMap<String, Node>,
}

impl Nodes {
    pub fn new(state_dir: Option<&std::path::Path>) -> Nodes {
        let file = state_dir.map(|d| d.join(FILE));
        let mut n = Nodes {
            file,
            tag: String::new(),
            region: "default".into(),
            pools: HashMap::new(),
            drain_max: DRAIN_MAX_DEFAULT,
            public: String::new(),
            ca_pem: String::new(),
            roots: Vec::new(),
            turn_secret: Vec::new(),
            signer: None,
            codes: IndexMap::new(),
            nodes: IndexMap::new(),
        };
        n.load();
        if n.tag.is_empty() {
            n.tag = pj::token_hex(3);
            n.save();
        }
        n
    }

    fn load(&mut self) {
        let Some(path) = &self.file else { return };
        let raw = match std::fs::read(path) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                log_warn(&format!("{} cannot be read: {e}", path.display()));
                return;
            }
        };
        let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&raw) else {
            log_warn(&format!("{} is not the node registry; starting without nodes", path.display()));
            return;
        };
        let tag = pj::text_of(&o, "relay_tag");
        if tag.len() == 6 && tag.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
            self.tag = tag;
        }
        for (k, v) in o.get("codes").and_then(Value::as_object).into_iter().flatten() {
            if let Some(c) = Code::from_value(v) {
                self.codes.insert(k.clone(), c);
            }
        }
        for v in o.get("nodes").and_then(Value::as_array).into_iter().flatten() {
            if let Some(n) = Node::from_value(v) {
                self.nodes.insert(n.id.clone(), n);
            }
        }
    }

    fn save(&self) {
        let Some(path) = &self.file else { return };
        let body = Value::Object(obj([
            ("v", Value::from(1)),
            ("relay_tag", Value::from(self.tag.clone())),
            ("codes", Value::Object(self.codes.iter().map(|(k, c)| (k.clone(), c.to_value())).collect())),
            ("nodes", Value::Array(self.nodes.values().map(Node::to_value).collect())),
        ]));
        if let Err(e) = crate::meet_tls::write_atomic(path, pj::dumps(&body).as_bytes()) {
            log_warn(&format!("{} cannot be written: {e}", path.display()));
        }
    }

    /// The relay.json settings, once at start: `region`, `media_pools`, `drain_max_s`, `nodes_public` and the CA.
    pub fn configure(&mut self, s: &Settings, turn_secret: &[u8], signer: Option<NodeSigner>) -> Result<(), String> {
        let region = if s.region.trim().is_empty() { "default".to_string() } else { s.region.trim().to_string() };
        if !region_ok(&region) {
            return Err("relay settings: region must be 1 to 32 lower-case letters, digits and hyphens".into());
        }
        let mut pools = HashMap::new();
        for (r, v) in &s.media_pools {
            if !region_ok(r) {
                return Err(format!("relay settings: media_pools has a region name that is not one ({r})"));
            }
            pools.insert(r.clone(), redis_of(r, v)?);
        }
        if !(DRAIN_MAX_RANGE.0..=DRAIN_MAX_RANGE.1).contains(&s.drain_max_s) {
            return Err(format!("relay settings: drain_max_s must be {} to {} seconds", DRAIN_MAX_RANGE.0, DRAIN_MAX_RANGE.1));
        }
        let ca = std::fs::read(&s.client_ca).unwrap_or_default();
        self.roots = pem_blocks(&ca, "CERTIFICATE").iter().filter_map(|(_, der)| Cert::from_der(der)).filter(|c| c.ca).collect();
        self.ca_pem = String::from_utf8_lossy(&ca).into_owned();
        self.region = region;
        self.pools = pools;
        self.drain_max = s.drain_max_s;
        self.public = s.nodes_public.trim().trim_end_matches('/').to_string();
        self.turn_secret = turn_secret.to_vec();
        self.signer = signer;
        Ok(())
    }

    /// Unit tests: a registry with this CA, these pools, a signer and a nodes port.
    #[cfg(test)]
    pub(super) fn test_configure(&mut self, region: &str, roots: Vec<Cert>, pools: &[(&str, Obj)], signer: NodeSigner) {
        self.region = region.into();
        self.roots = roots;
        self.pools = pools.iter().map(|(r, o)| (r.to_string(), o.clone())).collect();
        self.public = "https://relay.test:8445".into();
        self.ca_pem = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n".into();
        self.turn_secret = b"0123456789abcdef".to_vec();
        self.signer = Some(signer);
    }

    #[cfg(test)]
    pub(super) fn set_drain_max(&mut self, s: f64) {
        self.drain_max = s;
    }

    /// A serving node of `role` this relay may hand out now (P3): its certificate in date and not revoked, its agent
    /// heard within HEALTH_STALE.
    fn usable(n: &Node, role: &str, now: f64, denied: &Obj) -> bool {
        n.role == role && n.state == NodeState::Serving && (n.not_before as f64) <= now && now < n.not_after as f64 && !denied.contains_key(&n.serial) && n.health.as_ref().is_some_and(|h| now - h.at <= HEALTH_STALE)
    }

    /// The media nodes to place a call on: `region`'s usable ones, least loaded first.
    pub fn media(&self, region: &str, now: f64, denied: &Obj) -> Vec<&Node> {
        let mut v: Vec<&Node> = self.nodes.values().filter(|n| n.region == region && Self::usable(n, "media", now, denied)).collect();
        v.sort_by(|a, b| a.load().total_cmp(&b.load()).then_with(|| a.id.cmp(&b.id)));
        v
    }

    /// The regions with a usable media node, this relay's first.
    pub fn media_regions(&self, now: f64, denied: &Obj) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for n in self.nodes.values().filter(|n| Self::usable(n, "media", now, denied)) {
            if !out.contains(&n.region) {
                out.push(n.region.clone());
            }
        }
        out.sort_by_key(|r| (*r != self.region, r.clone()));
        out
    }

    /// P27: this region's usable TURN nodes' host names, least loaded first (a draining node is never listed).
    pub fn turn_hosts(&self, now: f64, denied: &Obj) -> Vec<String> {
        let mut v: Vec<&Node> = self.nodes.values().filter(|n| n.region == self.region && Self::usable(n, "turn", now, denied)).collect();
        v.sort_by(|a, b| a.load().total_cmp(&b.load()).then_with(|| a.id.cmp(&b.id)));
        v.into_iter().map(|n| n.address.clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    /// 2.2: `region` has a media node whose drain ran out (`drain_max_s`) or whose LiveKit stopped, or a serving one
    /// that went silent (its agent unheard for HEALTH_STALE after it had reported: the host is lost): the media sync
    /// moves the calls whose room that cluster closed or cannot answer for.
    pub fn moving(&self, region: &str, now: f64) -> bool {
        self.nodes.values().any(|n| {
            let drained = n.state == NodeState::Draining && (now >= n.drain_since + self.drain_max || n.health.as_ref().is_some_and(|h| h.livekit == "stopped"));
            let lost = n.state == NodeState::Serving && n.health.as_ref().is_some_and(|h| now - h.at > HEALTH_STALE);
            n.region == region && n.role == "media" && (drained || lost)
        })
    }

    /// Unit tests of the media slice: a serving media node at `address` with `participants`, reported now.
    #[cfg(test)]
    pub(super) fn test_media(&mut self, id: &str, region: &str, address: &str, participants: f64) {
        let now = pj::now();
        let health = Health { participants, livekit: "serving".into(), at: now, ..Default::default() };
        let node = Node {
            id: id.into(),
            role: "media".into(),
            region: region.into(),
            address: address.into(),
            state: NodeState::Serving,
            serial: format!("5e{}", self.nodes.len()),
            cert_pem: format!("-----BEGIN CERTIFICATE-----\n{id}\n-----END CERTIFICATE-----\n"),
            chain_pem: String::new(),
            not_before: now as i64 - 60,
            not_after: now as i64 + 86_400,
            joined: now,
            changed: now,
            drain_since: 0.0,
            by: "admin@x".into(),
            health: Some(health),
        };
        self.nodes.insert(id.into(), node);
    }

    /// 2.3: a join code for `role` in `region`, made by `by` (the console checked the admin's step-up).
    pub fn code(&mut self, role: &str, region: &str, by: &str, media_key: bool, now: f64) -> R<Obj> {
        if role == "relay" {
            return Err(E::Conflict(RELAY_ROLE.into()));
        }
        if !ROLES.contains(&role) {
            return bad("role must be media or turn");
        }
        if !region_ok(region) {
            return bad("region must be 1 to 32 lower-case letters, digits and hyphens");
        }
        if self.public.is_empty() {
            return Err(E::Conflict(NO_PORT.into()));
        }
        if self.signer.is_none() {
            return Err(E::Conflict(NO_SIGNER.into()));
        }
        if role == "media" && !media_key {
            return Err(E::Conflict(NO_MEDIA.into()));
        }
        if role == "media" && !self.pools.contains_key(region) {
            return Err(E::Conflict(format!("region {region} has no Redis for its media nodes (relay.json media_pools)")));
        }
        self.prune(now);
        if self.codes.values().filter(|c| c.used == 0.0 && c.expires > now).count() >= CODES_MAX {
            return Err(E::Conflict("too many unused join codes; let some expire first".into()));
        }
        let code = format!("{CODE_PREFIX}{}", pj::token_hex(16));
        let expires = now + CODE_TTL;
        self.codes.insert(crate::codec::sha256_hex(code.as_bytes()), Code { role: role.into(), region: region.into(), created: now, expires, by: by.into(), used: 0.0, node: String::new() });
        self.save();
        // the file for an air-gapped site: everything the installer needs, the code included (shown once)
        let file = obj([
            ("v", Value::from(1)),
            ("relay", Value::from(self.public.clone())),
            ("role", Value::from(role)),
            ("region", Value::from(region)),
            ("code", Value::from(code.clone())),
            ("expires", Value::from(expires as i64)),
            ("ca_pem", Value::from(self.ca_pem.clone())),
        ]);
        Ok(obj([("ok", Value::Bool(true)), ("code", Value::from(code)), ("role", Value::from(role)), ("region", Value::from(region)), ("expires", Value::from(expires as i64)), ("file", Value::Object(file))]))
    }

    /// The first part of a join: the code is good for this role and region and is taken now (single use); Ok is the
    /// code's key and the new node's id.
    fn reserve(&mut self, code: &str, role: &str, region: &str, now: f64) -> R<(String, String)> {
        let sha = crate::codec::sha256_hex(code.trim().as_bytes());
        let Some(c) = self.codes.get_mut(&sha) else { return forbidden(CODE_BAD) };
        if c.used != 0.0 {
            return forbidden(CODE_USED);
        }
        if now >= c.expires {
            return forbidden(CODE_EXPIRED);
        }
        if c.role != role {
            return forbidden(format!("this join code is for a {} node", c.role));
        }
        if c.region != region {
            return forbidden(format!("this join code is for region {}", c.region));
        }
        if self.nodes.len() >= NODES_MAX {
            return Err(E::Conflict("this relay holds the most nodes it can; remove some first".into()));
        }
        let id = format!("nd-{}", pj::token_hex(6));
        c.used = now;
        c.node = id.clone();
        self.save();
        Ok((sha, id))
    }

    /// The certificate server issued nothing: the code may be used again.
    fn release(&mut self, sha: &str) {
        if let Some(c) = self.codes.get_mut(sha) {
            c.used = 0.0;
            c.node.clear();
            self.save();
        }
    }

    /// The certificate server's answer is the node certificate asked for: for this key, with the node's id, role and
    /// region, chaining to the organization CA now. Ok: (leaf PEM, chain PEM, serial, notBefore, notAfter).
    fn check_issued(&self, answer: &Obj, spki: &[u8], id: &str, role: &str, region: &str, now: i64) -> R<(String, String, String, i64, i64)> {
        let wrong = || E::Status(502, "the certificate server's answer is not the node certificate asked for".into(), false);
        let cert_pem = pj::text_of(answer, "cert_pem");
        let chain_pem = pj::text_of(answer, "chain_pem");
        let leaf = Cert::from_pem(&cert_pem).ok_or_else(wrong)?;
        let chain: Vec<Cert> = pem_blocks(chain_pem.as_bytes(), "CERTIFICATE").iter().filter_map(|(_, der)| Cert::from_der(der)).collect();
        let uris = &leaf.names.uris;
        let has = |u: String| uris.contains(&u);
        if leaf.spki != spki || leaf.ca || !has(format!("{NODE_URI}{id}")) || !has(format!("{ROLE_URI}{role}")) || !has(format!("{REGION_URI}{region}")) {
            return Err(wrong());
        }
        if !self.roots.iter().any(|r| leaf.verify_chain(&chain, r, now)) {
            return Err(wrong());
        }
        Ok((cert_pem, chain_pem, leaf.serial.clone(), leaf.not_before, leaf.not_after))
    }

    /// What the node needs besides its certificate: a media node its region's Redis and the LiveKit keys and the
    /// most people in one call, a TURN node the REST secret.
    fn join_extra(&self, role: &str, region: &str, media: Option<(&str, &[u8], usize)>) -> Obj {
        let mut out = obj([("health_every", Value::from(HEALTH_EVERY as i64))]);
        if role == "media" {
            let (key, secret, max) = media.unwrap_or(("", &[], 0));
            out.insert(
                "media".into(),
                Value::Object(obj([
                    ("redis", Value::Object(self.pools.get(region).cloned().unwrap_or_default())),
                    ("api_key", Value::from(key)),
                    ("api_secret", Value::from(String::from_utf8_lossy(secret).into_owned())),
                    ("max_participants", Value::from(max)),
                ])),
            );
        } else {
            out.insert("turn".into(), Value::Object(obj([("secret", Value::from(String::from_utf8_lossy(&self.turn_secret).into_owned()))])));
        }
        out
    }

    /// A node's health report (its certificate verified by the TLS handshake): Ok is what the agent does next.
    pub fn health(&mut self, cert: &Cert, body: &Obj, now: f64, denied: &Obj) -> R<(Obj, bool)> {
        let n = self.node_of(cert, now, denied)?;
        let id = n.id.clone();
        let number = |k: &str, most: f64| -> R<f64> {
            match body.get(k) {
                None | Some(Value::Null) => Ok(0.0),
                v => pj::as_num(v).filter(|x| (0.0..=most).contains(x)).ok_or_else(|| E::Bad(format!("{k} must be a number from 0 to {most}"))),
            }
        };
        let mut h = Health { cpu_pct: number("cpu_pct", 100.0)?, at: now, ..Default::default() };
        let n = self.nodes.get_mut(&id).expect("a known node");
        if n.role == "media" {
            h.rooms = number("rooms", 100_000.0)?;
            h.participants = number("participants", 1_000_000.0)?;
            h.egress_mbps = number("egress_mbps", 1_000_000.0)?;
            h.livekit = match body.get("livekit").and_then(Value::as_str) {
                Some(x @ ("serving" | "draining" | "stopped")) => x.to_string(),
                None => "serving".into(),
                Some(_) => return bad("livekit must be serving, draining or stopped"),
            };
        } else {
            h.allocations = number("allocations", 10_000_000.0)?;
            h.relay_mbps = number("relay_mbps", 1_000_000.0)?;
        }
        let stopped_now = n.role == "media" && h.livekit == "stopped" && n.health.as_ref().is_none_or(|p| p.livekit != "stopped");
        n.health = Some(h);
        if n.state == NodeState::Joining {
            n.state = NodeState::Serving;
            n.changed = now;
            log_info(&format!("node serving id={id} role={} region={} address={}", n.role, n.region, n.address));
            self.save();
        }
        let n = &self.nodes[&id];
        let draining = n.state == NodeState::Draining;
        let lifetime = (n.not_after - n.not_before).max(1) as f64;
        let answer = obj([
            ("state", Value::from(n.state.name())),
            ("drain", Value::Bool(draining)),
            ("stop", Value::Bool(draining && now >= n.drain_since + self.drain_max)),
            ("renew", Value::Bool((n.not_after as f64 - now) < lifetime / 3.0)),
            ("health_every", Value::from(HEALTH_EVERY as i64)),
        ]);
        Ok((answer, draining && stopped_now))
    }

    /// The registry's node for a client certificate: its node URI, the serial it holds, not removed, in date, not
    /// revoked.
    fn node_of(&self, cert: &Cert, now: f64, denied: &Obj) -> R<&Node> {
        let id = cert.names.uris.iter().find_map(|u| u.strip_prefix(NODE_URI)).unwrap_or_default();
        let Some(n) = self.nodes.get(id).filter(|n| n.serial == cert.serial) else { return forbidden(NOT_A_NODE) };
        if n.state == NodeState::Removed {
            return forbidden(NODE_REMOVED);
        }
        if (cert.not_after as f64) < now || denied.contains_key(&cert.serial) {
            return forbidden(NOT_A_NODE);
        }
        Ok(n)
    }

    /// 2.2: a serving (or still joining) node starts draining; draining again changes nothing.
    pub fn drain(&mut self, id: &str, by: &str, now: f64) -> R<Obj> {
        let Some(n) = self.nodes.get_mut(id) else { return Err(E::NotFound(UNKNOWN_NODE.into())) };
        match n.state {
            NodeState::Removed => return Err(E::Conflict(NODE_REMOVED.into())),
            NodeState::Draining => {}
            NodeState::Joining | NodeState::Serving => {
                n.state = NodeState::Draining;
                n.drain_since = now;
                n.changed = now;
                log_info(&format!("node draining id={id} role={} region={} by={by}", n.role, n.region));
                self.save();
            }
        }
        let n = &self.nodes[id];
        Ok(obj([("ok", Value::Bool(true)), ("node", Value::from(id)), ("state", Value::from(n.state.name())), ("drain_since", f(n.drain_since)), ("drain_max_s", f(self.drain_max))]))
    }

    /// Before a removal: the node, which must be draining or never have served; Ok is its serial.
    fn removable(&self, id: &str) -> R<String> {
        let Some(n) = self.nodes.get(id) else { return Err(E::NotFound(UNKNOWN_NODE.into())) };
        match n.state {
            NodeState::Removed => Err(E::Conflict(NODE_REMOVED.into())),
            NodeState::Serving => Err(E::Conflict(DRAIN_FIRST.into())),
            NodeState::Joining | NodeState::Draining => Ok(n.serial.clone()),
        }
    }

    fn removed(&mut self, id: &str, by: &str, now: f64) -> Obj {
        if let Some(n) = self.nodes.get_mut(id) {
            n.state = NodeState::Removed;
            n.changed = now;
            n.health = None;
            log_info(&format!("node removed id={id} role={} region={} by={by}", n.role, n.region));
        }
        self.save();
        obj([("ok", Value::Bool(true)), ("node", Value::from(id)), ("state", Value::from("removed"))])
    }

    /// Used or expired codes and removed nodes past KEEP_S go.
    fn prune(&mut self, now: f64) {
        let before = (self.codes.len(), self.nodes.len());
        self.codes.retain(|_, c| now - c.expires.max(c.used) < KEEP_S);
        self.nodes.retain(|_, n| n.state != NodeState::Removed || now - n.changed < KEEP_S);
        if before != (self.codes.len(), self.nodes.len()) {
            self.save();
        }
    }

    /// The console's and admins' view: this relay's region, the regions with Redis, the nodes and the unused codes
    /// (never a code itself).
    pub fn view(&self, now: f64) -> Obj {
        let mut regions: Vec<&String> = self.pools.keys().collect();
        regions.sort();
        let codes: Vec<Value> = self
            .codes
            .values()
            .filter(|c| c.used == 0.0 && c.expires > now)
            .map(|c| Value::Object(obj([("role", Value::from(c.role.clone())), ("region", Value::from(c.region.clone())), ("expires", Value::from(c.expires as i64)), ("by", Value::from(c.by.clone()))])))
            .collect();
        obj([
            ("ok", Value::Bool(true)),
            ("region", Value::from(self.region.clone())),
            ("media_regions", Value::from(regions.into_iter().cloned().collect::<Vec<_>>())),
            ("drain_max_s", f(self.drain_max)),
            ("nodes", Value::Array(self.nodes.values().map(|n| n.view(now)).collect())),
            ("codes", Value::Array(codes)),
        ])
    }

    /// 3.1: one capacity row per node that is not removed: its keys and its `load`.
    pub fn capacity_rows(&self, now: f64) -> Vec<Value> {
        self.nodes
            .values()
            .filter(|n| n.state != NodeState::Removed)
            .map(|n| {
                let h = n.health.clone().unwrap_or_default();
                let mut o = obj([("id", Value::from(n.id.clone())), ("role", Value::from(n.role.clone())), ("region", Value::from(n.region.clone())), ("state", Value::from(n.state.name()))]);
                let fresh = n.health.as_ref().is_some_and(|h| now - h.at <= HEALTH_STALE);
                let val = |x: f64| if fresh { f(round3(x)) } else { Value::Null };
                if n.role == "media" {
                    o.insert("rooms".into(), val(h.rooms));
                    o.insert("participants".into(), val(h.participants));
                    o.insert("egress_mbps".into(), val(h.egress_mbps));
                } else {
                    o.insert("allocations".into(), val(h.allocations));
                    o.insert("relay_mbps".into(), val(h.relay_mbps));
                }
                o.insert("cpu_pct".into(), val(h.cpu_pct));
                o.insert("load".into(), val(n.load()));
                Value::Object(o)
            })
            .collect()
    }
}

/// The body's text `k`, at most `most` characters.
fn field(body: &Obj, k: &str, most: usize) -> R<String> {
    match body.get(k) {
        Some(Value::String(s)) if !s.trim().is_empty() && pj::char_len(s) <= most => Ok(s.trim().to_string()),
        _ => bad(format!("{k} is required (text of at most {most} characters)")),
    }
}

impl Hub {
    /// Start: relay.json's node settings, the certificate server for node certificates and the TURN secret.
    pub fn nodes_configure(&self, s: &Settings, turn_secret: &[u8]) -> Result<(), String> {
        let signer: Option<NodeSigner> = self.signer.clone().map(|c| {
            let f: NodeSigner = Arc::new(move |op: &str, body: &Obj| c.call(op, body));
            f
        });
        self.st.lock().nodes.configure(s, turn_secret, signer)
    }

    /// The console's Add capacity (2.3), after the admin's step-up: a join code and its file.
    pub fn nodes_code(&self, by: &str, role: &str, region: &str) -> R<Obj> {
        let now = pj::now();
        let mut st = self.st.lock();
        let media_key = st.sfu_base().is_some();
        let answer = st.nodes.code(role, region, by, media_key, now)?;
        drop(st);
        log_info(&format!("node code role={role} region={region} by={by}"));
        Ok(answer)
    }

    /// `POST /v1/nodes/join {code, role, region, csr_pem, address}` on the nodes port (no client certificate).
    pub fn nodes_join(&self, body: &Obj, from: &str) -> R<Obj> {
        let code = field(body, "code", 64)?;
        let role = field(body, "role", 16)?;
        let region = field(body, "region", 32)?;
        let address = field(body, "address", 300)?;
        if role == "relay" {
            return Err(E::Conflict(RELAY_ROLE.into()));
        }
        if !ROLES.contains(&role.as_str()) {
            return bad("role must be media or turn");
        }
        if !region_ok(&region) {
            return bad("region must be 1 to 32 lower-case letters, digits and hyphens");
        }
        let address = if role == "media" { address.trim_end_matches('/').to_string() } else { address.to_ascii_lowercase() };
        if role == "media" && !media_address_ok(&address) {
            return bad("a media node's address is its wss://host:port");
        }
        if role == "turn" && !host_ok(&address) {
            return bad("a TURN node's address is the host name clients reach it by");
        }
        let csr = load_csr(body.get("csr_pem"))?;
        let now = pj::now();
        let (sha, id, signer) = {
            let mut st = self.st.lock();
            let Some(signer) = st.nodes.signer.clone() else { return Err(E::Conflict(NO_SIGNER.into())) };
            let (sha, id) = st.nodes.reserve(&code, &role, &region, now)?;
            (sha, id, signer)
        };
        let ask = obj([
            ("csr_pem", Value::from(pj::str_or(body.get("csr_pem")))),
            ("node", Value::from(id.clone())),
            ("role", Value::from(role.clone())),
            ("region", Value::from(region.clone())),
            ("code_sha256", Value::from(sha.clone())),
            ("renew_of", Value::Null),
        ]);
        let answer = match signer("sign_node", &ask) {
            Ok(a) => a,
            Err(e) => {
                self.st.lock().nodes.release(&sha);
                log_info(&format!("node join refused id={id} role={role} region={region} from={from} why=signer"));
                return Err(match e {
                    SignerErr::Down(_) => E::Status(503, SIGNER_DOWN.into(), false),
                    SignerErr::Refused(e) => e,
                });
            }
        };
        let mut st = self.st.lock();
        let (cert_pem, chain_pem, serial, not_before, not_after) = st.nodes.check_issued(&answer, &csr.spki, &id, &role, &region, now as i64)?;
        let by = st.nodes.codes.get(&sha).map(|c| c.by.clone()).unwrap_or_default();
        st.nodes.nodes.insert(
            id.clone(),
            Node {
                id: id.clone(),
                role: role.clone(),
                region: region.clone(),
                address: address.clone(),
                state: NodeState::Joining,
                serial: serial.clone(),
                cert_pem: cert_pem.clone(),
                chain_pem: chain_pem.clone(),
                not_before,
                not_after,
                joined: now,
                changed: now,
                drain_since: 0.0,
                by,
                health: None,
            },
        );
        st.nodes.save();
        let media = st.sfu_base().map(|c| (c.api_key().to_string(), c.secret().to_vec(), c.max()));
        let extra = st.nodes.join_extra(&role, &region, media.as_ref().map(|(k, s, m)| (k.as_str(), s.as_slice(), *m)));
        drop(st);
        log_info(&format!("node joining id={id} role={role} region={region} address={address} serial={serial} from={from}"));
        let mut out = obj([
            ("ok", Value::Bool(true)),
            ("node", Value::from(id)),
            ("role", Value::from(role)),
            ("region", Value::from(region)),
            ("state", Value::from("joining")),
            ("cert_pem", Value::from(cert_pem)),
            ("chain_pem", Value::from(chain_pem)),
        ]);
        out.extend(extra);
        Ok(out)
    }

    /// `POST /v1/nodes/health` with the node's certificate: its readings; the answer says what it does next.
    pub fn nodes_health(&self, cert: &Cert, body: &Obj) -> R<Obj> {
        let now = pj::now();
        let mut guard = self.st.lock();
        let st = &mut *guard;
        let (answer, stopped) = st.nodes.health(cert, body, now, &st.denied)?;
        if stopped {
            // a draining media node's LiveKit stopped: its calls are moved at the next media sync, which runs now
            st.sfu_sync_soon(now);
        }
        Ok(answer)
    }

    /// `POST /v1/nodes/renew {csr_pem}` with the node's certificate: a new certificate for a new key, same node.
    pub fn nodes_renew(&self, cert: &Cert, body: &Obj) -> R<Obj> {
        let csr = load_csr(body.get("csr_pem"))?;
        let now = pj::now();
        let (id, role, region, serial, signer) = {
            let st = self.st.lock();
            let n = st.nodes.node_of(cert, now, &st.denied)?;
            let Some(signer) = st.nodes.signer.clone() else { return Err(E::Conflict(NO_SIGNER.into())) };
            (n.id.clone(), n.role.clone(), n.region.clone(), n.serial.clone(), signer)
        };
        let ask = obj([
            ("csr_pem", Value::from(pj::str_or(body.get("csr_pem")))),
            ("node", Value::from(id.clone())),
            ("role", Value::from(role.clone())),
            ("region", Value::from(region.clone())),
            ("code_sha256", Value::Null),
            ("renew_of", Value::from(serial.clone())),
        ]);
        let answer = signer("sign_node", &ask).map_err(|e| match e {
            SignerErr::Down(_) => E::Status(503, SIGNER_DOWN.into(), false),
            SignerErr::Refused(e) => e,
        })?;
        let mut st = self.st.lock();
        let (cert_pem, chain_pem, new_serial, not_before, not_after) = st.nodes.check_issued(&answer, &csr.spki, &id, &role, &region, now as i64)?;
        let Some(n) = st.nodes.nodes.get_mut(&id).filter(|n| n.serial == serial && n.state != NodeState::Removed) else { return Err(E::Conflict("this node changed meanwhile".into())) };
        n.serial = new_serial.clone();
        n.cert_pem = cert_pem.clone();
        n.chain_pem = chain_pem.clone();
        n.not_before = not_before;
        n.not_after = not_after;
        n.changed = now;
        st.nodes.save();
        drop(st);
        log_info(&format!("node renewed id={id} serial={new_serial} was={serial}"));
        Ok(obj([("ok", Value::Bool(true)), ("node", Value::from(id)), ("cert_pem", Value::from(cert_pem)), ("chain_pem", Value::from(chain_pem))]))
    }

    /// 2.2 drain (the console after a step-up, or a relay admin on the nodes port).
    pub fn nodes_drain(&self, id: &str, by: &str) -> R<Obj> {
        let now = pj::now();
        self.st.lock().nodes.drain(id, by, now)
    }

    /// 2.2 remove: a draining (or never served) node's certificate is revoked by the certificate server, then the
    /// node is removed.
    pub fn nodes_remove(&self, id: &str, by: &str) -> R<Obj> {
        let (serial, signer) = {
            let st = self.st.lock();
            let serial = st.nodes.removable(id)?;
            let Some(signer) = st.nodes.signer.clone() else { return Err(E::Conflict(NO_SIGNER.into())) };
            (serial, signer)
        };
        let answer = signer("revoke_node", &obj([("node", Value::from(id)), ("serial", Value::from(serial.clone()))])).map_err(|e| match e {
            SignerErr::Down(_) => E::Status(503, SIGNER_DOWN.into(), false),
            SignerErr::Refused(e) => e,
        })?;
        let now = pj::now();
        let mut st = self.st.lock();
        // the relay refuses the serial from now on, whatever list the clients hold
        let until = st.nodes.get(id).map(|n| n.not_after as f64).unwrap_or(now + 86_400.0);
        st.denied.insert(serial.clone(), Value::Object(obj([("principal", Value::from(format!("node:{id}"))), ("device", Value::from("")), ("until", f(until)), ("ts", f(now))])));
        st.dirty = true;
        let out = st.nodes.removed(id, by, now);
        drop(st);
        log_info(&format!("node revoked id={id} serial={serial} crl={}", if pj::truthy(answer.get("crl_pem")) { "yes" } else { "no" }));
        Ok(out)
    }

    pub fn nodes_view(&self) -> Obj {
        let now = pj::now();
        let mut st = self.st.lock();
        st.nodes.prune(now);
        st.nodes.view(now)
    }

    /// P27: the host names of this region's serving TURN nodes for `/v1/ice`.
    pub fn turn_hosts(&self) -> Vec<String> {
        let st = self.st.lock();
        st.nodes.turn_hosts(pj::now(), &st.denied)
    }

    /// 3.1: this relay's region and the capacity rows of its pools' nodes.
    pub fn capacity_region_nodes(&self) -> (String, Vec<Value>) {
        let st = self.st.lock();
        (st.nodes.region.clone(), st.nodes.capacity_rows(pj::now()))
    }
}

// ── the nodes port ────────────────────────────────────────────────────────────────────────────────────────────

struct Port {
    hub: Arc<Hub>,
    tls: Arc<rustls::ServerConfig>,
    open: AtomicUsize,
    refusals: RefusalLog,
}

/// `nodes_port` (nothing when 0): the relay's own certificate, a client certificate from the organization CA asked
/// for but optional. Without one only `POST /v1/nodes/join` answers; a node's certificate reports health and renews;
/// a relay admin's device certificate lists, drains and removes nodes.
pub fn start(settings: &Settings, hub: Arc<Hub>) -> Result<(), String> {
    let port = match pj::as_int(Some(&settings.nodes_port)) {
        Some(0) => return Ok(()),
        Some(p) if (1..=65535).contains(&p) => p as u16,
        _ => return Err("relay settings: nodes_port must be 0 (off) or a port".into()),
    };
    if settings.nodes_public.trim().is_empty() || !settings.nodes_public.trim().starts_with("https://") {
        return Err("relay settings: nodes_public must be the https:// address nodes reach the nodes port by".into());
    }
    let tls = crate::meet_tls::api_tls_config(settings)?;
    let listener = TcpListener::bind((settings.host.as_str(), port)).map_err(|e| format!("cannot listen on {}:{port} (nodes_port): {e}", settings.host))?;
    let port = Arc::new(Port { hub, tls, open: AtomicUsize::new(0), refusals: RefusalLog::new() });
    std::thread::Builder::new()
        .name("relay-nodes".into())
        .spawn(move || {
            for conn in listener.incoming() {
                let Ok(tcp) = conn else { continue };
                let Ok(peer) = tcp.peer_addr() else { continue };
                let address = address_of(&peer);
                if port.open.load(Ordering::SeqCst) >= CONNECTIONS_MAX {
                    port.refusals.note(&address);
                    continue;
                }
                port.open.fetch_add(1, Ordering::SeqCst);
                let p = port.clone();
                let spawned = std::thread::Builder::new().name("relay-node".into()).spawn(move || {
                    serve(&p, tcp, &address);
                    p.open.fetch_sub(1, Ordering::SeqCst);
                });
                if spawned.is_err() {
                    port.open.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    log_info(&format!("nodes port listening on {}:{} ({})", settings.host, settings.nodes_port, settings.nodes_public.trim()));
    Ok(())
}

fn serve(port: &Port, mut tcp: TcpStream, address: &str) {
    let timeout = Some(Duration::from_secs_f64(PORT_TIMEOUT));
    let _ = tcp.set_read_timeout(timeout);
    let _ = tcp.set_write_timeout(timeout);
    let Ok(mut conn) = rustls::ServerConnection::new(port.tls.clone()) else { return };
    while conn.is_handshaking() {
        if conn.complete_io(&mut tcp).is_err() {
            port.refusals.note(address);
            return;
        }
    }
    let der = conn.peer_certificates().and_then(|c| c.first()).map(|c| c.to_vec());
    let mut reader = BufReader::new(Tls::new(conn, tcp));
    loop {
        match one(port, &mut reader, address, der.as_deref()) {
            Ok(true) => continue,
            Ok(false) => break,
            Err(e) => {
                if !quiet_end(&e) {
                    port.refusals.note(address);
                }
                break;
            }
        }
    }
    let tls = reader.get_mut();
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

fn answer(w: &mut Tls, status: u16, payload: &Obj) -> std::io::Result<()> {
    let body = pj::dumps(&Value::Object(payload.clone()));
    let head = format!(
        "HTTP/1.1 {status} {}\r\nServer: {SERVER_VERSION} \r\nDate: {}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n",
        reason_phrase(status),
        http_date(),
        body.len()
    );
    w.write_all(head.as_bytes())?;
    w.write_all(body.as_bytes())?;
    w.flush()
}

/// The status a refusal answers on the nodes port.
fn status_of(e: &E) -> u16 {
    match e {
        E::Forbidden(_) | E::Held(..) => 403,
        E::Conflict(_) | E::ConflictInfo(..) => 409,
        E::NotFound(_) => 404,
        E::Unavailable(_) => 503,
        E::Gone(_) => 410,
        E::Status(s, ..) | E::Coded(s, ..) | E::CodedInfo(s, ..) | E::Body(s, _) => *s,
        E::Busy(..) => 429,
        E::Internal(_) => 500,
        _ => 400,
    }
}

/// The routes of the nodes port: Some(answer), or None for 404.
fn route(hub: &Hub, method: &str, path: &str, der: Option<&[u8]>, body: &Obj, from: &str) -> Option<R<Obj>> {
    let node_cert = || -> R<Cert> { der.and_then(Cert::from_der).ok_or_else(|| E::Forbidden("this route needs the node's certificate".into())) };
    let admin = || -> R<String> {
        let who = m::identity_from_cert(der)?;
        if who.principal.is_empty() || !hub.is_admin(&who.principal) || hub.is_denied(&who.serial) {
            return forbidden("only a relay admin's device can do that");
        }
        Ok(who.principal)
    };
    let tail = path.strip_prefix("/v1/nodes/");
    Some(match (method, path) {
        ("POST", "/v1/nodes/join") => hub.nodes_join(body, from),
        ("POST", "/v1/nodes/health") => node_cert().and_then(|c| hub.nodes_health(&c, body)),
        ("POST", "/v1/nodes/renew") => node_cert().and_then(|c| hub.nodes_renew(&c, body)),
        ("GET", "/v1/nodes") => admin().map(|_| hub.nodes_view()),
        ("POST", _) if tail.is_some_and(|t| t.ends_with("/drain") && !t[..t.len() - 6].contains('/')) => {
            let id = &tail.unwrap_or_default()[..tail.map_or(0, |t| t.len() - 6)];
            admin().and_then(|by| hub.nodes_drain(id, &by))
        }
        ("DELETE", _) if tail.is_some_and(|t| !t.is_empty() && !t.contains('/')) => admin().and_then(|by| hub.nodes_remove(tail.unwrap_or_default(), &by)),
        _ => return None,
    })
}

/// One request: Ok(false) when the connection closes after it.
fn one(port: &Port, reader: &mut BufReader<Tls>, address: &str, der: Option<&[u8]>) -> std::io::Result<bool> {
    let Some(head) = read_head(reader)? else { return Ok(false) };
    let (path, _) = head.path_query();
    let mut body = Obj::new();
    let length = head.header("content-length").and_then(|l| l.trim().parse::<usize>().ok()).unwrap_or(0);
    if length > BODY_MAX {
        crate::meet::drain_unread(reader, &head, false);
        answer(reader.get_mut(), 413, &obj([("error", Value::from("request too large"))]))?;
        return Ok(false);
    }
    if length > 0 {
        let mut raw = vec![0u8; length];
        reader.read_exact(&mut raw)?;
        match serde_json::from_slice::<Value>(&raw) {
            Ok(Value::Object(o)) => body = o,
            _ => {
                answer(reader.get_mut(), 400, &obj([("error", Value::from("the body must be a JSON object"))]))?;
                return Ok(false);
            }
        }
    }
    let (status, out) = match route(&port.hub, &head.method, &path, der, &body, address) {
        None => (404, obj([("error", Value::from("unknown path"))])),
        Some(Ok(o)) => (200, o),
        Some(Err(e)) => {
            let status = status_of(&e);
            if status != 403 || path != "/v1/nodes/health" {
                log_info(&format!("nodes refused status={status} path={path} from={address} why={}", m::kv(&e.message())));
            }
            (status, obj([("error", Value::from(e.message()))]))
        }
    };
    answer(reader.get_mut(), status, &out)?;
    Ok(!head.close && status == 200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meet_tls::testpki::{pem, Ca, Key};
    use serde_json::json;

    /// A relay with a media server key, one region with Redis, and a certificate server signing with `ca` (counting
    /// its calls; `down` makes it unreachable).
    struct Lab {
        hub: Hub,
        ca: Arc<Ca>,
        calls: Arc<Mutex<Vec<(String, Obj)>>>,
        down: Arc<AtomicBool>,
    }

    fn signer_of(ca: Arc<Ca>, calls: Arc<Mutex<Vec<(String, Obj)>>>, down: Arc<AtomicBool>, wrong: Arc<AtomicBool>) -> NodeSigner {
        Arc::new(move |op: &str, body: &Obj| {
            calls.lock().push((op.to_string(), body.clone()));
            if down.load(Ordering::SeqCst) {
                return Err(SignerErr::Down("down".into()));
            }
            if op == "revoke_node" {
                return Ok(obj([("ok", Value::Bool(true))]));
            }
            let csr = load_csr(body.get("csr_pem")).map_err(SignerErr::Refused)?;
            let (id, role, region) = (pj::s(body, "node"), pj::s(body, "role"), pj::s(body, "region"));
            let region = if wrong.load(Ordering::SeqCst) { "elsewhere".to_string() } else { region };
            let uris = [format!("{NODE_URI}{id}"), format!("{ROLE_URI}{role}"), format!("{REGION_URI}{region}")];
            let uris: Vec<&str> = uris.iter().map(String::as_str).collect();
            let serial = pj::random_bytes(8);
            let der = ca.leaf_spki(&serial, &id, None, &uris, &csr.spki, true, pj::now() as i64 - 60, pj::now() as i64 + 90 * 86_400);
            Ok(obj([("state", Value::from("signed")), ("cert_pem", Value::from(pem("CERTIFICATE", &der))), ("chain_pem", Value::from(""))]))
        })
    }

    fn lab() -> (Lab, Arc<AtomicBool>) {
        let hub = Hub::new(None, &["admin@x".into()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let ca = Arc::new(Ca::new("Acme Meet CA"));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let down = Arc::new(AtomicBool::new(false));
        let wrong = Arc::new(AtomicBool::new(false));
        let root = Cert::from_der(&ca.der).unwrap();
        let redis = obj([("address", Value::from("10.0.0.5:6379")), ("password", Value::from("pw"))]);
        {
            let mut st = hub.st.lock();
            st.sfu_test_server();
            st.nodes.test_configure("us-east", vec![root], &[("us-east", redis.clone()), ("eu-west", redis)], signer_of(ca.clone(), calls.clone(), down.clone(), wrong.clone()));
        }
        (Lab { hub, ca, calls, down }, wrong)
    }

    fn csr_pem(key: &Key) -> String {
        pem("CERTIFICATE REQUEST", &key.csr("node"))
    }

    fn join_body(code: &str, role: &str, region: &str, address: &str, key: &Key) -> Obj {
        obj([("code", Value::from(code)), ("role", Value::from(role)), ("region", Value::from(region)), ("address", Value::from(address)), ("csr_pem", Value::from(csr_pem(key)))])
    }

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Ok(_) => "ok".into(),
            Err(e) => e.message(),
        }
    }

    fn cert_of(answer: &Obj) -> Cert {
        Cert::from_pem(&pj::s(answer, "cert_pem")).unwrap()
    }

    /// A node that joined and reported once, serving now.
    fn serving(l: &Lab, role: &str, region: &str, address: &str, readings: Value) -> (String, Cert) {
        let code = l.hub.nodes_code("admin@x", role, region).unwrap();
        let joined = l.hub.nodes_join(&join_body(&pj::s(&code, "code"), role, region, address, &Key::new()), "198.51.100.7").unwrap();
        let cert = cert_of(&joined);
        l.hub.nodes_health(&cert, readings.as_object().unwrap()).unwrap();
        (pj::s(&joined, "node"), cert)
    }

    #[test]
    fn a_join_code_works_once_for_its_role_and_region_until_it_expires() {
        let (l, _) = lab();
        let made = l.hub.nodes_code("admin@x", "media", "us-east").unwrap();
        let code = pj::s(&made, "code");
        assert!(code.starts_with(CODE_PREFIX) && code.len() == CODE_PREFIX.len() + 32);
        let file = made["file"].as_object().unwrap();
        assert_eq!((pj::s(file, "relay"), pj::s(file, "role"), pj::s(file, "region"), pj::s(file, "code")), ("https://relay.test:8445".into(), "media".into(), "us-east".into(), code.clone()));
        assert!(pj::s(file, "ca_pem").contains("BEGIN CERTIFICATE"));
        // only its hash is kept
        assert!(!pj::dumps(&Value::Object(l.hub.nodes_view())).contains(&code));
        assert!(l.hub.st.lock().nodes.codes.keys().all(|k| k.len() == 64 && *k != code));

        let key = Key::new();
        // bound to its role and its region
        assert_eq!(refusal(l.hub.nodes_join(&join_body(&code, "turn", "us-east", "turn1.acme.test", &key), "x")), "this join code is for a media node");
        assert_eq!(refusal(l.hub.nodes_join(&join_body(&code, "media", "eu-west", "wss://m1.acme.test:7443", &key), "x")), "this join code is for region us-east");
        assert_eq!(refusal(l.hub.nodes_join(&join_body("lj1-00000000000000000000000000000000", "media", "us-east", "wss://m1.acme.test:7443", &key), "x")), CODE_BAD);
        // the certificate server down: nothing issued, the code stays good
        l.down.store(true, Ordering::SeqCst);
        assert_eq!(refusal(l.hub.nodes_join(&join_body(&code, "media", "us-east", "wss://m1.acme.test:7443", &key), "x")), SIGNER_DOWN);
        l.down.store(false, Ordering::SeqCst);
        let joined = l.hub.nodes_join(&join_body(&code, "media", "us-east", "wss://m1.acme.test:7443/", &key), "198.51.100.7").unwrap();
        assert_eq!(pj::s(&joined, "state"), "joining");
        let cert = cert_of(&joined);
        assert_eq!(cert.spki, key.spki);
        let media = joined["media"].as_object().unwrap();
        assert_eq!((media["redis"]["address"].as_str(), media["redis"]["password"].as_str(), media["api_key"].as_str(), media["api_secret"].as_str()), (Some("10.0.0.5:6379"), Some("pw"), Some("k"), Some("s")));
        assert!(joined.get("turn").is_none());
        // the signer was asked for exactly this node
        let (op, asked) = l.calls.lock().last().cloned().unwrap();
        assert_eq!((op.as_str(), pj::s(&asked, "role"), pj::s(&asked, "region"), pj::s(&asked, "node")), ("sign_node", "media".into(), "us-east".into(), pj::s(&joined, "node")));
        // single use
        assert_eq!(refusal(l.hub.nodes_join(&join_body(&code, "media", "us-east", "wss://m2.acme.test:7443", &Key::new()), "x")), CODE_USED);

        // 24 h
        let late = l.hub.nodes_code("admin@x", "turn", "us-east").unwrap();
        let late = pj::s(&late, "code");
        let sha = crate::codec::sha256_hex(late.as_bytes());
        l.hub.st.lock().nodes.codes.get_mut(&sha).unwrap().expires = pj::now() - 1.0;
        assert_eq!(refusal(l.hub.nodes_join(&join_body(&late, "turn", "us-east", "turn1.acme.test", &Key::new()), "x")), CODE_EXPIRED);
        let fresh = l.hub.nodes_code("admin@x", "turn", "us-east").unwrap();
        let sha = crate::codec::sha256_hex(pj::s(&fresh, "code").as_bytes());
        let c = l.hub.st.lock().nodes.codes[&sha].clone();
        assert!((c.expires - c.created - CODE_TTL).abs() < 1e-6);

        // what a code cannot be made for
        assert_eq!(refusal(l.hub.nodes_code("admin@x", "relay", "us-east")), RELAY_ROLE);
        assert_eq!(refusal(l.hub.nodes_code("admin@x", "media", "ap-south")), "region ap-south has no Redis for its media nodes (relay.json media_pools)");
        assert_eq!(refusal(l.hub.nodes_code("admin@x", "turn", "Bad Region")), "region must be 1 to 32 lower-case letters, digits and hyphens");
    }

    #[test]
    fn a_node_serves_only_with_the_certificate_it_was_given() {
        let (l, wrong) = lab();
        // a certificate server answering for another region: refused, nothing joins
        wrong.store(true, Ordering::SeqCst);
        let code = pj::s(&l.hub.nodes_code("admin@x", "media", "us-east").unwrap(), "code");
        assert_eq!(refusal(l.hub.nodes_join(&join_body(&code, "media", "us-east", "wss://m1.acme.test", &Key::new()), "x")), "the certificate server's answer is not the node certificate asked for");
        assert!(l.hub.st.lock().nodes.nodes.is_empty());
        wrong.store(false, Ordering::SeqCst);

        let code = pj::s(&l.hub.nodes_code("admin@x", "media", "us-east").unwrap(), "code");
        let joined = l.hub.nodes_join(&join_body(&code, "media", "us-east", "wss://m1.acme.test", &Key::new()), "x").unwrap();
        let id = pj::s(&joined, "node");
        // joining: never handed out
        assert!(l.hub.st.lock().sfu_target("us-east").is_none());
        // a certificate of the same CA with the node's id but another serial does not report for it
        let other = Cert::from_der(&l.ca.leaf(&[9, 9], &id, None, &[&format!("{NODE_URI}{id}")], &Key::new(), true)).unwrap();
        assert_eq!(refusal(l.hub.nodes_health(&other, &Obj::new())), NOT_A_NODE);
        // its own certificate: serving
        let cert = cert_of(&joined);
        let a = l.hub.nodes_health(&cert, json!({"rooms": 0, "participants": 0, "cpu_pct": 3.5}).as_object().unwrap()).unwrap();
        assert_eq!((pj::s(&a, "state"), a["drain"].as_bool(), a["stop"].as_bool(), a["renew"].as_bool()), ("serving".into(), Some(false), Some(false), Some(false)));
        let target = l.hub.st.lock().sfu_target("us-east").unwrap();
        assert_eq!(target.url(), "wss://m1.acme.test");
        assert_eq!(target.node_id(), id);
        // readings out of range are refused
        assert_eq!(refusal(l.hub.nodes_health(&cert, json!({"cpu_pct": 140}).as_object().unwrap())), "cpu_pct must be a number from 0 to 100");
        // a silent agent: not handed out
        l.hub.st.lock().nodes.nodes.get_mut(&id).unwrap().health.as_mut().unwrap().at -= HEALTH_STALE + 1.0;
        assert!(l.hub.st.lock().sfu_target("us-east").is_none());
        l.hub.nodes_health(&cert, &Obj::new()).unwrap();
        // a revoked serial: never handed out, and refused
        l.hub.st.lock().denied.insert(cert.serial.clone(), json!({}));
        assert!(l.hub.st.lock().sfu_target("us-east").is_none());
        assert_eq!(refusal(l.hub.nodes_health(&cert, &Obj::new())), NOT_A_NODE);
    }

    #[test]
    fn calls_are_placed_in_the_relays_region_on_the_least_loaded_node() {
        let (l, _) = lab();
        let (a, _) = serving(&l, "media", "us-east", "wss://a.acme.test:7443", json!({"participants": 600, "cpu_pct": 20}));
        let (b, _) = serving(&l, "media", "us-east", "wss://b.acme.test:7443", json!({"participants": 10, "cpu_pct": 30}));
        let (c, _) = serving(&l, "media", "eu-west", "wss://c.acme.test:7443", json!({"participants": 0, "cpu_pct": 1}));
        let st = l.hub.st.lock();
        let order: Vec<String> = st.nodes.media("us-east", pj::now(), &st.denied).iter().map(|n| n.id.clone()).collect();
        assert_eq!(order, [b.clone(), a.clone()], "load 0.3 before 0.6");
        // the relay picks its own region even when another region's node is idler
        assert_eq!(st.sfu_target("us-east").unwrap().node_id(), b);
        assert_eq!(st.nodes.media_regions(pj::now(), &st.denied), ["us-east", "eu-west"]);
        assert_eq!(st.sfu_target("eu-west").unwrap().node_id(), c);
        // the capacity rows: the media keys and a load from 0 to 1
        let rows = st.nodes.capacity_rows(pj::now());
        let row = rows.iter().find(|r| r["id"] == Value::from(a.clone())).unwrap();
        assert_eq!((row["role"].as_str(), row["participants"].as_f64(), row["cpu_pct"].as_f64(), row["load"].as_f64()), (Some("media"), Some(600.0), Some(20.0), Some(0.6)));
        assert!(row.get("allocations").is_none() && row.get("rooms").is_some() && row.get("egress_mbps").is_some());
    }

    #[test]
    fn turn_lists_leave_draining_nodes_out_and_drain_moves_to_stop() {
        let (l, _) = lab();
        let (t1, _) = serving(&l, "turn", "us-east", "turn1.acme.test", json!({"allocations": 10, "relay_mbps": 400, "cpu_pct": 10}));
        let (t2, _) = serving(&l, "turn", "us-east", "TURN2.acme.test", json!({"allocations": 3, "relay_mbps": 100, "cpu_pct": 5}));
        serving(&l, "turn", "eu-west", "turn3.acme.test", json!({}));
        assert_eq!(l.hub.turn_hosts(), ["turn2.acme.test", "turn1.acme.test"]);
        let joined_turn = l.hub.st.lock().nodes.get(&t1).unwrap().clone();
        assert_eq!(joined_turn.address, "turn1.acme.test");
        // a turn node's join answer carries the REST secret
        let code = pj::s(&l.hub.nodes_code("admin@x", "turn", "us-east").unwrap(), "code");
        let j = l.hub.nodes_join(&join_body(&code, "turn", "us-east", "turn4.acme.test", &Key::new()), "x").unwrap();
        assert_eq!(j["turn"]["secret"].as_str(), Some("0123456789abcdef"));
        assert!(j.get("media").is_none());

        l.hub.nodes_drain(&t2, "admin@x").unwrap();
        assert_eq!(l.hub.turn_hosts(), ["turn1.acme.test"], "a draining TURN node is never listed");
        // ICE answers list the pool after the static turn_host, each with the REST credentials
        let s = Settings { turn_host: "turn.acme.test".into(), ..Settings::default() };
        let who = Identity { principal: "ann@x".into(), ..Default::default() };
        let ice = m::turn_credentials(&s, b"secret", &who, "10.0.0.9", &l.hub.turn_hosts());
        let servers = ice["iceServers"].as_array().unwrap();
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0]["urls"][0], "turn:turn.acme.test:3478?transport=udp");
        assert_eq!(servers[1]["urls"].as_array().unwrap().iter().map(|u| u.as_str().unwrap()).collect::<Vec<_>>(), ["turn:turn1.acme.test:3478?transport=udp", "turn:turn1.acme.test:3478?transport=tcp", "turns:turn1.acme.test:5349?transport=tcp"]);
        assert_eq!(servers[0]["credential"], servers[1]["credential"]);
        assert_eq!(servers[0]["username"], servers[1]["username"]);

        // a draining media node: no new calls, `stop` after drain_max_s
        let (m1, c1) = serving(&l, "media", "us-east", "wss://m1.acme.test", json!({}));
        l.hub.nodes_drain(&m1, "admin@x").unwrap();
        assert!(l.hub.st.lock().sfu_target("us-east").is_none());
        let a = l.hub.nodes_health(&c1, json!({"livekit": "draining"}).as_object().unwrap()).unwrap();
        assert_eq!((pj::s(&a, "state"), a["drain"].as_bool(), a["stop"].as_bool()), ("draining".into(), Some(true), Some(false)));
        l.hub.st.lock().nodes.set_drain_max(60.0);
        l.hub.st.lock().nodes.nodes.get_mut(&m1).unwrap().drain_since -= 61.0;
        let a = l.hub.nodes_health(&c1, json!({"livekit": "draining"}).as_object().unwrap()).unwrap();
        assert_eq!(a["stop"].as_bool(), Some(true));
        // its LiveKit stopped: the media sync runs now
        l.hub.st.lock().sfu_hold_sync(pj::now() + 600.0);
        l.hub.nodes_health(&c1, json!({"livekit": "stopped"}).as_object().unwrap()).unwrap();
        assert!(l.hub.st.lock().sfu_sync_due(pj::now()));

        // removal: only after draining, revoked by the certificate server, refused from then on
        assert_eq!(refusal(l.hub.nodes_remove(&t1, "admin@x")), DRAIN_FIRST);
        l.down.store(true, Ordering::SeqCst);
        assert_eq!(refusal(l.hub.nodes_remove(&m1, "admin@x")), SIGNER_DOWN);
        l.down.store(false, Ordering::SeqCst);
        l.hub.nodes_remove(&m1, "admin@x").unwrap();
        assert_eq!(l.calls.lock().last().map(|(op, b)| (op.clone(), pj::s(b, "node"))), Some(("revoke_node".into(), m1.clone())));
        assert_eq!(refusal(l.hub.nodes_health(&c1, &Obj::new())), NODE_REMOVED);
        assert!(l.hub.is_denied(&c1.serial));
        assert_eq!(refusal(l.hub.nodes_drain(&m1, "admin@x")), NODE_REMOVED);
        let (region, rows) = l.hub.capacity_region_nodes();
        assert_eq!(region, "us-east");
        assert!(rows.iter().all(|r| r["id"] != Value::from(m1.clone())));
        // the rows read as the console reads a relay's `capacity` event
        let event = json!({"v": 1, "ts": 1, "nodes": rows});
        assert_eq!(crate::fleet_metrics::capacity_rows(&event).map(|r| r.len()), Some(rows.len()));
    }

    #[test]
    fn the_registry_survives_a_restart_without_health() {
        let dir = crate::meet_tls::testpki::dir("nodes");
        let ca = Arc::new(Ca::new("Acme Meet CA"));
        let open = || {
            let hub = Hub::new(Some(dir.clone()), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
            hub.st.lock().nodes.test_configure("us-east", vec![Cert::from_der(&ca.der).unwrap()], &[], signer_of(ca.clone(), Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false))));
            hub
        };
        let hub = open();
        let code = pj::s(&hub.nodes_code("admin@x", "turn", "us-east").unwrap(), "code");
        let joined = hub.nodes_join(&join_body(&code, "turn", "us-east", "turn1.acme.test", &Key::new()), "x").unwrap();
        let cert = cert_of(&joined);
        hub.nodes_health(&cert, &Obj::new()).unwrap();
        let unused = pj::s(&hub.nodes_code("admin@x", "turn", "us-east").unwrap(), "code");
        drop(hub);
        let hub = open();
        let st = hub.st.lock();
        let n = st.nodes.get(&pj::s(&joined, "node")).unwrap();
        assert_eq!((n.state, n.serial.clone(), n.health.is_none()), (NodeState::Serving, cert.serial.clone(), true));
        // not handed out until it reports again
        assert!(st.nodes.turn_hosts(pj::now(), &st.denied).is_empty());
        assert!(st.nodes.codes[&crate::codec::sha256_hex(code.as_bytes())].used > 0.0);
        assert_eq!(st.nodes.codes[&crate::codec::sha256_hex(unused.as_bytes())].used, 0.0);
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains(&code) && !text.contains(&unused));
    }

    #[test]
    fn the_nodes_port_routes_need_the_right_certificate() {
        let (l, _) = lab();
        let (id, cert) = serving(&l, "turn", "us-east", "turn1.acme.test", json!({}));
        let node_der = |c: &Cert| {
            let st = l.hub.st.lock();
            let pem = st.nodes.get(&id).unwrap().cert_pem.clone();
            assert_eq!(Cert::from_pem(&pem).unwrap().serial, c.serial);
            pem_blocks(pem.as_bytes(), "CERTIFICATE")[0].1.clone()
        };
        let der = node_der(&cert);
        let empty = Obj::new();
        // no certificate: join only
        assert_eq!(route(&l.hub, "POST", "/v1/nodes/health", None, &empty, "x").map(refusal), Some("this route needs the node's certificate".to_string()));
        assert_eq!(route(&l.hub, "GET", "/v1/nodes", None, &empty, "x").map(refusal), Some("no client certificate".to_string()));
        assert!(route(&l.hub, "GET", "/v1/other", None, &empty, "x").is_none());
        assert!(route(&l.hub, "POST", "/v1/nodes/a/b/drain", None, &empty, "x").is_none());
        // the node's certificate reports, but is no admin
        assert_eq!(route(&l.hub, "POST", "/v1/nodes/health", Some(&der), &empty, "x").map(|r| r.map(|o| pj::s(&o, "state"))).unwrap().unwrap(), "serving");
        assert!(route(&l.hub, "POST", &format!("/v1/nodes/{id}/drain"), Some(&der), &empty, "x").unwrap().is_err());
        // a relay admin's device drains and removes
        let admin = l.ca.leaf(&[4, 2], "Admin", Some("admin@x"), &["urn:lucid-meet:device:00112233445566ff"], &Key::new(), true);
        let drained = route(&l.hub, "POST", &format!("/v1/nodes/{id}/drain"), Some(&admin), &empty, "x").unwrap().unwrap();
        assert_eq!(pj::s(&drained, "state"), "draining");
        let listed = route(&l.hub, "GET", "/v1/nodes", Some(&admin), &empty, "x").unwrap().unwrap();
        assert_eq!(listed["nodes"][0]["state"], "draining");
        assert!(!pj::dumps(&Value::Object(listed)).contains("BEGIN CERTIFICATE"));
        let removed = route(&l.hub, "DELETE", &format!("/v1/nodes/{id}"), Some(&admin), &empty, "x").unwrap().unwrap();
        assert_eq!(pj::s(&removed, "state"), "removed");
        let other = l.ca.leaf(&[4, 3], "Ben", Some("ben@x"), &["urn:lucid-meet:device:00112233445566fe"], &Key::new(), true);
        assert_eq!(route(&l.hub, "GET", "/v1/nodes", Some(&other), &empty, "x").map(refusal), Some("only a relay admin's device can do that".to_string()));
    }

    #[test]
    fn media_pool_settings_are_checked_at_start() {
        let d = crate::meet_tls::testpki::dir("pools");
        let pw = d.join("redis.pw");
        std::fs::write(&pw, "s3cret\n").unwrap();
        let ok = redis_of("us-east", &json!({"address": "10.0.0.5:6379", "password_file": pw.to_string_lossy()})).unwrap();
        assert_eq!(Value::Object(ok), json!({"address": "10.0.0.5:6379", "password": "s3cret"}));
        let sentinel = redis_of("eu", &json!({"sentinel_master": "lucid-eu", "sentinel_addresses": ["10.1.0.1:26379", "10.1.0.2:26379", "10.1.0.3:26379"]})).unwrap();
        assert_eq!(sentinel["sentinel_addresses"].as_array().unwrap().len(), 3);
        for bad in [json!({}), json!({"address": "nohost"}), json!({"address": "h:1", "sentinel_master": "m", "sentinel_addresses": ["h:2"]}), json!({"sentinel_master": "m"}), json!({"address": "h:1", "other": 1}), json!("h:1")] {
            assert!(redis_of("r", &bad).is_err(), "{bad}");
        }
        assert!(redis_of("r", &json!({"address": "h:1", "password_file": d.join("missing").to_string_lossy()})).is_err());
        assert!(region_ok("us-east-2") && !region_ok("") && !region_ok("-x") && !region_ok("US") && !region_ok(&"a".repeat(33)));
        let mut n = Nodes::new(None);
        let s = Settings { region: "Bad".into(), ..Settings::default() };
        assert!(n.configure(&s, b"x", None).unwrap_err().contains("region"));
        let s = Settings { drain_max_s: 10.0, ..Settings::default() };
        assert!(n.configure(&s, b"x", None).unwrap_err().contains("drain_max_s"));
        n.configure(&Settings::default(), b"x", None).unwrap();
        assert_eq!(n.region, "default");
        // no nodes port or certificate server: no codes
        assert_eq!(refusal(n.code("turn", "default", "a", true, pj::now())), NO_PORT);
    }
}
