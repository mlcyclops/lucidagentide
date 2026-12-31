// Phase C (ADR-0540), wave 3: large calls (meet_relay._Wave3LargeCalls). A LiveKit SFU carries the media of a call a
// mesh cannot hold. The media mode is chosen once per stay, at its first join: `sfu` when the relay has a media server
// and the first joiner asked for a large call (join `large: true`), or the room is a scheduled meeting of
// `sfu_threshold` or more people, or the call of a group chat or channel with that many members; else `mesh` (at most
// PEER_MAX_PER_ROOM). The join answer says `media` and, for sfu, `sfu: {url, token, expires}`: a LiveKit access token
// (JWT HS256 with the media server's API secret) for the stay's identity format (WA-1 4.3 revision 4: `"peer"`, the
// identity `<peer>`, when every certificate holder seated at the stay's first token joined with the cap
// `peer_identity`, else `"legacy"`, `<principal>|<peer>`, which 0.96.3 apps verify; fixed until the stay ends; the
// captioner service only listens) in a LiveKit room of its own per
// stay (`<room>.s<12 hex>`), valid TOKEN_TTL, publishing microphone and camera only (the presenter the relay names
// also gets the screen). A peer leaving the relay room is removed from the media server too, the stay's LiveKit room
// is deleted when the stay ends, and every SYNC_EVERY the relay removes any participant that is not a current seat
// and deletes rooms of stays it does not know, so a token never outlives the seat it was given for. Every call to the
// media server runs on its own thread (it may be slow or down, and callers hold the lock). A child module of
// meet_hub: it shares the one lock.
//
// A phone stay (PH-1, meet_phone: a personal phone call or a meeting that allows phone callers) runs here too, without
// end-to-end encryption; its own rules replace the ones below.
//
// Every sfu stay is end-to-end encrypted (contract E2EE-1); the media server and this relay are untrusted for keys. A
// seat joins one only with `e2ee: true` (409 otherwise) and never as a web guest (403). The join answer adds
// `e2ee: {required: true, stay}` (`stay`: the stay's LiveKit room, bound in what seats sign) and the rows carry each
// seat's `cert`, `epk` and `sig`. `POST /v1/e2ee` publishes a seat's ephemeral key to the room (`e2ee_epk`);
// `POST /v1/e2ee/keys` delivers a seat's own wrapped sender key, each only to its recipient (`e2ee_key`, contract
// E2EE-2: every member is the only source of its own key, there is no key leader); `POST /v1/e2ee/roster` fans a
// member's signed list of the members it verified out to the others (`e2ee_roster`). Caption lines of a large call
// must be ciphertext (409 otherwise). Nothing of it is kept or logged beyond counts.

use super::*;
use crate::meet_tls;

/// A media server token's life (renewed through /v1/sfu/token), and the relay's own RoomService token's.
const TOKEN_TTL: i64 = 600;
const ADMIN_TTL: i64 = 120;
/// How often the media server's rooms are checked against seats, and how soon after a large call starts.
const SYNC_EVERY: f64 = 60.0;
const SYNC_SOON: f64 = 10.0;
/// What any seat may publish, and what the named presenter may.
const SOURCES: [&str; 2] = ["microphone", "camera"];
const PRESENTER_SOURCES: [&str; 4] = ["MICROPHONE", "CAMERA", "SCREEN_SHARE", "SCREEN_SHARE_AUDIO"];
/// sfu_max above this is a typo, not a call.
const MAX_LIMIT: i64 = 1000;
const LOCAL_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "::1"];
const NOT_USED: &str = "this call does not use the media server";
const NO_SFU: &str = "this relay has no media server (sfu_url)";
const CALL_TIMEOUT: f64 = 5.0;
// End-to-end encryption of large calls (contract E2EE-1): the relay forwards each seat's ephemeral public key and the
// wrapped group keys as opaque base64; it never holds a key.
const E2EE_REQUIRED: &str = "this call is end-to-end encrypted and this app cannot join it";
pub(super) const E2EE_GUESTS: &str = "guests cannot join an end-to-end encrypted large call";
/// WA-1 4.3 revision 4: a seat without the cap `peer_identity` asking for media in a `"peer"` stay.
const NEEDS_NEW_APP: &str = "this call needs the newest Lucid app; update Lucid to join it";
/// An uncompressed P-384 point: 0x04 || X (48) || Y (48).
const E2EE_EPK_BYTES: usize = 97;
const E2EE_BAD_EPK: &str = "epk must be a P-384 public key (base64 of 97 bytes)";
/// Bytes of a DER ECDSA signature (P-384: at most 104).
const E2EE_SIG_MAX: usize = 256;
/// Characters of one wrapped key (base64; 80 in practice).
const E2EE_BLOB_MAX: usize = 512;
/// Recipients of one key delivery.
const E2EE_TO_MAX: usize = 200;
/// Epochs and attestation counters: JSON integers a browser holds exactly (2^53 - 1).
const E2EE_COUNT_MAX: i64 = (1 << 53) - 1;
/// The body of `/v1/e2ee/keys`: a key delivery to E2EE_TO_MAX recipients with the largest blobs fits.
pub const E2EE_BODY_MAX: usize = 192 * 1024;
/// One roster entry: {principal, peer, epk_sha256}, exactly these, with these most characters.
const E2EE_ROSTER_FIELDS: [(&str, usize); 3] = [("principal", 320), ("peer", 64), ("epk_sha256", 128)];
/// The body of `/v1/e2ee/roster`: a roster of MAX_LIMIT entries of the largest fields fits.
pub const E2EE_ROSTER_BODY_MAX: usize = 640 * 1024;
/// A caption line of a large call is the sender's ciphertext, `lme2:<epoch>:<seq>:<base64>`; anything else is refused.
const E2EE_CAPTION_PLAIN: &str = "captions in an end-to-end encrypted call must be encrypted";

/// The media server, from relay.json (checked at start): the keys and limits of every media node, and the address
/// of one node. SC-1b: `sfu_url` (when set) is this relay's region's one-node pool; a joined media node is the same
/// keys and limits with its own address, id, region and certificate (`for_node`).
pub(super) struct Cfg {
    url: String,
    host: String,
    port: u16,
    tls: bool,
    key: String,
    secret: Vec<u8>,
    threshold: usize,
    max: usize,
    /// relay.json `sfu_ca` as PEM text ("" = none), handed to apps in every grant as `ca`.
    ca: String,
    /// The government profile: only `sfu_ca` is trusted (grants say `ca_only: true`).
    ca_only: bool,
    /// The TLS client for a wss media server (built at start; None for ws://).
    tls_client: Option<Arc<rustls::ClientConfig>>,
    /// SC-1b: the joined media node this is ("" for relay.json `sfu_url`), its region, and its node certificate with
    /// its chain to the organization CA, handed to apps in grants (P3).
    node: String,
    region: String,
    node_pem: String,
}

impl Cfg {
    /// Unit tests: a media server nobody listens on (key `k`, secret `s`).
    #[cfg(test)]
    pub(super) fn test_plain() -> Cfg {
        Cfg {
            url: "ws://127.0.0.1:9".into(),
            host: "127.0.0.1".into(),
            port: 9,
            tls: false,
            key: "k".into(),
            secret: b"s".to_vec(),
            threshold: 9,
            max: 100,
            ca: String::new(),
            ca_only: false,
            tls_client: None,
            node: String::new(),
            region: "default".into(),
            node_pem: String::new(),
        }
    }

    /// PH-1: the API key LiveKit names as a webhook's `iss`, and the secret it signs webhooks with.
    pub(super) fn api_key(&self) -> &str {
        &self.key
    }

    pub(super) fn secret(&self) -> &[u8] {
        &self.secret
    }

    /// The most people in one large call (sfu_max).
    pub(super) fn max(&self) -> usize {
        self.max
    }

    #[cfg(test)]
    pub(super) fn url(&self) -> &str {
        &self.url
    }

    /// The joined media node ("" for relay.json `sfu_url`).
    #[cfg(test)]
    pub(super) fn node_id(&self) -> &str {
        &self.node
    }

    /// SC-1b: this media server's keys and limits at a joined node's address (None when the address does not read).
    fn for_node(&self, n: &nodes::Node) -> Option<Cfg> {
        let (scheme, host, port) = parse_url(&n.address)?;
        let tls = scheme == "wss";
        Some(Cfg {
            url: n.address.trim_end_matches('/').to_string(),
            host,
            port: port.unwrap_or(if tls { 443 } else { 80 }),
            tls,
            key: self.key.clone(),
            secret: self.secret.clone(),
            threshold: self.threshold,
            max: self.max,
            ca: self.ca.clone(),
            ca_only: self.ca_only,
            tls_client: self.tls_client.clone(),
            node: n.id.clone(),
            region: n.region.clone(),
            node_pem: format!("{}{}", n.cert_pem, n.chain_pem),
        })
    }
}

/// The stays' media modes and LiveKit rooms (from a stay's first join until it is empty).
#[derive(Default)]
pub(super) struct Sfu {
    cfg: Option<Arc<Cfg>>,
    /// room -> "sfu" | "mesh"
    media: HashMap<String, &'static str>,
    /// room -> the LiveKit room of its current stay (sfu stays only)
    rooms: HashMap<String, String>,
    /// room -> the identity the media server lets share a screen ("" = nobody)
    presenter: HashMap<String, String>,
    /// room -> its stay's LiveKit identity format, "peer" | "legacy" (fixed at the stay's first token)
    format: HashMap<String, &'static str>,
    /// SC-1b: room -> the media node its stay was placed on (its region's LiveKit cluster holds the stay's room)
    placed: HashMap<String, Arc<Cfg>>,
    /// SC-1b: the stays' LiveKit rooms a sync has seen on their cluster (a room seen and then gone was closed by its
    /// node, as a drained node's LiveKit does when it stops)
    seen: HashSet<String>,
    /// time of the next check against seats, and whether one runs now
    next_sync: f64,
    syncing: bool,
    /// SC-1b, MR-2: other relays may share these media servers (relay.json `media_pools` or `cluster`), so a sync
    /// deletes only the unknown rooms that carry this relay's tag; a relay alone deletes every unknown stay room.
    shared: bool,
    /// SC-1c 10.2: the health check's next time (wall seconds), whether one runs now, the failures in a row and
    /// whether the media server counts as down (three failures; one success clears it).
    health_next: f64,
    health_running: bool,
    health_fails: u32,
    health_down: bool,
}

/// SC-1c 10.2: the media server is checked this often (seconds); this many failures in a row make it `down`.
const HEALTH_EVERY: f64 = 10.0;
const HEALTH_FAILS: u32 = 3;

/// SC-1c 10.2 (its own thread): a token can be issued and the LiveKit HTTP port answers (any HTTP status).
fn healthy(cfg: &Cfg) -> bool {
    let now = pj::now() as i64;
    let claims = obj([("iss", Value::from(cfg.key.clone())), ("sub", Value::from("lucid-meet-relay")), ("nbf", Value::from(now - 10)), ("exp", Value::from(now + ADMIN_TTL))]);
    if jwt(&claims, &cfg.secret).is_empty() {
        return false;
    }
    let headers: [(&str, String); 0] = [];
    let answered = if cfg.tls {
        match &cfg.tls_client {
            Some(tls) => meet_tls::https_request(tls, &cfg.host, cfg.port, CALL_TIMEOUT, "GET", "/", &headers, None, &|_: &[u8]| Ok(())),
            None => return false,
        }
    } else {
        meet_tls::http_request(&cfg.host, cfg.port, CALL_TIMEOUT, "GET", "/", &headers, None)
    };
    answered.is_ok()
}

/// The media server's room of one stay: `<relay room>.s<12 hex>` (SFU_ROOM_RE, full match).
fn stay_room(name: &str) -> bool {
    let b = name.as_bytes();
    if b.len() < 15 {
        return false;
    }
    let (rest, tail) = b.split_at(b.len() - 14);
    !rest.contains(&b'\n') && tail.starts_with(b".s") && tail[2..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

/// The seat's LiveKit identity in its stay's format: `<peer>` (apps map peers to people from the member rows), or
/// `<principal>|<peer>` once the stay is fixed "legacy" (what 0.96.3 apps verify, WA-1 4.3 revision 4).
fn identity(peer: &Peer, legacy: bool) -> String {
    if legacy {
        format!("{}|{}", peer.who.principal, peer.peer_id)
    } else {
        peer.peer_id.clone()
    }
}

/// The seat verifies `<peer>` LiveKit identities: guest pages and web clients always, an app when its join listed
/// `peer_identity` (WA-1 4.3 revision 4).
fn peer_capable(who: &Identity, caps: Option<&[String]>) -> bool {
    who.guest || who.kind == "web" || caps.is_some_and(|c| c.iter().any(|x| x == "peer_identity"))
}

/// A compact JWT, HS256 (what LiveKit verifies with the API secret).
fn jwt(claims: &Obj, secret: &[u8]) -> String {
    let header = crate::codec::b64u(b"{\"alg\":\"HS256\",\"typ\":\"JWT\"}");
    let payload = crate::codec::b64u(pj::dumps_compact(&Value::Object(claims.clone())).as_bytes());
    let signing = format!("{header}.{payload}");
    let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, secret);
    let signature = aws_lc_rs::hmac::sign(&key, signing.as_bytes());
    format!("{signing}.{}", crate::codec::b64u(signature.as_ref()))
}

/// The media server may be slow or down, and callers hold the lock: its own thread.
pub(super) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.to_string()).spawn(f);
}

/// One LiveKit RoomService call (Twirp, JSON) with a short-lived admin token: `(status, answer)`, `(None, None)` when
/// the media server could not be reached.
fn call(cfg: &Cfg, method: &str, body: &Obj, video: Obj) -> (Option<u16>, Option<Obj>) {
    twirp(cfg, &format!("livekit.RoomService/{method}"), body, obj([("video", Value::Object(video))]))
}

/// PH-1: one LiveKit SIP service call (Twirp, JSON: `CreateSIPParticipant` and the dispatch rules) with a
/// short-lived token holding the SIP grant (admin and call) and, for a call into a room, that room's admin grant.
pub(super) fn sip_call(cfg: &Cfg, method: &str, body: &Obj, room: Option<&str>) -> (Option<u16>, Option<Obj>) {
    let mut grants = obj([("sip", Value::Object(obj([("admin", Value::Bool(true)), ("call", Value::Bool(true))])))]);
    if let Some(room) = room {
        grants.insert("video".into(), Value::Object(admin_video(room)));
    }
    twirp(cfg, &format!("livekit.SIP/{method}"), body, grants)
}

/// One Twirp call (`<package>.<Service>/<Method>`) with the relay's admin token carrying `grants`.
fn twirp(cfg: &Cfg, service: &str, body: &Obj, grants: Obj) -> (Option<u16>, Option<Obj>) {
    let now = pj::now() as i64;
    let mut claims = obj([("iss", Value::from(cfg.key.clone())), ("sub", Value::from("lucid-meet-relay")), ("nbf", Value::from(now - 10)), ("exp", Value::from(now + ADMIN_TTL))]);
    claims.extend(grants);
    let token = jwt(&claims, &cfg.secret);
    let method = service.rsplit('/').next().unwrap_or(service);
    let path = format!("/twirp/{service}");
    let headers = [("Authorization", format!("Bearer {token}")), ("Content-Type", "application/json".to_string())];
    let data = pj::dumps(&Value::Object(body.clone()));
    let sent = if cfg.tls {
        match &cfg.tls_client {
            Some(tls) => meet_tls::https_request(tls, &cfg.host, cfg.port, CALL_TIMEOUT, "POST", &path, &headers, Some(data.as_bytes()), &|_: &[u8]| Ok(())),
            None => Err(Err("SSLError".to_string())),
        }
    } else {
        meet_tls::http_request(&cfg.host, cfg.port, CALL_TIMEOUT, "POST", &path, &headers, Some(data.as_bytes()))
    };
    match sent {
        Ok(r) => {
            let answer = if r.body.is_empty() { Some(Obj::new()) } else { serde_json::from_slice::<Value>(&r.body).ok().and_then(|v| v.as_object().cloned()) };
            (Some(r.status), answer)
        }
        Err(e) => {
            log_info(&format!("sfu {method} failed={}", e.unwrap_or_else(|m| m)));
            (None, None)
        }
    }
}

/// _e2ee_b64: the bytes of `value`: standard base64 with padding (RFC 4648 section 4, no line breaks) of `least` to
/// `most` bytes; 400 `message` otherwise.
pub(super) fn e2ee_b64(value: Body, least: usize, most: usize, message: &str) -> R<Vec<u8>> {
    let Some(Value::String(text)) = value else { return bad(message) };
    if text.is_empty() || text.len() > 4 * most.div_ceil(3) {
        return bad(message);
    }
    match pj::b64_strict(text) {
        Some(raw) if (least..=most).contains(&raw.len()) => Ok(raw),
        _ => bad(message),
    }
}

/// _e2ee_count: an epoch or attestation counter: a JSON whole number from 0 to E2EE_COUNT_MAX.
fn e2ee_count(value: Body, what: &str) -> R<i64> {
    match pj::as_int(value) {
        Some(n) if (0..=E2EE_COUNT_MAX).contains(&n) => Ok(n),
        _ => bad(format!("{what} must be a whole number from 0 to {E2EE_COUNT_MAX}")),
    }
}

/// E2EE_CAPTION_RE (full match): `lme[23]:[0-9]+:[0-9]+:[A-Za-z0-9+/=]+` (lme3: a captioner's line for another seat,
/// WA-1 5.2).
fn sealed_caption(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("lme2:").or_else(|| text.strip_prefix("lme3:")) else { return false };
    let mut parts = rest.splitn(3, ':');
    let (Some(epoch), Some(seq), Some(data)) = (parts.next(), parts.next(), parts.next()) else { return false };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    digits(epoch) && digits(seq) && !data.is_empty() && data.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
}

/// A LiveKit room's `creation_time` in seconds (protojson writes an int64 as a string), 0 when it does not say.
fn created_at(room: &Obj) -> f64 {
    match room.get("creation_time").or_else(|| room.get("creationTime")) {
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        v => pj::as_num(v).unwrap_or(0.0),
    }
}

fn status_text(status: Option<u16>) -> String {
    status.map(|s| s.to_string()).unwrap_or_else(|| "failed".into())
}

fn admin_video(lk_room: &str) -> Obj {
    obj([("room", Value::from(lk_room)), ("roomAdmin", Value::Bool(true))])
}

pub(super) fn remove_now(cfg: &Cfg, lk_room: &str, who: &str, why: &str) {
    let (status, _) = call(cfg, "RemoveParticipant", &obj([("room", Value::from(lk_room)), ("identity", Value::from(who))]), admin_video(lk_room));
    // 404: the participant had already gone (or never connected): nothing to remove
    log_info(&format!("sfu remove room={lk_room} identity={who} why={why} status={}", status_text(status)));
}

fn delete_room(cfg: &Cfg, lk_room: &str, why: &str) {
    let (status, _) = call(cfg, "DeleteRoom", &obj([("room", Value::from(lk_room))]), obj([("room", Value::from(lk_room)), ("roomCreate", Value::Bool(true))]));
    log_info(&format!("sfu delete room={lk_room} why={why} status={}", status_text(status)));
}

/// UpdateParticipant: the screen added (presenter) or taken away (best effort).
fn permission(cfg: &Cfg, lk_room: &str, who: &str, screen: bool) {
    let sources = if screen { &PRESENTER_SOURCES[..] } else { &PRESENTER_SOURCES[..2] };
    let body = obj([
        ("room", Value::from(lk_room)),
        ("identity", Value::from(who)),
        ("permission", Value::Object(obj([("canSubscribe", Value::Bool(true)), ("canPublish", Value::Bool(true)), ("canPublishData", Value::Bool(false)), ("canPublishSources", Value::from(sources.to_vec()))]))),
    ]);
    let (status, _) = call(cfg, "UpdateParticipant", &body, admin_video(lk_room));
    let status = status.map(|s| s.to_string()).unwrap_or_else(|| "None".into());
    log_info(&format!("sfu permission room={lk_room} identity={who} screen={} status={status}", if screen { "on" } else { "off" }));
}

/// The parts of `ws[s]://host[:port][/]`: (scheme, host, port), None when it is anything else.
pub(super) fn parse_url(url: &str) -> Option<(String, String, Option<u16>)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (netloc, tail) = rest.split_at(end);
    if !(tail.is_empty() || tail == "/") || netloc.contains('@') {
        return None;
    }
    let (host, port) = if let Some(v6) = netloc.strip_prefix('[') {
        let (h, after) = v6.split_once(']')?;
        (h.to_string(), after.strip_prefix(':'))
    } else {
        match netloc.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (netloc.to_string(), None),
        }
    };
    let port = match port {
        None | Some("") => None,
        Some(p) => Some(p.parse::<u16>().ok()?),
    };
    (!host.is_empty()).then(|| (scheme.to_lowercase(), host.to_lowercase(), port))
}

impl State {
    /// _sfu_configure: the `sfu_*` settings, read and checked once at start.
    pub(super) fn sfu_configure(&mut self, s: &m::Settings) -> Result<(), String> {
        let url = s.sfu_url.trim();
        // SC-1b: media pools need the same keys and limits without a single `sfu_url`
        if url.is_empty() && s.media_pools.is_empty() {
            self.sfu.cfg = None;
            return Ok(());
        }
        // host and port only: Hubs refuse an address with a user, path, query or fragment
        let (scheme, host, port) = if url.is_empty() {
            (String::new(), String::new(), None)
        } else {
            let Some(parts) = parse_url(url).filter(|(scheme, ..)| scheme == "wss" || scheme == "ws") else {
                return Err("relay settings: sfu_url must be the media server's wss:// address".into());
            };
            parts
        };
        if scheme == "ws" && !LOCAL_HOSTS.contains(&host.as_str()) {
            return Err("relay settings: sfu_url must use wss:// (ws:// only for a media server on this machine)".into());
        }
        let key = s.sfu_api_key.trim();
        if key.is_empty() || !pj::printable(key) || key.contains(' ') {
            return Err("relay settings: sfu_api_key must name the media server's API key".into());
        }
        let secret = std::fs::read_to_string(&s.sfu_secret_file).map_err(|_| "relay settings: sfu_secret_file must be a readable file holding the media server's API secret".to_string())?;
        let secret = secret.trim();
        if secret.is_empty() {
            return Err("relay settings: sfu_secret_file is empty".into());
        }
        let most = pj::as_int(Some(&s.sfu_max)).filter(|n| (2..=MAX_LIMIT).contains(n)).ok_or_else(|| format!("relay settings: sfu_max must be a whole number from 2 to {MAX_LIMIT}"))?;
        let threshold = pj::as_int(Some(&s.sfu_threshold)).filter(|n| (2..=most).contains(n)).ok_or_else(|| "relay settings: sfu_threshold must be a whole number from 2 to sfu_max".to_string())?;
        let tls = scheme == "wss";
        // relay.json `sfu_ca`: extra roots besides the public ones, the only ones in the government profile (a
        // government relay without it never gets here: `meet_tls::sfu_ca_start` refused the start)
        let (ca, extra) = if s.sfu_ca.trim().is_empty() { (String::new(), Vec::new()) } else { meet_tls::sfu_ca_read(s.sfu_ca.trim())? };
        let ca_only = s.government;
        // SC-1b: joined media nodes are wss:// too, so the TLS client is built whenever the pools are on
        let tls_client = if tls || !s.media_pools.is_empty() { Some(meet_tls::sfu_client_config(&extra, ca_only)?) } else { None };
        let region = if s.region.trim().is_empty() { "default".to_string() } else { s.region.trim().to_string() };
        let cfg = Cfg {
            url: url.trim_end_matches('/').to_string(),
            host,
            port: port.unwrap_or(if tls { 443 } else { 80 }),
            tls,
            key: key.to_string(),
            secret: secret.as_bytes().to_vec(),
            threshold: threshold as usize,
            max: most as usize,
            ca,
            ca_only,
            tls_client,
            node: String::new(),
            region,
            node_pem: String::new(),
        };
        log_info(&format!("sfu configured url={} threshold={threshold} max={most} sfu_ca={} ca_only={ca_only} pools={}", cfg.url, extra.len(), s.media_pools.len()));
        self.sfu.cfg = Some(Arc::new(cfg));
        self.sfu.shared = !s.media_pools.is_empty() || s.cluster.is_some();
        Ok(())
    }

    /// SC-1b: relay.json `sfu_url`, this relay's region's one-node pool (None without one).
    fn sfu_static(&self, region: &str) -> Option<Arc<Cfg>> {
        self.sfu.cfg.clone().filter(|c| !c.url.is_empty() && c.region == region)
    }

    /// SC-1b (2.1, P25): the media node of `region` a new stay is handed: its least loaded usable joined node (P3), else
    /// relay.json `sfu_url` when it is in that region. LiveKit's own node selector then places the stay's room inside
    /// that region's cluster.
    pub(super) fn sfu_target(&self, region: &str) -> Option<Arc<Cfg>> {
        let base = self.sfu.cfg.as_ref()?;
        let now = pj::now();
        if let Some(n) = self.nodes.media(region, now, &self.denied).first() {
            if let Some(c) = base.for_node(n) {
                return Some(Arc::new(c));
            }
        }
        self.sfu_static(region)
    }

    /// SC-1b: where a new large call goes: this relay's region first (routing proposal 4.4), then the other regions
    /// with a usable media node.
    fn sfu_pick(&self) -> Option<Arc<Cfg>> {
        let own = self.nodes.region.clone();
        if let Some(c) = self.sfu_target(&own) {
            return Some(c);
        }
        let now = pj::now();
        self.nodes.media_regions(now, &self.denied).into_iter().filter(|r| *r != own).find_map(|r| self.sfu_target(&r))
    }

    /// The media node of a stay's later calls: the node it was placed on while that node is usable, else another of
    /// its region's cluster (any node of a LiveKit cluster answers for every room of it), else the one it was placed
    /// on.
    fn sfu_of(&self, room: &str) -> Option<Arc<Cfg>> {
        let placed = self.sfu.placed.get(room)?;
        if placed.node.is_empty() {
            return Some(placed.clone());
        }
        let now = pj::now();
        if self.nodes.media(&placed.region, now, &self.denied).iter().any(|n| n.id == placed.node) {
            return Some(placed.clone());
        }
        self.sfu_target(&placed.region).or_else(|| Some(placed.clone()))
    }

    /// SC-1b: the media sync runs at the next tick (a draining node's LiveKit stopped).
    pub(super) fn sfu_sync_soon(&mut self, now: f64) {
        self.sfu.next_sync = self.sfu.next_sync.min(now);
    }

    #[cfg(test)]
    pub(super) fn sfu_hold_sync(&mut self, until: f64) {
        self.sfu.next_sync = until;
    }

    #[cfg(test)]
    pub(super) fn sfu_sync_due(&self, now: f64) -> bool {
        now >= self.sfu.next_sync
    }

    /// The media server's keys (relay.json `sfu_api_key` and `sfu_secret_file`) and limits, without an address.
    pub(super) fn sfu_base(&self) -> Option<Arc<Cfg>> {
        self.sfu.cfg.clone()
    }

    /// _sfu_why: why the stay starting now uses the media server ("" = it does not).
    fn sfu_why(&self, room: &str, large: bool) -> &'static str {
        let Some(cfg) = &self.sfu.cfg else { return "" };
        // SC-1b: no usable media node anywhere is no media server for this stay (a mesh, as without one)
        if self.sfu_pick().is_none() {
            return "";
        }
        // PH-1 section 7: a phone stay (a personal call, a meeting that allows phone callers) always runs here
        if self.phone_kind(room).is_some() {
            return "phone";
        }
        if large {
            return "large";
        }
        let need = cfg.threshold;
        if let Some(meeting) = as_obj(self.meetings.get(room)).filter(|m| !pj::truthy(m.get("canceled"))) {
            let mut people: HashSet<String> = HashSet::new();
            people.insert(as_obj(meeting.get("organizer")).map(|o| pj::text_of(o, "principal")).unwrap_or_default());
            for a in meeting.get("attendees").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
                if pj::text_of(a, "response") != "decline" {
                    people.insert(pj::py_str(a.get("principal").unwrap_or(&Value::Null)));
                }
            }
            if people.len() >= need {
                return "meeting";
            }
        }
        if room.starts_with("cv-") {
            for (cid, ch) in self.channels.iter() {
                let Some(ch) = ch.as_object() else { continue };
                if pj::truthy(ch.get("archived")) {
                    continue;
                }
                let rest = cid.strip_prefix("c-").unwrap_or(cid);
                let call: String = format!("cv-{rest}").chars().take(40).collect();
                if call == room && channels::members_of(Some(ch)).len() >= need {
                    return "conversation";
                }
            }
        }
        ""
    }

    /// _sfu_may_join (before anything changes): a large call is end-to-end encrypted, so a seat joins one only with
    /// `e2ee: true` (409 otherwise) and never as a web guest (403). The stay's mode decides, or the one this join
    /// would start (a seat taken over keeps the stay).
    pub(super) fn sfu_may_join(&self, room: &str, who: &Identity, ext: &Obj) -> R<()> {
        let large = m::flag(ext.get("large"), "large")?;
        let e2ee = m::flag(ext.get("e2ee"), "e2ee")?;
        // PH-1 section 7: a phone stay is not end-to-end encrypted; its own rules decide (the `phone` cap, the owner)
        if let Some(decided) = self.phone_may_join(room, who, ext) {
            return decided;
        }
        let sfu = if self.stays.contains_key(room) { self.sfu.media.get(room) == Some(&"sfu") } else { !self.sfu_why(room, large).is_empty() };
        if sfu && who.guest {
            // WA-1 4.3: a guest with its key, an admission and rules allowing large calls
            let ok = self.guests.rec.get(&guests::guest_id(&who.principal)).is_some_and(|r| !r.key.is_empty() && !r.admission.is_null() && r.rules.as_ref().and_then(|x| x.get("large_calls")).and_then(Value::as_str) != Some("refuse"));
            // WA-1 4.3 revision 4: no guest in a stay whose identities 0.96.3 apps verify
            if !ok || self.sfu.format.get(room).copied().unwrap_or_else(|| self.sfu_decide(room)) == "legacy" {
                return forbidden(E2EE_GUESTS);
            }
        }
        if sfu && !e2ee {
            return Err(E::Conflict(E2EE_REQUIRED.into()));
        }
        // WA-1 4.3 revision 4: a seat without `peer_identity` cannot verify the media of a "peer" stay
        if sfu && self.sfu.format.get(room) == Some(&"peer") && !peer_capable(who, wa::caps(ext)?.0.as_deref()) {
            return Err(E::Conflict(NEEDS_NEW_APP.into()));
        }
        Ok(())
    }

    /// The format a stay's first SFU token fixes: "peer" when every certificate holder seated in it now has the cap
    /// `peer_identity`, else "legacy".
    fn sfu_decide(&self, room: &str) -> &'static str {
        if self.peers.values().filter(|p| p.room == room).all(|p| peer_capable(&p.who, p.caps.as_deref())) {
            "peer"
        } else {
            "legacy"
        }
    }

    /// The stay's identity format is fixed "legacy" (guests refused, WA-1 4.3 revision 4).
    pub(super) fn sfu_legacy(&self, room: &str) -> bool {
        self.sfu.format.get(room) == Some(&"legacy")
    }

    /// _sfu_grant with the stay's identity format: the stay's first grant fixes it; 403 for a guest in a "legacy"
    /// stay, 409 for a seat without `peer_identity` in a "peer" one; the answer says `identity`.
    fn sfu_media_grant(&mut self, peer_id: &str) -> R<Obj> {
        let room = self.peers[peer_id].room.clone();
        let format = match self.sfu.format.get(&room) {
            Some(f) => *f,
            None => {
                let f = self.sfu_decide(&room);
                self.sfu.format.insert(room.clone(), f);
                log_info(&format!("sfu room={room} identity={f}"));
                f
            }
        };
        let peer = &self.peers[peer_id];
        // PH-1 revision 3 (section 11.4): a phone stay is not end-to-end encrypted; its joins checked the `phone` cap
        let phone = self.phone_stay(&room);
        if format == "legacy" && peer.who.guest && !phone {
            return forbidden(E2EE_GUESTS);
        }
        if format == "peer" && !phone && !peer_capable(&peer.who, peer.caps.as_deref()) {
            return Err(E::Conflict(NEEDS_NEW_APP.into()));
        }
        let mut grant = self.sfu_grant(peer_id);
        grant.insert("identity".into(), Value::from(format));
        Ok(grant)
    }

    /// _sfu_stay_created: the media mode of the stay this join starts.
    pub(super) fn sfu_stay_created(&mut self, room: &str, who: &Identity, ext: &Obj) {
        // PH-1: a personal phone call (sfu_why: "phone") runs on the media server; revision 3: a meeting with a PIN
        // starts like any stay and is armed for dial-in below
        let why = self.sfu_why(room, ext.get("large") == Some(&Value::Bool(true)));
        let media = if why.is_empty() { "mesh" } else { "sfu" };
        self.sfu.media.insert(room.to_string(), media);
        if media == "sfu" {
            // PH-1: a personal phone call's stay is the LiveKit room its caller is already in
            // SC-1b: the 12 hex start with this relay's tag (its rooms on a region cluster shared under MR-2)
            let lk_room = self.phone_lk_room(room).unwrap_or_else(|| format!("{room}.s{}{}", self.nodes.tag, pj::token_hex(3)));
            self.sfu.rooms.insert(room.to_string(), lk_room.clone());
            self.sfu.presenter.insert(room.to_string(), String::new());
            // SC-1b: the region's media node this stay is handed (sfu_why found one)
            let placed = self.sfu_pick().or_else(|| self.sfu.cfg.clone());
            let (node, region) = placed.as_ref().map(|c| (c.node.clone(), c.region.clone())).unwrap_or_default();
            if let Some(c) = placed {
                self.sfu.placed.insert(room.to_string(), c);
            }
            // check the media server soon after a large call starts (leftovers of a restart)
            self.sfu.next_sync = self.sfu.next_sync.min(pj::now() + SYNC_SOON);
            log_info(&format!("sfu room={room} principal={} media=sfu why={why} sfu_room={lk_room} region={region} node={}", who.principal, if node.is_empty() { "sfu_url" } else { &node }));
        }
        // PH-1 revision 3 (section 11.2): every new stay of a meeting with a PIN, mesh or media server, is armed
        self.phone_stay_created(room);
    }

    /// PH-1 revision 3 (section 11.3): a phone caller switched the stay: it runs on the media server in the dial-in
    /// room, with no presenter and no identity format (a phone stay needs none); the sync soon deletes the old
    /// end-to-end encrypted room nobody uses any more.
    pub(super) fn sfu_phone_switch(&mut self, room: &str, lk_room: &str) {
        self.sfu.media.insert(room.to_string(), "sfu");
        self.sfu.rooms.insert(room.to_string(), lk_room.to_string());
        self.sfu.presenter.insert(room.to_string(), String::new());
        self.sfu.format.remove(room);
        // the dial-in room is in this relay's region's cluster (the phone service's)
        if let Some(c) = self.sfu_target(&self.nodes.region.clone()) {
            self.sfu.placed.insert(room.to_string(), c);
        }
        self.sfu.next_sync = self.sfu.next_sync.min(pj::now() + SYNC_SOON);
    }

    /// The LiveKit room of a large call's stay (its E2EE `stay`), None for a mesh call.
    pub(super) fn sfu_stay(&self, room: &str) -> Option<String> {
        self.sfu.rooms.get(room).cloned()
    }

    /// _sfu_cap: a large call holds sfu_max people, a mesh PEER_MAX_PER_ROOM.
    pub(super) fn sfu_cap(&self, room: &str) -> usize {
        match &self.sfu.cfg {
            Some(cfg) if self.sfu.media.get(room) == Some(&"sfu") => cfg.max,
            _ => PEER_MAX_PER_ROOM,
        }
    }

    /// _sfu_join_extra: `media` (absent without a media server: the wave-2 answer) and, for sfu, the seat's token (a
    /// joiner waiting for recording consent gets it once admitted, through /v1/sfu/token).
    pub(super) fn sfu_join_extra(&mut self, room: &str, peer_id: &str) -> Obj {
        if self.sfu.cfg.is_none() {
            return Obj::new();
        }
        if self.sfu.media.get(room) != Some(&"sfu") {
            return obj([("media", Value::from("mesh"))]);
        }
        let pending = self.peers.get(peer_id).map(|p| p.admission_pending).unwrap_or(true);
        let grant = if pending { Value::Null } else { self.sfu_media_grant(peer_id).map(Value::Object).unwrap_or(Value::Null) };
        // PH-1 section 7: a phone stay says so, never end-to-end encrypted
        if let Some(phone) = self.phone_join_extra(room) {
            return obj([("media", Value::from("sfu")), ("sfu", grant), ("e2ee", Value::Object(obj([("required", Value::Bool(false))]))), ("phone", Value::Object(phone))]);
        }
        let stay = self.sfu.rooms.get(room).cloned().unwrap_or_default();
        // `stay`: the stay's LiveKit room, bound in what seats sign
        let mut e2ee = obj([("required", Value::Bool(true)), ("stay", Value::from(stay))]);
        // the stay's identity format once its first token fixed it (a seat waiting for consent reads it from its
        // /v1/sfu/token answer)
        if let Some(format) = self.sfu.format.get(room) {
            e2ee.insert("identity".into(), Value::from(*format));
        }
        obj([("media", Value::from("sfu")), ("sfu", grant), ("e2ee", Value::Object(e2ee))])
    }

    /// _sfu_member: a large call's member row (State::member): the seat's published ephemeral key and signature, null
    /// until it publishes.
    pub(super) fn sfu_member(&self, peer: &Peer, row: &mut Obj) {
        if self.sfu.media.get(&peer.room) == Some(&"sfu") {
            let or_null = |v: &str| if v.is_empty() { Value::Null } else { Value::from(v) };
            row.insert("epk".into(), or_null(&peer.epk));
            row.insert("sig".into(), or_null(&peer.epk_sig));
        }
    }

    /// _sfu_left: the seat's media server participant goes too.
    pub(super) fn sfu_left(&mut self, peer: &Peer, why: &str) {
        let (Some(cfg), Some(lk_room)) = (self.sfu_of(&peer.room), self.sfu.rooms.get(&peer.room).cloned()) else { return };
        let (who, why) = (identity(peer, self.sfu_legacy(&peer.room)), why.to_string());
        spawn("sfu-remove", move || remove_now(&cfg, &lk_room, &who, &why));
    }

    /// _sfu_room_empty: the stay is over: anyone still connected to its LiveKit room goes with it.
    pub(super) fn sfu_room_empty(&mut self, room: &str) {
        let cfg = self.sfu_of(room);
        self.sfu.media.remove(room);
        self.sfu.presenter.remove(room);
        self.sfu.format.remove(room);
        self.sfu.placed.remove(room);
        let lk_room = self.sfu.rooms.remove(room);
        if let Some(lk) = &lk_room {
            self.sfu.seen.remove(lk);
        }
        if let (Some(cfg), Some(lk_room)) = (cfg, lk_room) {
            spawn("sfu-delete", move || delete_room(&cfg, &lk_room, "empty"));
        }
    }

    /// _sfu_prune: a room whose stay ended some other way forgets its mode.
    pub(super) fn sfu_prune(&mut self) {
        let gone: Vec<String> = self.sfu.media.keys().filter(|r| !self.stays.contains_key(*r)).cloned().collect();
        for room in gone {
            self.sfu.media.remove(&room);
            if let Some(lk) = self.sfu.rooms.remove(&room) {
                self.sfu.seen.remove(&lk);
            }
            self.sfu.presenter.remove(&room);
            self.sfu.format.remove(&room);
            self.sfu.placed.remove(&room);
        }
    }

    /// _sfu_stage_view: runs for every stage view; acts only when the presenter changed (the media server then lets
    /// only that identity share a screen).
    pub(super) fn sfu_stage_view(&mut self, room: &str, view: &Obj) {
        let (Some(cfg), Some(lk_room)) = (self.sfu_of(room), self.sfu.rooms.get(room).cloned()) else { return };
        // PH-1 section 7: nobody shares a screen in a personal phone call
        if self.phone_personal(room) {
            return;
        }
        let peer = view.get("presenter").and_then(|p| p.get("peer")).map(pj::py_str).unwrap_or_default();
        let now_id = self.peers.get(&peer).filter(|p| p.room == room).map(|p| identity(p, self.sfu_legacy(room))).unwrap_or_default();
        let before = self.sfu.presenter.get(room).cloned().unwrap_or_default();
        if now_id == before {
            return;
        }
        self.sfu.presenter.insert(room.to_string(), now_id.clone());
        spawn("sfu-stage", move || {
            if !before.is_empty() {
                permission(&cfg, &lk_room, &before, false);
            }
            if !now_id.is_empty() {
                permission(&cfg, &lk_room, &now_id, true);
            }
        });
    }

    /// _sfu_tick: a check against seats is due (at most every SYNC_EVERY): one media node of each region's cluster in
    /// use (this relay's region and every region a stay was placed in), whether that region moves the calls whose room
    /// its cluster closed (SC-1b: a region with a drained node), and it is now running.
    pub(super) fn sfu_tick(&mut self, now: f64) -> Option<Vec<(Arc<Cfg>, bool)>> {
        self.sfu.cfg.as_ref()?;
        if self.sfu.syncing || now < self.sfu.next_sync {
            return None;
        }
        let mut regions: Vec<String> = vec![self.nodes.region.clone()];
        for c in self.sfu.placed.values() {
            if !regions.contains(&c.region) {
                regions.push(c.region.clone());
            }
        }
        let plan: Vec<(Arc<Cfg>, bool)> = regions
            .iter()
            .filter_map(|r| {
                let cfg = self.sfu_target(r).or_else(|| self.sfu.placed.values().find(|c| c.region == *r).cloned())?;
                Some((cfg, self.nodes.moving(r, now)))
            })
            .collect();
        if plan.is_empty() {
            return None;
        }
        self.sfu.next_sync = now + SYNC_EVERY;
        self.sfu.syncing = true;
        Some(plan)
    }

    /// SC-1c 10.2: a health check is due (every HEALTH_EVERY, one at a time): the media server to check. Only a
    /// relay.json `sfu_url` is probed: SC-1b media nodes are kept by their agents' reports (HEALTH_STALE), and a relay
    /// with pools and no `sfu_url` has no address to probe (checking one would mark every pool `down`).
    pub(super) fn sfu_health_due(&mut self, now: f64) -> Option<Arc<Cfg>> {
        let cfg = self.sfu.cfg.clone().filter(|c| !c.url.is_empty())?;
        if self.sfu.health_running || now < self.sfu.health_next {
            return None;
        }
        self.sfu.health_next = now + HEALTH_EVERY;
        self.sfu.health_running = true;
        Some(cfg)
    }

    /// One check's result; true when it just made the media server `down`.
    pub(super) fn sfu_health_note(&mut self, ok: bool) -> bool {
        self.sfu.health_running = false;
        if ok {
            if self.sfu.health_down {
                log_info("sfu health=ok");
            }
            self.sfu.health_fails = 0;
            self.sfu.health_down = false;
            return false;
        }
        self.sfu.health_fails += 1;
        if !self.sfu.health_down && self.sfu.health_fails >= HEALTH_FAILS {
            self.sfu.health_down = true;
            log_warn(&format!("sfu health=down fails={}", self.sfu.health_fails));
            return true;
        }
        false
    }

    /// SC-1c 10.2: `ok`, `down` or `none` (no media server).
    pub(super) fn sfu_health(&self) -> &'static str {
        match (&self.sfu.cfg, self.sfu.health_down) {
            (None, _) => "none",
            (Some(_), true) => "down",
            (Some(_), false) => "ok",
        }
    }

    /// The join would sit in a large call: the stay's mode, or the mode it would start.
    pub(super) fn sfu_large_join(&self, room: &str, ext: &Obj) -> bool {
        if self.stays.contains_key(room) {
            self.sfu.media.get(room) == Some(&"sfu")
        } else {
            !self.sfu_why(room, ext.get("large") == Some(&Value::Bool(true))).is_empty()
        }
    }

    /// The rooms whose stay runs on the media server.
    pub(super) fn sfu_large_rooms(&self) -> Vec<String> {
        self.sfu.media.iter().filter(|(_, m)| **m == "sfu").map(|(r, _)| r.clone()).collect()
    }

    #[cfg(test)]
    pub(super) fn sfu_test_down(&mut self) {
        self.sfu.health_down = true;
    }

    fn sfu_seats(&self, room: &str) -> HashSet<String> {
        self.peers.values().filter(|p| p.room == room && !p.admission_pending).map(|p| identity(p, self.sfu_legacy(room))).collect()
    }

    // ── end-to-end encryption: keys pass through, opaque, never kept ──

    /// _sfu_encrypted: `room`'s current stay is a large call (end-to-end encrypted, no guests).
    pub(super) fn sfu_encrypted(&self, room: &str) -> bool {
        // PH-1: a phone stay runs on the media server without end-to-end encryption
        self.stays.contains_key(room) && self.sfu.media.get(room) == Some(&"sfu") && !self.phone_stay(room)
    }

    /// PH-1: the media server's settings (the phone slice calls LiveKit and checks its webhooks with them): relay.json
    /// `sfu_url`, else (SC-1b) a usable media node of this relay's region (its cluster holds the dial-in rooms).
    pub(super) fn sfu_cfg(&self) -> Option<Arc<Cfg>> {
        let base = self.sfu.cfg.as_ref()?;
        if !base.url.is_empty() {
            return Some(base.clone());
        }
        self.sfu_target(&self.nodes.region)
    }

    /// Unit tests of other slices: a media server nobody listens on (key `k`, secret `s`).
    #[cfg(test)]
    pub(super) fn sfu_test_server(&mut self) {
        self.sfu.cfg = Some(Arc::new(Cfg::test_plain()));
    }

    /// Unit tests of other slices: the media server is a fake on 127.0.0.1:`port` (key `k`, secret `s`).
    #[cfg(test)]
    pub(super) fn sfu_test_server_at(&mut self, port: u16) {
        self.sfu.cfg = Some(Arc::new(Cfg { url: format!("ws://127.0.0.1:{port}"), port, ..Cfg::test_plain() }));
    }

    /// _sfu_caption_check: in a large call every caption line is the sender's ciphertext (contract E2EE-2 section 5):
    /// a line that is not refuses the whole request (409), so a client that would leak its transcript in plain text is
    /// stopped before anything is kept. Each text is matched trimmed; `texts` is read only in a large call.
    pub(super) fn sfu_caption_check<S: AsRef<str>>(&self, peer_id: &str, mut texts: impl Iterator<Item = S>) -> R<()> {
        if self.sfu_encrypted(&self.peers[peer_id].room) && !texts.all(|t| sealed_caption(t.as_ref().trim())) {
            return Err(E::Conflict(E2EE_CAPTION_PLAIN.into()));
        }
        Ok(())
    }

    /// _sfu_e2ee_seat: the caller's own seat in a large call, ready for keys.
    fn sfu_e2ee_seat(&self, peer_id: &str, who: &Identity) -> R<()> {
        self.owned(peer_id, who)?;
        if self.sfu.cfg.is_none() {
            return Err(E::Unavailable(NO_SFU.into()));
        }
        let peer = &self.peers[peer_id];
        if !self.sfu_encrypted(&peer.room) {
            return Err(E::Conflict(NOT_USED.into()));
        }
        if !peer.e2ee {
            return Err(E::Conflict(E2EE_REQUIRED.into()));
        }
        if peer.admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        Ok(())
    }

    /// _sfu_grant: `{url, token, expires}` for this seat.
    fn sfu_grant(&self, peer_id: &str) -> Obj {
        let peer = &self.peers[peer_id];
        // SC-1b: the stay's media node (contract SC-1 8: `sfu.url` names it)
        let cfg = &self.sfu_of(&peer.room).or_else(|| self.sfu.cfg.clone()).expect("a media server");
        let now = pj::now() as i64;
        let expires = now + TOKEN_TTL;
        let who = identity(peer, self.sfu_legacy(&peer.room));
        // the named presenter keeps the screen across a reconnect with a fresh token
        let mut sources: Vec<Value> = SOURCES.iter().map(|s| Value::from(*s)).collect();
        // PH-1 section 7: a personal phone call carries the microphone only, never a screen
        let personal = self.phone_personal(&peer.room);
        if personal {
            sources.truncate(1);
        } else if self.sfu.presenter.get(&peer.room) == Some(&who) {
            sources.extend(["screen_share", "screen_share_audio"].map(Value::from));
        }
        let publish = peer.who.kind != "captioner"; // WA-1 5.3: the captioner only listens
        // PH-1 section 8: the keypad's tones (RFC 4733 through LiveKit publishDtmf) travel as data packets
        let data = self.phone_stay(&peer.room);
        let video = obj([
            ("room", Value::from(self.sfu.rooms.get(&peer.room).cloned().unwrap_or_default())),
            ("roomJoin", Value::Bool(true)),
            ("canPublish", Value::Bool(publish)),
            ("canSubscribe", Value::Bool(true)),
            ("canPublishData", Value::Bool(data)),
            ("canPublishSources", Value::Array(if publish { sources } else { Vec::new() })),
        ]);
        let claims = obj([
            ("iss", Value::from(cfg.key.clone())),
            ("sub", Value::from(who)),
            ("name", Value::from(peer.who.name.clone())),
            ("nbf", Value::from(now - 10)),
            ("exp", Value::from(expires)),
            ("jti", Value::from(pj::token_hex(8))),
            ("video", Value::Object(video)),
        ]);
        let mut grant = obj([("url", Value::from(cfg.url.clone())), ("token", Value::from(jwt(&claims, &cfg.secret))), ("expires", Value::from(expires))]);
        // relay.json `sfu_ca`: the roots the apps add for the media server (only them in the government profile)
        if !cfg.ca.is_empty() {
            grant.insert("ca".into(), Value::from(cfg.ca.clone()));
            if cfg.ca_only {
                grant.insert("ca_only".into(), Value::Bool(true));
            }
        }
        // SC-1 P3: a joined media node's certificate and its chain to the organization CA (role media, its region),
        // which apps check before they connect; relay.json `sfu_url` has none
        if !cfg.node.is_empty() {
            grant.insert("node".into(), Value::Object(obj([("id", Value::from(cfg.node.clone())), ("region", Value::from(cfg.region.clone())), ("cert", Value::from(cfg.node_pem.clone()))])));
        }
        grant
    }
}

impl Hub {
    /// SC-1c 10.2 (its own thread, never under the lock): one health check; a media server that just went down moves
    /// the members of its large calls to the fallback (`call_move`).
    pub(super) fn sfu_health_run(&self, cfg: Arc<Cfg>) {
        let ok = healthy(&cfg);
        let down_now = self.st.lock().sfu_health_note(ok);
        if down_now {
            self.onc_sfu_down();
        }
    }

    /// _sfu_sync (its own thread): delete LiveKit rooms of stays this relay does not know (it restarted, or a delete was
    /// missed) and remove participants that are not a current seat of their stay.
    pub(super) fn sfu_sync(&self, plan: Vec<(Arc<Cfg>, bool)>) {
        let (mut removed, mut deleted, mut moved) = (0, 0, 0);
        for (cfg, moving) in &plan {
            let (r, d, m) = self.sfu_sync_cluster(cfg, *moving);
            (removed, deleted, moved) = (removed + r, deleted + d, moved + m);
        }
        let active = self.st.lock().sfu.rooms.len();
        log_info(&format!("sfu sync rooms={active} removed={removed} deleted={deleted} moved={moved} clusters={}", plan.len()));
        self.st.lock().sfu.syncing = false;
    }

    /// SC-1b 2.2 drain: a call whose LiveKit room its cluster closed (a drained node's LiveKit stopped) is moved: every
    /// seat is dropped, and the apps rejoin the room as MR-1 3.1 has them, which starts a new stay on a serving node.
    fn sfu_move(&self, room: &str, lk_room: &str) -> bool {
        let mut st = self.st.lock();
        if st.sfu.rooms.get(room).map(String::as_str) != Some(lk_room) {
            return false;
        }
        let seats: Vec<String> = st.peers.iter().filter(|(_, p)| p.room == room).map(|(id, _)| id.clone()).collect();
        for id in &seats {
            st.drop_peer(id, "media_moved", true, true, "");
        }
        // a stay with no seat left (all waiting in the lobby, say) forgets its media room too
        if st.sfu.rooms.get(room).map(String::as_str) == Some(lk_room) {
            st.sfu.seen.remove(lk_room);
        }
        drop(st);
        self.wake();
        log_info(&format!("sfu moved room={room} sfu_room={lk_room} seats={} why=media_node_drained", seats.len()));
        true
    }

    /// One region's cluster: (participants removed, rooms deleted, calls moved).
    fn sfu_sync_cluster(&self, cfg: &Arc<Cfg>, moving: bool) -> (usize, usize, usize) {
        let (mut removed, mut deleted, mut moved) = (0, 0, 0);
        let (status, answer) = call(cfg, "ListRooms", &Obj::new(), obj([("roomList", Value::Bool(true))]));
        let names: Vec<(String, f64)> = answer.as_ref().and_then(|a| a.get("rooms")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).map(|r| (pj::s(r, "name"), created_at(r))).collect();
        // the stays of this cluster: those placed in its region
        let active: Vec<(String, String)> = {
            let st = self.st.lock();
            st.sfu.rooms.iter().filter(|(k, _)| st.sfu.placed.get(*k).is_some_and(|c| c.region == cfg.region)).map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        if status == Some(200) {
            let listed: HashSet<&str> = names.iter().map(|(n, _)| n.as_str()).collect();
            let mut gone: Vec<(String, String)> = Vec::new();
            {
                let mut st = self.st.lock();
                for (room, lk) in &active {
                    if listed.contains(lk.as_str()) {
                        st.sfu.seen.insert(lk.clone());
                    } else if moving && st.sfu.seen.contains(lk) {
                        gone.push((room.clone(), lk.clone()));
                    }
                }
            }
            for (room, lk) in gone {
                if self.sfu_move(&room, &lk) {
                    moved += 1;
                }
            }
        }
        let active: Vec<(String, String)> = active.into_iter().filter(|(room, lk)| self.st.lock().sfu.rooms.get(room) == Some(lk)).collect();
        for (name, created) in names {
            // PH-1 section 7: a `lucid-phone_*` room without a phone stay goes too (a relay restart drops calls in
            // progress), once old enough that its call's webhook cannot still be on its way
            let phone_room = name.starts_with(phone::LK_PREFIX);
            if !(stay_room(&name) || phone_room) || active.iter().any(|(_, lk)| *lk == name) {
                continue;
            }
            // SC-1b: where media servers are shared, a stay room another relay named (its tag) is never this relay's
            // to delete
            if stay_room(&name) {
                let st = self.st.lock();
                if st.sfu.shared && !name[name.len() - 12..].starts_with(st.nodes.tag.as_str()) {
                    continue;
                }
            }
            if self.st.lock().sfu.rooms.values().any(|lk| *lk == name) {
                continue;
            }
            if phone_room && !self.st.lock().phone_room_unheld(&name, created) {
                continue;
            }
            delete_room(cfg, &name, "unknown");
            deleted += 1;
        }
        // SC-1b: in a region whose node was lost (or drained), a room its cluster cannot answer for lived on that node;
        // with no usable node left in the region (no relay.json `sfu_url` either) a cluster that does not answer at all
        // is gone too, and its calls move (the rejoin starts a mesh, or lands on another region's node)
        let region_gone = moving && self.st.lock().sfu_target(&cfg.region).is_none();
        let mut unanswered: Vec<(String, String)> = Vec::new();
        for (room, lk_room) in &active {
            let (status, answer) = call(cfg, "ListParticipants", &obj([("room", Value::from(lk_room.clone()))]), admin_video(lk_room));
            if status != Some(200) {
                if moving && (status.is_some() || region_gone) && self.st.lock().sfu.seen.contains(lk_room) {
                    unanswered.push((room.clone(), lk_room.clone()));
                }
                continue;
            }
            // identity -> a SIP participant (LiveKit `kind` SIP, as its name or its number 3)
            let there: HashMap<String, bool> = answer
                .as_ref()
                .and_then(|a| a.get("participants"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .map(|p| (pj::s(p, "identity"), p.get("kind") == Some(&Value::from("SIP")) || pj::as_int(p.get("kind")) == Some(3)))
                .collect();
            let extra: Vec<String> = {
                let st = self.st.lock();
                if st.sfu.rooms.get(room) != Some(lk_room) {
                    continue; // the stay ended meanwhile (its room was deleted)
                }
                let seats = st.sfu_seats(room);
                // PH-1 section 7: the phone participants of a live phone stay are not seats and stay
                let mut extra: Vec<String> = there.into_iter().filter(|(i, sip)| !i.is_empty() && !seats.contains(i) && !st.phone_keeps(room, i, *sip)).map(|(i, _)| i).collect();
                extra.sort();
                extra
            };
            for who in extra {
                remove_now(cfg, lk_room, &who, "not_a_seat");
                removed += 1;
            }
        }
        for (room, lk) in unanswered {
            if self.sfu_move(&room, &lk) {
                moved += 1;
            }
        }
        (removed, deleted, moved)
    }

    /// `POST /v1/sfu/token {peer}`: a fresh media server token for the caller's own seat in a call that uses it (only
    /// a seat that joined it with `e2ee: true`: there is no unencrypted large call).
    pub fn sfu_token(&self, peer_id: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        st.owned(peer_id, who)?;
        if st.sfu.cfg.is_none() {
            return Err(E::Unavailable(NO_SFU.into()));
        }
        let peer = &st.peers[peer_id];
        if st.sfu.media.get(&peer.room) != Some(&"sfu") {
            return Err(E::Conflict(NOT_USED.into()));
        }
        // PH-1: a phone stay is the one media server call that is not end-to-end encrypted
        if !peer.e2ee && !st.phone_stay(&peer.room) {
            return Err(E::Conflict(E2EE_REQUIRED.into()));
        }
        // PH-1 revision 3 (section 11.4): a seat a phone caller switched (a guest keeps its seat and asks here) needs
        // the `phone` cap
        if st.phone_stay(&peer.room) && !peer.caps.as_ref().is_some_and(|c| c.iter().any(|x| x == "phone")) {
            return Err(E::Conflict(phone::NEEDS_UPDATE.into()));
        }
        if peer.admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        st.sfu_media_grant(peer_id)
    }

    /// `POST /v1/e2ee {peer, epk, sig}` -> `{ok}`: the seat's ephemeral public key for this stay (base64 of an
    /// uncompressed P-384 point) and its device certificate's signature over it (base64 DER ECDSA), replacing any
    /// earlier one. Everyone else in the room hears `e2ee_epk {peer, principal, epk, sig}`; later joiners find both in
    /// the member rows. The relay checks only their size: the members verify them.
    pub fn e2ee_publish(&self, peer_id: &str, who: &Identity, epk: Body, sig: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(String, bool)> {
            st.sfu_e2ee_seat(peer_id, who)?;
            let point = e2ee_b64(epk, E2EE_EPK_BYTES, E2EE_EPK_BYTES, E2EE_BAD_EPK)?;
            if point[0] != 4 {
                return bad(E2EE_BAD_EPK);
            }
            e2ee_b64(sig, 8, E2EE_SIG_MAX, &format!("sig must be a signature (base64 of at most {E2EE_SIG_MAX} bytes)"))?;
            let epk = epk.and_then(Value::as_str).unwrap_or_default().to_string();
            let sig = sig.and_then(Value::as_str).unwrap_or_default().to_string();
            let peer = st.peers.get_mut(peer_id).expect("an owned seat");
            let again = !peer.epk.is_empty();
            peer.epk.clone_from(&epk);
            peer.epk_sig.clone_from(&sig);
            let (room, principal) = (peer.room.clone(), peer.who.principal.clone());
            let event = obj([("type", Value::from("e2ee_epk")), ("peer", Value::from(peer_id)), ("principal", Value::from(principal)), ("epk", Value::from(epk)), ("sig", Value::from(sig))]);
            st.broadcast(&room, &event, Some(peer_id));
            Ok((room, again))
        })();
        drop(st);
        self.wake();
        let (room, again) = r?;
        log_info(&format!("e2ee epk room={room} principal={} peer={peer_id} again={}", who.principal, if again { "yes" } else { "no" }));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// `POST /v1/e2ee/keys {peer, epoch, to: [{peer, blob}]}` -> `{ok, delivered}`: the seat's own sender key of that
    /// epoch, wrapped for each recipient, delivered to that seat only as `e2ee_key {from, epoch, blob}`. Any seat of
    /// the large call may send its own keys (there is no key leader). A recipient that is not (or not yet) an admitted
    /// seat of the call, or the sender itself, is skipped (`delivered` counts the rest). Receivers keep only newer
    /// epochs: the relay does not order them.
    pub fn e2ee_keys(&self, peer_id: &str, who: &Identity, epoch: Body, to: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(String, usize, usize)> {
            st.sfu_e2ee_seat(peer_id, who)?;
            let room = st.peers[peer_id].room.clone();
            let epoch = e2ee_count(epoch, "epoch")?;
            let Some(to) = to.and_then(Value::as_array).filter(|t| (1..=E2EE_TO_MAX).contains(&t.len())) else {
                return bad(format!("to must list 1 to {E2EE_TO_MAX} recipients ({{peer, blob}})"));
            };
            let bad_blob = format!("each blob must be base64 of at most {E2EE_BLOB_MAX} characters");
            let mut wraps: Vec<(&str, &str)> = Vec::with_capacity(to.len());
            for item in to {
                let target = item.as_object().and_then(|i| i.get("peer")).and_then(Value::as_str).filter(|t| (1..=64).contains(&pj::char_len(t)));
                let Some(target) = target else { return bad("each recipient needs its peer and a blob") };
                let blob = item.get("blob");
                // E2EE_BLOB_MAX characters of base64 carry 3/4 as many bytes
                e2ee_b64(blob, 1, E2EE_BLOB_MAX * 3 / 4, &bad_blob)?;
                wraps.push((target, blob.and_then(Value::as_str).unwrap_or_default()));
            }
            let mut delivered = 0;
            for (target, blob) in &wraps {
                if *target == peer_id || !st.peers.get(*target).is_some_and(|seat| seat.room == room && !seat.admission_pending) {
                    continue;
                }
                st.push_peer(target, obj([("type", Value::from("e2ee_key")), ("from", Value::from(peer_id)), ("epoch", Value::from(epoch)), ("blob", Value::from(*blob))]));
                delivered += 1;
            }
            Ok((room, wraps.len(), delivered))
        })();
        drop(st);
        self.wake();
        let (room, sent, delivered) = r?;
        log_info(&format!("e2ee keys room={room} principal={} to={sent} delivered={delivered}", who.principal));
        Ok(obj([("ok", Value::Bool(true)), ("delivered", Value::from(delivered))]))
    }

    /// `POST /v1/e2ee/roster {peer, seq, sig, roster: [{principal, peer, epk_sha256}]}` -> `{ok}`: the seat's signed
    /// attestation of the members it verified, passed to every other admitted seat of the call as
    /// `e2ee_roster {from, roster_seq, roster, sig}` (`roster_seq`: the attestation's `seq`; an event's own `seq` is its
    /// queue number). Never stored: a later joiner hears the next one (every 20 s). The relay checks only shapes and
    /// sizes; members verify the signature and the order.
    pub fn e2ee_roster(&self, peer_id: &str, who: &Identity, seq: Body, sig: Body, roster: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(String, usize)> {
            st.sfu_e2ee_seat(peer_id, who)?;
            let seq = e2ee_count(seq, "seq")?;
            e2ee_b64(sig, 8, E2EE_SIG_MAX, &format!("sig must be a signature (base64 of at most {E2EE_SIG_MAX} bytes)"))?;
            let most = st.sfu.cfg.as_ref().map(|c| c.max).unwrap_or_default();
            let Some(entries) = roster.and_then(Value::as_array).filter(|r| (1..=most).contains(&r.len())) else {
                return bad(format!("roster must list 1 to {most} members"));
            };
            let entry_ok = |item: &Value| {
                item.as_object().is_some_and(|o| {
                    o.len() == E2EE_ROSTER_FIELDS.len() && E2EE_ROSTER_FIELDS.iter().all(|(k, n)| o.get(*k).and_then(Value::as_str).is_some_and(|v| (1..=*n).contains(&pj::char_len(v))))
                })
            };
            if !entries.iter().all(entry_ok) {
                return bad("each roster entry is {principal, peer, epk_sha256}, short texts");
            }
            let room = st.peers[peer_id].room.clone();
            let event = obj([
                ("type", Value::from("e2ee_roster")),
                ("from", Value::from(peer_id)),
                ("roster_seq", Value::from(seq)),
                ("roster", Value::Array(entries.clone())),
                ("sig", sig.cloned().unwrap_or(Value::Null)),
            ]);
            st.broadcast(&room, &event, Some(peer_id));
            Ok((room, entries.len()))
        })();
        drop(st);
        self.wake();
        let (room, members) = r?;
        m::log_debug(&format!("e2ee roster room={room} principal={} members={members}", who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_server_addresses_and_rooms() {
        assert_eq!(parse_url("wss://sfu.test"), Some(("wss".into(), "sfu.test".into(), None)));
        assert_eq!(parse_url("ws://127.0.0.1:7880/"), Some(("ws".into(), "127.0.0.1".into(), Some(7880))));
        assert_eq!(parse_url("ws://[::1]:7880"), Some(("ws".into(), "::1".into(), Some(7880))));
        assert!(parse_url("wss://sfu.test/lk").is_none() && parse_url("wss://u@sfu.test").is_none() && parse_url("https:/x").is_none());
        assert!(stay_room("big.s0123456789ab") && !stay_room(".s0123456789ab") && !stay_room("not-ours") && !stay_room("big.s0123456789AB"));
    }

    #[test]
    fn tokens_are_hs256_with_the_secret() {
        let token = jwt(&obj([("sub", Value::from("a|b"))]), b"secret");
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9");
        let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, b"secret");
        let want = aws_lc_rs::hmac::sign(&key, format!("{}.{}", parts[0], parts[1]).as_bytes());
        assert_eq!(parts[2], crate::codec::b64u(want.as_ref()));
    }

    #[test]
    fn e2ee_base64_is_strict_and_sized() {
        let ok = |v: Value, least, most| e2ee_b64(Some(&v), least, most, "no").ok();
        assert_eq!(ok(Value::from("AAAA"), 1, 3), Some(vec![0, 0, 0]));
        assert_eq!(ok(Value::from("AA=="), 1, 3), Some(vec![0]));
        for bad in [Value::Null, Value::from(""), Value::from("AA"), Value::from("AA=A"), Value::from("A==="), Value::from("%%%%"), Value::from(1)] {
            assert_eq!(ok(bad.clone(), 1, 3), None, "{bad}");
        }
        assert_eq!(ok(Value::from("AAAAAA=="), 1, 3), None); // 4 bytes
        assert_eq!(ok(Value::from("AAAA"), 4, 6), None); // 3 bytes
        assert_eq!(ok(Value::from("A".repeat(512)), 1, 384).map(|b| b.len()), Some(384));
        assert_eq!(ok(Value::from("A".repeat(516)), 1, 384), None);
    }

    fn seat(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), cert_pem: format!("-----BEGIN CERTIFICATE-----\n{p}\n-----END CERTIFICATE-----\n"), ..Default::default() }
    }

    fn body(v: Value) -> Obj {
        v.as_object().cloned().unwrap()
    }

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Err(e @ (E::Forbidden(_) | E::Conflict(_) | E::Bad(_) | E::Unavailable(_))) => e.message(),
            Err(e) => format!("other {}", e.message()),
            Ok(_) => "ok".into(),
        }
    }

    fn events_of(h: &Hub, peer: &str, kind: &str) -> Vec<Obj> {
        h.st.lock().peers[peer].events.iter().filter(|e| pj::text_of(&e.event, "type") == kind).map(Queued::answer).collect()
    }

    #[test]
    fn member_rows_carry_the_presented_chain_when_bounded() {
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let inter = crate::meet::chain_pem_of([&b"intermediate-b"[..]]);
        assert!(inter.starts_with("-----BEGIN CERTIFICATE-----") && inter.ends_with("-----END CERTIFICATE-----\n"));
        let two = crate::meet::chain_pem_of([&b"one"[..], &b"two"[..]]);
        assert_eq!(two.matches("-----BEGIN CERTIFICATE-----").count(), 2);
        assert_eq!(two, crate::meet::chain_pem_of([&b"one"[..]]) + &crate::meet::chain_pem_of([&b"two"[..]]));
        // over the bound: five certificates, or more than 16 KiB, give no chain
        assert_eq!(crate::meet::chain_pem_of([&b"x"[..]; 5]), "");
        assert_eq!(crate::meet::chain_pem_of([&b"x"[..]; 4]).matches("BEGIN").count(), 4);
        let big = vec![7u8; 13 * 1024];
        assert_eq!(crate::meet::chain_pem_of([&big[..]]), "");
        assert_eq!(crate::meet::chain_pem_of(std::iter::empty::<&[u8]>()), "");

        let ann = Identity { chain_pem: inter.clone(), ..seat("ann@x", "aaaaaaaaaaaaaaaa") };
        let ben = seat("ben@x", "bbbbbbbbbbbbbbbb");
        let a = h.join("r", &ann, "", false, None).unwrap();
        let ap = a["peer"].as_str().unwrap().to_string();
        assert_eq!(a["you"]["chain"], Value::from(inter.clone()));
        let b = h.join("r", &ben, "", false, None).unwrap();
        assert!(b["you"].get("chain").is_none() && b["you"]["cert"] == Value::from(ben.cert_pem.clone()));
        let members = b["members"].as_array().unwrap();
        let row = members.iter().find(|m| m["peer"] == Value::from(ap.clone())).unwrap();
        assert_eq!(row["chain"], Value::from(inter.clone()));
        let joins = events_of(&h, &ap, "join");
        assert!(joins[0].get("chain").is_none() && joins[0]["cert"] == Value::from(ben.cert_pem.clone()));
        let cy = Identity { chain_pem: inter.clone(), ..seat("cy@x", "cccccccccccccccc") };
        h.join("r", &cy, "", false, None).unwrap();
        let joins = events_of(&h, &ap, "join");
        assert_eq!(joins[1]["chain"], Value::from(inter));
    }

    #[test]
    fn a_stays_identity_format_is_fixed_at_its_first_token() {
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        h.st.lock().sfu.cfg = Some(Arc::new(Cfg::test_plain()));
        let (ann, ben, cy) = (seat("ann@x", "aaaaaaaaaaaaaaaa"), seat("ben@x", "bbbbbbbbbbbbbbbb"), seat("cy@x", "cccccccccccccccc"));
        let new = body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]}));
        let old = body(serde_json::json!({"e2ee": true}));
        let a = h.join("new", &ann, "", false, Some(&new)).unwrap();
        let ap = a["peer"].as_str().unwrap().to_string();
        assert_eq!((&a["e2ee"]["identity"], &a["sfu"]["identity"]), (&Value::from("peer"), &Value::from("peer")));
        // a 0.96.3 app cannot verify `<peer>` identities: refused before it takes a seat
        assert_eq!(refusal(h.join("new", &ben, "", false, Some(&old))), NEEDS_NEW_APP);
        assert_eq!(h.sfu_token(&ap, &ann).unwrap()["identity"], Value::from("peer"));
        assert_eq!(h.st.lock().sfu_seats("new"), HashSet::from([ap.clone()]));

        // an old app first: "legacy" for the whole stay, even for new apps joining later
        let large_old = body(serde_json::json!({"large": true, "e2ee": true}));
        let b = h.join("old", &ben, "", false, Some(&large_old)).unwrap();
        let bp = b["peer"].as_str().unwrap().to_string();
        let c = h.join("old", &cy, "", false, Some(&new)).unwrap();
        let cp = c["peer"].as_str().unwrap().to_string();
        assert_eq!(c["e2ee"]["identity"], Value::from("legacy"));
        assert_eq!(h.st.lock().sfu_seats("old"), HashSet::from([format!("ben@x|{bp}"), format!("cy@x|{cp}")]));
        let guest = Identity { guest: true, ..seat("guest-0123456789abcdef@guest.invalid", "") };
        assert_eq!(refusal(h.join("old", &guest, "", false, Some(&old))), E2EE_GUESTS);

        // the stay ends: the next one decides again
        h.leave(&bp, &ben).unwrap();
        h.leave(&cp, &cy).unwrap();
        assert!(!h.st.lock().sfu.format.contains_key("old"));
    }

    /// A LiveKit RoomService on 127.0.0.1: ListRooms answers the names in `rooms`, ListParticipants on a room of
    /// `broken` answers 503 (its node is gone), every other method `{}`; each call is logged in `calls` as
    /// `<method> <room>`.
    fn fake_livekit(rooms: Arc<Mutex<Vec<String>>>, calls: Arc<Mutex<Vec<String>>>) -> u16 {
        fake_livekit_with(rooms, calls, Arc::new(Mutex::new(Vec::new())))
    }

    fn fake_livekit_with(rooms: Arc<Mutex<Vec<String>>>, calls: Arc<Mutex<Vec<String>>>, broken: Arc<Mutex<Vec<String>>>) -> u16 {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { continue };
                let (rooms, calls, broken) = (rooms.clone(), calls.clone(), broken.clone());
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let head_end = loop {
                        let Ok(n) = s.read(&mut chunk) else { return };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    while buf.len() < head_end + length {
                        let Ok(n) = s.read(&mut chunk) else { return };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let method = head.split_whitespace().nth(1).unwrap_or_default().rsplit('/').next().unwrap_or_default().to_string();
                    let asked: Value = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
                    let room = asked.get("room").and_then(Value::as_str).unwrap_or_default().to_string();
                    calls.lock().push(format!("{method} {room}"));
                    let (status, body) = if method == "ListRooms" {
                        ("200 OK", serde_json::json!({"rooms": rooms.lock().iter().map(|n| serde_json::json!({"name": n})).collect::<Vec<_>>()}).to_string())
                    } else if method == "ListParticipants" && broken.lock().contains(&room) {
                        ("503 Service Unavailable", "{\"code\": \"unavailable\"}".to_string())
                    } else {
                        ("200 OK", "{}".to_string())
                    };
                    let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
                });
            }
        });
        port
    }

    /// SC-1b: a single `sfu_url` is this relay's region's one-node pool, exactly as before.
    #[test]
    fn a_single_sfu_url_is_a_one_node_pool() {
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        h.st.lock().sfu.cfg = Some(Arc::new(Cfg::test_plain()));
        let ann = seat("ann@x", "aaaaaaaaaaaaaaaa");
        let a = h.join("big", &ann, "", false, Some(&body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]})))).unwrap();
        assert_eq!(a["media"], "sfu");
        assert_eq!(a["sfu"]["url"], "ws://127.0.0.1:9");
        assert!(a["sfu"].get("node").is_none(), "relay.json sfu_url has no node certificate");
        let mut st = h.st.lock();
        let plan = st.sfu_tick(pj::now()).unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!((plan[0].0.url(), plan[0].0.node_id(), plan[0].1), ("ws://127.0.0.1:9", "", false));
        // no media server at all: a mesh, as before
        drop(st);
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        assert!(h.join("big", &ann, "", false, Some(&body(serde_json::json!({"large": true, "e2ee": true})))).unwrap().get("media").is_none());
    }

    /// SC-1b 2.1, 2.2, P3, P25: a large call is handed the region's least loaded serving node with its certificate;
    /// a drained node's closed rooms move their calls (every seat dropped, the rejoin lands on a serving node); a
    /// region without a drained node never moves a call whose room is missing.
    #[test]
    fn pool_calls_go_to_the_least_loaded_node_and_move_off_a_drained_one() {
        let rooms = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (pa, pb) = (fake_livekit(rooms.clone(), calls.clone()), fake_livekit(rooms.clone(), calls.clone()));
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        {
            let mut st = h.st.lock();
            // keys and limits only: no single sfu_url
            st.sfu.cfg = Some(Arc::new(Cfg { url: String::new(), host: String::new(), ..Cfg::test_plain() }));
            st.nodes.test_media("nd-a", "default", &format!("ws://127.0.0.1:{pa}"), 500.0);
            st.nodes.test_media("nd-b", "default", &format!("ws://127.0.0.1:{pb}"), 10.0);
            st.nodes.test_media("nd-far", "eu-west", "wss://far.acme.test", 0.0);
            // no `sfu_url` to probe: the pool stays `ok` (the lab run on VM 250 saw it go `down` and refuse large calls)
            assert!(st.sfu_health_due(pj::now()).is_none());
            assert_eq!(st.sfu_health(), "ok");
        }
        let large = body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]}));
        let (ann, ben) = (seat("ann@x", "aaaaaaaaaaaaaaaa"), seat("ben@x", "bbbbbbbbbbbbbbbb"));
        let a = h.join("big", &ann, "", false, Some(&large)).unwrap();
        let ap = a["peer"].as_str().unwrap().to_string();
        let b = h.join("big", &ben, "", false, Some(&large)).unwrap();
        assert_eq!(a["sfu"]["url"], Value::from(format!("ws://127.0.0.1:{pb}")), "the least loaded node of this relay's region");
        assert_eq!((a["sfu"]["node"]["id"].as_str(), a["sfu"]["node"]["region"].as_str()), (Some("nd-b"), Some("default")));
        assert!(a["sfu"]["node"]["cert"].as_str().unwrap().contains("nd-b"));
        assert_eq!(b["sfu"]["url"], a["sfu"]["url"]);
        let lk = h.st.lock().sfu.rooms["big"].clone();

        // the cluster lists the room: seen
        rooms.lock().push(lk.clone());
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        assert_eq!(plan.iter().map(|(c, m)| (c.node_id().to_string(), *m)).collect::<Vec<_>>(), [("nd-b".to_string(), false)]);
        h.sfu_sync(plan);
        assert!(h.st.lock().sfu.seen.contains(&lk));

        // the room is gone but no node drains here: the call stays as it is
        rooms.lock().clear();
        h.st.lock().sfu_hold_sync(0.0);
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        h.sfu_sync(plan);
        assert_eq!(h.st.lock().peers.values().filter(|p| p.room == "big").count(), 2);

        // nd-b drains: new tokens name nd-a; once its LiveKit stopped, the call whose room is gone moves
        h.nodes_drain("nd-b", "admin@x").unwrap();
        let fresh = h.sfu_token(&ap, &ann).unwrap();
        assert_eq!(fresh["url"], Value::from(format!("ws://127.0.0.1:{pa}")), "the stay's cluster through a serving node");
        h.st.lock().nodes.nodes.get_mut("nd-b").unwrap().health.as_mut().unwrap().livekit = "stopped".into();
        h.st.lock().sfu_hold_sync(0.0);
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        assert!(plan.iter().all(|(_, moving)| *moving));
        h.sfu_sync(plan);
        {
            let st = h.st.lock();
            assert_eq!(st.peers.values().filter(|p| p.room == "big").count(), 0, "every seat dropped");
            assert!(!st.sfu.rooms.contains_key("big") && !st.sfu.placed.contains_key("big"));
        }
        assert_eq!(refusal(h.sfu_token(&ap, &ann)), "other not in a room (the relay dropped this session); join again");
        // the rejoin (MR-1 3.1) starts a new stay on the serving node
        let again = h.join("big", &ann, "", false, Some(&large)).unwrap();
        assert_eq!(again["sfu"]["node"]["id"], "nd-a");
        assert_ne!(h.st.lock().sfu.rooms["big"], lk);
        assert!(calls.lock().iter().any(|m| m.starts_with("ListRooms")));
    }

    /// A placed stay on a node whose agent went silent (a crashed host): its cluster cannot answer for the room, and
    /// the call moves like a drain; while every node reports, an unanswered room moves nothing.
    #[test]
    fn calls_on_a_lost_node_move() {
        let (rooms, calls, broken) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let (pa, pb) = (fake_livekit_with(rooms.clone(), calls.clone(), broken.clone()), fake_livekit_with(rooms.clone(), calls.clone(), broken.clone()));
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        {
            let mut st = h.st.lock();
            st.sfu.cfg = Some(Arc::new(Cfg { url: String::new(), host: String::new(), ..Cfg::test_plain() }));
            st.nodes.test_media("nd-a", "default", &format!("ws://127.0.0.1:{pa}"), 500.0);
            st.nodes.test_media("nd-b", "default", &format!("ws://127.0.0.1:{pb}"), 10.0);
        }
        let large = body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]}));
        let ann = seat("ann@x", "aaaaaaaaaaaaaaaa");
        let a = h.join("big", &ann, "", false, Some(&large)).unwrap();
        assert_eq!(a["sfu"]["node"]["id"], "nd-b");
        let lk = h.st.lock().sfu.rooms["big"].clone();
        rooms.lock().push(lk.clone());
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        h.sfu_sync(plan);
        // the room's node stops answering for it, but every agent still reports: nothing moves
        broken.lock().push(lk.clone());
        h.st.lock().sfu_hold_sync(0.0);
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        assert!(plan.iter().all(|(_, moving)| !moving));
        h.sfu_sync(plan);
        assert_eq!(h.st.lock().peers.values().filter(|p| p.room == "big").count(), 1);
        // nd-b's agent goes silent (its host crashed; LiveKit still lists the room): the call moves
        h.st.lock().nodes.nodes.get_mut("nd-b").unwrap().health.as_mut().unwrap().at -= nodes::HEALTH_STALE + 1.0;
        h.st.lock().sfu_hold_sync(0.0);
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        assert_eq!(plan.iter().map(|(c, m)| (c.node_id().to_string(), *m)).collect::<Vec<_>>(), [("nd-a".to_string(), true)]);
        h.sfu_sync(plan);
        assert_eq!(h.st.lock().peers.values().filter(|p| p.room == "big").count(), 0, "every seat dropped");
        let again = h.join("big", &ann, "", false, Some(&large)).unwrap();
        assert_eq!(again["sfu"]["node"]["id"], "nd-a", "the rejoin lands on a reporting node");
    }

    /// SC-1b: every media node of the region is gone (no `sfu_url`) and its cluster does not answer at all: the call
    /// still moves, and the rejoin is a mesh (the VM 250 lab run saw such calls stay on a dead LiveKit).
    #[test]
    fn calls_move_when_their_whole_region_is_gone() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        {
            let mut st = h.st.lock();
            st.sfu.cfg = Some(Arc::new(Cfg { url: String::new(), host: String::new(), ..Cfg::test_plain() }));
            st.nodes.test_media("nd-a", "default", &format!("ws://127.0.0.1:{dead}"), 0.0);
        }
        let large = body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]}));
        let ann = seat("ann@x", "aaaaaaaaaaaaaaaa");
        let a = h.join("big", &ann, "", false, Some(&large)).unwrap();
        assert_eq!(a["sfu"]["node"]["id"], "nd-a");
        let lk = h.st.lock().sfu.rooms["big"].clone();
        h.st.lock().sfu.seen.insert(lk);
        // the node's agent still reports: a cluster that does not answer moves nothing
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        assert!(plan.iter().all(|(_, moving)| !moving));
        h.sfu_sync(plan);
        assert_eq!(h.st.lock().peers.values().filter(|p| p.room == "big").count(), 1);
        // its agent goes silent: no usable node is left in the region, and the call moves
        h.st.lock().nodes.nodes.get_mut("nd-a").unwrap().health.as_mut().unwrap().at -= nodes::HEALTH_STALE + 1.0;
        h.st.lock().sfu_hold_sync(0.0);
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        assert!(plan.iter().all(|(_, moving)| *moving));
        h.sfu_sync(plan);
        assert_eq!(h.st.lock().peers.values().filter(|p| p.room == "big").count(), 0, "every seat dropped");
        let again = h.join("big", &ann, "", false, Some(&large)).unwrap();
        assert!(again.get("sfu").is_none() && again.get("media") != Some(&Value::from("sfu")), "the rejoin is a mesh: {again:?}");
    }

    /// SC-1b, MR-2: a relay names its stay rooms with its tag; where media servers are shared it deletes only unknown
    /// rooms that carry it, and alone it deletes every unknown stay room.
    #[test]
    fn a_relay_deletes_only_its_own_unknown_rooms() {
        let (rooms, calls) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let port = fake_livekit(rooms.clone(), calls.clone());
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        h.st.lock().sfu.cfg = Some(Arc::new(Cfg { url: format!("ws://127.0.0.1:{port}"), port, ..Cfg::test_plain() }));
        h.st.lock().sfu.shared = true;
        let tag = h.st.lock().nodes.tag.clone();
        assert!(tag.len() == 6 && tag.bytes().all(|c| c.is_ascii_hexdigit()));
        let ann = seat("ann@x", "aaaaaaaaaaaaaaaa");
        h.join("big", &ann, "", false, Some(&body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]})))).unwrap();
        let lk = h.st.lock().sfu.rooms["big"].clone();
        assert!(stay_room(&lk) && lk[lk.len() - 12..].starts_with(&tag), "{lk}");
        let other_tag = if tag == "000000" { "111111" } else { "000000" };
        let (mine, theirs) = (format!("old.s{tag}abcdef"), format!("old.s{other_tag}abcdef"));
        rooms.lock().extend([lk.clone(), mine.clone(), theirs.clone()]);
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        h.sfu_sync(plan);
        let log = calls.lock().clone();
        assert!(log.contains(&format!("DeleteRoom {mine}")), "{log:?}");
        assert!(!log.iter().any(|c| c.contains(&theirs) && c.starts_with("DeleteRoom")), "another relay's room stays: {log:?}");
        assert!(!log.contains(&format!("DeleteRoom {lk}")));
        // alone (no pools, no cluster): an unknown stay room of any tag goes
        calls.lock().clear();
        {
            let mut st = h.st.lock();
            st.sfu.shared = false;
            st.sfu.syncing = false;
            st.sfu.next_sync = 0.0;
        }
        let plan = h.st.lock().sfu_tick(pj::now()).unwrap();
        h.sfu_sync(plan);
        let log = calls.lock().clone();
        assert!(log.contains(&format!("DeleteRoom {theirs}")), "{log:?}");
        assert!(!log.contains(&format!("DeleteRoom {lk}")));
        // the tag is kept across restarts
        let d = crate::meet_tls::testpki::dir("tag");
        let first = Hub::new(Some(d.clone()), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new())).st.lock().nodes.tag.clone();
        let second = Hub::new(Some(d), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new())).st.lock().nodes.tag.clone();
        assert_eq!(first, second);
    }

    #[test]
    fn grants_carry_the_media_servers_ca_only_when_set() {
        let new = body(serde_json::json!({"large": true, "e2ee": true, "caps": ["peer_identity"]}));
        let ann = seat("ann@x", "aaaaaaaaaaaaaaaa");
        let pem = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        for (cfg, ca, ca_only) in [
            (Cfg::test_plain(), None, None),
            (Cfg { ca: pem.into(), ..Cfg::test_plain() }, Some(pem), None),
            (Cfg { ca: pem.into(), ca_only: true, ..Cfg::test_plain() }, Some(pem), Some(true)),
        ] {
            let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
            h.st.lock().sfu.cfg = Some(Arc::new(cfg));
            let a = h.join("big", &ann, "", false, Some(&new)).unwrap();
            let ap = a["peer"].as_str().unwrap().to_string();
            let token = h.sfu_token(&ap, &ann).unwrap();
            for grant in [&a["sfu"], &Value::Object(token)] {
                assert_eq!(grant.get("ca").and_then(Value::as_str), ca);
                assert_eq!(grant.get("ca_only").and_then(Value::as_bool), ca_only);
            }
        }
        // (the government profile without `sfu_ca` never starts: meet_tls `sfu_ca_start`)
    }

    #[test]
    fn large_calls_carry_certs_sender_keys_rosters_and_sealed_captions() {
        let h = Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        // a media server nobody listens on: leaving seats are removed from it on their own threads
        h.st.lock().sfu.cfg = Some(Arc::new(Cfg::test_plain()));
        let (ann, ben, cy) = (seat("ann@x", "aaaaaaaaaaaaaaaa"), seat("ben@x", "bbbbbbbbbbbbbbbb"), seat("cy@x", "cccccccccccccccc"));
        let large = body(serde_json::json!({"large": true}));
        let e2ee = body(serde_json::json!({"large": true, "e2ee": true}));
        assert_eq!(refusal(h.join("big", &ann, "", false, Some(&large))), E2EE_REQUIRED);
        let guest = Identity { guest: true, ..seat("guest-0123456789abcdef@guest.invalid", "") };
        assert_eq!(refusal(h.join("big", &guest, "", false, Some(&e2ee))), E2EE_GUESTS);
        let a = h.join("big", &ann, "", false, Some(&e2ee)).unwrap();
        let ap = a["peer"].as_str().unwrap().to_string();
        let stay = h.st.lock().sfu.rooms.get("big").cloned().unwrap();
        // ann's join had no `peer_identity`: her first token fixed the stay "legacy" (WA-1 4.3 revision 4)
        assert_eq!(a["e2ee"], serde_json::json!({"required": true, "stay": stay, "identity": "legacy"}));
        assert_eq!(a["sfu"]["identity"], Value::from("legacy"));
        assert_eq!(a["you"]["cert"], Value::from(ann.cert_pem.clone()));
        assert_eq!((&a["you"]["epk"], &a["you"]["sig"]), (&Value::Null, &Value::Null));
        let later = body(serde_json::json!({"e2ee": true}));
        let bp = h.join("big", &ben, "", false, Some(&later)).unwrap()["peer"].as_str().unwrap().to_string();
        let cp = h.join("big", &cy, "", false, Some(&later)).unwrap()["peer"].as_str().unwrap().to_string();
        let joins = events_of(&h, &ap, "join");
        assert_eq!(joins[0]["cert"], Value::from(ben.cert_pem.clone()));

        // an ephemeral key goes to everyone else and into later member rows
        let mut raw = [0u8; E2EE_EPK_BYTES];
        raw[0] = 2; // a compressed point's prefix
        let compressed = pj::b64(&raw);
        raw[0] = 4;
        let point = pj::b64(&raw);
        let sig = pj::b64(&[0x30; 70]);
        assert_eq!(refusal(h.e2ee_publish(&ap, &ann, Some(&Value::from(compressed)), Some(&Value::from(sig.clone())))), E2EE_BAD_EPK);
        h.e2ee_publish(&ap, &ann, Some(&Value::from(point.clone())), Some(&Value::from(sig.clone()))).unwrap();
        assert!(events_of(&h, &ap, "e2ee_epk").is_empty());
        let heard = &events_of(&h, &bp, "e2ee_epk")[0];
        assert_eq!((heard["peer"].as_str(), heard["principal"].as_str(), heard["epk"].as_str()), (Some(ap.as_str()), Some("ann@x"), Some(point.as_str())));
        let row = h.st.lock().members("big").into_iter().find(|m| m["peer"].as_str() == Some(ap.as_str())).unwrap();
        assert_eq!((row["epk"].as_str(), row["sig"].as_str()), (Some(point.as_str()), Some(sig.as_str())));

        // every seat sends its own sender key, each blob only to its recipient (never back to the sender)
        assert!(a["stage"].get("e2ee_leader").is_none());
        let to = serde_json::json!([{"peer": bp, "blob": "AAAA"}, {"peer": "gone", "blob": "AAAA"}, {"peer": ap, "blob": "AAAA"}]);
        assert_eq!(h.e2ee_keys(&ap, &ann, Some(&Value::from(0)), Some(&to)).unwrap()["delivered"], Value::from(1));
        let got = &events_of(&h, &bp, "e2ee_key")[0];
        assert_eq!((got["from"].as_str(), &got["epoch"]), (Some(ap.as_str()), &Value::from(0)));
        assert!(events_of(&h, &cp, "e2ee_key").is_empty() && events_of(&h, &ap, "e2ee_key").is_empty());
        let most = E2EE_COUNT_MAX;
        assert_eq!(h.e2ee_keys(&cp, &cy, Some(&Value::from(most)), Some(&serde_json::json!([{"peer": ap, "blob": "AAAA"}]))).unwrap()["delivered"], Value::from(1));
        let bad_epoch = "epoch must be a whole number from 0 to 9007199254740991";
        for epoch in [Value::from(most + 1), Value::from(-1), Value::Bool(true), Value::from("0"), Value::from(1.5), Value::Null] {
            assert_eq!(refusal(h.e2ee_keys(&ap, &ann, Some(&epoch), Some(&to))), bad_epoch, "{epoch}");
        }
        assert_eq!(refusal(h.e2ee_keys(&ap, &ann, Some(&Value::from(1)), Some(&serde_json::json!([])))), "to must list 1 to 200 recipients ({peer, blob})");
        assert_eq!(refusal(h.e2ee_keys(&ap, &ann, Some(&Value::from(1)), Some(&serde_json::json!([{"blob": "AAAA"}])))), "each recipient needs its peer and a blob");

        // a signed roster goes to the other members, never kept
        let entry = serde_json::json!({"principal": "ann@x", "peer": ap, "epk_sha256": "f".repeat(64)});
        let roster = serde_json::json!([entry]);
        h.e2ee_roster(&ap, &ann, Some(&Value::from(3)), Some(&Value::from(sig.clone())), Some(&roster)).unwrap();
        assert!(events_of(&h, &ap, "e2ee_roster").is_empty());
        let heard = &events_of(&h, &cp, "e2ee_roster")[0];
        assert_eq!(heard.keys().map(String::as_str).collect::<Vec<_>>(), ["type", "from", "roster_seq", "roster", "sig", "seq"]);
        assert_eq!((heard["from"].as_str(), &heard["roster_seq"], &heard["roster"]), (Some(ap.as_str()), &Value::from(3), &roster));
        let bad_entry = "each roster entry is {principal, peer, epk_sha256}, short texts";
        for item in [serde_json::json!("x"), serde_json::json!({"principal": "a", "peer": "p"}), serde_json::json!({"principal": "a", "peer": "p", "epk_sha256": "f", "extra": "1"}), serde_json::json!({"principal": 7, "peer": "p", "epk_sha256": "f"}), serde_json::json!({"principal": "a", "peer": "p".repeat(65), "epk_sha256": "f"})] {
            assert_eq!(refusal(h.e2ee_roster(&ap, &ann, Some(&Value::from(4)), Some(&Value::from(sig.clone())), Some(&serde_json::json!([item])))), bad_entry);
        }
        assert_eq!(refusal(h.e2ee_roster(&ap, &ann, Some(&Value::from(4)), Some(&Value::from(sig.clone())), Some(&serde_json::json!([])))), "roster must list 1 to 100 members");

        // captions of a large call are ciphertext; plain text is refused whole
        let sealed = format!("lme2:3:1:{}", pj::b64(&[1u8; 40]));
        assert!(sealed_caption(&sealed));
        for text in ["the budget is approved", "lme2:3:1:", "lme2:x:1:QUJD", "lme2:3:1:QUJD!", "LME2:3:1:QUJD", "lme2:3:1:QU:JD"] {
            assert!(!sealed_caption(text), "{text}");
            assert_eq!(refusal(h.caption(&ap, &ann, text, Some(&Value::from(1)), None, None)), E2EE_CAPTION_PLAIN, "{text}");
        }
        let lines = serde_json::json!([{"text": sealed, "cseq": 1}, {"text": "the budget is approved", "cseq": 2}]);
        assert_eq!(refusal(h.captions(&ap, &ann, Some(&lines), None, None, None)), E2EE_CAPTION_PLAIN);
        assert!(events_of(&h, &bp, "caption").is_empty());
        assert_eq!(h.caption(&ap, &ann, &sealed, Some(&Value::from(1)), None, None).unwrap()["text"], Value::from(sealed.clone()));

        // the host leaves: nobody leads keys, any seat still sends its own
        h.leave(&ap, &ann).unwrap();
        let stage = events_of(&h, &cp, "stage").into_iter().find(|e| pj::text_of(e, "why") == "leave").unwrap();
        assert!(stage["stage"].get("e2ee_leader").is_none());
        assert_eq!(h.e2ee_keys(&cp, &cy, Some(&Value::from(2)), Some(&serde_json::json!([{"peer": bp, "blob": "AAAA"}]))).unwrap()["delivered"], Value::from(1));

        // nothing of it in state.json; a random hex id may hold the letters e2ee, so look for the names
        let snapshot = h.st.lock().snapshot();
        assert!(!snapshot.contains("e2ee_") && !snapshot.contains("\"e2ee\"") && !snapshot.contains("BEGIN CERTIFICATE") && !snapshot.contains(&point) && !snapshot.contains(&"f".repeat(64)));
    }
}
