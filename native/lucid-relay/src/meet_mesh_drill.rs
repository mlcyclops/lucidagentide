// MR-2a 10 (docs/multi-relay/plan-mr2a.md): the in-process exit drill. Three mesh nodes `a`, `b`, `c`, each a real
// `Hub` on its own state folder with its `Cluster`, change log and mesh, started in the order `meet.rs` starts a relay
// (Cluster::open, recover_at_start, Hub::new, the coordinator's sink, the witness checked once). They share one v2
// directory signed by the test root, a fake witness on a fake clock, and reach each other through `LocalMeshPeer`.
//
// A driver advances the clock one second at a time and runs what a relay's threads run: a client writing one chat
// message per second on the node it was sent to (following 503 `active` hints), the save tick every 2 s, each
// replica's pull, the probes every tick (every node every 30 s) and the witness round. A node whose witness round
// decides a restart (exit 0) is restarted at once, as systemd does. A killed node is dropped without `close`.
//
// The exit criterion: kill any one node and no write acknowledged at or before `kill - lease_s` is lost.

use crate::console_webauthn::testkit::{test_root_der, test_root_key};
use crate::meet::Settings;
use crate::meet_cluster::testkit::{Blob, FakeWitness};
use crate::meet_cluster::{Answer, Cluster, ClusterSettings, MeshView, Role, Step, Topology};
use crate::meet_console::LinkStats;
use crate::meet_hub::{journal, Hub};
use crate::meet_json::{self as pj, obj, Obj};
use crate::meet_mesh::testkit::{connect, Net};
use crate::meet_mesh::{coordinator_sink, recover_at_start, Mesh};
use crate::meet_tls::testpki::{pem, Ca, Key};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::Signature;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const ID: &str = "emertins-meet";
const LEASE_S: i64 = 10;
const PROMOTE_AFTER_S: i64 = 15;
/// The witness and probe tick of lease_s 10: `max(lease_s / 3, 2)`.
const TICK: i64 = 3;
/// The hub's save tick (`SAVE_EVERY`).
const SAVE_EVERY: i64 = 2;
/// meet_mesh.rs: every node is probed this often, the coordinator every tick.
const PROBE_ALL: i64 = 30;
/// meet_mesh.rs: a failed pull waits this long before the next.
const PULL_RETRY: i64 = 5;
/// `Blob::new` starts its clock here; drill second `t` is clock `T0 + t`.
const T0: f64 = 1000.0;
const CHANNEL: &str = "c-00000000000000d1";
const WRITER: &str = "ann@x";
const PEOPLE: [&str; 2] = ["ben@x", "cy@x"];
/// a, b, c with the plan's priorities; `a` founds the mesh.
const STANDARD: [(&str, u64); 3] = [("a", 10), ("b", 20), ("c", 30)];
/// The coordinator kill times of the repeated drill.
const SEEDS: [u64; 20] = [3, 17, 29, 42, 58, 61, 77, 85, 96, 104, 119, 123, 138, 147, 152, 166, 171, 189, 193, 208];

fn pin(der: &[u8]) -> String {
    crate::codec::b64u(&crate::codec::sha256(&crate::meet_x509::Cert::from_der(der).unwrap().spki))
}

/// One v2 directory with the nodes `(id, pin, priority)`, signed by the test root.
fn directory(nodes: &[(&str, &str, u64)]) -> Value {
    let nodes: Vec<Value> = nodes
        .iter()
        .map(|(id, pin, prio)| json!({"id": id, "server": format!("{id}.emertins.com"), "port": 443, "region": "home", "priority": prio, "spki_sha256": pin}))
        .collect();
    let d = json!({"v": 2, "typ": "lucid-meet-relay-directory", "cluster": ID, "version": 1, "issued": "2026-11-26T04:00:00Z", "expires": "2027-11-26T04:00:00Z", "nodes": nodes});
    let sig: Signature = test_root_key().sign(&crate::meet_relays::signed_bytes_v2(&d).unwrap());
    json!({"directory": d, "sig": pj::b64(sig.to_der().as_bytes())})
}

fn conv(a: &str, b: &str) -> String {
    let mut pair = [a, b];
    pair.sort();
    pair.join(" ")
}

/// Chat message `seq`: two DMs and a channel in turn. (conversation or channel, is a channel, id, message)
fn message(seq: u64) -> (String, bool, String, Obj) {
    let id = format!("m{seq:05}");
    let (now, text) = (pj::now(), format!("message {seq}"));
    if seq % 3 == 2 {
        let m = obj([("id", Value::from(id.clone())), ("channel", Value::from(CHANNEL)), ("from", Value::from(WRITER)), ("ts", Value::from(now)), ("text", Value::from(text))]);
        return (CHANNEL.to_string(), true, id, m);
    }
    let to = PEOPLE[(seq % 3) as usize];
    let m = obj([("id", Value::from(id.clone())), ("from", Value::from(WRITER)), ("to", Value::from(to)), ("ts", Value::from(now)), ("text", Value::from(text))]);
    (conv(WRITER, to), false, id, m)
}

/// How often each message id is in the state on disk (state.json and its journal) of `dir`.
fn held(dir: &Path) -> BTreeMap<String, usize> {
    let state = journal::read_state(dir).unwrap_or_default();
    let mut out = BTreeMap::new();
    for section in ["dms", "channel_messages"] {
        let lists = state.get(section).and_then(Value::as_object);
        for m in lists.into_iter().flat_map(|o| o.values()).filter_map(Value::as_array).flatten() {
            if let Some(id) = m.get("id").and_then(Value::as_str) {
                *out.entry(id.to_string()).or_insert(0) += 1;
            }
        }
    }
    out
}

fn without_mesh(v: Value) -> Obj {
    let mut o = match v {
        Value::Object(o) => o,
        _ => Obj::new(),
    };
    o.shift_remove(journal::MESH_KEY);
    o
}

/// The folders a node moved aside (`state.before-epoch-*`).
fn asides(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("state.before-epoch-")).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// A running node: what one relay process holds.
struct Live {
    hub: Arc<Hub>,
    m: Arc<Mesh>,
    c: Arc<Cluster>,
}

struct Node {
    id: String,
    dir: PathBuf,
    der: Vec<u8>,
    /// Cuts every call this node makes to the others.
    down: Arc<AtomicBool>,
    live: Option<Live>,
    /// The driver runs no pull on this node.
    paused: bool,
    probe_at: i64,
    all_at: Option<i64>,
    pull_at: i64,
}

#[derive(Clone)]
struct Sent {
    id: String,
    at: i64,
}

/// A witness round that decided a restart: who, when, and the role it had (standby: a promotion).
#[derive(Clone)]
struct Exit {
    node: String,
    at: i64,
    was: Role,
}

struct Drill {
    root: PathBuf,
    blob: Arc<Blob>,
    net: Net,
    /// In directory priority order: the order every step visits them.
    nodes: Vec<Node>,
    settings: Settings,
    v2: String,
    /// `Hub::journal_limits(0, compact)`: folds and whole writes as often as the seeds want.
    compact: Option<usize>,
    t: i64,
    writing: bool,
    target: String,
    seq: u64,
    sent: Vec<Sent>,
    exits: Vec<Exit>,
}

impl Drop for Drill {
    fn drop(&mut self) {
        self.net.lock().clear();
        for n in &mut self.nodes {
            n.live = None;
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Drill {
    /// Nodes `(id, priority)`; `a` starts active, the others standby and bootstrap from it.
    fn new(name: &str, spec: &[(&str, u64)], compact: Option<usize>) -> Drill {
        let root = std::env::temp_dir().join(format!("meet-mesh-drill-{name}-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        let ca_path = root.join("client-ca.pem");
        std::fs::write(&ca_path, pem("CERTIFICATE", &test_root_der())).unwrap();
        let settings = Settings { client_ca: ca_path.display().to_string(), ..Settings::default() };
        let ca = Ca::new("Relay Client CA");
        let mut spec = spec.to_vec();
        spec.sort_by_key(|(id, prio)| (*prio, id.to_string()));
        let ders: Vec<Vec<u8>> = spec.iter().enumerate().map(|(i, (id, _))| ca.leaf(&[0x40 + i as u8], &format!("relay-{id}"), None, &[], &Key::new(), true)).collect();
        let pins: Vec<String> = ders.iter().map(|d| pin(d)).collect();
        let wire = directory(&spec.iter().zip(&pins).map(|((id, prio), p)| (*id, p.as_str(), *prio)).collect::<Vec<_>>());
        let mut nodes = Vec::new();
        for ((id, _), der) in spec.iter().zip(ders) {
            let dir = root.join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(crate::meet_relays::V2_FILE), wire.to_string()).unwrap();
            nodes.push(Node { id: id.to_string(), dir, der, down: Arc::new(AtomicBool::new(false)), live: None, paused: false, probe_at: 0, all_at: None, pull_at: 0 });
        }
        let blob = Blob::new(crate::meet_witness::blob_lease_s(LEASE_S as u64) as f64);
        blob.at(T0);
        let net: Net = Arc::new(Mutex::new(HashMap::new()));
        let mut d = Drill { root, blob, net, nodes, settings, v2: wire.to_string(), compact, t: 0, writing: false, target: "a".into(), seq: 0, sent: Vec::new(), exits: Vec::new() };
        let order: Vec<String> = std::iter::once("a".to_string()).chain(d.nodes.iter().map(|n| n.id.clone()).filter(|id| id != "a")).collect();
        for id in order {
            d.boot(&id);
        }
        d
    }

    fn index(&self, id: &str) -> usize {
        self.nodes.iter().position(|n| n.id == id).unwrap_or_else(|| panic!("no node {id}"))
    }

    fn live(&self, id: &str) -> &Live {
        self.nodes[self.index(id)].live.as_ref().unwrap_or_else(|| panic!("the node {id} is not running"))
    }

    fn is_live(&self, id: &str) -> bool {
        self.nodes.iter().any(|n| n.id == id && n.live.is_some())
    }

    fn dir(&self, id: &str) -> PathBuf {
        self.nodes[self.index(id)].dir.clone()
    }

    /// Start a relay process on the node's folder (meet.rs `serve`, then `meet_cluster::start`).
    fn boot(&mut self, id: &str) {
        let i = self.index(id);
        let (dir, der, down) = (self.nodes[i].dir.clone(), self.nodes[i].der.clone(), self.nodes[i].down.clone());
        let cfg = ClusterSettings {
            id: ID.into(),
            node: id.to_string(),
            role: if id == "a" { Role::Active } else { Role::Standby },
            topology: Topology::Mesh,
            client_cert: "/c.crt".into(),
            client_key: "/c.key".into(),
            witness_file: String::new(),
            lease_s: LEASE_S as u64,
            promote_after_s: PROMOTE_AFTER_S as u64,
            auto_promote: true,
        };
        let c = Cluster::open(&cfg, &dir).unwrap_or_else(|e| panic!("{id}: {e}"));
        let b = self.blob.clone();
        c.set_clock(Box::new(move || *b.clock.lock()));
        c.set_client_ca(&self.settings.client_ca);
        let (log, fresh) = recover_at_start(&c, &self.settings).unwrap_or_else(|e| panic!("{id}: {e}"));
        let hub = Arc::new(Hub::new(Some(dir), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new())));
        if let Some(compact) = self.compact {
            hub.journal_limits(0, Some(compact));
        }
        hub.set_cluster(c.clone());
        let m = Mesh::new(&c, log, vec![test_root_der()], connect(self.net.clone(), der, down), hub.mesh_applied(), fresh);
        c.set_mesh(m.clone());
        if c.role() != Role::Standby {
            hub.set_change_sink(coordinator_sink(&m, &c));
        }
        c.set_witness(FakeWitness::new(self.blob.clone()));
        c.hold_until_renewed();
        self.net.lock().insert(id.to_string(), m.clone());
        let n = &mut self.nodes[i];
        n.live = Some(Live { hub, m, c: c.clone() });
        (n.probe_at, n.all_at, n.pull_at) = (self.t, None, self.t);
        // meet_cluster::start: a node that may hold the lease checks the witness once before it answers anyone
        let was = c.role();
        if was != Role::Standby && c.witness_tick(None) == Step::Exit {
            drop(c);
            self.exits.push(Exit { node: id.to_string(), at: self.t, was });
            self.restart(id);
        }
    }

    /// kill -9: no more calls reach it, its hub is dropped without `close`.
    fn kill(&mut self, id: &str) {
        self.net.lock().remove(id);
        let i = self.index(id);
        self.nodes[i].live = None;
    }

    fn restart(&mut self, id: &str) {
        self.kill(id);
        self.boot(id);
    }

    /// The node starts again on an empty folder (a new replica).
    fn wipe(&mut self, id: &str) {
        self.kill(id);
        let dir = self.dir(id);
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::meet_relays::V2_FILE), &self.v2).unwrap();
        self.boot(id);
    }

    /// The node's calls to the others fail and theirs to it (a network cut; clients still reach it).
    fn cut(&mut self, id: &str, cut: bool) {
        let i = self.index(id);
        self.nodes[i].down.store(cut, Ordering::SeqCst);
        let m = self.nodes[i].live.as_ref().map(|l| l.m.clone());
        match (cut, m) {
            (true, _) => {
                self.net.lock().remove(id);
            }
            (false, Some(m)) => {
                self.net.lock().insert(id.to_string(), m);
            }
            (false, None) => {}
        }
    }

    /// The client: one chat message on the node it believes coordinates; a 503 moves it to the node the answer names,
    /// a node that does not answer (or names nobody alive) to the next node.
    fn write_one(&mut self) {
        if !self.is_live(&self.target) {
            self.rotate();
            return;
        }
        let (c, hub) = {
            let l = self.live(&self.target);
            (l.c.clone(), l.hub.clone())
        };
        match c.admit("POST", "/v1/dm") {
            Ok(_admitted) => {
                self.seq += 1;
                let (key, channel, id, msg) = message(self.seq);
                hub.test_post(&key, channel, msg);
                self.sent.push(Sent { id, at: self.t });
            }
            Err((_, body)) => match body.get("active").and_then(Value::as_str).filter(|a| *a != self.target && self.is_live(a)) {
                Some(a) => self.target = a.to_string(),
                None => self.rotate(),
            },
        }
    }

    fn rotate(&mut self) {
        let at = self.nodes.iter().position(|n| n.id == self.target).unwrap_or(0);
        for k in 1..=self.nodes.len() {
            let n = &self.nodes[(at + k) % self.nodes.len()];
            if n.live.is_some() {
                self.target = n.id.clone();
                return;
            }
        }
    }

    /// One second of every running node.
    fn step(&mut self) {
        self.t += 1;
        let t = self.t;
        self.blob.at(T0 + t as f64);
        if self.writing {
            self.write_one();
        }
        if t % SAVE_EVERY == 0 {
            for l in self.nodes.iter().filter_map(|n| n.live.as_ref()) {
                l.hub.save();
            }
        }
        for n in &mut self.nodes {
            let Some(l) = &n.live else { continue };
            if n.paused || n.pull_at > t || l.c.role() != Role::Standby || l.m.coordinator().is_none() {
                continue;
            }
            if l.m.pull_once(0).is_err() {
                n.pull_at = t + PULL_RETRY;
            }
        }
        for n in &mut self.nodes {
            let Some(l) = &n.live else { continue };
            if n.probe_at > t {
                continue;
            }
            let all = n.all_at.is_none_or(|a| t - a >= PROBE_ALL);
            if all {
                n.all_at = Some(t);
            }
            l.m.probe_round(all);
            n.probe_at = t + TICK;
        }
        for i in 0..self.nodes.len() {
            let Some(l) = &self.nodes[i].live else { continue };
            let was = l.c.role();
            if l.c.witness_tick(None) == Step::Exit {
                let id = self.nodes[i].id.clone();
                self.exits.push(Exit { node: id.clone(), at: t, was });
                self.restart(&id);
            }
        }
    }

    fn run(&mut self, seconds: i64) {
        for _ in 0..seconds {
            self.step();
        }
    }

    /// Steps until `done` holds (true), at most `most` of them.
    fn until(&mut self, most: i64, done: impl Fn(&Drill) -> bool) -> bool {
        for _ in 0..most {
            if done(self) {
                return true;
            }
            self.step();
        }
        done(self)
    }

    /// The first promotion (a standby's restart as active) at or after `since`.
    fn promoted(&self, since: i64) -> Option<Exit> {
        self.exits.iter().find(|e| e.at >= since && e.was == Role::Standby).cloned()
    }

    /// `coord` serves and every other running node is a replica holding exactly what it committed.
    fn converged(&self, coord: &str) -> bool {
        let Some(c) = self.nodes.iter().find(|n| n.id == coord).and_then(|n| n.live.as_ref()) else { return false };
        let want = c.m.applied();
        c.c.serving() && !want.is_empty() && self.nodes.iter().filter(|n| n.id != coord).filter_map(|n| n.live.as_ref()).all(|l| l.c.role() == Role::Standby && l.m.applied() == want)
    }

    /// The writes stop; `coord` saves what it holds and the replicas reach it.
    fn settle(&mut self, coord: &str, most: i64) {
        self.writing = false;
        self.run(SAVE_EVERY);
        let done = self.until(most, |d| d.converged(coord));
        assert!(done, "the mesh did not converge on {coord} within {most} s (at {})", self.t);
    }

    /// The replicas bootstrap from `a` and follow it.
    fn warm_up(&mut self) {
        assert!(self.until(40, |d| d.converged("a")), "the replicas did not bootstrap from a");
    }

    /// The takeover after a kill at `killed`: who, checked against the window of 6.2.
    fn takeover(&mut self, killed: i64) -> String {
        assert!(self.until(PROMOTE_AFTER_S + 2 * LEASE_S + 4 * TICK, |d| d.promoted(killed).is_some()), "no replica took over after the kill at {killed}");
        let p = self.promoted(killed).unwrap();
        let took = p.at - killed;
        assert!((PROMOTE_AFTER_S..=PROMOTE_AFTER_S + 2 * LEASE_S + 2 * TICK).contains(&took), "{} took over {took} s after the kill", p.node);
        p.node
    }

    /// Every message acknowledged at or before `upto` is on `node`, and none is there twice.
    fn assert_kept(&self, node: &str, upto: i64) {
        let held = held(&self.dir(node));
        let due: Vec<&Sent> = self.sent.iter().filter(|s| s.at <= upto).collect();
        assert!(due.len() >= 5, "only {} messages were acknowledged by {upto}: the drill proves nothing", due.len());
        let missing: Vec<&str> = due.iter().filter(|s| !held.contains_key(&s.id)).map(|s| s.id.as_str()).collect();
        assert!(missing.is_empty(), "{node} lost messages acknowledged at or before {upto}: {missing:?}");
        let twice: Vec<&String> = held.iter().filter(|(_, n)| **n > 1).map(|(id, _)| id).collect();
        assert!(twice.is_empty(), "{node} holds messages twice: {twice:?}");
    }

    /// `other`'s state on disk, `mesh` aside, is the coordinator's `snapshot_value`.
    fn assert_same_state(&self, coord: &str, other: &str) {
        let mine = without_mesh(self.live(coord).hub.test_snapshot_value());
        let theirs = without_mesh(Value::Object(journal::read_state(&self.dir(other)).unwrap_or_default()));
        let keys: Vec<&String> = mine.keys().chain(theirs.keys()).filter(|k| mine.get(*k) != theirs.get(*k)).collect();
        assert!(keys.is_empty(), "{other}'s state differs from the coordinator {coord}'s in {keys:?}");
    }

    /// People get 503 `standby` from `node`, naming `coord`.
    fn assert_refuses_naming(&self, node: &str, coord: &str) {
        let (status, body) = self.live(node).c.refusal("POST", "/v1/dm").unwrap_or_else(|| panic!("{node} serves people"));
        assert_eq!((status, body.get("code").and_then(Value::as_str), body.get("active").and_then(Value::as_str)), (503, Some("standby"), Some(coord)));
    }

    /// The first batch of `coord`'s own origin opens its term: an `epoch` entry naming it (asked as `asker`).
    fn assert_term_opened(&self, coord: &str, epoch: u64, asker: &str) {
        let der = self.nodes[self.index(asker)].der.clone();
        let q: Vec<(String, String)> = [("from", coord), ("have", "0"), ("wait", "0")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let Some(Answer::Json(200, o)) = self.live(coord).m.route("GET", "/v1/mesh/changes", &q, Some(&der)) else { panic!("{coord} gave no changes") };
        let first = &o["batches"][0][0];
        assert_eq!((first["kind"].as_str(), first["body"]["epoch"].as_u64(), first["body"]["coordinator"].as_str()), (Some("epoch"), Some(epoch), Some(coord)), "{first}");
        assert_eq!(self.live(coord).c.epoch(), epoch);
    }

    fn acked_on_after(&self, since: i64) -> usize {
        self.sent.iter().filter(|s| s.at > since).count()
    }
}

/// Kill the coordinator: b (the better priority of two caught-up replicas) takes over within the window, restarts and
/// opens term 2; nothing acknowledged at or before `kill - lease_s` is lost on b or c; c ends as b's copy and points
/// people at b.
#[test]
fn killing_the_coordinator_loses_no_write_acknowledged_before_the_lease_window() {
    let mut d = Drill::new("kill-coordinator", &STANDARD, None);
    d.warm_up();
    d.writing = true;
    d.run(30);
    let killed = d.t;
    d.kill("a");
    assert_eq!(d.takeover(killed), "b");
    d.run(10);
    d.settle("b", 60);
    assert!(d.acked_on_after(killed + PROMOTE_AFTER_S) > 0, "the client found the new coordinator");
    d.assert_term_opened("b", 2, "c");
    for node in ["b", "c"] {
        d.assert_kept(node, killed - LEASE_S);
    }
    d.assert_same_state("b", "c");
    d.assert_refuses_naming("c", "b");
}

/// Kill a replica: the coordinator keeps serving on a majority of 2 of 3 and loses nothing; the replica restarts on its
/// folder and catches up from the log, without a snapshot.
#[test]
fn killing_a_replica_keeps_the_coordinator_serving_and_the_replica_catches_up_without_a_snapshot() {
    let mut d = Drill::new("kill-replica", &STANDARD, None);
    d.warm_up();
    d.writing = true;
    d.run(20);
    let before = asides(&d.dir("c"));
    let killed = d.t;
    d.kill("c");
    for _ in 0..30 {
        d.step();
        assert!(d.live("a").c.serving(), "a stopped serving at {} with c down", d.t);
    }
    assert!(d.acked_on_after(killed) >= 25, "a kept taking writes");
    d.boot("c");
    d.writing = true;
    d.run(5);
    d.settle("a", 60);
    assert!(d.exits.is_empty(), "no node changed its role");
    assert_eq!(asides(&d.dir("c")), before, "c caught up from the log, no snapshot was installed");
    for node in ["a", "b", "c"] {
        d.assert_kept(node, d.t);
    }
    d.assert_same_state("a", "c");
}

/// Kill the coordinator while c lags (its pulls paused): with the priorities swapped c has the better priority and is
/// visited first in every round, yet b, the fresher, ranks first and takes over; c then catches up a's origin to the
/// new term's `after` from b.
#[test]
fn a_fresher_replica_takes_over_from_a_lagging_one_with_a_better_priority() {
    let mut d = Drill::new("lagging-replica", &[("a", 10), ("b", 30), ("c", 20)], None);
    d.warm_up();
    d.writing = true;
    d.run(20);
    let i = d.index("c");
    d.nodes[i].paused = true;
    d.run(8);
    let (lagged, fresh) = (d.live("c").m.applied()["a"], d.live("b").m.applied()["a"]);
    assert!(lagged < fresh, "c lags behind b ({lagged} < {fresh})");
    let killed = d.t;
    d.kill("a");
    assert_eq!(d.takeover(killed), "b");
    let i = d.index("c");
    d.nodes[i].paused = false;
    d.run(5);
    d.settle("b", 60);
    let after = d.live("b").m.applied()["a"];
    assert!(after >= fresh);
    assert_eq!(d.live("c").m.applied()["a"], after, "c caught up a's origin to the term's after");
    for node in ["b", "c"] {
        d.assert_kept(node, killed - LEASE_S);
    }
    d.assert_same_state("b", "c");
}

/// The old coordinator comes back after every write it took was replicated: it steps down to replica of term 2 with its
/// state kept (nothing moved aside) and follows b.
#[test]
fn an_old_coordinator_whose_writes_were_all_adopted_rejoins_without_moving_aside() {
    let mut d = Drill::new("rejoin-clean", &STANDARD, None);
    d.warm_up();
    d.writing = true;
    d.run(20);
    d.settle("a", 20);
    let killed = d.t;
    d.kill("a");
    assert_eq!(d.takeover(killed), "b");
    d.run(6);
    let back = d.t;
    d.boot("a");
    assert!(d.exits.iter().any(|e| e.node == "a" && e.at >= back && e.was != Role::Standby), "a stepped down at its start");
    d.settle("b", 60);
    let a = d.live("a");
    assert_eq!((a.c.role(), a.c.epoch()), (Role::Standby, 2));
    assert!(asides(&d.dir("a")).is_empty(), "a kept its state: {:?}", asides(&d.dir("a")));
    for node in ["a", "b", "c"] {
        d.assert_kept(node, d.t);
    }
    d.assert_same_state("b", "a");
}

/// The old coordinator comes back holding batches above the new term's `after` (written while the replicas did not
/// pull): it moves its set aside to `state.before-epoch-2/`, which holds those writes, bootstraps from b and ends as
/// b's copy; the unadopted writes are on no other node.
#[test]
fn an_old_coordinator_with_unadopted_batches_moves_them_aside_and_bootstraps() {
    let mut d = Drill::new("rejoin-aside", &STANDARD, None);
    d.warm_up();
    d.writing = true;
    d.run(20);
    let paused = d.t;
    for id in ["b", "c"] {
        let i = d.index(id);
        d.nodes[i].paused = true;
    }
    d.run(4);
    d.writing = false;
    d.run(SAVE_EVERY);
    let unadopted: Vec<String> = d.sent.iter().filter(|s| s.at > paused).map(|s| s.id.clone()).collect();
    assert!(!unadopted.is_empty());
    let killed = d.t;
    d.kill("a");
    for id in ["b", "c"] {
        let i = d.index(id);
        d.nodes[i].paused = false;
    }
    assert_eq!(d.takeover(killed), "b");
    d.run(6);
    d.boot("a");
    d.settle("b", 60);
    let aside = d.dir("a").join("state.before-epoch-2");
    assert!(aside.is_dir(), "a moved its set aside: {:?}", asides(&d.dir("a")));
    let kept = held(&aside);
    let lost: Vec<&String> = unadopted.iter().filter(|id| !kept.contains_key(*id)).collect();
    assert!(lost.is_empty(), "the moved-aside folder lacks {lost:?}");
    let on_b = held(&d.dir("b"));
    assert!(unadopted.iter().all(|id| !on_b.contains_key(id)), "no term adopted them");
    for node in ["a", "b", "c"] {
        d.assert_kept(node, killed - LEASE_S);
    }
    d.assert_same_state("b", "a");
}

/// The coordinator cut off from both replicas but not from the witness or its clients: it fences within lease_s of its
/// oldest unacknowledged batch and stops renewing; b takes the lease only after it expired; everything acknowledged
/// lease_s before the cut is on b and c; healed, a moves aside and follows b.
#[test]
fn a_coordinator_cut_off_from_both_replicas_fences_within_the_lease_and_a_replica_takes_over() {
    let mut d = Drill::new("cut-coordinator", &STANDARD, None);
    d.warm_up();
    d.writing = true;
    d.run(20);
    let cut = d.t;
    d.cut("a", true);
    assert!(d.until(LEASE_S + 6, |d| d.live("a").c.role() == Role::Fenced), "a did not fence");
    let fenced = d.t;
    // the oldest batch the replicas never acknowledged was committed at most one save tick before the cut, the fence
    // round runs every second: lease_s after it, plus those two
    assert!((LEASE_S - 1..=LEASE_S + 3).contains(&(fenced - cut)), "a fenced {} s after the cut", fenced - cut);
    let a_lease = crate::meet_witness::lease_id(ID, "a");
    let expiry = d.blob.lease.lock().clone().filter(|(h, _)| *h == a_lease).map(|(_, exp)| exp).expect("a holds the lease when it fences");
    assert!(d.until(PROMOTE_AFTER_S + 2 * LEASE_S + 4 * TICK, |d| {
        let l = d.blob.lease.lock().clone();
        assert!(!l.as_ref().is_some_and(|(h, exp)| *h == a_lease && *exp != expiry), "a renewed after it fenced");
        d.promoted(cut).is_some()
    }));
    let p = d.promoted(cut).unwrap();
    assert_eq!(p.node, "b");
    assert!(T0 + p.at as f64 >= expiry, "b took the lease at {} before it expired at {expiry}", T0 + p.at as f64);
    d.cut("a", false);
    d.run(10);
    d.settle("b", 60);
    for node in ["b", "c"] {
        d.assert_kept(node, cut - LEASE_S);
    }
    d.assert_same_state("b", "c");
    d.assert_same_state("b", "a");
    d.assert_refuses_naming("c", "b");
}

/// The coordinator kill at 20 fixed times: folds and whole writes run often (small journal limits), and some runs
/// start c over on an empty folder just before or after the kill, so it bootstraps from a or from b around it. Each
/// run: a takeover within the window, nothing acknowledged at or before `kill - lease_s` lost, no duplicate, c as b's
/// copy.
#[test]
fn coordinator_kills_at_twenty_fixed_times_lose_nothing_acknowledged_before_the_lease_window() {
    for seed in SEEDS {
        let mut d = Drill::new(&format!("seed-{seed}"), &STANDARD, Some(1024 * (1 + (seed % 4) as usize)));
        d.warm_up();
        d.writing = true;
        // at least lease_s + 6 s of writes, so messages are due at `kill - lease_s`
        let lead = LEASE_S + 6 + (seed % 31) as i64;
        if seed % 4 == 1 {
            d.run(lead - 1);
            d.wipe("c");
            d.run(1);
        } else {
            d.run(lead);
        }
        let killed = d.t;
        d.kill("a");
        if seed % 4 == 3 {
            d.run(2);
            d.wipe("c");
        }
        let winner = d.takeover(killed);
        assert_eq!(winner, "b", "seed {seed}");
        d.run(5);
        d.settle("b", 90);
        for node in ["b", "c"] {
            d.assert_kept(node, killed - LEASE_S);
        }
        d.assert_same_state("b", "c");
    }
}
