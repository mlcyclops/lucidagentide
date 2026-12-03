// SC-1c wire contract section 6: relay time checkpoints. The active relay signs `{v, typ, cluster, relay, server,
// seq, t, cert, chain}` with its server key (relay.key, P-256 only) under the label CHECKPOINT at start and every
// CP_EVERY_MS; `seq` is per node in state_dir/meet-time-checkpoint.json (never replicated). Hello answers carry the
// current checkpoint and inbox polls carry it when the device's newest (`cpt`) is a minute old. The server names of
// every relay directory this relay accepted are kept (ext["ownnet_time"].servers) for the upload route's 6.3 rule 3.
// A child module of meet_hub: it shares the one lock.

use super::*;
use crate::meet_ownnet::{self as on, CP_EVERY_MS};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

/// Per node, in the state folder: `{"seq": n}`.
pub const SEQ_FILE: &str = "meet-time-checkpoint.json";
/// 6.1: what the Admin Console shows when the relay key cannot sign checkpoints.
pub const NOT_P256: &str = "This relay cannot sign time checkpoints: its certificate key is not P-256. Messages sent over the own network cannot be time-checked.";
const TYP: &str = "lucid-meet-time-checkpoint";
/// Checkpoints minted here that the upload route also knows without a device sending them (a day of them).
const MINTED_KEEP: usize = 1440;
/// Server names kept from accepted directories (16 nodes a version).
const SERVERS_MAX: usize = 1024;
const EXT: &str = "ownnet_time";

/// In memory: the signing key, the certificate it goes with, and the checkpoints minted since start.
#[derive(Default)]
pub struct Ont {
    key: Option<EcdsaKeyPair>,
    cert: String,
    chain: Vec<Value>,
    dns: Vec<String>,
    state_dir: String,
    node: String,
    seq: i64,
    minted: VecDeque<Value>,
}

/// The relay certificate file: the leaf (base64 DER), up to 2 intermediates after it, and the leaf's DNS names.
fn cert_parts(path: &str) -> Result<(String, Vec<Value>, Vec<String>), String> {
    let text = crate::meet_tls::read_bytes(std::path::Path::new(path));
    let blocks = pem_blocks(&text, "CERTIFICATE");
    let Some((_, leaf)) = blocks.first() else { return Err("the relay certificate does not read".into()) };
    let dns = Cert::from_der(leaf).map(|c| c.names.dns.iter().map(|d| d.trim().to_lowercase()).collect()).unwrap_or_default();
    let chain = blocks.iter().skip(1).take(2).map(|(_, der)| Value::from(pj::b64(der))).collect();
    Ok((pj::b64(leaf), chain, dns))
}

/// The relay key as a P-256 signer (None with why when it is not one).
fn p256_key(path: &str) -> Result<EcdsaKeyPair, String> {
    let text = crate::meet_tls::read_bytes(std::path::Path::new(path));
    let der = ["PRIVATE KEY", "EC PRIVATE KEY"].iter().find_map(|label| pem_blocks(&text, label).into_iter().next().map(|(_, der)| der));
    let Some(der) = der else { return Err("the relay key does not read".into()) };
    EcdsaKeyPair::from_private_key_der(&ECDSA_P256_SHA256_ASN1_SIGNING, &der).map_err(|_| NOT_P256.to_string())
}

/// The held directory (`{cluster, nodes}`), when the state folder has one.
fn directory(state_dir: &str) -> Option<Value> {
    if state_dir.is_empty() {
        return None;
    }
    let held = crate::meet_relays::get(std::path::Path::new(state_dir));
    held.get("directory").and_then(|w| w.get("directory")).filter(|d| d.is_object()).cloned()
}

fn read_seq(state_dir: &str) -> i64 {
    if state_dir.is_empty() {
        return 0;
    }
    let text = crate::meet_tls::read_bytes(&std::path::Path::new(state_dir).join(SEQ_FILE));
    serde_json::from_slice::<Value>(&text).ok().and_then(|v| v.get("seq").and_then(Value::as_i64)).filter(|n| (0..=ce_max()).contains(n)).unwrap_or(0)
}

const fn ce_max() -> i64 {
    (1 << 53) - 1
}

impl State {
    /// _wave3 configure: the key and certificate the checkpoints are signed with, and the node's persisted `seq`.
    /// A key that is not P-256 is not an error: the relay runs and mints none (6.1).
    pub(super) fn ont_configure(&mut self, s: &m::Settings) -> Result<(), String> {
        let mut ont = Ont { state_dir: s.state_dir.clone(), node: s.cluster.as_ref().map(|k| k.node.clone()).unwrap_or_default(), ..Ont::default() };
        ont.seq = read_seq(&s.state_dir);
        match (cert_parts(&s.cert), p256_key(&s.key)) {
            (Ok((cert, chain, dns)), Ok(key)) => {
                ont.cert = cert;
                ont.chain = chain;
                ont.dns = dns;
                ont.key = Some(key);
            }
            // 6.1: the relay runs and mints none; the log says why (NOT_P256 for a key that is not P-256)
            (Err(why), _) | (_, Err(why)) => log_warn(&format!("ownnet.checkpoint off why={}", kv(&why))),
        }
        self.ont = ont;
        Ok(())
    }

    /// The server name checkpoints carry: this node's `server` in the held directory, else the certificate's first DNS
    /// name.
    fn ont_server(&self, dir: Option<&Value>) -> String {
        let node = dir.and_then(|d| d.get("nodes")).and_then(Value::as_array).into_iter().flatten().find(|n| !self.ont.node.is_empty() && n.get("id").and_then(Value::as_str) == Some(self.ont.node.as_str()));
        match node.and_then(|n| n.get("server")).and_then(Value::as_str) {
            Some(server) => server.to_string(),
            None => self.ont.dns.first().cloned().unwrap_or_default(),
        }
    }

    /// Remembers the server names of the held directory (6.3 rule 3: every directory version accepted).
    fn ont_note_directory(&mut self, dir: Option<&Value>) {
        let names: Vec<String> = dir.and_then(|d| d.get("nodes")).and_then(Value::as_array).into_iter().flatten().filter_map(|n| n.get("server").and_then(Value::as_str)).map(str::to_string).collect();
        if names.is_empty() {
            return;
        }
        let kept = obj_mut(&mut self.ext, EXT);
        let list = list_mut(kept, "servers");
        let mut changed = false;
        for name in names {
            if list.len() < SERVERS_MAX && !list.iter().any(|v| v.as_str() == Some(name.as_str())) {
                list.push(Value::from(name));
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
        }
    }

    /// Mints the next checkpoint (None when this relay cannot sign).
    fn ont_mint(&mut self, now_ms: i64) -> Option<Value> {
        self.ont.key.as_ref()?;
        let dir = directory(&self.ont.state_dir);
        self.ont_note_directory(dir.as_ref());
        let cluster = dir.as_ref().and_then(|d| d.get("cluster")).and_then(Value::as_str).unwrap_or("").to_string();
        let relay = if dir.is_some() { self.ont.node.clone() } else { String::new() };
        let server = self.ont_server(dir.as_ref());
        let seq = self.ont.seq + 1;
        let unsigned = serde_json::json!({"v": 1, "typ": TYP, "cluster": cluster, "relay": relay, "server": server, "seq": seq, "t": now_ms, "cert": self.ont.cert, "chain": self.ont.chain});
        let signed = on::signed_bytes(on::CHECKPOINT, &unsigned).ok()?;
        let sig = self.ont.key.as_ref()?.sign(&SystemRandom::new(), &signed).ok()?;
        let mut cp = unsigned;
        cp["sig"] = Value::from(pj::b64(sig.as_ref()));
        self.ont.seq = seq;
        if !self.ont.state_dir.is_empty() {
            let path = std::path::Path::new(&self.ont.state_dir).join(SEQ_FILE);
            if let Err(e) = crate::meet_tls::write_atomic(&path, format!("{{\"seq\":{seq}}}\n").as_bytes()) {
                log_warn(&format!("ownnet.checkpoint seq_not_saved why={}", kv(&e.to_string())));
            }
        }
        self.ont.minted.push_back(cp.clone());
        while self.ont.minted.len() > MINTED_KEEP {
            self.ont.minted.pop_front();
        }
        Some(cp)
    }

    /// Every reap while serving (6.2): one checkpoint at start and one every CP_EVERY_MS.
    pub(super) fn ont_tick(&mut self, now_ms: i64) {
        let due = match self.ont.minted.back() {
            None => true,
            Some(cp) => now_ms - cp.get("t").and_then(Value::as_i64).unwrap_or(0) >= CP_EVERY_MS,
        };
        if due {
            self.ont_mint(now_ms);
        }
    }

    /// The current checkpoint, None while this relay mints none.
    pub(super) fn ont_current(&self) -> Option<Value> {
        self.ont.minted.back().cloned()
    }

    /// The checkpoints minted here since start (newest last).
    pub(super) fn ont_held(&self) -> Vec<Value> {
        self.ont.minted.iter().cloned().collect()
    }

    /// 6.3 rule 3: the server of every directory this relay accepted, and its own.
    pub(super) fn ont_servers_held(&self) -> Vec<String> {
        let mut out: Vec<String> = self.ext.get(EXT).and_then(|e| e.get("servers")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let own = self.ont_server(directory(&self.ont.state_dir).as_ref());
        if !own.is_empty() && !out.contains(&own) {
            out.push(own);
        }
        out
    }
}

impl Hub {
    /// 6.2: the checkpoint a hello answer carries (`cpt` None) or an inbox answer carries (only when the current one
    /// is at least CP_EVERY_MS newer than the device's newest, `cpt`). A serving relay without one mints it now, so
    /// the first hello after start already gets one.
    pub fn ont_checkpoint(&self, cpt: Option<i64>) -> Option<Value> {
        let mut st = self.st.lock();
        if st.ont.minted.is_empty() && self.serving() {
            st.ont_mint(crate::codec::now_ms());
        }
        let current = st.ont_current()?;
        match cpt {
            None => Some(current),
            Some(cpt) => (current.get("t").and_then(Value::as_i64).unwrap_or(0) - cpt >= CP_EVERY_MS).then_some(current),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_p384_key_is_not_a_checkpoint_signer() {
        let dir = std::env::temp_dir().join(format!("ont-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let p384 = aws_lc_rs::signature::EcdsaKeyPair::generate_pkcs8(&aws_lc_rs::signature::ECDSA_P384_SHA384_ASN1_SIGNING, &SystemRandom::new()).unwrap();
        let pem = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", pj::b64(p384.as_ref()));
        let path = dir.join("relay.key");
        std::fs::write(&path, pem).unwrap();
        assert_eq!(p256_key(path.to_str().unwrap()).err().as_deref(), Some(NOT_P256));
        let p256 = aws_lc_rs::signature::EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new()).unwrap();
        std::fs::write(&path, format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", pj::b64(p256.as_ref()))).unwrap();
        assert!(p256_key(path.to_str().unwrap()).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_seq_file_survives_and_bad_ones_start_at_zero() {
        let dir = std::env::temp_dir().join(format!("ont-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_str().unwrap();
        assert_eq!(read_seq(d), 0);
        std::fs::write(dir.join(SEQ_FILE), "{\"seq\":418}\n").unwrap();
        assert_eq!(read_seq(d), 418);
        std::fs::write(dir.join(SEQ_FILE), "{\"seq\":-1}").unwrap();
        assert_eq!(read_seq(d), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
