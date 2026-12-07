// MR-2a 10 (docs/multi-relay/plan-mr2a.md): the three-process mesh drill. Three `lucid-relay meet` processes on
// loopback ports form one mesh (`cluster.mode = "mesh"`) over a lab lease file (`FileWitness`, feature `lab-witness`),
// with lease_s 10 and promote_after_s 15. The test makes its own organization CA, the relays' server and relay-client
// certificates, a device certificate, and the signed v2 and v1 relay directories, and it is the supervisor: a relay
// that exits 0 (a new role) is started again, as systemd does; any other exit fails the drill.
//
// A device posts a direct message every 200 ms, following 503 `active` hints as RelaySelector does, and records each
// acknowledgment. Kill -9 the coordinator: a replica takes over within promote_after_s + 2 x lease_s + 15 s, every
// message acknowledged at or before `kill - lease_s` is readable on it, and the killed node, started again, rejoins as
// a replica. Then the same with a replica killed: the coordinator keeps serving and loses nothing.
//
// Slow and needs the lab build: `cargo test --features lab-witness --test mesh_drill -- --ignored`.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CLUSTER: &str = "drill-mesh";
const LEASE_S: u64 = 10;
const PROMOTE_AFTER_S: u64 = 15;
const POST_EVERY: Duration = Duration::from_millis(200);
/// Node ids and directory priorities; `a` founds the mesh.
const NODES: [(&str, u64); 3] = [("a", 10), ("b", 20), ("c", 30)];
const WRITER: &str = "ann@mesh.test";
/// The writer's messages go round these people, so no conversation holds more than one history page (500).
const RECIPIENTS: [&str; 6] = ["r0@mesh.test", "r1@mesh.test", "r2@mesh.test", "r3@mesh.test", "r4@mesh.test", "r5@mesh.test"];
const DEVICE: &str = "a1b2c3d4e5f60718";
/// The device certificate's serial, and the same in hex as the relay names it.
const DEVICE_SERIAL: [u8; 4] = [0x5a, 0x7e, 0x01, 0x02];
const DEVICE_SERIAL_HEX: &str = "5a7e0102";
const RELAY_URI: &str = "urn:lucid-meet:relay";
const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const HISTORY_MAX: usize = 500;

// ── DER, keys and certificates (P-256, ecdsa-with-SHA256), as the relay's own test PKI writes them ──────────

const ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const SPKI_PREFIX: [u8; 26] = [0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00];

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = body.len();
    if n < 0x80 {
        out.push(n as u8);
    } else if n < 0x100 {
        out.extend([0x81, n as u8]);
    } else {
        out.extend([0x82, (n >> 8) as u8, n as u8]);
    }
    out.extend_from_slice(body);
    out
}

fn int(b: &[u8]) -> Vec<u8> {
    let mut v = b.to_vec();
    if v.first().is_some_and(|x| x & 0x80 != 0) {
        v.insert(0, 0);
    }
    tlv(0x02, &v)
}

fn alg() -> Vec<u8> {
    tlv(0x30, &tlv(0x06, ECDSA_SHA256))
}

fn name(cn: &str) -> Vec<u8> {
    tlv(0x30, &tlv(0x31, &tlv(0x30, &[tlv(0x06, &[0x55, 0x04, 0x03]), tlv(0x0c, cn.as_bytes())].concat())))
}

fn ext(oid: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut body = tlv(0x06, oid);
    if critical {
        body.extend(tlv(0x01, &[0xff]));
    }
    body.extend(tlv(0x04, value));
    tlv(0x30, &body)
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn clock(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    (y, m, d, t / 3600, t / 60 % 60, t % 60)
}

/// UTCTime of a time in seconds.
fn utc_time(secs: i64) -> Vec<u8> {
    let (y, m, d, h, mi, s) = clock(secs);
    tlv(0x17, format!("{:02}{m:02}{d:02}{h:02}{mi:02}{s:02}Z", y % 100).as_bytes())
}

/// RFC 3339 UTC with whole seconds, as the relay directory wants it.
fn rfc3339(secs: i64) -> String {
    let (y, m, d, h, mi, s) = clock(secs);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn sha256(data: &[u8]) -> Vec<u8> {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, data).as_ref().to_vec()
}

fn base64(data: &[u8], url: bool) -> String {
    let table: &[u8] = if url { b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_" } else { b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/" };
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(table[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else if !url {
                out.push('=');
            }
        }
    }
    out
}

fn pem(label: &str, der: &[u8]) -> String {
    let b = base64(der, false);
    let lines: Vec<&str> = b.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

struct Key {
    pair: EcdsaKeyPair,
    pkcs8: Vec<u8>,
    spki: Vec<u8>,
}

impl Key {
    fn new() -> Key {
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new()).unwrap().as_ref().to_vec();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &pkcs8).unwrap();
        let mut spki = SPKI_PREFIX.to_vec();
        spki.extend_from_slice(pair.public_key().as_ref());
        Key { pair, pkcs8, spki }
    }

    /// An ECDSA P-256 SHA-256 signature (DER).
    fn sign(&self, data: &[u8]) -> Vec<u8> {
        self.pair.sign(&SystemRandom::new(), data).unwrap().as_ref().to_vec()
    }

    fn signed(&self, tbs: Vec<u8>) -> Vec<u8> {
        let sig = self.sign(&tbs);
        tlv(0x30, &[tbs, alg(), tlv(0x03, &[&[0u8][..], &sig].concat())].concat())
    }

    fn id(&self) -> Vec<u8> {
        sha256(&self.spki)[..20].to_vec()
    }

    /// The relay directory's pin: base64url (no padding) SHA-256 of the SubjectPublicKeyInfo.
    fn pin(&self) -> String {
        base64(&sha256(&self.spki), true)
    }
}

/// The organization root: signs every certificate of the drill and the relay directories.
struct Ca {
    key: Key,
    cn: String,
    der: Vec<u8>,
}

impl Ca {
    fn new(cn: &str) -> Ca {
        let key = Key::new();
        let now = now_s();
        let exts = [
            ext(&[0x55, 0x1d, 0x13], true, &tlv(0x30, &tlv(0x01, &[0xff]))),
            ext(&[0x55, 0x1d, 0x0f], true, &tlv(0x03, &[0x01, 0x06])),
            ext(&[0x55, 0x1d, 0x0e], false, &tlv(0x04, &key.id())),
        ]
        .concat();
        let tbs = tlv(0x30, &[tlv(0xa0, &int(&[2])), int(&[1]), alg(), name(cn), tlv(0x30, &[utc_time(now - 86_400), utc_time(now + 365 * 86_400)].concat()), name(cn), key.spki.clone(), tlv(0xa3, &tlv(0x30, &exts))].concat());
        let der = key.signed(tbs);
        Ca { key, cn: cn.to_string(), der }
    }

    /// A leaf for `key`: `cn`, an optional email, SAN URIs and DNS names; clientAuth when `client`, else serverAuth.
    fn leaf(&self, serial: &[u8], cn: &str, email: Option<&str>, uris: &[&str], dns: &[&str], key: &Key, client: bool) -> Vec<u8> {
        let now = now_s();
        let mut san: Vec<u8> = Vec::new();
        if let Some(e) = email {
            san.extend(tlv(0x81, e.as_bytes()));
        }
        for u in uris {
            san.extend(tlv(0x86, u.as_bytes()));
        }
        for d in dns {
            san.extend(tlv(0x82, d.as_bytes()));
        }
        let eku: &[u8] = if client { &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02] } else { &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01] };
        let mut exts = vec![
            ext(&[0x55, 0x1d, 0x13], true, &tlv(0x30, &[])),
            ext(&[0x55, 0x1d, 0x0f], true, &tlv(0x03, &[0x07, 0x80])),
            ext(&[0x55, 0x1d, 0x25], false, &tlv(0x30, &tlv(0x06, eku))),
            ext(&[0x55, 0x1d, 0x23], false, &tlv(0x30, &tlv(0x80, &self.key.id()))),
        ];
        if !san.is_empty() {
            exts.push(ext(&[0x55, 0x1d, 0x11], false, &tlv(0x30, &san)));
        }
        let validity = tlv(0x30, &[utc_time(now - 3600), utc_time(now + 90 * 86_400)].concat());
        let tbs = tlv(0x30, &[tlv(0xa0, &int(&[2])), int(serial), alg(), name(&self.cn), validity, name(cn), key.spki.clone(), tlv(0xa3, &tlv(0x30, &exts.concat()))].concat());
        self.key.signed(tbs)
    }
}

// ── the signed relay directories ─────────────────────────────────────────────────────────────────────────

/// CE-1 canonical JSON (keys sorted, compact); the directories hold only strings and whole numbers.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", serde_json::to_string(k).unwrap(), canonical(&o[k.as_str()]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

fn lp(fields: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        out.extend_from_slice(&(f.len() as u32).to_be_bytes());
        out.extend_from_slice(f);
    }
    out
}

/// The wire `{directory, sig}`: the root's signature over `lp(label) || lp(canonical(directory))`.
fn signed_directory(ca: &Ca, label: &str, directory: Value) -> Value {
    let sig = ca.key.sign(&lp(&[label.as_bytes(), canonical(&directory).as_bytes()]));
    json!({"directory": directory, "sig": base64(&sig, false)})
}

// ── HTTPS with a client certificate ──────────────────────────────────────────────────────────────────────

fn tls_client(ca_der: &[u8], cert: &[u8], pkcs8: &[u8]) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(ca_der.to_vec())).unwrap();
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_client_auth_cert(vec![CertificateDer::from(cert.to_vec())], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.to_vec())))
        .unwrap();
    Arc::new(cfg)
}

/// One request on a fresh connection (like the Hub): the status and the JSON body (Null when empty).
fn https(cfg: &Arc<rustls::ClientConfig>, server: &str, port: u16, method: &str, target: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
    let tcp = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)).map_err(|e| e.to_string())?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(10)));
    let sni = ServerName::try_from(server.to_string()).map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(cfg.clone(), sni).map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, tcp);
    let data = body.map(Value::to_string).unwrap_or_default();
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: {server}:{port}\r\nAccept-Encoding: identity\r\nConnection: close\r\n");
    if body.is_some() {
        req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", data.len()));
    }
    req.push_str("\r\n");
    req.push_str(&data);
    tls.write_all(req.as_bytes()).and_then(|()| tls.flush()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    if let Err(e) = tls.read_to_end(&mut raw) {
        // a server that closes without close_notify after the whole answer
        if raw.is_empty() || e.kind() != std::io::ErrorKind::UnexpectedEof {
            return Err(e.to_string());
        }
    }
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer head")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut body = raw[split + 4..].to_vec();
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or("no status")?;
    let header = |k: &str| head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(n, _)| n.trim().eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string()));
    if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        body = unchunk(&body)?;
    } else if let Some(n) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.truncate(n);
    }
    if body.is_empty() {
        return Ok((status, Value::Null));
    }
    Ok((status, serde_json::from_slice(&body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()))))
}

fn unchunk(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let eol = data.windows(2).position(|w| w == b"\r\n").ok_or("a cut chunk")?;
        let size = usize::from_str_radix(String::from_utf8_lossy(&data[..eol]).split(';').next().unwrap_or("").trim(), 16).map_err(|e| e.to_string())?;
        data = &data[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        out.extend_from_slice(data.get(..size).ok_or("a cut chunk")?);
        data = data.get(size + 2..).ok_or("a cut chunk")?;
    }
}

/// A CE-1 envelope the relay accepts for a direct message: its shape and sizes only (the relay never reads the
/// ciphertext or judges the signature).
fn envelope(counter: u64) -> Value {
    json!({"v": 1, "d": DEVICE, "sr": DEVICE_SERIAL_HEX, "e": 1, "c": counter, "pe": 0, "pc": 0, "k": "post", "r": "", "s": 1,
           "t": "", "q": "", "a": false, "ls": 0, "lh": ZERO_HASH, "n": base64(&[7u8; 12], false), "x": base64(&[9u8; 272], false), "g": base64(&[5u8; 64], false)})
}

// ── the relay processes ──────────────────────────────────────────────────────────────────────────────────

/// A secret file: on Unix open to its owner alone, as the relay requires for keys and the witness file.
fn write_private(path: &Path, data: &[u8]) {
    std::fs::write(path, data).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

struct Proc {
    id: String,
    port: u16,
    config: PathBuf,
    log: PathBuf,
    child: Option<Child>,
}

impl Proc {
    fn spawn(&mut self) {
        let log = std::fs::OpenOptions::new().create(true).append(true).open(&self.log).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_lucid-relay"))
            .args(["meet", "--config"])
            .arg(&self.config)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap_or_else(|e| panic!("cannot start relay {}: {e}", self.id));
        self.child = Some(child);
    }

    /// kill -9.
    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// systemd's restart: a relay that exits 0 (it takes a new role) starts again; any other exit fails the drill.
    fn supervise(&mut self) {
        let Some(c) = &mut self.child else { return };
        if let Ok(Some(status)) = c.try_wait() {
            self.child = None;
            assert!(status.success(), "relay {} exited with {status}:\n{}", self.id, tail(&self.log));
            self.spawn();
        }
    }
}

struct Lab {
    root: PathBuf,
    procs: Vec<Proc>,
    /// The device's TLS client.
    device: Arc<rustls::ClientConfig>,
    /// Each node's relay-client certificate as a TLS client (asks the other nodes' mesh routes).
    relay: BTreeMap<String, Arc<rustls::ClientConfig>>,
}

impl Drop for Lab {
    fn drop(&mut self) {
        for p in &mut self.procs {
            p.kill();
        }
        // a failed drill keeps the three relay logs: the assertion names the symptom, the logs the cause
        if std::thread::panicking() {
            let kept = self.root.with_extension("logs");
            if std::fs::create_dir_all(&kept).is_ok() {
                for p in &self.procs {
                    let _ = std::fs::copy(&p.log, kept.join(format!("{}.log", p.id)));
                }
                eprintln!("the relay logs are kept in {}", kept.display());
            }
        }
        // a killed process's files can stay open a moment on Windows
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.root).is_ok() || !self.root.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

fn free_ports(n: usize) -> Vec<u16> {
    let held: Vec<TcpListener> = (0..n).map(|_| TcpListener::bind("127.0.0.1:0").unwrap()).collect();
    held.iter().map(|l| l.local_addr().unwrap().port()).collect()
}

impl Lab {
    fn new() -> Lab {
        let ca = Ca::new("Lucid Meet Drill CA");
        let device_key = Key::new();
        let device_uri = format!("urn:lucid-meet:device:{DEVICE}");
        let device = ca.leaf(&DEVICE_SERIAL, "Ann Drill", Some(WRITER), &[device_uri.as_str()], &[], &device_key, true);
        let root = std::env::temp_dir().join(format!("lucid-mesh-drill-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&root).unwrap();
        // from here every exit path, panics included, kills the relays and removes the folder (Drop)
        let mut lab = Lab { root: root.clone(), procs: Vec::new(), device: tls_client(&ca.der, &device, &device_key.pkcs8), relay: BTreeMap::new() };
        let ca_file = root.join("ca.crt");
        std::fs::write(&ca_file, pem("CERTIFICATE", &ca.der)).unwrap();
        // one server certificate for the three names (the mesh dials `server` at `address`)
        let server_key = Key::new();
        let names: Vec<String> = NODES.iter().map(|(id, _)| format!("{id}.mesh.test")).collect();
        let server = ca.leaf(&[0x10], &names[0], None, &[], &names.iter().map(String::as_str).collect::<Vec<_>>(), &server_key, false);
        std::fs::write(root.join("server.crt"), pem("CERTIFICATE", &server)).unwrap();
        write_private(&root.join("server.key"), pem("PRIVATE KEY", &server_key.pkcs8).as_bytes());
        let ports = free_ports(NODES.len());
        let witness_dir = root.join("witness");
        std::fs::create_dir_all(&witness_dir).unwrap();
        let lease = witness_dir.join("lease.json");
        let witness_url = root.join("witness.url");
        write_private(&witness_url, format!("file:///{}", lease.display().to_string().replace('\\', "/").trim_start_matches('/')).as_bytes());
        let mut pins = Vec::new();
        for (i, (id, _)) in NODES.iter().enumerate() {
            let key = Key::new();
            let cert = ca.leaf(&[0x20 + i as u8], "Lucid Meet Relay", None, &[RELAY_URI], &[], &key, true);
            std::fs::write(root.join(format!("{id}-client.crt")), pem("CERTIFICATE", &cert)).unwrap();
            write_private(&root.join(format!("{id}-client.key")), pem("PRIVATE KEY", &key.pkcs8).as_bytes());
            lab.relay.insert(id.to_string(), tls_client(&ca.der, &cert, &key.pkcs8));
            pins.push(key.pin());
        }
        let now = now_s();
        let node = |i: usize, v2: bool| {
            let (id, priority) = NODES[i];
            let mut n = json!({"id": id, "server": format!("{id}.mesh.test"), "port": ports[i], "address": "127.0.0.1", "region": "lab", "priority": priority});
            if v2 {
                n["spki_sha256"] = json!(pins[i]);
            }
            n
        };
        let directory = |v: u64| {
            json!({"v": v, "typ": "lucid-meet-relay-directory", "cluster": CLUSTER, "version": 1, "issued": rfc3339(now - 3600), "expires": rfc3339(now + 300 * 86_400),
                   "nodes": (0..NODES.len()).map(|i| node(i, v == 2)).collect::<Vec<_>>()})
        };
        let v2 = signed_directory(&ca, "lucid-meet-relay-directory-v2", directory(2));
        let v1 = signed_directory(&ca, "lucid-meet-relay-directory-v1", directory(1));
        // A Meeting Hub state from before the license gate (people with a device record): every node gets the 2-day
        // upgrade period at its first start, so whichever coordinates serves without a license. The replicas'
        // copies are moved aside when they bootstrap from the founder.
        let seen = now as f64;
        let mut people = serde_json::Map::new();
        people.insert(WRITER.into(), json!({"name": "Ann Drill", "last_seen": seen, "devices": {DEVICE: {"label": "Ann PC", "last_seen": seen, "added": seen}}}));
        for (k, r) in RECIPIENTS.iter().enumerate() {
            people.insert(r.to_string(), json!({"name": format!("Recipient {k}"), "last_seen": seen, "devices": {(format!("{k:016x}")): {"label": "PC", "last_seen": seen, "added": seen}}}));
        }
        let seed = json!({"v": 2, "directory": people});
        let secret = base64(&sha256(root.display().to_string().as_bytes()), false);
        std::fs::write(root.join("turn.secret"), format!("{secret}\n")).unwrap();
        for (i, (id, _)) in NODES.iter().enumerate() {
            let state = root.join(format!("{id}-state"));
            std::fs::create_dir_all(&state).unwrap();
            std::fs::write(state.join("relays-v2.json"), format!("{v2}\n")).unwrap();
            std::fs::write(state.join("relays.json"), format!("{v1}\n")).unwrap();
            std::fs::write(state.join("state.json"), seed.to_string()).unwrap();
            let path = |f: &str| root.join(f).display().to_string();
            // read at the first start only: `a` founds the mesh
            let role = if *id == "a" { "active" } else { "standby" };
            let cfg = json!({
                "host": "127.0.0.1", "port": ports[i], "cert": path("server.crt"), "key": path("server.key"),
                "client_ca": ca_file.display().to_string(), "crl": "", "turn_secret_file": path("turn.secret"),
                "turn_host": "turn.test", "turn_host_public": "turn.public.test", "stun_urls": ["stun:stun.test:3478"],
                "state_dir": state.display().to_string(), "admins": [WRITER], "history_hours": 168, "mail_days": 30,
                "cluster": {"mode": "mesh", "id": CLUSTER, "node": id, "role": role,
                            "client_cert": path(&format!("{id}-client.crt")), "client_key": path(&format!("{id}-client.key")),
                            "witness_file": witness_url.display().to_string(), "lease_s": LEASE_S, "promote_after_s": PROMOTE_AFTER_S, "auto_promote": true}
            });
            let config = root.join(format!("{id}-relay.json"));
            std::fs::write(&config, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
            lab.procs.push(Proc { id: id.to_string(), port: ports[i], config, log: root.join(format!("{id}.log")), child: None });
        }
        lab
    }

    fn proc(&mut self, id: &str) -> &mut Proc {
        self.procs.iter_mut().find(|p| p.id == id).unwrap_or_else(|| panic!("no relay {id}"))
    }

    fn port(&self, id: &str) -> u16 {
        self.procs.iter().find(|p| p.id == id).map(|p| p.port).unwrap()
    }

    fn call(&self, node: &str, as_: &Arc<rustls::ClientConfig>, method: &str, target: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        https(as_, &format!("{node}.mesh.test"), self.port(node), method, target, body)
    }

    /// `/healthz`: role and epoch, None when the node does not answer.
    fn health(&self, node: &str) -> Option<(String, u64)> {
        match self.call(node, &self.device, "GET", "/healthz", None) {
            Ok((200, v)) => Some((v["role"].as_str().unwrap_or("").to_string(), v["epoch"].as_u64().unwrap_or(0))),
            _ => None,
        }
    }

    /// `node`'s mesh status, asked with the relay-client certificate of another node.
    fn mesh_status(&self, node: &str) -> Option<Value> {
        let asker = NODES.iter().map(|(id, _)| *id).find(|id| *id != node).unwrap();
        match self.call(node, &self.relay[asker], "GET", "/v1/mesh/status", None) {
            Ok((200, v)) => Some(v),
            _ => None,
        }
    }

    fn coordinator(&self) -> Option<(String, u64)> {
        NODES.iter().find_map(|(id, _)| self.health(id).filter(|(role, _)| role == "active").map(|(_, epoch)| (id.to_string(), epoch)))
    }

    /// `node` is a replica of `coord` at `epoch` holding everything `coord` has.
    fn rejoined(&self, node: &str, coord: &str, epoch: u64) -> bool {
        self.health(node).is_some_and(|(role, e)| role == "standby" && e == epoch)
            && self.mesh_status(node).is_some_and(|s| s["caughtUp"] == json!(true) && s["coordinator"].as_str() == Some(coord))
    }

    fn wait_listening(&self, id: &str, most: Duration) {
        let p = self.procs.iter().find(|p| p.id == id).unwrap();
        let want = format!("listening on 127.0.0.1:{}", p.port);
        let until = Instant::now() + most;
        while Instant::now() < until {
            if std::fs::read_to_string(&p.log).unwrap_or_default().contains(&want) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("relay {id} did not start listening:\n{}", tail(&p.log));
    }

    fn supervise(&mut self) {
        for p in &mut self.procs {
            p.supervise();
        }
    }

    /// The client posts every 200 ms (the relays supervised in between) until `done` gives a value or `most` passes.
    fn drive_until<T>(&mut self, client: &mut Client, most: Duration, mut done: impl FnMut(&Lab) -> Option<T>) -> Option<(T, Duration)> {
        let start = Instant::now();
        let mut next = start;
        while start.elapsed() < most {
            self.supervise();
            if let Some(v) = done(self) {
                return Some((v, start.elapsed()));
            }
            if client.posting {
                client.post_once(self);
            }
            next += POST_EVERY;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        None
    }

    fn drive(&mut self, client: &mut Client, d: Duration) {
        self.drive_until(client, d, |_| None::<()>);
    }

    /// Every message of `ids` is in its conversation's history on `node` (the coordinator), each once.
    fn assert_readable(&self, node: &str, ids: &[String]) {
        let (status, hello) = self.call(node, &self.device, "POST", "/v1/hello", Some(&json!({}))).unwrap_or_else(|e| panic!("{node}: {e}"));
        assert_eq!(status, 200, "{node} answered hello: {hello}");
        let session = hello["session"].as_str().unwrap().to_string();
        let mut held: HashMap<String, usize> = HashMap::new();
        for r in RECIPIENTS {
            let target = format!("/v1/dm/history?session={session}&with={r}&after=0&limit={HISTORY_MAX}");
            let (status, v) = self.call(node, &self.device, "GET", &target, None).unwrap_or_else(|e| panic!("{node}: {e}"));
            assert_eq!(status, 200, "{node} answered the history of {r}: {v}");
            let msgs = v["messages"].as_array().cloned().unwrap_or_default();
            assert!(msgs.len() < HISTORY_MAX, "the conversation with {r} outgrew one history page");
            for m in msgs {
                *held.entry(m["id"].as_str().unwrap_or("").to_string()).or_insert(0) += 1;
            }
        }
        let missing: Vec<&String> = ids.iter().filter(|id| !held.contains_key(*id)).collect();
        assert!(missing.is_empty(), "{node} lost {} acknowledged messages: {missing:?}", missing.len());
        let twice: Vec<&String> = held.iter().filter(|(_, n)| **n > 1).map(|(id, _)| id).collect();
        assert!(twice.is_empty(), "{node} holds messages twice: {twice:?}");
    }
}

struct Ack {
    id: String,
    at: Instant,
}

/// One device with RelaySelector's rules: the node an answer names as `active` first, a `standby` answer rests that
/// node 5 s, a connection error marks it down 2 s; a session per node.
struct Client {
    posting: bool,
    target: String,
    sessions: HashMap<String, String>,
    rest: HashMap<String, Instant>,
    n: u64,
    nonce: u64,
    acks: Vec<Ack>,
}

impl Client {
    fn new() -> Client {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64;
        Client { posting: true, target: "a".into(), sessions: HashMap::new(), rest: HashMap::new(), n: 0, nonce, acks: Vec::new() }
    }

    fn resting(&self, node: &str) -> bool {
        self.rest.get(node).is_some_and(|until| *until > Instant::now())
    }

    fn rest_and_move(&mut self, node: &str, d: Duration) {
        self.rest.insert(node.to_string(), Instant::now() + d);
        self.sessions.remove(node);
        let at = NODES.iter().position(|(id, _)| *id == node).unwrap_or(0);
        for k in 1..=NODES.len() {
            let id = NODES[(at + k) % NODES.len()].0;
            if !self.resting(id) {
                self.target = id.to_string();
                return;
            }
        }
    }

    fn follow(&mut self, node: &str, answer: &Value) {
        match answer["active"].as_str().filter(|a| *a != node && !self.resting(a)) {
            Some(a) => self.target = a.to_string(),
            None => self.rest_and_move(node, Duration::from_secs(5)),
        }
    }

    fn post_once(&mut self, lab: &Lab) {
        if self.resting(&self.target) {
            match NODES.iter().map(|(id, _)| *id).find(|id| !self.resting(id)) {
                Some(id) => self.target = id.to_string(),
                None => return,
            }
        }
        let node = self.target.clone();
        let session = match self.sessions.get(&node) {
            Some(s) => s.clone(),
            None => match lab.call(&node, &lab.device, "POST", "/v1/hello", Some(&json!({}))) {
                Ok((200, v)) => {
                    let s = v["session"].as_str().unwrap_or_default().to_string();
                    self.sessions.insert(node.clone(), s.clone());
                    s
                }
                Ok((503, v)) => return self.follow(&node, &v),
                Ok(_) => return self.rest_and_move(&node, Duration::from_secs(1)),
                Err(_) => return self.rest_and_move(&node, Duration::from_secs(2)),
            },
        };
        self.n += 1;
        let id = format!("{:016x}{:016x}", self.nonce, self.n);
        let to = RECIPIENTS[(self.n % RECIPIENTS.len() as u64) as usize];
        let body = json!({"session": session, "to": to, "id": id, "enc": envelope(self.n)});
        match lab.call(&node, &lab.device, "POST", "/v1/dm", Some(&body)) {
            Ok((200, _)) => self.acks.push(Ack { id, at: Instant::now() }),
            Ok((503, v)) => {
                self.sessions.remove(&node);
                self.follow(&node, &v);
            }
            Ok(_) => {
                self.sessions.remove(&node);
            }
            Err(_) => self.rest_and_move(&node, Duration::from_secs(2)),
        }
    }

    /// The ids of the messages acknowledged at or before `at`.
    fn acked_by(&self, at: Instant) -> Vec<String> {
        self.acks.iter().filter(|a| a.at <= at).map(|a| a.id.clone()).collect()
    }
}

#[test]
#[ignore]
fn three_relays_lose_no_write_acknowledged_before_the_lease_window_when_any_one_is_killed() {
    let mut lab = Lab::new();
    lab.proc("a").spawn();
    lab.wait_listening("a", Duration::from_secs(60));
    for id in ["b", "c"] {
        lab.proc(id).spawn();
        lab.wait_listening(id, Duration::from_secs(60));
    }
    let mut client = Client::new();
    let formed = lab.drive_until(&mut client, Duration::from_secs(90), |lab| (lab.rejoined("b", "a", 1) && lab.rejoined("c", "a", 1)).then_some(()));
    assert!(formed.is_some(), "b and c did not bootstrap from a:\n{}\n{}", tail(&lab.root.join("b.log")), tail(&lab.root.join("c.log")));
    lab.drive(&mut client, Duration::from_secs(20));

    // the coordinator, kill -9
    let (old, old_epoch) = lab.coordinator().expect("a coordinator");
    let killed = Instant::now();
    lab.proc(&old).kill();
    let window = Duration::from_secs(PROMOTE_AFTER_S + 2 * LEASE_S + 15);
    let found = lab.drive_until(&mut client, window, |lab| NODES.iter().find_map(|(id, _)| (*id != old).then(|| lab.health(id)).flatten().filter(|(role, e)| role == "active" && *e > old_epoch).map(|(_, e)| (id.to_string(), e))));
    let ((coord, epoch), took) = found.unwrap_or_else(|| panic!("no replica took over within {window:?} of the kill"));
    assert!(took <= window, "{coord} took over {took:?} after the kill");
    // a client that rested every node while none served finds the new coordinator within its 5 s rests
    lab.drive(&mut client, Duration::from_secs(10));
    let due = client.acked_by(killed - Duration::from_secs(LEASE_S));
    assert!(due.len() >= 20, "only {} messages were acknowledged before the lease window", due.len());
    lab.assert_readable(&coord, &due);
    assert!(client.acks.iter().any(|a| a.at > killed + took), "the client found the new coordinator");

    // the killed node starts again: it steps down (exit 0, started again) and rejoins as a replica
    lab.proc(&old).spawn();
    let back = lab.drive_until(&mut client, Duration::from_secs(90), |lab| lab.rejoined(&old, &coord, epoch).then_some(()));
    assert!(back.is_some(), "{old} did not rejoin as a replica of {coord}:\n{}", tail(&lab.root.join(format!("{old}.log"))));

    // a replica, kill -9: the coordinator keeps serving on a majority and loses nothing
    let replica = NODES.iter().map(|(id, _)| *id).find(|id| *id != coord).unwrap().to_string();
    let from = client.acks.len();
    let killed = Instant::now();
    lab.proc(&replica).kill();
    let mut answered = 0;
    let lost = lab.drive_until(&mut client, Duration::from_secs(20), |lab| match lab.health(&coord) {
        Some((role, e)) if role == "active" && e == epoch => {
            answered += 1;
            None
        }
        Some(other) => Some(other),
        None => None,
    });
    assert!(lost.is_none(), "{coord} stopped coordinating with {replica} down: {lost:?}");
    assert!(answered > 0, "{coord} did not answer");
    assert!(client.acks.iter().any(|a| a.at > killed + Duration::from_secs(1)), "{coord} kept taking writes with {replica} down");
    lab.proc(&replica).spawn();
    let back = lab.drive_until(&mut client, Duration::from_secs(90), |lab| lab.rejoined(&replica, &coord, epoch).then_some(()));
    assert!(back.is_some(), "{replica} did not rejoin:\n{}", tail(&lab.root.join(format!("{replica}.log"))));
    lab.drive(&mut client, Duration::from_secs(5));
    client.posting = false;
    // the last saves (every 2 s) reach the log before the reads
    lab.drive(&mut client, Duration::from_secs(3));
    assert_eq!(lab.coordinator(), Some((coord.clone(), epoch)), "no other takeover happened");
    let since: Vec<String> = client.acks[from..].iter().map(|a| a.id.clone()).collect();
    assert!(!since.is_empty());
    lab.assert_readable(&coord, &since);
    lab.assert_readable(&coord, &due);
}
