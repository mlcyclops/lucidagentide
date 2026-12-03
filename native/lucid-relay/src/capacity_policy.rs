// SC-1d (contract SC-1 revision 6, sections 2.4, 6 and 12 P1): the capacity policy, signed by the organization root
// (or the signer's intermediate) like the other signed org objects (org storage and AI maps), set once and changed by
// an admin's step-up:
//
//   {"v": 1, "org": "<org id>", "issued": <unix s>, "expires": <unix s>,
//    "regions": {"<region>": {"relay": {"min", "max"}, "media": {"min", "max"}, "turn": {"min", "max"},
//                             "mode": "auto" | "manual",
//                             "provider": {"kind": "manual"} |
//                                         {"kind": "azure", "subscription", "location", "scale_sets": {"media", "turn"}} |
//                                         {"kind": "aws", "account", "region", "auto_scaling_groups": {"media", "turn"}} |
//                                         {"kind": "gcp", "project", "region", "instance_groups": {"media", "turn"}}}}}
//
// SC-1f adds `aws` (Auto Scaling group names in the policy's account and AWS region) and `gcp` (managed instance groups,
// `projects/<project>/regions/<region>/instanceGroupManagers/<name>` or the zonal form in a zone of the region).
//
// Wire `{policy, sig, chain}`; the signed bytes are `lp("lucid-meet-capacity-policy-v1", CE-1 canonical JSON)`. A
// relay keeps one capacity policy (its node pools belong to one deployment): a newer `issued` of the same org replaces
// it; another org's is refused while the held one is in date. The relay maximums summed over regions never exceed the
// license's `relays` (6), and `auto` needs a license edition other than `standard` (6: autoscaling is Enterprise).
// Mode `auto` needs a provider with a scale set; relays are never scaled by a provider (Q2, P1: an admin signs the
// directory), so a scale set names only `media` or `turn`.

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::codec::sha256_hex;
use crate::meet_json as pj;
use crate::meet_org_policy::{self as op, PolicyError};
use crate::meet_x509::{ecdsa_sha256_verified, Cert, Crl};

pub type Obj = Map<String, Value>;

const LABEL: &str = "lucid-meet-capacity-policy-v1";
const KEYS: &[&str] = &["v", "org", "issued", "expires", "regions"];
const WIRE_KEYS: &[&str] = &["policy", "sig", "chain"];
const REGION_KEYS: &[&str] = &["relay", "media", "turn", "mode", "provider"];
const REGION_REQUIRED: &[&str] = &["relay", "media", "turn", "mode"];
const AZURE_KEYS: &[&str] = &["kind", "subscription", "location", "scale_sets"];
const AWS_KEYS: &[&str] = &["kind", "account", "region", "auto_scaling_groups"];
const GCP_KEYS: &[&str] = &["kind", "project", "region", "instance_groups"];
const REGIONS_MAX: usize = 32;
/// The most nodes one pool of one region may hold.
pub const POOL_MAX: i64 = 1000;
const SIGNED_MAX: usize = 64 * 1024;
const LIFE_MAX: i64 = 400 * 86_400;
const SKEW: i64 = 300;
const MAX_INT: i64 = (1 << 53) - 1;
/// The pools of a region, in the order the console shows them.
pub const ROLES: [&str; 3] = ["relay", "media", "turn"];
/// The pools a provider scale set may resize (2.4: relays are added by an admin).
pub const SCALED_ROLES: [&str; 2] = ["media", "turn"];

pub const SHAPE: &str = "the signed capacity policy must be {policy, sig, chain}";
pub const NOT_NEWER: &str = "that capacity policy is not newer than the one this relay holds";
pub const BAD_SIG: &str = "the capacity policy's signature does not verify";
pub const EXPIRED: &str = "the capacity policy has expired";
pub const AUTO_EDITION: &str = "automatic capacity needs an Enterprise license; set every region to manual";

/// A pool's redundancy floor and ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min: u32,
    pub max: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Manual,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Manual => "manual",
        }
    }
}

/// An Azure provider block: the subscription, the Azure location and the scale set (ARM resource id) per pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Azure {
    pub subscription: String,
    pub location: String,
    pub scale_sets: IndexMap<String, String>,
}

/// SC-1f: an AWS provider block: the account, the AWS region and the Auto Scaling group name per pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aws {
    pub account: String,
    pub region: String,
    pub groups: IndexMap<String, String>,
}

/// SC-1f: a Google Cloud provider block: the project, the Google Cloud region and the managed instance group
/// (`projects/<project>/regions/<region>/instanceGroupManagers/<name>`, or `zones/<zone>`) per pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gcp {
    pub project: String,
    pub region: String,
    pub groups: IndexMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Provider {
    Manual,
    Azure(Azure),
    Aws(Aws),
    Gcp(Gcp),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub relay: Bounds,
    pub media: Bounds,
    pub turn: Bounds,
    pub mode: Mode,
    pub provider: Provider,
}

impl Region {
    pub fn bounds(&self, role: &str) -> Bounds {
        match role {
            "relay" => self.relay,
            "media" => self.media,
            _ => self.turn,
        }
    }

    /// The Azure block, when the region names one.
    pub fn azure(&self) -> Option<&Azure> {
        match &self.provider {
            Provider::Azure(a) => Some(a),
            _ => None,
        }
    }

    /// The AWS block, when the region names one.
    pub fn aws(&self) -> Option<&Aws> {
        match &self.provider {
            Provider::Aws(a) => Some(a),
            _ => None,
        }
    }

    /// The Google Cloud block, when the region names one.
    pub fn gcp(&self) -> Option<&Gcp> {
        match &self.provider {
            Provider::Gcp(g) => Some(g),
            _ => None,
        }
    }

    /// The scale set of `role` (media or TURN) in this region's Azure block.
    pub fn scale_set(&self, role: &str) -> Option<&str> {
        self.azure().and_then(|a| a.scale_sets.get(role)).map(String::as_str)
    }

    /// The provider's group of `role` (media or TURN), whatever the provider: an Azure scale set, an Auto Scaling group
    /// or a managed instance group.
    pub fn group(&self, role: &str) -> Option<&str> {
        let groups = match &self.provider {
            Provider::Manual => return None,
            Provider::Azure(a) => &a.scale_sets,
            Provider::Aws(a) => &a.groups,
            Provider::Gcp(g) => &g.groups,
        };
        groups.get(role).map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub org: String,
    pub issued: i64,
    pub expires: i64,
    pub regions: IndexMap<String, Region>,
}

impl Policy {
    /// The relay maximums summed over regions (what 6 compares with the license's `relays`).
    pub fn relay_max(&self) -> u64 {
        self.regions.values().map(|r| u64::from(r.relay.max)).sum()
    }
}

fn bad(m: impl Into<String>) -> PolicyError {
    PolicyError::Bad(m.into())
}

fn refused(m: impl Into<String>) -> PolicyError {
    PolicyError::Refused(m.into())
}

/// An object whose keys are among `allowed` and include `required`.
fn object<'a>(v: &'a Value, allowed: &[&str], required: &[&str], what: &str) -> Result<&'a Obj, PolicyError> {
    let o = v.as_object().ok_or_else(|| bad(format!("{what} must be an object")))?;
    if let Some(k) = o.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(bad(format!("{what} has an unknown key {k}")));
    }
    if let Some(k) = required.iter().find(|k| !o.contains_key(**k)) {
        return Err(bad(format!("{what} needs {k}")));
    }
    Ok(o)
}

fn int(v: Option<&Value>, what: &str, low: i64, high: i64) -> Result<i64, PolicyError> {
    v.filter(|x| !x.is_boolean()).and_then(Value::as_i64).filter(|n| (low..=high).contains(n)).ok_or_else(|| bad(format!("{what} must be an integer from {low} to {high}")))
}

fn slug_ok(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// A lower-case GUID.
pub fn guid_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// An Azure location name (`eastus`, `westeurope`).
fn location_ok(s: &str) -> bool {
    (2..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// `/subscriptions/<subscription>/resourceGroups/<group>/providers/Microsoft.Compute/virtualMachineScaleSets/<name>`
/// (the fixed segments compared without case, as ARM does), in the policy's subscription.
pub fn scale_set_ok(id: &str, subscription: &str) -> bool {
    let p: Vec<&str> = id.split('/').collect();
    let group_ok = |g: &str| (1..=90).contains(&g.len()) && g.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'(' | b')')) && !g.ends_with('.');
    let name_ok = |n: &str| (1..=64).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    p.len() == 9
        && p[0].is_empty()
        && p[1].eq_ignore_ascii_case("subscriptions")
        && p[2].eq_ignore_ascii_case(subscription)
        && p[3].eq_ignore_ascii_case("resourceGroups")
        && group_ok(p[4])
        && p[5].eq_ignore_ascii_case("providers")
        && p[6].eq_ignore_ascii_case("Microsoft.Compute")
        && p[7].eq_ignore_ascii_case("virtualMachineScaleSets")
        && name_ok(p[8])
}

fn lower_word(w: &str) -> bool {
    !w.is_empty() && w.bytes().all(|c| c.is_ascii_lowercase())
}

/// SC-1f: an AWS account id (12 digits).
pub fn aws_account_ok(s: &str) -> bool {
    s.len() == 12 && s.bytes().all(|c| c.is_ascii_digit())
}

/// An AWS region name (`us-east-1`, `us-gov-west-1`): two letters, one or more words, then a number.
pub fn aws_region_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    s.len() <= 32 && p.len() >= 3 && p[0].len() == 2 && lower_word(p[0]) && p[1..p.len() - 1].iter().all(|w| lower_word(w)) && p.last().is_some_and(|n| (1..=2).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
}

/// An Auto Scaling group name as deploy/aws makes them: 1 to 255 of letters, digits, `.`, `_` and `-`.
pub fn asg_name_ok(s: &str) -> bool {
    (1..=255).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// A Google Cloud project id: 6 to 30 of a-z, 0-9 and `-`, starting with a letter, not ending with `-`.
pub fn gcp_project_ok(s: &str) -> bool {
    (6..=30).contains(&s.len()) && s.starts_with(|c: char| c.is_ascii_lowercase()) && !s.ends_with('-') && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// A Google Cloud region (`us-east1`, `europe-west4`): words joined by `-`, the last one ending in one or two digits.
pub fn gcp_region_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    let last_ok = |w: &str| {
        let digits = w.bytes().rev().take_while(u8::is_ascii_digit).count();
        (1..=2).contains(&digits) && lower_word(&w[..w.len() - digits])
    };
    s.len() <= 32 && p.len() >= 2 && p[..p.len() - 1].iter().all(|w| lower_word(w)) && p.last().is_some_and(|w| last_ok(w))
}

/// A zone of a Google Cloud region (`us-east1-b`).
pub fn gcp_zone_in(zone: &str, region: &str) -> bool {
    zone.strip_prefix(region).and_then(|z| z.strip_prefix('-')).is_some_and(|z| z.len() == 1 && lower_word(z))
}

/// A Compute Engine resource name (RFC 1035): 1 to 63 of a-z, 0-9 and `-`, starting with a letter, not ending with `-`.
pub fn gce_name_ok(s: &str) -> bool {
    (1..=63).contains(&s.len()) && s.starts_with(|c: char| c.is_ascii_lowercase()) && !s.ends_with('-') && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// A managed instance group of `project`: `projects/<project>/regions/<region>/instanceGroupManagers/<name>`, or the
/// zonal `projects/<project>/zones/<zone>/instanceGroupManagers/<name>` in a zone of `region`.
pub fn instance_group_ok(path: &str, project: &str, region: &str) -> bool {
    let p: Vec<&str> = path.split('/').collect();
    p.len() == 6
        && p[0] == "projects"
        && p[1] == project
        && ((p[2] == "regions" && p[3] == region) || (p[2] == "zones" && gcp_zone_in(p[3], region)))
        && p[4] == "instanceGroupManagers"
        && gce_name_ok(p[5])
}

/// A provider block's group per pool (`media`, `turn`; at least one), each checked by `ok`.
fn groups(v: &Value, what: &str, ok: impl Fn(&str) -> bool, words: &str) -> Result<IndexMap<String, String>, PolicyError> {
    let sets = object(v, &SCALED_ROLES, &[], what)?;
    if sets.is_empty() {
        return Err(bad(format!("{what} must name the media or turn group")));
    }
    let mut out = IndexMap::new();
    for (role, id) in sets {
        let id = id.as_str().filter(|id| ok(id)).ok_or_else(|| bad(format!("{what}.{role} must be {words}")))?;
        out.insert(role.clone(), id.to_string());
    }
    Ok(out)
}

fn bounds(v: Option<&Value>, what: &str) -> Result<Bounds, PolicyError> {
    let o = object(v.unwrap_or(&Value::Null), &["min", "max"], &["min", "max"], what)?;
    let min = int(o.get("min"), &format!("{what}.min"), 0, POOL_MAX)?;
    let max = int(o.get("max"), &format!("{what}.max"), 0, POOL_MAX)?;
    if min > max {
        return Err(bad(format!("{what}.min is above its max")));
    }
    Ok(Bounds { min: min as u32, max: max as u32 })
}

fn provider(v: Option<&Value>, at: &str) -> Result<Provider, PolicyError> {
    let Some(v) = v else { return Ok(Provider::Manual) };
    let what = format!("{at}.provider");
    let kind = v.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "manual" => {
            object(v, &["kind"], &["kind"], &what)?;
            Ok(Provider::Manual)
        }
        "azure" => {
            let o = object(v, AZURE_KEYS, AZURE_KEYS, &what)?;
            let subscription = o["subscription"].as_str().filter(|s| guid_ok(s)).ok_or_else(|| bad(format!("{what}.subscription must be a lower-case subscription id")))?;
            let location = o["location"].as_str().filter(|s| location_ok(s)).ok_or_else(|| bad(format!("{what}.location must be an Azure location name")))?;
            let sets = object(&o["scale_sets"], &SCALED_ROLES, &[], &format!("{what}.scale_sets"))?;
            if sets.is_empty() {
                return Err(bad(format!("{what}.scale_sets must name the media or turn scale set")));
            }
            let mut scale_sets = IndexMap::new();
            for (role, id) in sets {
                let id = id.as_str().filter(|id| scale_set_ok(id, subscription)).ok_or_else(|| bad(format!("{what}.scale_sets.{role} must be a scale set resource id in subscription {subscription}")))?;
                scale_sets.insert(role.clone(), id.to_string());
            }
            Ok(Provider::Azure(Azure { subscription: subscription.into(), location: location.into(), scale_sets }))
        }
        "aws" => {
            let o = object(v, AWS_KEYS, AWS_KEYS, &what)?;
            let account = o["account"].as_str().filter(|s| aws_account_ok(s)).ok_or_else(|| bad(format!("{what}.account must be a 12-digit AWS account id")))?;
            let region = o["region"].as_str().filter(|s| aws_region_ok(s)).ok_or_else(|| bad(format!("{what}.region must be an AWS region name")))?;
            let groups = groups(&o["auto_scaling_groups"], &format!("{what}.auto_scaling_groups"), asg_name_ok, "an Auto Scaling group name")?;
            Ok(Provider::Aws(Aws { account: account.into(), region: region.into(), groups }))
        }
        "gcp" => {
            let o = object(v, GCP_KEYS, GCP_KEYS, &what)?;
            let project = o["project"].as_str().filter(|s| gcp_project_ok(s)).ok_or_else(|| bad(format!("{what}.project must be a Google Cloud project id")))?;
            let region = o["region"].as_str().filter(|s| gcp_region_ok(s)).ok_or_else(|| bad(format!("{what}.region must be a Google Cloud region name")))?;
            let words = format!("a managed instance group of project {project} in {region}");
            let groups = groups(&o["instance_groups"], &format!("{what}.instance_groups"), |g| instance_group_ok(g, project, region), &words)?;
            Ok(Provider::Gcp(Gcp { project: project.into(), region: region.into(), groups }))
        }
        _ => Err(bad(format!("{what}.kind must be manual, azure, aws or gcp"))),
    }
}

/// The field rules of a capacity policy (Bad naming the field).
pub fn check(policy: &Value) -> Result<Policy, PolicyError> {
    let o = object(policy, KEYS, KEYS, "the capacity policy")?;
    int(o.get("v"), "v", 1, 1)?;
    let org = o["org"].as_str().filter(|s| slug_ok(s)).ok_or_else(|| bad("org must be 1 to 32 of a-z, 0-9 and -"))?;
    let issued = int(o.get("issued"), "issued", 1, MAX_INT)?;
    let expires = int(o.get("expires"), "expires", 1, MAX_INT)?;
    if expires <= issued || expires - issued > LIFE_MAX {
        return Err(bad("expires must be after issued, at most 400 days later"));
    }
    let raw = o["regions"].as_object().ok_or_else(|| bad("regions must be an object"))?;
    if raw.is_empty() || raw.len() > REGIONS_MAX {
        return Err(bad(format!("regions must name 1 to {REGIONS_MAX} regions")));
    }
    let mut regions = IndexMap::new();
    for (name, r) in raw {
        if !crate::meet_hub::nodes::region_ok(name) {
            return Err(bad(format!("{name} is not a region name (1 to 32 lower-case letters, digits and hyphens)")));
        }
        let ro = object(r, REGION_KEYS, REGION_REQUIRED, &format!("regions.{name}"))?;
        let mode = match ro["mode"].as_str() {
            Some("auto") => Mode::Auto,
            Some("manual") => Mode::Manual,
            _ => return Err(bad(format!("regions.{name}.mode must be auto or manual"))),
        };
        let region = Region {
            relay: bounds(ro.get("relay"), &format!("regions.{name}.relay"))?,
            media: bounds(ro.get("media"), &format!("regions.{name}.media"))?,
            turn: bounds(ro.get("turn"), &format!("regions.{name}.turn"))?,
            mode,
            provider: provider(ro.get("provider"), &format!("regions.{name}"))?,
        };
        if mode == Mode::Auto && region.provider == Provider::Manual {
            return Err(bad(format!("regions.{name}: automatic mode needs a provider with a scale set")));
        }
        regions.insert(name.clone(), region);
    }
    Ok(Policy { org: org.into(), issued, expires, regions })
}

/// 6: the relay maximums within the license's `relays`, and `auto` only beyond the standard edition.
pub fn check_license(policy: &Policy, relays: i64, edition: Option<&str>) -> Result<(), String> {
    let sum = policy.relay_max();
    if sum > relays.max(0) as u64 {
        return Err(format!("the policy's relay maximums add up to {sum}, above the {relays} relays the license allows"));
    }
    if edition == Some("standard") && policy.regions.values().any(|r| r.mode == Mode::Auto) {
        return Err(AUTO_EDITION.into());
    }
    Ok(())
}

/// `lp("lucid-meet-capacity-policy-v1", canonical JSON)`; empty JSON for a policy canonical JSON refuses (every
/// caller checks it first).
pub fn signed_bytes(policy: &Value) -> Vec<u8> {
    let json = op::canonical_json(policy).unwrap_or_default();
    op::lp(&[LABEL.as_bytes(), &json])
}

/// The hash a policy has once signed (`Verified::hash`): SHA-256 of its signed bytes, hex. The console's
/// `meet.capacity.sign` request names the policy by it.
pub fn hash(policy: &Value) -> String {
    sha256_hex(&signed_bytes(policy))
}

/// A verified signed capacity policy.
#[derive(Clone, Debug)]
pub struct Verified {
    pub wire: Obj,
    pub policy: Policy,
    pub hash: String,
    /// "root" or the intermediate's serial (hex).
    pub signer: String,
}

/// A relay's check of a signed capacity policy, as `verify_storage_map` checks a map: the root-signed signer policy,
/// the signature by the root or the signer's current (or previous) intermediate valid at `issued` and not in the
/// root's CRL, the field rules, in date, and an org the root assigned domains to.
pub fn verify(wire: &Value, root: &Cert, signer_policy: &Obj, root_crl: Option<&Crl>, previous_serial: &str, now: f64) -> Result<Verified, PolicyError> {
    let w = wire.as_object().filter(|w| w.len() == WIRE_KEYS.len() && WIRE_KEYS.iter().all(|k| w.contains_key(*k))).ok_or_else(|| bad(SHAPE))?;
    if op::canonical_json(wire)?.len() > SIGNED_MAX {
        return Err(bad("the signed capacity policy is larger than 64 KB"));
    }
    if !op::verify_signer_policy(root, signer_policy) {
        return Err(refused("the signer policy is not signed by the root"));
    }
    let terms = op::signer_terms(signer_policy)?;
    let p = w["policy"].as_object().ok_or_else(|| bad("policy must be an object"))?;
    let issued = int(p.get("issued"), "issued", 1, MAX_INT)?;
    if issued as f64 > now + SKEW as f64 {
        return Err(refused("the capacity policy is dated in the future"));
    }
    op::canonical_json(&w["policy"])?;
    let sig = pj::b64_strict(&pj::py_str(&w["sig"])).ok_or("sig must be base64")?;
    let chain = match &w["chain"] {
        Value::Array(c) if c.len() <= 1 && c.iter().all(Value::is_string) => c,
        _ => return Err(bad("chain must be [] or [one intermediate PEM]")),
    };
    let inter = chain
        .first()
        .and_then(Value::as_str)
        .map(|pem| Some(pem).filter(|p| p.is_ascii()).and_then(Cert::from_pem).ok_or("the chain is not a certificate"))
        .transpose()?;
    let signer = match &inter {
        Some(c) => op::check_intermediate(c, root, &terms, previous_serial, issued, root_crl)?,
        None => "root".to_string(),
    };
    let data = signed_bytes(&w["policy"]);
    let spki = inter.as_ref().map_or(&root.spki, |c| &c.spki);
    if !ecdsa_sha256_verified(spki, &data, &sig) {
        return Err(refused(BAD_SIG));
    }
    let policy = check(&w["policy"])?;
    if policy.expires as f64 <= now {
        return Err(refused(EXPIRED));
    }
    if !terms.org_domains.contains_key(&policy.org) {
        return Err(refused(op::DOMAIN_REFUSED));
    }
    Ok(Verified { wire: w.clone(), policy, hash: sha256_hex(&data), signer })
}

/// The relay's one capacity policy (its pools belong to one deployment).
#[derive(Default)]
pub struct Store {
    pub held: Option<Verified>,
}

impl Store {
    /// Verify and keep a signed policy: a newer `issued` of the held org replaces it; another org's only once the held
    /// one expired. The license rule of 6 (`license`: the license's relays and edition) is checked before anything is
    /// kept. Ok(true) when it is new.
    #[allow(clippy::too_many_arguments)]
    pub fn accept(&mut self, wire: &Value, root: &Cert, signer_policy: &Obj, root_crl: Option<&Crl>, previous_serial: &str, now: f64, license: Option<(i64, Option<&str>)>) -> Result<(Verified, bool), PolicyError> {
        let v = verify(wire, root, signer_policy, root_crl, previous_serial, now)?;
        if let Some((relays, edition)) = license {
            check_license(&v.policy, relays, edition).map_err(PolicyError::Refused)?;
        }
        if let Some(h) = &self.held {
            if h.hash == v.hash {
                return Ok((h.clone(), false));
            }
            let held_live = (h.policy.expires as f64) > now;
            if h.policy.org != v.policy.org && held_live {
                return Err(refused(format!("this relay's capacity policy belongs to {}; it expires first", h.policy.org)));
            }
            if h.policy.org == v.policy.org && v.policy.issued <= h.policy.issued {
                return Err(refused(NOT_NEWER));
            }
        }
        self.held = Some(v.clone());
        Ok((v, true))
    }

    /// The policy in force at `now` (none once it expired).
    pub fn current(&self, now: f64) -> Option<&Verified> {
        self.held.as_ref().filter(|v| (v.policy.expires as f64) > now)
    }
}

/// The console's view of a policy (unsigned body with the signer).
pub fn view(v: &Verified) -> Value {
    let mut o = v.wire.get("policy").and_then(Value::as_object).cloned().unwrap_or_default();
    o.remove("v");
    o.insert("signer".into(), Value::from(v.signer.clone()));
    o.insert("hash".into(), Value::from(v.hash.clone()));
    Value::Object(o)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::meet_tls::testpki::{pem, Ca};
    use serde_json::json;

    pub(crate) const SUB: &str = "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0";

    pub(crate) fn scale_set(name: &str) -> String {
        format!("/subscriptions/{SUB}/resourceGroups/lucid-rg/providers/Microsoft.Compute/virtualMachineScaleSets/{name}")
    }

    /// The contract's example: us-east automatic on Azure, eu-onprem manual.
    pub(crate) fn example(now: i64) -> Value {
        json!({"v": 1, "org": "acme", "issued": now - 60, "expires": now + 30 * 86_400,
            "regions": {
                "us-east": {"relay": {"min": 2, "max": 4}, "media": {"min": 2, "max": 12}, "turn": {"min": 1, "max": 4}, "mode": "auto",
                            "provider": {"kind": "azure", "subscription": SUB, "location": "eastus",
                                         "scale_sets": {"media": scale_set("lucid-media-us-east"), "turn": scale_set("lucid-turn-us-east")}}},
                "eu-onprem": {"relay": {"min": 2, "max": 3}, "media": {"min": 1, "max": 6}, "turn": {"min": 1, "max": 2}, "mode": "manual"}}})
    }

    pub(crate) const ACCOUNT: &str = "123456789012";
    pub(crate) const PROJECT: &str = "acme-meet-prod";

    pub(crate) fn mig(name: &str) -> String {
        format!("projects/{PROJECT}/regions/us-east1/instanceGroupManagers/{name}")
    }

    /// SC-1f: the example with an AWS region (`us-west`, us-west-2) and a Google Cloud region (`us-central`, us-east1)
    /// added, both automatic.
    pub(crate) fn clouds(now: i64) -> Value {
        let mut p = example(now);
        p["regions"]["us-west"] = json!({"relay": {"min": 0, "max": 1}, "media": {"min": 1, "max": 8}, "turn": {"min": 1, "max": 3}, "mode": "auto",
            "provider": {"kind": "aws", "account": ACCOUNT, "region": "us-west-2", "auto_scaling_groups": {"media": "lucid-us-west-media", "turn": "lucid-us-west-turn"}}});
        p["regions"]["us-central"] = json!({"relay": {"min": 0, "max": 1}, "media": {"min": 1, "max": 8}, "turn": {"min": 1, "max": 3}, "mode": "auto",
            "provider": {"kind": "gcp", "project": PROJECT, "region": "us-east1", "instance_groups": {"media": mig("lucid-us-central-media"), "turn": mig("lucid-us-central-turn")}}});
        p
    }

    /// An organization root with a signer policy assigning `acme` its domain.
    pub(crate) struct Root {
        pub ca: Ca,
        pub cert: Cert,
        pub signer_policy: Obj,
    }

    pub(crate) fn root() -> Root {
        let ca = Ca::new("Acme Meet CA");
        let cert = Cert::from_der(&ca.der).unwrap();
        let mut signer_policy = json!({"v": 2, "org_domains": {"acme": ["acme.com"]}, "intermediate_serial": "1a"}).as_object().unwrap().clone();
        let sig = ca.key.sign(op::signer_policy_body(&signer_policy).as_bytes());
        signer_policy.insert("policy_sig".into(), json!(pj::b64(&sig)));
        Root { ca, cert, signer_policy }
    }

    pub(crate) fn signed(r: &Root, policy: &Value) -> Value {
        let sig = r.ca.key.sign(&signed_bytes(policy));
        json!({"policy": policy, "sig": pj::b64(&sig), "chain": []})
    }

    fn words<T: std::fmt::Debug>(r: Result<T, PolicyError>) -> String {
        r.map(|_| "ok".to_string()).unwrap_or_else(|e| e.to_string())
    }

    /// The shared vectors (tests/org_capacity_v1.json, copied byte for byte from the Meeting Hub repository's
    /// tests/vectors/, made by make_org_capacity_v1.py with the Python signing helpers): every case kept by this
    /// relay's store with its license and held policy gives the Python verdict.
    #[test]
    fn the_shared_capacity_vectors_give_the_expected_verdicts() {
        let path = format!("{}/tests/org_capacity_v1.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e} (copy it from the Meeting Hub repository's tests/vectors/)"));
        let doc: Value = serde_json::from_str(&text).unwrap();
        let root = Cert::from_pem(doc["root_pem"].as_str().unwrap()).unwrap();
        let crl = Crl::from_pem(doc["root_crl_pem"].as_str().unwrap().as_bytes()).unwrap();
        let now = doc["now"].as_f64().unwrap();
        let cases = doc["cases"].as_array().unwrap();
        let mut names = Vec::new();
        for case in cases {
            let name = case["name"].as_str().unwrap();
            names.push(name);
            let sp = case["signer_policy"].as_object().unwrap();
            assert!(op::verify_signer_policy(&root, sp), "{name}");
            let mut store = Store::default();
            if !case["held"].is_null() {
                store.held = Some(verify(&case["held"], &root, sp, Some(&crl), "", now).unwrap_or_else(|e| panic!("{name}: held: {e}")));
            }
            let license = &case["license"];
            let lic = Some((license["relays"].as_i64().unwrap(), license["edition"].as_str()));
            let verdict = match store.accept(&case["signed"], &root, sp, Some(&crl), "", now, lic) {
                Ok((v, _)) if Some(v.hash.as_str()) == case["policy_sha256"].as_str() => "ok".to_string(),
                Ok(_) => "hash differs".to_string(),
                Err(e) => e.to_string(),
            };
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{name}");
        }
        for want in ["root_signed", "intermediate_signed", "wrong_signer", "tampered_field", "relays_over_license", "auto_on_standard", "expired", "older_issued", "newer_issued"] {
            assert!(names.contains(&want), "the vectors lack {want}");
        }
        // the intermediate case is signed by the signer's intermediate, the root case by the root
        let signer_of = |n: &str| {
            let c = cases.iter().find(|c| c["name"] == n).unwrap();
            verify(&c["signed"], &root, c["signer_policy"].as_object().unwrap(), Some(&crl), "", now).unwrap().signer
        };
        assert_eq!((signer_of("root_signed"), signer_of("intermediate_signed")), ("root".to_string(), "2001".to_string()));
    }

    #[test]
    fn the_example_policy_reads_and_verifies() {
        let now = pj::now() as i64;
        let r = root();
        let v = verify(&signed(&r, &example(now)), &r.cert, &r.signer_policy, None, "", now as f64).unwrap();
        assert_eq!((v.policy.org.as_str(), v.signer.as_str(), v.policy.relay_max()), ("acme", "root", 7));
        let east = &v.policy.regions["us-east"];
        assert_eq!((east.mode, east.media, east.scale_set("media").map(str::to_string)), (Mode::Auto, Bounds { min: 2, max: 12 }, Some(scale_set("lucid-media-us-east"))));
        assert_eq!(east.azure().map(|a| a.location.as_str()), Some("eastus"));
        let eu = &v.policy.regions["eu-onprem"];
        assert_eq!((eu.mode, &eu.provider), (Mode::Manual, &Provider::Manual));
        let shown = view(&v);
        assert_eq!((shown["org"].as_str(), shown["signer"].as_str(), shown.get("v")), (Some("acme"), Some("root"), None));
    }

    #[test]
    fn a_policy_is_refused_for_its_signature_shape_dates_and_org() {
        let now = pj::now() as i64;
        let r = root();
        let ok = signed(&r, &example(now));
        // a changed field breaks the signature
        let mut changed = ok.clone();
        changed["policy"]["regions"]["us-east"]["media"]["max"] = json!(100);
        assert_eq!(words(verify(&changed, &r.cert, &r.signer_policy, None, "", now as f64)), BAD_SIG);
        // signed by another key
        let other = root();
        assert_eq!(words(verify(&signed(&other, &example(now)), &r.cert, &r.signer_policy, None, "", now as f64)), BAD_SIG);
        // a signer policy the root did not sign
        assert_eq!(words(verify(&ok, &r.cert, &other.signer_policy, None, "", now as f64)), "the signer policy is not signed by the root");
        // expired, or dated in the future
        assert_eq!(words(verify(&ok, &r.cert, &r.signer_policy, None, "", (now + 31 * 86_400) as f64)), EXPIRED);
        assert_eq!(words(verify(&ok, &r.cert, &r.signer_policy, None, "", (now - 3600) as f64)), "the capacity policy is dated in the future");
        // an org the root did not assign
        let mut p = example(now);
        p["org"] = json!("globex");
        assert_eq!(words(verify(&signed(&r, &p), &r.cert, &r.signer_policy, None, "", now as f64)), op::DOMAIN_REFUSED);
        // the wire's shape
        assert_eq!(words(verify(&json!({"policy": example(now), "sig": "AA=="}), &r.cert, &r.signer_policy, None, "", now as f64)), SHAPE);
    }

    #[test]
    fn field_rules() {
        let now = pj::now() as i64;
        let refused = |edit: &dyn Fn(&mut Value)| {
            let mut p = example(now);
            edit(&mut p);
            words(check(&p))
        };
        assert_eq!(refused(&|_| {}), "ok");
        assert_eq!(refused(&|p| p["regions"]["us-east"]["media"]["min"] = json!(13)), "regions.us-east.media.min is above its max");
        assert_eq!(refused(&|p| p["regions"]["us-east"]["media"]["max"] = json!(1001)), "regions.us-east.media.max must be an integer from 0 to 1000");
        assert_eq!(refused(&|p| p["regions"]["us-east"]["mode"] = json!("fast")), "regions.us-east.mode must be auto or manual");
        assert_eq!(refused(&|p| p["regions"]["eu-onprem"]["mode"] = json!("auto")), "regions.eu-onprem: automatic mode needs a provider with a scale set");
        // a scale set outside the policy's subscription, a relay scale set, an unknown key
        assert!(refused(&|p| p["regions"]["us-east"]["provider"]["scale_sets"]["media"] = json!(scale_set("x").replace(SUB, "11111111-2222-3333-4444-555555555555"))).contains("must be a scale set resource id in subscription"));
        assert_eq!(refused(&|p| p["regions"]["us-east"]["provider"]["scale_sets"]["relay"] = json!(scale_set("r"))), "regions.us-east.provider.scale_sets has an unknown key relay");
        assert_eq!(refused(&|p| p["regions"]["us-east"]["extra"] = json!(1)), "regions.us-east has an unknown key extra");
        assert_eq!(refused(&|p| p["regions"] = json!({"US East": p["regions"]["us-east"].clone()})), "US East is not a region name (1 to 32 lower-case letters, digits and hyphens)");
        assert_eq!(refused(&|p| p["expires"] = json!(now + 401 * 86_400)), "expires must be after issued, at most 400 days later");
        assert_eq!(refused(&|p| p["regions"]["us-east"]["provider"]["subscription"] = json!("NOT-A-GUID")), "regions.us-east.provider.subscription must be a lower-case subscription id");
        assert!(scale_set_ok(&scale_set("a").to_lowercase(), SUB), "ARM ids compare without case");
    }

    #[test]
    fn aws_and_gcp_providers_read_and_their_fields_are_checked() {
        let now = pj::now() as i64;
        let p = check(&clouds(now)).unwrap();
        let west = &p.regions["us-west"];
        assert_eq!(west.aws().map(|a| (a.account.as_str(), a.region.as_str())), Some((ACCOUNT, "us-west-2")));
        assert_eq!((west.group("media"), west.group("turn"), west.scale_set("media")), (Some("lucid-us-west-media"), Some("lucid-us-west-turn"), None));
        let central = &p.regions["us-central"];
        assert_eq!(central.gcp().map(|g| (g.project.as_str(), g.region.as_str())), Some((PROJECT, "us-east1")));
        assert_eq!(central.group("media").map(str::to_string), Some(mig("lucid-us-central-media")));
        assert_eq!(p.regions["us-east"].group("turn").map(str::to_string), Some(scale_set("lucid-turn-us-east")), "group() reads Azure's scale sets too");
        assert_eq!(p.regions["eu-onprem"].group("media"), None);
        let refused = |edit: &dyn Fn(&mut Value)| {
            let mut p = clouds(now);
            edit(&mut p);
            words(check(&p))
        };
        assert_eq!(refused(&|p| p["regions"]["us-west"]["provider"]["account"] = json!("12345678901")), "regions.us-west.provider.account must be a 12-digit AWS account id");
        assert_eq!(refused(&|p| p["regions"]["us-west"]["provider"]["region"] = json!("uswest2")), "regions.us-west.provider.region must be an AWS region name");
        assert_eq!(refused(&|p| p["regions"]["us-west"]["provider"]["auto_scaling_groups"] = json!({})), "regions.us-west.provider.auto_scaling_groups must name the media or turn group");
        assert_eq!(refused(&|p| p["regions"]["us-west"]["provider"]["auto_scaling_groups"]["media"] = json!("a:b")), "regions.us-west.provider.auto_scaling_groups.media must be an Auto Scaling group name");
        assert_eq!(refused(&|p| p["regions"]["us-west"]["provider"]["auto_scaling_groups"]["relay"] = json!("r")), "regions.us-west.provider.auto_scaling_groups has an unknown key relay");
        assert_eq!(refused(&|p| p["regions"]["us-west"]["provider"]["scale_sets"] = json!({})), "regions.us-west.provider has an unknown key scale_sets");
        assert_eq!(refused(&|p| p["regions"]["us-central"]["provider"]["project"] = json!("Acme")), "regions.us-central.provider.project must be a Google Cloud project id");
        assert_eq!(refused(&|p| p["regions"]["us-central"]["provider"]["region"] = json!("us-east")), "regions.us-central.provider.region must be a Google Cloud region name");
        let other_project = "projects/other-project/regions/us-east1/instanceGroupManagers/m";
        assert_eq!(refused(&|p| p["regions"]["us-central"]["provider"]["instance_groups"]["media"] = json!(other_project)), format!("regions.us-central.provider.instance_groups.media must be a managed instance group of project {PROJECT} in us-east1"));
        // a zonal group in a zone of the region passes; a zone of another region does not
        assert_eq!(refused(&|p| p["regions"]["us-central"]["provider"]["instance_groups"]["media"] = json!(format!("projects/{PROJECT}/zones/us-east1-b/instanceGroupManagers/m"))), "ok");
        assert!(refused(&|p| p["regions"]["us-central"]["provider"]["instance_groups"]["media"] = json!(format!("projects/{PROJECT}/zones/us-west1-b/instanceGroupManagers/m"))).contains("must be a managed instance group"));
        assert_eq!(refused(&|p| p["regions"]["us-central"]["provider"]["kind"] = json!("oracle")), "regions.us-central.provider.kind must be manual, azure, aws or gcp");
        for ok in ["us-east-1", "us-gov-west-1", "ap-southeast-2", "il-central-1"] {
            assert!(aws_region_ok(ok), "{ok}");
        }
        for bad in ["us-east", "useast-1", "us-east-123", "US-east-1", "-east-1"] {
            assert!(!aws_region_ok(bad), "{bad}");
        }
        for ok in ["us-east1", "europe-west4", "northamerica-northeast1", "me-central2"] {
            assert!(gcp_region_ok(ok), "{ok}");
        }
        for bad in ["us-east", "us-east123", "us_east1", "east1", "us-1"] {
            assert!(!gcp_region_ok(bad), "{bad}");
        }
        assert!(gcp_project_ok("acme-meet-prod") && !gcp_project_ok("acme-") && !gcp_project_ok("1acme-meet") && !gcp_project_ok("short"));
    }

    #[test]
    fn relay_maximums_above_the_license_are_refused_and_auto_needs_enterprise() {
        let now = pj::now() as i64;
        let p = check(&example(now)).unwrap();
        assert_eq!(check_license(&p, 7, Some("enterprise")), Ok(()));
        assert_eq!(check_license(&p, 6, Some("enterprise")), Err("the policy's relay maximums add up to 7, above the 6 relays the license allows".into()));
        assert_eq!(check_license(&p, 7, Some("standard")), Err(AUTO_EDITION.into()));
        // the store refuses it before anything is kept
        let r = root();
        let mut store = Store::default();
        let refusal = store.accept(&signed(&r, &example(now)), &r.cert, &r.signer_policy, None, "", now as f64, Some((6, Some("enterprise")))).unwrap_err();
        assert_eq!(refusal, PolicyError::Refused("the policy's relay maximums add up to 7, above the 6 relays the license allows".into()));
        assert!(store.held.is_none());
    }

    #[test]
    fn the_store_keeps_one_policy_and_takes_only_a_newer_one() {
        let now = pj::now() as i64;
        let r = root();
        let mut store = Store::default();
        let lic = Some((10, Some("enterprise")));
        let first = signed(&r, &example(now));
        assert!(store.accept(&first, &r.cert, &r.signer_policy, None, "", now as f64, lic).unwrap().1);
        assert!(!store.accept(&first, &r.cert, &r.signer_policy, None, "", now as f64, lic).unwrap().1, "the same one again changes nothing");
        let mut older = example(now);
        older["issued"] = json!(now - 120);
        assert_eq!(store.accept(&signed(&r, &older), &r.cert, &r.signer_policy, None, "", now as f64, lic).unwrap_err(), PolicyError::Refused(NOT_NEWER.into()));
        let mut newer = example(now);
        newer["issued"] = json!(now - 30);
        newer["regions"]["us-east"]["media"]["max"] = json!(20);
        store.accept(&signed(&r, &newer), &r.cert, &r.signer_policy, None, "", now as f64, lic).unwrap();
        assert_eq!(store.current(now as f64).map(|v| v.policy.regions["us-east"].media.max), Some(20));
        assert!(store.current((now + 31 * 86_400) as f64).is_none(), "an expired policy is not in force");
        // a certificate PEM as the chain must be one
        let mut w = signed(&r, &example(now));
        w["chain"] = json!([pem("CERTIFICATE", b"junk")]);
        assert!(verify(&w, &r.cert, &r.signer_policy, None, "", now as f64).is_err());
    }
}
