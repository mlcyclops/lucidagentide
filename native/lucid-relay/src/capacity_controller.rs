// SC-1d (contract SC-1 revision 6, section 3; section 12 P1, P4, P24): the capacity controller of the Admin Console.
// One per organization deployment; it runs on the console's minute on the node that may write (MR-1 2.4) and reads
// the per-node `load` and capacity rows SC-1b publishes (`meet_nodes::capacity_rows`, the relay's own row).
//
// Rules per pool (region and role), with the 3.2 defaults and N+1 (P24):
// - scale out when the pool's demand (the sum of its serving nodes' `load`) stays above OUT_LOAD times the capacity
//   of all its nodes but one for OUT_FOR (that is, the average over n - 1 nodes above 0.70 for 5 min), or any node
//   stays above HOT_LOAD for HOT_FOR; by the fewest nodes that bring demand back under OUT_LOAD of n + k - 1 nodes;
// - scale in by one when the average stays below IN_LOAD for IN_FOR, the pool is above `min`, nothing is joining or
//   draining, and N+1 still holds after the removal (demand at most OUT_LOAD of n - 2 nodes); the node removed is the
//   one with the fewest rooms (media) or allocations (TURN), and it drains first through the SC-1b drain path, with
//   the automatic drain limit AUTO_DRAIN_MAX (2.2: 30 min), before it is removed (certificate revoked) and its cloud
//   instance deleted;
// - a pool below `min` grows to `min`, a pool above `max` (or relays above the license) shrinks by one;
// - COOLDOWN after any change of a pool; never below `min`, above `max` or, for relays, above the license.
// Mode `auto` sets the scale set's desired count through the provider adapter; mode `manual` (and every relay pool:
// Q2, P1, relays are added by an admin who signs the directory, SC-1e) only makes a recommendation, which the console
// shows and mails, and never calls a provider. A provider that refuses access stops automatic mode in that region and
// raises a console alert until an admin resumes it (P4). Every decision, automatic or recommended, is audited with the
// signals behind it.
//
// File: `state_dir/capacity-controller.json` (cooldowns, desired counts, removals in progress, stopped regions, the
// last decisions and the current recommendations). Load samples live in memory: a restart starts the windows again,
// which can only delay a change.

use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::path::PathBuf;

use crate::capacity_policy::{Mode, Policy, Region, ROLES};
use crate::meet_json as pj;

/// 3.2 defaults (SC-1a measures them).
pub const OUT_LOAD: f64 = 0.70;
pub const OUT_FOR: f64 = 300.0;
pub const HOT_LOAD: f64 = 0.90;
pub const HOT_FOR: f64 = 60.0;
pub const IN_LOAD: f64 = 0.30;
pub const IN_FOR: f64 = 1800.0;
pub const COOLDOWN: f64 = 600.0;
/// 2.2: how long an automatically drained node keeps its calls before they move.
pub const AUTO_DRAIN_MAX: f64 = 1800.0;
/// After AUTO_DRAIN_MAX the node agent stops LiveKit at its next report; the removal waits this much longer at most.
const REMOVE_GRACE: f64 = 120.0;
/// A desired count set on a scale set counts as nodes for this long while its instances join.
const JOIN_WAIT: f64 = 900.0;
const DECISIONS_MAX: usize = 50;
const SAMPLES_KEEP: f64 = IN_FOR + 300.0;
const FILE: &str = "capacity-controller.json";

/// One node as the controller reads it (a capacity row plus what the registry knows).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub role: String,
    pub region: String,
    /// `joining`, `serving` or `draining` (removed nodes are not rows).
    pub state: String,
    /// 0 to 1; None while the node's readings are stale.
    pub load: Option<f64>,
    /// A media node's rooms, a TURN node's allocations (None: stale, or a relay).
    pub rooms: Option<f64>,
    /// The cloud instance (Azure: the scale set VM's resource id; AWS: `<Auto Scaling group>/<instance id>`; Google
    /// Cloud: `projects/<project>/zones/<zone>/instances/<name>`); "" for a node joined with a code.
    pub instance: String,
    /// A media node's LiveKit reported it stopped (its calls moved).
    pub stopped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderError {
    /// The cloud refused the identity (401, 403): automatic mode stops (P4).
    Denied(String),
    Failed(String),
}

/// A provider adapter (3.3): the controller keeps the logic, the adapter only resizes and deletes.
pub trait Provider {
    fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError>;
    fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError>;
    /// The adapter acts for `region` (its policy block is this adapter's cloud). A region no adapter serves gets
    /// recommendations, as a manual one.
    fn serves(&self, _region: &str) -> bool {
        true
    }
}

/// SC-1f: the adapters of the clouds this relay holds credentials for (relay.json `azure`, `aws`, `gcp`); each region
/// goes to the one that serves it.
pub struct Providers<'a>(pub Vec<&'a dyn Provider>);

impl Providers<'_> {
    fn of(&self, region: &str) -> Result<&dyn Provider, ProviderError> {
        self.0.iter().copied().find(|p| p.serves(region)).ok_or_else(|| ProviderError::Failed(format!("this relay holds no credentials for the cloud of {region}")))
    }
}

impl Provider for Providers<'_> {
    fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError> {
        self.of(region)?.set_desired_count(region, role, count)
    }

    fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError> {
        self.of(region)?.delete_instance(region, role, instance)
    }

    fn serves(&self, region: &str) -> bool {
        self.0.iter().any(|p| p.serves(region))
    }
}

/// What the controller acts through on the relay: the SC-1b drain and remove paths.
pub trait Fleet {
    fn drain(&self, node: &str, max_s: f64) -> Result<(), String>;
    fn remove(&self, node: &str) -> Result<(), String>;
}

/// The org's audit log (the console's, actor `relay`).
pub trait Audit {
    fn audit(&self, action: &str, target: &str, detail: Value);
}

pub struct Input<'a> {
    pub policy: Option<&'a Policy>,
    pub rows: &'a [Row],
    /// The license's `relays`.
    pub license_relays: i64,
    pub now: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    t: f64,
    /// Serving nodes with a reading.
    n: u32,
    avg: f64,
    max: f64,
    demand: f64,
}

#[derive(Default)]
struct Pool {
    samples: VecDeque<Sample>,
    last_change: f64,
    /// The count last set on the scale set and when.
    desired: Option<(u32, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Removal {
    region: String,
    role: String,
    instance: String,
    since: f64,
    /// The node is removed (certificate revoked); the instance is still to be deleted.
    removed: bool,
    error: String,
}

enum Want {
    Nothing,
    Out { to: u32, reason: &'static str, window: f64 },
    In { node: String, reason: &'static str, window: f64 },
}

pub struct Controller {
    file: Option<PathBuf>,
    pools: IndexMap<String, Pool>,
    removals: IndexMap<String, Removal>,
    stopped: IndexMap<String, Value>,
    decisions: VecDeque<Value>,
    recommendations: IndexMap<String, Value>,
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// A load (1.0 is one full node) in thousandths: a decision's signals go to the console's audit log, whose canonical
/// JSON takes integers only.
fn permille(x: f64) -> i64 {
    (x * 1000.0).round() as i64
}

/// The words a pool goes by.
fn pool_word(role: &str) -> &'static str {
    match role {
        "relay" => "relay",
        "media" => "media",
        _ => "TURN",
    }
}

/// True when `pred` held for every sample of the last `dur` seconds: there is a sample at least `dur` old and it and
/// every later one hold.
fn sustained(samples: &VecDeque<Sample>, now: f64, dur: f64, pred: impl Fn(&Sample) -> bool) -> bool {
    let Some(start) = samples.iter().rposition(|s| s.t <= now - dur) else { return false };
    samples.iter().skip(start).all(pred)
}

impl Controller {
    pub fn new(state_dir: Option<&std::path::Path>) -> Controller {
        let mut c = Controller { file: state_dir.map(|d| d.join(FILE)), pools: IndexMap::new(), removals: IndexMap::new(), stopped: IndexMap::new(), decisions: VecDeque::new(), recommendations: IndexMap::new() };
        c.load();
        c
    }

    fn load(&mut self) {
        let Some(path) = &self.file else { return };
        let Ok(raw) = std::fs::read(path) else { return };
        let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&raw) else {
            crate::meet::log_warn(&format!("{} is not the capacity controller's record; starting without it", path.display()));
            return;
        };
        for (k, p) in o.get("pools").and_then(Value::as_object).into_iter().flatten() {
            let desired = p.get("desired").and_then(Value::as_u64).map(|n| (n as u32, p.get("desired_at").and_then(Value::as_f64).unwrap_or(0.0)));
            self.pools.insert(k.clone(), Pool { samples: VecDeque::new(), last_change: p.get("last_change").and_then(Value::as_f64).unwrap_or(0.0), desired });
        }
        for r in o.get("removals").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
            let text = |k: &str| pj::text_of(r, k);
            self.removals.insert(
                text("node"),
                Removal { region: text("region"), role: text("role"), instance: text("instance"), since: pj::num(r, "since"), removed: r.get("removed") == Some(&Value::Bool(true)), error: text("error") },
            );
        }
        self.stopped = o.get("stopped").and_then(Value::as_object).map(|s| s.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        self.decisions = o.get("decisions").and_then(Value::as_array).map(|d| d.iter().take(DECISIONS_MAX).cloned().collect()).unwrap_or_default();
        self.recommendations = o.get("recommendations").and_then(Value::as_object).map(|s| s.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    }

    fn save(&self) {
        let Some(path) = &self.file else { return };
        let pools: Map<String, Value> = self
            .pools
            .iter()
            .map(|(k, p)| (k.clone(), json!({"last_change": p.last_change, "desired": p.desired.map(|d| d.0), "desired_at": p.desired.map(|d| d.1)})))
            .collect();
        let removals: Vec<Value> = self
            .removals
            .iter()
            .map(|(n, r)| json!({"node": n, "region": r.region, "role": r.role, "instance": r.instance, "since": r.since, "removed": r.removed, "error": r.error}))
            .collect();
        let map = |m: &IndexMap<String, Value>| -> Map<String, Value> { m.iter().map(|(k, v)| (k.clone(), v.clone())).collect() };
        let body = json!({"v": 1, "pools": pools, "removals": removals, "stopped": map(&self.stopped), "decisions": self.decisions, "recommendations": map(&self.recommendations)});
        if let Err(e) = crate::meet_tls::write_atomic(path, pj::dumps(&body).as_bytes()) {
            crate::meet::log_warn(&format!("{} cannot be written: {e}", path.display()));
        }
    }

    /// Record and audit one decision (newest first).
    #[allow(clippy::too_many_arguments)]
    fn decide(&mut self, audit: &dyn Audit, action: &str, region: &str, role: &str, mode: &str, from: Option<u32>, to: Option<u32>, node: Option<&str>, reason: &str, signals: Value, now: f64) {
        let d = json!({"at": now.round() as i64, "region": region, "role": role, "action": action, "mode": mode, "from": from, "to": to, "node": node, "reason": reason, "signals": signals});
        audit.audit(&format!("capacity.{action}"), &format!("{region}/{role}"), d.clone());
        self.decisions.push_front(d);
        self.decisions.truncate(DECISIONS_MAX);
    }

    /// P4: the provider refused access; automatic mode stops in `region` until an admin resumes it.
    fn deny(&mut self, audit: &dyn Audit, region: &str, role: &str, why: &str, now: f64) {
        self.stopped.insert(region.to_string(), json!({"at": now.round() as i64, "why": why}));
        self.decide(audit, "denied", region, role, "auto", None, None, None, why, Value::Null, now);
        crate::meet::log_warn(&format!("capacity automatic mode stopped region={region}: {why}"));
    }

    /// An admin resumes automatic mode in `region` after fixing the identity's access; false when it was not stopped.
    pub fn resume(&mut self, region: &str, by: &str, audit: &dyn Audit, now: f64) -> bool {
        if self.stopped.shift_remove(region).is_none() {
            return false;
        }
        self.decide(audit, "resume", region, "-", "auto", None, None, None, &format!("resumed by {by}"), Value::Null, now);
        self.save();
        true
    }

    /// The controller's minute.
    pub fn tick(&mut self, input: &Input, fleet: &dyn Fleet, provider: Option<&dyn Provider>, audit: &dyn Audit) {
        let Some(policy) = input.policy else {
            // no capacity policy in force: every region is manual with nothing to compare with
            if !self.recommendations.is_empty() {
                self.recommendations.clear();
                self.save();
            }
            return;
        };
        self.removals(input, policy, fleet, provider, audit);
        let relays_total = input.rows.iter().filter(|r| r.role == "relay").count() as u32;
        for (name, region) in &policy.regions {
            for role in ROLES {
                self.pool(name, region, role, input, relays_total, fleet, provider, audit);
            }
        }
        self.recommendations.retain(|k, _| k.split_once('/').is_some_and(|(r, _)| policy.regions.contains_key(r)));
        self.save();
    }

    fn automatic(&self, region: &str, r: &Region, role: &str) -> bool {
        r.mode == Mode::Auto && role != "relay" && r.group(role).is_some() && !self.stopped.contains_key(region)
    }

    /// Drained nodes the controller is removing: removed once empty (or after the drain limit), then their instance
    /// deleted. Only while the region is automatic.
    fn removals(&mut self, input: &Input, policy: &Policy, fleet: &dyn Fleet, provider: Option<&dyn Provider>, audit: &dyn Audit) {
        let now = input.now;
        for id in self.removals.keys().cloned().collect::<Vec<_>>() {
            let rm = self.removals[&id].clone();
            let Some(region) = policy.regions.get(&rm.region) else { continue };
            if !self.automatic(&rm.region, region, &rm.role) {
                continue;
            }
            let Some(provider) = provider.filter(|p| p.serves(&rm.region)) else { continue };
            let mut removed = rm.removed;
            if !removed {
                let row = input.rows.iter().find(|r| r.id == id);
                if let Some(r) = row {
                    if r.state != "draining" {
                        self.removals.shift_remove(&id);
                        continue;
                    }
                    let ready = r.rooms == Some(0.0) || r.stopped || now >= rm.since + AUTO_DRAIN_MAX + REMOVE_GRACE;
                    if !ready {
                        continue;
                    }
                    if let Err(e) = fleet.remove(&id) {
                        if rm.error != e {
                            self.decide(audit, "failed", &rm.region, &rm.role, "auto", None, None, Some(&id), &format!("remove: {e}"), Value::Null, now);
                            self.removals[&id].error = e;
                        }
                        continue;
                    }
                }
                removed = true;
                self.removals[&id].removed = true;
            }
            debug_assert!(removed);
            match provider.delete_instance(&rm.region, &rm.role, &rm.instance) {
                Ok(()) => {
                    self.removals.shift_remove(&id);
                    let signals = json!({"instance": rm.instance, "drained_s": (now - rm.since).round() as i64});
                    self.decide(audit, "remove", &rm.region, &rm.role, "auto", None, None, Some(&id), "drained; certificate revoked and instance deleted", signals, now);
                    if let Some(p) = self.pools.get_mut(&format!("{}/{}", rm.region, rm.role)) {
                        p.desired = None;
                        p.last_change = now;
                    }
                }
                Err(ProviderError::Denied(why)) => self.deny(audit, &rm.region, &rm.role, &why, now),
                Err(ProviderError::Failed(why)) => {
                    if rm.error != why {
                        self.decide(audit, "failed", &rm.region, &rm.role, "auto", None, None, Some(&id), &format!("delete instance: {why}"), Value::Null, now);
                        self.removals[&id].error = why;
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pool(&mut self, name: &str, region: &Region, role: &str, input: &Input, relays_total: u32, fleet: &dyn Fleet, provider: Option<&dyn Provider>, audit: &dyn Audit) {
        let now = input.now;
        let key = format!("{name}/{role}");
        let rows: Vec<&Row> = input.rows.iter().filter(|r| r.region == name && r.role == role).collect();
        let serving: Vec<&Row> = rows.iter().copied().filter(|r| r.state == "serving" && r.load.is_some()).collect();
        let joining = rows.iter().filter(|r| r.state == "joining").count() as u32;
        let draining = rows.iter().filter(|r| r.state == "draining").count() as u32;
        let b = region.bounds(role);
        let pool = self.pools.entry(key.clone()).or_default();
        let pending = pool.desired.filter(|(_, at)| now - at < JOIN_WAIT).map_or(0, |(n, _)| n);
        let live = serving.len() as u32 + joining;
        let n = live.max(pending);
        let demand: f64 = serving.iter().filter_map(|r| r.load).sum();
        let max = serving.iter().filter_map(|r| r.load).fold(0.0, f64::max);
        let avg = if serving.is_empty() { 0.0 } else { demand / serving.len() as f64 };
        if !serving.is_empty() {
            pool.samples.push_back(Sample { t: now, n: serving.len() as u32, avg, max, demand });
        }
        while pool.samples.front().is_some_and(|s| s.t < now - SAMPLES_KEEP) {
            pool.samples.pop_front();
        }
        // 6: relays never above the license
        let cap = if role == "relay" {
            let room = (input.license_relays.max(0) as u32).saturating_sub(relays_total);
            b.max.min(rows.len() as u32 + room)
        } else {
            b.max
        };
        let want = if n < b.min && n < cap {
            Want::Out { to: b.min.min(cap), reason: "below the pool's minimum", window: 0.0 }
        } else if n > cap {
            match Self::fewest(&serving, &rows) {
                Some(node) => Want::In { node, reason: if role == "relay" { "above the pool's maximum or the license" } else { "above the pool's maximum" }, window: 0.0 },
                None => Want::Nothing,
            }
        } else if sustained(&pool.samples, now, OUT_FOR, |s| s.demand > OUT_LOAD * f64::from(s.n.saturating_sub(1))) || sustained(&pool.samples, now, HOT_FOR, |s| s.max > HOT_LOAD) {
            let hot = !sustained(&pool.samples, now, OUT_FOR, |s| s.demand > OUT_LOAD * f64::from(s.n.saturating_sub(1)));
            let mut to = n + 1;
            while demand > OUT_LOAD * f64::from(to.saturating_sub(1)) && to < cap {
                to += 1;
            }
            let to = to.min(cap);
            if to > n {
                if hot {
                    Want::Out { to, reason: "a node above 90 percent for 1 min", window: HOT_FOR }
                } else {
                    Want::Out { to, reason: "demand above the capacity of all nodes but one for 5 min", window: OUT_FOR }
                }
            } else {
                Want::Nothing
            }
        } else if joining == 0 && draining == 0 && pending <= live && n > b.min && !serving.is_empty() && sustained(&pool.samples, now, IN_FOR, |s| s.avg < IN_LOAD) && demand <= OUT_LOAD * (f64::from(n) - 2.0).max(0.0) {
            match Self::fewest(&serving, &rows) {
                Some(node) => Want::In { node, reason: "average below 30 percent for 30 min, and one node can still be lost after the removal", window: IN_FOR },
                None => Want::Nothing,
            }
        } else {
            Want::Nothing
        };
        let cooling = now < pool.last_change + COOLDOWN;
        let signals = json!({"avg_permille": permille(avg), "max_permille": permille(max), "demand_permille": permille(demand), "nodes": n, "serving": serving.len(), "joining": joining, "draining": draining});
        let auto = self.automatic(name, region, role);
        let mode = if auto { "auto" } else { Mode::Manual.name() };
        match want {
            Want::Nothing => {
                if self.recommendations.shift_remove(&key).is_some() {
                    self.save();
                }
            }
            Want::Out { to, reason, window } => {
                if cooling {
                    return;
                }
                match provider.filter(|p| auto && p.serves(name)) {
                    Some(p) => match p.set_desired_count(name, role, to) {
                        Ok(()) => {
                            let pool = self.pools.get_mut(&key).expect("the pool");
                            pool.desired = Some((to, now));
                            pool.last_change = now;
                            pool.samples.clear();
                            self.recommendations.shift_remove(&key);
                            self.decide(audit, "scale-out", name, role, mode, Some(n), Some(to), None, reason, signals, now);
                        }
                        Err(ProviderError::Denied(why)) => self.deny(audit, name, role, &why, now),
                        Err(ProviderError::Failed(why)) => {
                            self.pools.get_mut(&key).expect("the pool").last_change = now;
                            self.decide(audit, "failed", name, role, mode, Some(n), Some(to), None, &format!("set desired count: {why}"), signals, now);
                        }
                    },
                    None => {
                        let count = to - n;
                        let what = if role == "relay" {
                            format!("add {count} {} (an admin adds it with the relay installer and signs the directory)", if count == 1 { "relay" } else { "relays" })
                        } else {
                            format!("add {count} {} {}", pool_word(role), if count == 1 { "node" } else { "nodes" })
                        };
                        self.recommend(audit, name, role, "add", Some(count), None, &what, avg, window, reason, signals, now);
                    }
                }
            }
            Want::In { node, reason, window } => {
                if cooling {
                    return;
                }
                let instance = rows.iter().find(|r| r.id == node).map(|r| r.instance.clone()).unwrap_or_default();
                if auto && provider.is_some_and(|p| p.serves(name)) && !instance.is_empty() {
                    match fleet.drain(&node, AUTO_DRAIN_MAX) {
                        Ok(()) => {
                            self.removals.insert(node.clone(), Removal { region: name.into(), role: role.into(), instance, since: now, removed: false, error: String::new() });
                            let pool = self.pools.get_mut(&key).expect("the pool");
                            pool.last_change = now;
                            pool.samples.clear();
                            self.recommendations.shift_remove(&key);
                            self.decide(audit, "scale-in", name, role, mode, Some(n), Some(n - 1), Some(&node), reason, signals, now);
                        }
                        Err(e) => {
                            self.pools.get_mut(&key).expect("the pool").last_change = now;
                            self.decide(audit, "failed", name, role, mode, Some(n), Some(n - 1), Some(&node), &format!("drain: {e}"), signals, now);
                        }
                    }
                } else {
                    let what = format!("drain and remove {} {} {node}", pool_word(role), if role == "relay" { "" } else { "node" }).replace("  ", " ");
                    self.recommend(audit, name, role, "remove", None, Some(&node), &what, avg, window, reason, signals, now);
                }
            }
        }
    }

    /// The node a scale-in takes: the serving one with the fewest rooms (or allocations), then the least loaded; a
    /// joining one when none serves.
    fn fewest(serving: &[&Row], rows: &[&Row]) -> Option<String> {
        let mut v: Vec<&Row> = if serving.is_empty() { rows.iter().copied().filter(|r| r.state == "joining").collect() } else { serving.to_vec() };
        v.sort_by(|a, b| a.rooms.unwrap_or(0.0).total_cmp(&b.rooms.unwrap_or(0.0)).then(a.load.unwrap_or(0.0).total_cmp(&b.load.unwrap_or(0.0))).then_with(|| a.id.cmp(&b.id)));
        v.first().map(|r| r.id.clone())
    }

    /// Mode manual (and relays): a recommendation for the console and its mail; recorded and audited when it is new
    /// or changed.
    #[allow(clippy::too_many_arguments)]
    fn recommend(&mut self, audit: &dyn Audit, region: &str, role: &str, action: &str, count: Option<u32>, node: Option<&str>, what: &str, avg: f64, window: f64, reason: &str, signals: Value, now: f64) {
        let key = format!("{region}/{role}");
        let percent = (avg * 100.0).round() as i64;
        let minutes = (window / 60.0).round() as i64;
        let words = format!("{region} {} pool at {percent} percent for {minutes} min: {what}", pool_word(role));
        if self.recommendations.get(&key).is_some_and(|r| r["action"] == action && r["count"] == json!(count) && r["node"] == json!(node)) {
            return;
        }
        let r = json!({"at": now.round() as i64, "region": region, "role": role, "action": action, "count": count, "node": node, "words": words,
            "percent": percent, "minutes": minutes, "what": what, "reason": reason});
        self.recommendations.insert(key, r);
        let mut s = signals;
        s["recommendation"] = Value::from(words);
        self.decide(audit, "recommend", region, role, Mode::Manual.name(), None, count, node, reason, s, now);
        self.save();
    }

    /// 3.2 and 7: attention items (kind, args): each recommendation and each stopped region.
    pub fn attention(&self) -> Vec<(&'static str, Value)> {
        let mut out: Vec<(&'static str, Value)> = self
            .recommendations
            .values()
            .map(|r| ("capacity-recommend", json!({"region": r["region"], "pool": pool_word(r["role"].as_str().unwrap_or("")), "percent": r["percent"], "minutes": r["minutes"], "action": r["what"]})))
            .collect();
        out.extend(self.stopped.iter().map(|(region, s)| ("capacity-denied", json!({"region": region, "reason": s["why"]}))));
        out
    }

    /// The console's view: per region its pools, mode and alert; the decisions, recommendations and alerts.
    pub fn view(&self, policy: Option<&Policy>, rows: &[Row], now: f64) -> Value {
        let mut regions: Vec<Value> = Vec::new();
        let mut names: Vec<String> = policy.map(|p| p.regions.keys().cloned().collect()).unwrap_or_default();
        for r in rows {
            if !names.contains(&r.region) {
                names.push(r.region.clone());
            }
        }
        for name in names {
            let region = policy.and_then(|p| p.regions.get(&name));
            let pools: Vec<Value> = ROLES
                .iter()
                .map(|role| {
                    let mine: Vec<&Row> = rows.iter().filter(|r| r.region == name && r.role == *role).collect();
                    let loads: Vec<f64> = mine.iter().filter(|r| r.state == "serving").filter_map(|r| r.load).collect();
                    let demand: f64 = loads.iter().sum();
                    let b = region.map(|r| r.bounds(role));
                    let until = self.pools.get(&format!("{name}/{role}")).map(|p| p.last_change + COOLDOWN).filter(|u| *u > now);
                    json!({"role": role, "min": b.map(|b| b.min), "max": b.map(|b| b.max), "nodes": mine.iter().filter(|r| r.state != "draining").count(),
                        "draining": mine.iter().filter(|r| r.state == "draining").count(),
                        "load": if loads.is_empty() { Value::Null } else { json!(round3(demand / loads.len() as f64)) }, "demand": round3(demand),
                        "cooldown_until": until.map(|u| u.round() as i64)})
                })
                .collect();
            let mode = match region {
                Some(r) if r.mode == Mode::Auto => "auto",
                Some(_) => "manual",
                None => "none",
            };
            regions.push(json!({"region": name, "mode": mode, "stopped": self.stopped.get(&name).cloned(), "pools": pools}));
        }
        let alerts: Vec<Value> = self.stopped.iter().map(|(r, s)| json!({"region": r, "at": s["at"], "why": s["why"]})).collect();
        let removing: Vec<Value> = self.removals.iter().map(|(n, r)| json!({"node": n, "region": r.region, "role": r.role, "since": r.since.round() as i64, "removed": r.removed, "error": r.error})).collect();
        json!({"regions": regions, "decisions": self.decisions, "recommendations": self.recommendations.values().collect::<Vec<_>>(), "alerts": alerts, "removing": removing})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capacity_policy::{check, tests::example};
    use parking_lot::Mutex;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        deny: RefCell<bool>,
    }

    impl Provider for Fake {
        fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError> {
            self.calls.borrow_mut().push(format!("set {region}/{role} {count}"));
            if *self.deny.borrow() {
                return Err(ProviderError::Denied("Azure refused access (403 AuthorizationFailed)".into()));
            }
            Ok(())
        }
        fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError> {
            self.calls.borrow_mut().push(format!("delete {region}/{role} {instance}"));
            if *self.deny.borrow() {
                return Err(ProviderError::Denied("Azure refused access (403 AuthorizationFailed)".into()));
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeFleet {
        calls: RefCell<Vec<String>>,
    }

    impl Fleet for FakeFleet {
        fn drain(&self, node: &str, max_s: f64) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("drain {node} {max_s}"));
            Ok(())
        }
        fn remove(&self, node: &str) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("remove {node}"));
            Ok(())
        }
    }

    #[derive(Default)]
    struct Log(Mutex<Vec<(String, String, Value)>>);

    /// Every entry must pass the console audit's canonical JSON (integers only), or the console drops it.
    impl Audit for Log {
        fn audit(&self, action: &str, target: &str, detail: Value) {
            assert!(crate::console_audit::canonical_json(&detail).is_ok(), "{action} {target}: not canonical JSON: {detail}");
            self.0.lock().push((action.into(), target.into(), detail));
        }
    }

    fn node(id: &str, role: &str, region: &str, state: &str, load: f64, rooms: f64) -> Row {
        Row { id: id.into(), role: role.into(), region: region.into(), state: state.into(), load: Some(load), rooms: Some(rooms), instance: format!("{}/virtualMachines/{id}", crate::capacity_policy::tests::scale_set("s")), stopped: false }
    }

    /// The example policy (us-east automatic on Azure, eu-onprem manual) with `edit` applied.
    fn policy(edit: impl Fn(&mut Value)) -> Policy {
        let mut p = example(1_800_000_000);
        edit(&mut p);
        check(&p).unwrap()
    }

    struct Rig {
        c: Controller,
        provider: Fake,
        fleet: FakeFleet,
        log: Log,
        policy: Policy,
        relays: i64,
    }

    impl Rig {
        fn new(policy: Policy) -> Rig {
            Rig { c: Controller::new(None), provider: Fake::default(), fleet: FakeFleet::default(), log: Log::default(), policy, relays: 10 }
        }

        /// One tick a minute from `from` for `minutes` (inclusive of both ends) with these rows.
        fn run(&mut self, rows: &[Row], from: f64, minutes: u32) {
            for m in 0..=minutes {
                let input = Input { policy: Some(&self.policy), rows, license_relays: self.relays, now: from + f64::from(m) * 60.0 };
                self.c.tick(&input, &self.fleet, Some(&self.provider), &self.log);
            }
        }

        fn actions(&self) -> Vec<String> {
            self.log.0.lock().iter().map(|(a, t, _)| format!("{a} {t}")).collect()
        }
    }

    const T0: f64 = 1_800_000_000.0;

    /// Two serving relays and two idle TURN nodes (east_only's floors), so only the pool under test moves.
    fn quiet(region: &str) -> Vec<Row> {
        vec![
            node(&format!("{region}-r1"), "relay", region, "serving", 0.1, 0.0),
            node(&format!("{region}-r2"), "relay", region, "serving", 0.1, 0.0),
            node(&format!("{region}-t1"), "turn", region, "serving", 0.0, 0.0),
            node(&format!("{region}-t2"), "turn", region, "serving", 0.0, 0.0),
        ]
    }

    fn with(mut base: Vec<Row>, more: &[Row]) -> Vec<Row> {
        base.extend_from_slice(more);
        base
    }

    fn east_only() -> Policy {
        policy(|p| {
            p["regions"].as_object_mut().unwrap().shift_remove("eu-onprem");
            p["regions"]["us-east"]["turn"] = json!({"min": 2, "max": 4});
            p["regions"]["us-east"]["relay"] = json!({"min": 2, "max": 2});
        })
    }

    #[test]
    fn scale_out_follows_n_plus_one_after_five_minutes() {
        let mut rig = Rig::new(east_only());
        // three media nodes at 0.5: demand 1.5 is above 0.7 x 2 = 1.4, the capacity of all nodes but one
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.5, 4.0), node("m2", "media", "us-east", "serving", 0.5, 4.0), node("m3", "media", "us-east", "serving", 0.5, 4.0)]);
        rig.run(&rows, T0, 4);
        assert!(rig.provider.calls.borrow().is_empty(), "not sustained for 5 min yet");
        rig.run(&rows, T0 + 300.0, 0);
        assert_eq!(*rig.provider.calls.borrow(), ["set us-east/media 4"], "demand 1.5 fits 0.7 x (4 - 1)");
        let (action, target, d) = rig.log.0.lock()[0].clone();
        assert_eq!((action.as_str(), target.as_str(), d["from"].as_u64(), d["to"].as_u64(), d["mode"].as_str()), ("capacity.scale-out", "us-east/media", Some(3), Some(4), Some("auto")));
        assert_eq!((d["signals"]["demand_permille"].as_i64(), d["signals"]["avg_permille"].as_i64(), d["signals"]["max_permille"].as_i64(), d["signals"]["nodes"].as_u64()), (Some(1500), Some(500), Some(500), Some(3)));
        // a pool of three at 0.45 (demand 1.35, under 1.4) never scales out: the average alone (below 0.7) is no reason
        let mut calm = Rig::new(east_only());
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.45, 4.0), node("m2", "media", "us-east", "serving", 0.45, 4.0), node("m3", "media", "us-east", "serving", 0.45, 4.0)]);
        calm.run(&rows, T0, 40);
        assert!(calm.provider.calls.borrow().is_empty());
        // a big jump adds as many nodes as N+1 needs, never above max
        let mut jump = Rig::new(east_only());
        let hot: Vec<Row> = (0..3).map(|i| node(&format!("m{i}"), "media", "us-east", "serving", 1.0, 9.0)).collect();
        jump.run(&with(quiet("us-east"), &hot), T0, 5);
        assert_eq!(*jump.provider.calls.borrow(), ["set us-east/media 6"], "the 1 min hot rule fires first; demand 3.0 needs 0.7 x 5 >= 3.0");
    }

    #[test]
    fn cooldown_holds_ten_minutes_after_a_change() {
        let mut rig = Rig::new(east_only());
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.95, 4.0), node("m2", "media", "us-east", "serving", 0.95, 4.0)]);
        rig.run(&rows, T0, 1);
        assert_eq!(rig.provider.calls.borrow().len(), 1, "one node above 0.9 for 1 min");
        // the new nodes have not joined and load stays high: nothing for 10 min
        rig.run(&rows, T0 + 120.0, 8);
        assert_eq!(rig.provider.calls.borrow().len(), 1, "cooldown");
        rig.run(&rows, T0 + 60.0 + COOLDOWN + 60.0, 1);
        assert_eq!(rig.provider.calls.borrow().len(), 2, "after the cooldown the rule fires again");
    }

    #[test]
    fn scale_in_drains_the_node_with_the_fewest_rooms_then_removes_and_deletes_it() {
        let mut rig = Rig::new(east_only());
        let media = [node("m1", "media", "us-east", "serving", 0.1, 3.0), node("m2", "media", "us-east", "serving", 0.1, 1.0), node("m3", "media", "us-east", "serving", 0.1, 2.0), node("m4", "media", "us-east", "serving", 0.1, 5.0)];
        let rows = with(quiet("us-east"), &media);
        rig.run(&rows, T0, 29);
        assert!(rig.fleet.calls.borrow().is_empty(), "not 30 min yet");
        rig.run(&rows, T0 + IN_FOR, 0);
        assert_eq!(*rig.fleet.calls.borrow(), [format!("drain m2 {AUTO_DRAIN_MAX}")], "the fewest rooms, drained first with the automatic limit");
        assert!(rig.provider.calls.borrow().is_empty(), "nothing deleted while it drains");
        // draining with rooms: it waits
        let mut rows2 = rows.clone();
        rows2.iter_mut().find(|r| r.id == "m2").unwrap().state = "draining".into();
        rig.run(&rows2, T0 + IN_FOR + 60.0, 3);
        assert_eq!(rig.fleet.calls.borrow().len(), 1);
        // its rooms ended: removed (certificate revoked) and its instance deleted
        rows2.iter_mut().find(|r| r.id == "m2").unwrap().rooms = Some(0.0);
        rig.run(&rows2, T0 + IN_FOR + 300.0, 0);
        assert_eq!(rig.fleet.calls.borrow().last().map(String::as_str), Some("remove m2"));
        assert_eq!(*rig.provider.calls.borrow(), [format!("delete us-east/media {}/virtualMachines/m2", crate::capacity_policy::tests::scale_set("s"))]);
        let actions = rig.actions();
        assert!(actions.contains(&"capacity.scale-in us-east/media".to_string()) && actions.contains(&"capacity.remove us-east/media".to_string()), "{actions:?}");
        // a node that never drains in time is removed after the automatic drain limit
        let mut slow = Rig::new(east_only());
        slow.run(&rows, T0, 30);
        let mut rows3 = rows.clone();
        rows3.iter_mut().find(|r| r.id == "m2").unwrap().state = "draining".into();
        slow.run(&rows3, T0 + IN_FOR + AUTO_DRAIN_MAX, 0);
        assert_eq!(slow.fleet.calls.borrow().len(), 1);
        slow.run(&rows3, T0 + IN_FOR + AUTO_DRAIN_MAX + REMOVE_GRACE + 1.0, 0);
        assert_eq!(slow.fleet.calls.borrow().last().map(String::as_str), Some("remove m2"));
    }

    #[test]
    fn scale_in_keeps_n_plus_one_and_the_minimum() {
        // two nodes at the floor (min 2): never in, however idle
        let mut rig = Rig::new(east_only());
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.0, 0.0), node("m2", "media", "us-east", "serving", 0.0, 0.0)]);
        rig.run(&rows, T0, 60);
        assert!(rig.fleet.calls.borrow().is_empty() && rig.provider.calls.borrow().is_empty());
        // three nodes averaging 0.25: below 0.3, but after a removal demand 0.75 would exceed 0.7 x (2 - 1): kept
        let mut keep = Rig::new(east_only());
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.25, 1.0), node("m2", "media", "us-east", "serving", 0.25, 1.0), node("m3", "media", "us-east", "serving", 0.25, 1.0)]);
        keep.run(&rows, T0, 60);
        assert!(keep.fleet.calls.borrow().is_empty(), "N+1 after the removal decides");
    }

    #[test]
    fn min_max_and_the_license_are_never_crossed() {
        // below min: grows to min at once
        let mut rig = Rig::new(east_only());
        rig.run(&with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.1, 0.0)]), T0, 0);
        assert_eq!(*rig.provider.calls.borrow(), ["set us-east/media 2"]);
        // at max with every node hot: nothing is asked above max
        let mut full = Rig::new(east_only());
        let hot: Vec<Row> = (0..12).map(|i| node(&format!("m{i}"), "media", "us-east", "serving", 0.99, 9.0)).collect();
        full.run(&with(quiet("us-east"), &hot), T0, 20);
        assert!(full.provider.calls.borrow().is_empty());
        // above max (the policy was lowered): shrinks by one, with the fewest rooms
        let mut over = Rig::new(east_only());
        let many: Vec<Row> = (0..13).map(|i| node(&format!("m{i:02}"), "media", "us-east", "serving", 0.5, f64::from(20 - i))).collect();
        over.run(&with(quiet("us-east"), &many), T0, 0);
        assert_eq!(*over.fleet.calls.borrow(), [format!("drain m12 {AUTO_DRAIN_MAX}")]);
        // relays: recommended only up to the license (two relays, license 3, max 4): add 1, never 2
        let mut relays = Rig::new(policy(|p| {
            p["regions"].as_object_mut().unwrap().shift_remove("eu-onprem");
            p["regions"]["us-east"]["relay"] = json!({"min": 2, "max": 4});
        }));
        relays.relays = 3;
        let rows = vec![node("r1", "relay", "us-east", "serving", 1.0, 0.0), node("r2", "relay", "us-east", "serving", 1.0, 0.0), node("t1", "turn", "us-east", "serving", 0.0, 0.0)];
        relays.run(&rows, T0, 10);
        let recs = relays.c.view(Some(&relays.policy), &rows, T0).get("recommendations").cloned().unwrap();
        let rec = recs.as_array().unwrap().iter().find(|r| r["role"] == "relay").cloned().unwrap();
        assert_eq!((rec["action"].as_str(), rec["count"].as_u64()), (Some("add"), Some(1)));
        assert!(relays.provider.calls.borrow().iter().all(|c| !c.contains("/relay")), "relays never go through a provider (Q2)");
        // at the license already: nothing to recommend for relays
        let mut capped = Rig::new(relays.policy.clone());
        capped.relays = 2;
        capped.run(&rows, T0, 10);
        assert!(capped.c.view(Some(&capped.policy), &rows, T0)["recommendations"].as_array().unwrap().iter().all(|r| r["role"] != "relay"));
    }

    #[test]
    fn manual_mode_never_calls_a_provider_and_recommends_once() {
        let mut rig = Rig::new(policy(|p| {
            p["regions"].as_object_mut().unwrap().shift_remove("us-east");
        }));
        // two nodes at 0.65: demand 1.3 is above the 0.7 one node holds, and three nodes hold it with one lost
        let rows = with(quiet("eu-onprem"), &[node("m1", "media", "eu-onprem", "serving", 0.65, 3.0), node("m2", "media", "eu-onprem", "serving", 0.65, 3.0)]);
        rig.run(&rows, T0, 15);
        assert!(rig.provider.calls.borrow().is_empty(), "manual: no provider call");
        assert!(rig.fleet.calls.borrow().is_empty(), "manual: no drain either");
        let view = rig.c.view(Some(&rig.policy), &rows, T0 + 900.0);
        let rec = view["recommendations"].as_array().unwrap().iter().find(|r| r["role"] == "media").cloned().unwrap();
        assert_eq!(rec["words"], "eu-onprem media pool at 65 percent for 5 min: add 1 media node");
        let recommends = rig.actions().iter().filter(|a| *a == "capacity.recommend eu-onprem/media").count();
        assert_eq!(recommends, 1, "audited once, not every minute");
        let attention = rig.c.attention();
        assert!(attention.iter().any(|(k, a)| *k == "capacity-recommend" && a["region"] == "eu-onprem" && a["action"] == "add 1 media node" && a["percent"] == 65));
        // load falls: the recommendation goes
        let calm = with(quiet("eu-onprem"), &[node("m1", "media", "eu-onprem", "serving", 0.3, 3.0), node("m2", "media", "eu-onprem", "serving", 0.3, 3.0)]);
        rig.run(&calm, T0 + 960.0, 0);
        assert!(!rig.c.recommendations.contains_key("eu-onprem/media"));
        assert!(rig.c.attention().iter().all(|(_, a)| a["pool"] != "media"));
    }

    #[test]
    fn denied_access_stops_automatic_mode_with_an_alert_until_resumed() {
        let mut rig = Rig::new(east_only());
        *rig.provider.deny.borrow_mut() = true;
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.1, 0.0)]);
        rig.run(&rows, T0, 0);
        assert_eq!(rig.provider.calls.borrow().len(), 1);
        let view = rig.c.view(Some(&rig.policy), &rows, T0);
        assert_eq!(view["alerts"][0]["region"], "us-east");
        assert_eq!(view["regions"][0]["stopped"]["why"], "Azure refused access (403 AuthorizationFailed)");
        assert!(rig.c.attention().iter().any(|(k, a)| *k == "capacity-denied" && a["region"] == "us-east"));
        assert!(rig.actions().contains(&"capacity.denied us-east/media".to_string()));
        // stopped: the region now only recommends
        rig.run(&rows, T0 + 60.0, 5);
        assert_eq!(rig.provider.calls.borrow().len(), 1, "no provider call while stopped");
        assert!(rig.c.recommendations.contains_key("us-east/media"));
        // resumed by an admin: automatic again
        *rig.provider.deny.borrow_mut() = false;
        assert!(rig.c.resume("us-east", "admin@acme.com", &rig.log, T0 + 400.0));
        assert!(!rig.c.resume("us-east", "admin@acme.com", &rig.log, T0 + 400.0));
        rig.run(&rows, T0 + 420.0, 0);
        assert_eq!(rig.provider.calls.borrow().last().map(String::as_str), Some("set us-east/media 2"));
    }

    #[test]
    fn every_decision_is_audited_with_its_signals_and_survives_a_restart() {
        let dir = crate::meet_tls::testpki::dir("capacity");
        let log = Log::default();
        let (provider, fleet) = (Fake::default(), FakeFleet::default());
        let p = east_only();
        let rows = with(quiet("us-east"), &[node("m1", "media", "us-east", "serving", 0.1, 0.0)]);
        {
            let mut c = Controller::new(Some(&dir));
            c.tick(&Input { policy: Some(&p), rows: &rows, license_relays: 10, now: T0 }, &fleet, Some(&provider), &log);
        }
        let entries = log.0.lock().clone();
        assert_eq!(entries.len(), 1);
        let (action, target, d) = &entries[0];
        assert_eq!((action.as_str(), target.as_str()), ("capacity.scale-out", "us-east/media"));
        for k in ["at", "region", "role", "action", "mode", "from", "to", "reason", "signals"] {
            assert!(d.get(k).is_some(), "{k}");
        }
        assert_eq!(d["reason"], "below the pool's minimum");
        // after a restart the cooldown and the decision are still there
        let mut c = Controller::new(Some(&dir));
        assert_eq!(c.view(Some(&p), &rows, T0)["decisions"][0]["action"], "scale-out");
        c.tick(&Input { policy: Some(&p), rows: &rows, license_relays: 10, now: T0 + 60.0 }, &fleet, Some(&provider), &log);
        assert_eq!(provider.calls.borrow().len(), 1, "the cooldown and the desired count came back from the file");
    }

    /// A fake adapter serving one region only.
    struct Only<'a>(&'a Fake, &'static str);

    impl Provider for Only<'_> {
        fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError> {
            self.0.set_desired_count(region, role, count)
        }
        fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError> {
            self.0.delete_instance(region, role, instance)
        }
        fn serves(&self, region: &str) -> bool {
            region == self.1
        }
    }

    /// SC-1f: each automatic region goes to the adapter of its cloud; a region whose cloud this relay holds no
    /// credentials for gets a recommendation and no provider call.
    #[test]
    fn each_region_goes_to_the_adapter_of_its_cloud() {
        let p = check(&crate::capacity_policy::tests::clouds(1_800_000_000)).unwrap();
        let (aws, gcp, fleet, log) = (Fake::default(), Fake::default(), FakeFleet::default(), Log::default());
        let (only_aws, only_gcp) = (Only(&aws, "us-west"), Only(&gcp, "us-central"));
        let mut c = Controller::new(None);
        let both = Providers(vec![&only_aws as &dyn Provider, &only_gcp]);
        c.tick(&Input { policy: Some(&p), rows: &[], license_relays: 10, now: T0 }, &fleet, Some(&both), &log);
        assert_eq!(*aws.calls.borrow(), ["set us-west/media 1", "set us-west/turn 1"]);
        assert_eq!(*gcp.calls.borrow(), ["set us-central/media 1", "set us-central/turn 1"]);
        let recommended: Vec<String> = c.view(Some(&p), &[], T0)["recommendations"].as_array().unwrap().iter().map(|r| format!("{}/{}", r["region"].as_str().unwrap(), r["role"].as_str().unwrap())).collect();
        assert!(recommended.contains(&"us-east/media".to_string()), "Azure: no credentials here, so a recommendation: {recommended:?}");
        assert!(!recommended.iter().any(|r| r.starts_with("us-west/") && r != "us-west/relay"), "{recommended:?}");
        // without the Google Cloud adapter its region is recommended too
        let (aws, fleet, log) = (Fake::default(), FakeFleet::default(), Log::default());
        let only_aws = Only(&aws, "us-west");
        let mut c = Controller::new(None);
        let one = Providers(vec![&only_aws as &dyn Provider]);
        c.tick(&Input { policy: Some(&p), rows: &[], license_relays: 10, now: T0 }, &fleet, Some(&one), &log);
        assert_eq!(aws.calls.borrow().len(), 2);
        assert!(c.view(Some(&p), &[], T0)["recommendations"].as_array().unwrap().iter().any(|r| r["region"] == "us-central" && r["role"] == "media"));
        assert_eq!(one.set_desired_count("us-central", "media", 2), Err(ProviderError::Failed("this relay holds no credentials for the cloud of us-central".into())));
    }
}
