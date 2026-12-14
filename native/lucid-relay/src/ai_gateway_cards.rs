// Contract AI-1 section 3.1 for the AI gateway: model cards, one per backend, kept in the state folder as
// `cards/<card_id>.json` (the card as the admin and the benchmark wrote it) next to `cards/<card_id>.state.json`
// (what the gateway measured: the last benchmark, the digest check, degraded or quarantined). A card missing any
// field its tier requires, or with a field outside its type, is refused with one sentence.
//
// Evidence is `{value, source, observed_at, sample_size}`. `limits`, `throughput` and `quality["lucid-ask"]` are
// each ONE Evidence whose `value` is the object the contract lists (`{context_tokens, output_tokens}`,
// `{prefill_tps, decode_tps, at_concurrency}`, `{answers_pct, citations_pct}`).
//
// Revision 7 (R7.1 to R7.3): every card carries `origin` (developer, country, open or closed weights, and the base
// model's developer and country for a fine-tune). `card-add` refuses a card without it; a card stored before R7
// loads with status `needs-origin` and is not usable until the admin adds it. The gateway config's `origins` rule
// (`Origins`) denies cards by origin country (any tier, or frontier only) and by developer. An org card may name the
// shared `cluster` that serves it (name, models list URL, how long a model switch takes, where its load comes from).

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub type Obj = Map<String, Value>;

pub const PROVIDERS: [&str; 5] = ["local", "anthropic", "openai", "azure", "amazon-bedrock"];
const PRECISION_W: [&str; 9] = ["fp32", "bf16", "fp16", "fp8-e4m3", "fp8-e5m2", "int8", "int4-awq", "int4-gptq", "nf4"];
const PRECISION_KV: [&str; 4] = ["bf16", "fp16", "fp8", "int8"];
const SOURCES: [&str; 3] = ["advertised", "tested", "unknown"];
const APPROVALS: [&str; 3] = ["pending", "approved", "rejected"];
const RETIRE_MAX_DAYS: i64 = 366;
const CARD_KEYS: [&str; 22] = [
    "card_id", "tier", "provider", "endpoint", "enclave", "exact_model_id", "weights_digest", "precision", "runtime", "hardware", "arch", "limits", "throughput", "slots", "quality", "data_handling", "price", "license", "approval", "retire_after", "origin", "cluster",
];
const ORG_ONLY: [&str; 8] = ["enclave", "weights_digest", "precision", "runtime", "hardware", "arch", "slots", "cluster"];
const FRONTIER_ONLY: [&str; 2] = ["data_handling", "price"];
const ORIGIN_KEYS: [&str; 4] = ["developer", "country", "weights", "base"];
const CLUSTER_KEYS: [&str; 4] = ["name", "models_url", "est_ready_minutes", "load"];
/// R7.2: the most entries one list of the `origins` rule holds.
const ORIGIN_LIST_MAX: usize = 64;

/// R7.1 refusal sentences (verbatim).
pub const ORIGIN_SHAPE: &str = "origin is an object with developer, country and weights";
pub const ORIGIN_COUNTRY: &str = "origin.country must be a two-letter country code in capitals";
pub const ORIGIN_WEIGHTS: &str = "origin.weights must be open or closed";
const CLUSTER_SHAPE: &str = "cluster is an object with name, est_ready_minutes, load and an optional models_url";

/// R7.1: where a model comes from, as the origin rule reads it (`weights` is checked and kept in the card's raw JSON,
/// which the console shows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub developer: String,
    pub country: String,
    /// `base`: the base model's (developer, country) for a fine-tune or distillation.
    pub base: Option<(String, String)>,
}

/// R7.3: the shared cluster an org card is served from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cluster {
    pub name: String,
    /// The OpenAI-compatible model list as written ("" means `<endpoint>/models`).
    pub models_url: String,
    pub est_ready_minutes: u64,
    /// `load: gateway`: the card's load is what the gateway measures itself (no `/metrics`, no `memory` check).
    pub gateway_load: bool,
}

/// One Evidence value.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    pub value: Value,
    pub source: String,
    pub observed_at: i64,
    pub sample_size: u64,
}

impl Evidence {
    pub fn tested(value: Value, sample_size: u64, now: i64) -> Evidence {
        Evidence { value, source: "tested".into(), observed_at: now, sample_size }
    }

    pub fn to_value(&self) -> Value {
        json!({"value": self.value, "source": self.source, "observed_at": self.observed_at, "sample_size": self.sample_size})
    }

    /// The integer `key` of the value, None when the evidence is `unknown` or the field is missing.
    pub fn int(&self, key: &str) -> Option<u64> {
        if self.source == "unknown" {
            return None;
        }
        self.value.get(key).and_then(Value::as_u64)
    }
}

/// A checked card.
#[derive(Clone, Debug)]
pub struct Card {
    pub raw: Obj,
    pub card_id: String,
    pub tier: String,
    pub provider: String,
    pub endpoint: String,
    pub enclave: bool,
    pub model: String,
    pub weights_digest: String,
    pub kv_cache: String,
    pub arch: Option<(u64, u64, u64)>,
    pub limits: Evidence,
    pub throughput: Evidence,
    pub slots: u64,
    pub quality: Evidence,
    pub retention_zero: bool,
    pub price: (u64, u64),
    pub approval_status: String,
    pub for_classes: Vec<String>,
    /// `approval.retention_override`: the admin's typed reason to send classes above the lowest to a frontier card
    /// whose `data_handling.retention` is not `zero` ("" when none).
    pub retention_override: String,
    pub approved_at: i64,
    pub retire_after: i64,
    /// R7.1: None only for a card stored before R7 (status `needs-origin`, never usable).
    pub origin: Option<Origin>,
    /// R7.3: the shared cluster an org card is served from.
    pub cluster: Option<Cluster>,
}

fn slug_ok(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

use crate::codec::printable_ascii;

fn sha_digest_ok(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// An `https://` URL of at most 256 characters with a host.
pub fn https_url_ok(s: &str) -> bool {
    s.len() <= 256 && s.strip_prefix("https://").is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/') && rest.bytes().all(|b| (0x21..=0x7e).contains(&b)))
}

/// A `YYYY-MM-DD` date (optionally with a time) as unix seconds.
fn date(v: Option<&Value>) -> Option<i64> {
    let t = v?.as_str()?;
    if t.len() < 10 {
        return None;
    }
    crate::meet_json::from_iso(t).map(|x| x as i64)
}

/// `o[key]` as an unsigned integer in `low..=high` (negative numbers never pass; `ai_mcp` and `api_map` keep signed variants).
fn int_in(o: &Obj, key: &str, low: u64, high: u64) -> Option<u64> {
    o.get(key).and_then(Value::as_u64).filter(|n| (low..=high).contains(n))
}

fn evidence(v: Option<&Value>, what: &str) -> Result<Evidence, String> {
    let o = v.and_then(Value::as_object).ok_or_else(|| format!("{what} must be evidence"))?;
    let source = o.get("source").and_then(Value::as_str).filter(|s| SOURCES.contains(s)).ok_or_else(|| format!("{what}.source must be advertised, tested or unknown"))?;
    let value = o.get("value").filter(|v| v.is_object()).cloned().ok_or_else(|| format!("{what}.value must be an object"))?;
    Ok(Evidence {
        value,
        source: source.to_string(),
        observed_at: o.get("observed_at").and_then(Value::as_i64).unwrap_or(0),
        sample_size: o.get("sample_size").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// An ISO 3166-1 alpha-2 code in capitals.
fn country_ok(s: &str) -> bool {
    s.len() == 2 && s.bytes().all(|b| b.is_ascii_uppercase())
}

/// R7.1: `origin` with its refusal sentences.
fn origin_of(v: &Value) -> Result<Origin, String> {
    let o = v.as_object().filter(|o| o.keys().all(|k| ORIGIN_KEYS.contains(&k.as_str()))).ok_or(ORIGIN_SHAPE)?;
    let s = |o: &Obj, k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let developer = s(o, "developer");
    if !printable_ascii(&developer, 64) {
        return Err(ORIGIN_SHAPE.into());
    }
    let country = s(o, "country");
    if !country_ok(&country) {
        return Err(ORIGIN_COUNTRY.into());
    }
    if !matches!(o.get("weights").and_then(Value::as_str), Some("open" | "closed")) {
        return Err(ORIGIN_WEIGHTS.into());
    }
    let base = match o.get("base") {
        None => None,
        Some(b) => {
            let b = b.as_object().filter(|b| b.len() == 2 && b.contains_key("developer") && b.contains_key("country")).ok_or(ORIGIN_SHAPE)?;
            let (dev, ctry) = (s(b, "developer"), s(b, "country"));
            if !printable_ascii(&dev, 64) {
                return Err(ORIGIN_SHAPE.into());
            }
            if !country_ok(&ctry) {
                return Err(ORIGIN_COUNTRY.into());
            }
            Some((dev, ctry))
        }
    };
    Ok(Origin { developer, country, base })
}

/// R7.3: `cluster` of an org card.
fn cluster_of(v: &Value) -> Result<Cluster, String> {
    let o = v.as_object().filter(|o| o.keys().all(|k| CLUSTER_KEYS.contains(&k.as_str()))).ok_or(CLUSTER_SHAPE)?;
    let name = o.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    if !slug_ok(&name, 64) {
        return Err("cluster.name must be 1 to 64 of a-z, 0-9 and -".into());
    }
    let models_url = match o.get("models_url") {
        None => String::new(),
        Some(u) => u.as_str().filter(|u| https_url_ok(u)).ok_or("cluster.models_url must be an https:// URL of at most 256 characters")?.to_string(),
    };
    let est_ready_minutes = int_in(o, "est_ready_minutes", 1, 240).ok_or("cluster.est_ready_minutes must be 1 to 240")?;
    let gateway_load = match o.get("load").and_then(Value::as_str) {
        Some("gateway") => true,
        Some("metrics") => false,
        _ => return Err("cluster.load must be metrics or gateway".into()),
    };
    Ok(Cluster { name, models_url, est_ready_minutes, gateway_load })
}

/// Contract 3.1 with R7.1: the card's shape for its tier, `origin` required (`card-add`). The benchmark's results may
/// be `unknown` until it runs; approval (`approval_gap`) needs them tested.
pub fn check_card(v: &Value) -> Result<Card, String> {
    check(v, false)
}

/// R7.1: a card file read from the state folder. A card stored before R7 without `origin` still loads (its status is
/// `needs-origin`); every other field is checked as `check_card` does.
pub fn check_stored(v: &Value) -> Result<Card, String> {
    check(v, true)
}

fn check(v: &Value, stored: bool) -> Result<Card, String> {
    let o = v.as_object().ok_or("a card must be an object")?;
    if let Some(k) = o.keys().find(|k| !CARD_KEYS.contains(&k.as_str())) {
        return Err(format!("a card has no field {k}"));
    }
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let card_id = s("card_id");
    if !slug_ok(&card_id, 64) {
        return Err("card_id must be 1 to 64 of a-z, 0-9 and -".into());
    }
    let tier = s("tier");
    let org = match tier.as_str() {
        "org" => true,
        "frontier" => false,
        _ => return Err("tier must be org or frontier".into()),
    };
    let wrong_tier: &[&str] = if org { &FRONTIER_ONLY } else { &ORG_ONLY };
    if let Some(k) = wrong_tier.iter().find(|k| o.contains_key(**k)) {
        return Err(format!("{tier} cards have no {k}"));
    }
    let provider = s("provider");
    if !PROVIDERS.contains(&provider.as_str()) || (org && provider != "local") || (!org && provider == "local") {
        return Err("provider must be local for an org card, or anthropic, openai, azure or amazon-bedrock for a frontier card".into());
    }
    let endpoint = s("endpoint");
    if !https_url_ok(&endpoint) {
        return Err("endpoint must be an https:// URL of at most 256 characters".into());
    }
    let model = s("exact_model_id");
    if !printable_ascii(&model, 128) || model.to_ascii_lowercase().contains("latest") {
        return Err("exact_model_id must be 1 to 128 printable ASCII characters and name an exact model, not latest".into());
    }
    let origin = match o.get("origin") {
        None if stored => None,
        None => return Err(ORIGIN_SHAPE.into()),
        Some(x) => Some(origin_of(x)?),
    };
    let lic = o.get("license").and_then(|l| l.get("commercial_runtime_use")).and_then(Value::as_str);
    if lic != Some("allowed") {
        return Err("license.commercial_runtime_use must be allowed".into());
    }
    let limits = evidence(o.get("limits"), "limits")?;
    let throughput = evidence(o.get("throughput"), "throughput")?;
    let quality = evidence(o.get("quality").and_then(|q| q.get("lucid-ask")), "quality[\"lucid-ask\"]")?;
    let ap = o.get("approval").and_then(Value::as_object).ok_or("approval must be {status, by, at, for_classes}")?;
    let status = ap.get("status").and_then(Value::as_str).filter(|x| APPROVALS.contains(x)).ok_or("approval.status must be pending, approved or rejected")?;
    let for_classes: Vec<String> = ap.get("for_classes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if ap.get("for_classes").and_then(Value::as_array).map_or(true, |a| a.len() != for_classes.len() || a.len() > 8 || for_classes.iter().any(|c| !slug_ok(c, 32))) {
        return Err("approval.for_classes must list 0 to 8 classes".into());
    }
    let retention_override = ap.get("retention_override").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let approved_at = date(ap.get("at"));
    let retire_after = date(o.get("retire_after")).ok_or("retire_after must be a date")?;
    if status == "approved" {
        let at = approved_at.ok_or("approval.at must be a date")?;
        if !printable_ascii(ap.get("by").and_then(Value::as_str).unwrap_or_default(), 254) {
            return Err("approval.by must name who approved".into());
        }
        if retire_after > at + RETIRE_MAX_DAYS * 86_400 {
            return Err("retire_after must be at most 12 months after approval.at".into());
        }
    }
    let mut card = Card {
        raw: o.clone(),
        card_id,
        tier,
        provider,
        endpoint,
        enclave: false,
        model,
        weights_digest: String::new(),
        kv_cache: String::new(),
        arch: None,
        limits,
        throughput,
        slots: 0,
        quality,
        retention_zero: false,
        price: (0, 0),
        approval_status: status.to_string(),
        for_classes,
        retention_override,
        approved_at: approved_at.unwrap_or(0),
        retire_after,
        origin,
        cluster: None,
    };
    if org {
        card.enclave = o.get("enclave").and_then(Value::as_bool).ok_or("enclave must be true or false")?;
        card.weights_digest = s("weights_digest");
        if !sha_digest_ok(&card.weights_digest) {
            return Err("weights_digest must be sha256: and 64 hex".into());
        }
        let p = o.get("precision").and_then(Value::as_object).ok_or("precision must be {weights, activations, kv_cache}")?;
        let ok = |k: &str, set: &[&str]| p.get(k).and_then(Value::as_str).is_some_and(|x| set.contains(&x));
        if p.len() != 3 || !ok("weights", &PRECISION_W) || !ok("activations", &PRECISION_W) || !ok("kv_cache", &PRECISION_KV) {
            return Err("precision must be {weights, activations, kv_cache} from the contract's lists".into());
        }
        card.kv_cache = p["kv_cache"].as_str().unwrap_or_default().to_string();
        let r = o.get("runtime").and_then(Value::as_object).ok_or("runtime must be {name, version, image_digest?}")?;
        let rs = |k: &str| r.get(k).and_then(Value::as_str).is_some_and(|x| printable_ascii(x, 128));
        if !rs("name") || !rs("version") || r.keys().any(|k| !["name", "version", "image_digest"].contains(&k.as_str())) || r.get("image_digest").is_some_and(|d| !d.as_str().is_some_and(sha_digest_ok)) {
            return Err("runtime must be {name, version, image_digest?}".into());
        }
        let h = o.get("hardware").and_then(Value::as_object).ok_or("hardware must be {gpu, count, vram_mb_each, tp, pp}")?;
        if h.len() != 5 || !h.get("gpu").and_then(Value::as_str).is_some_and(|g| printable_ascii(g, 128)) || ["count", "vram_mb_each", "tp", "pp"].iter().any(|k| int_in(h, k, 1, 1 << 40).is_none()) {
            return Err("hardware must be {gpu, count, vram_mb_each, tp, pp}".into());
        }
        let a = o.get("arch").and_then(Value::as_object).ok_or("arch must be {layers, kv_heads, head_dim}")?;
        match (int_in(a, "layers", 1, 4096), int_in(a, "kv_heads", 1, 4096), int_in(a, "head_dim", 1, 4096)) {
            (Some(l), Some(k), Some(d)) if a.len() == 3 => card.arch = Some((l, k, d)),
            _ => return Err("arch must be {layers, kv_heads, head_dim}, integers 1 to 4096".into()),
        }
        card.slots = int_in(o, "slots", 1, 1024).ok_or("slots must be 1 to 1024")?;
        card.cluster = o.get("cluster").map(cluster_of).transpose()?;
    } else {
        let d = o.get("data_handling").and_then(Value::as_object).ok_or("data_handling must be {retention, training_use, region, terms_ref}")?;
        if ["retention", "training_use", "region", "terms_ref"].iter().any(|k| !d.get(*k).and_then(Value::as_str).is_some_and(|x| printable_ascii(x, 256))) || d.len() != 4 {
            return Err("data_handling must be {retention, training_use, region, terms_ref}".into());
        }
        card.retention_zero = d["retention"].as_str() == Some("zero");
        let p = o.get("price").and_then(Value::as_object).ok_or("price must be {usd_per_mtok_in, usd_per_mtok_out}")?;
        match (int_in(p, "usd_per_mtok_in", 0, 1 << 40), int_in(p, "usd_per_mtok_out", 0, 1 << 40)) {
            (Some(i), Some(out)) if p.len() == 2 => card.price = (i, out),
            _ => return Err("price must be {usd_per_mtok_in, usd_per_mtok_out}, whole micro-dollars".into()),
        }
    }
    Ok(card)
}

impl Card {
    pub fn org(&self) -> bool {
        self.tier == "org"
    }

    /// Why the card cannot be approved yet ("" when it can): org needs tested limits, throughput and quality;
    /// frontier needs tested throughput and quality (advertised limits are enough).
    pub fn approval_gap(&self) -> &'static str {
        if self.limits.source == "unknown" || (self.org() && self.limits.source != "tested") {
            return "the card's limits are not tested";
        }
        if self.throughput.source != "tested" {
            return "the card's throughput is not tested";
        }
        if self.quality.source != "tested" {
            return "the card's quality is not tested";
        }
        ""
    }

    /// `provider/model` as the Lucid IDE matches `models.allowed` and `models.denied`.
    pub fn model_key(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }

    /// R7.1: the card's origin countries, `origin.country` and `origin.base.country` (empty without an origin).
    pub fn origin_countries(&self) -> Vec<&str> {
        self.origin.iter().flat_map(|o| std::iter::once(o.country.as_str()).chain(o.base.iter().map(|b| b.1.as_str()))).collect()
    }

    /// R7.2: the developers the rule matches, `origin.developer` and `origin.base.developer`.
    pub fn origin_developers(&self) -> Vec<&str> {
        self.origin.iter().flat_map(|o| std::iter::once(o.developer.as_str()).chain(o.base.iter().map(|b| b.0.as_str()))).collect()
    }

    /// R7.3: a `load: gateway` cluster card (its load is what the gateway measures; no `memory` check).
    pub fn gateway_load(&self) -> bool {
        self.cluster.as_ref().is_some_and(|c| c.gateway_load)
    }
}

/// R7.2: the gateway config's `origins` rule (R7a: the gateway's own config, not the signed policy).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origins {
    /// Origin countries no card of any tier may have.
    pub deny_countries: Vec<String>,
    /// Origin countries no frontier card may have (a hosted API sends the content to that provider).
    pub deny_frontier_countries: Vec<String>,
    /// Developers no card may have (case-insensitive, on `origin.developer` and `origin.base.developer`).
    pub deny_developers: Vec<String>,
}

impl Default for Origins {
    /// Absent `origins`: `{"deny_countries": [], "deny_frontier_countries": ["CN"], "deny_developers": []}`.
    fn default() -> Origins {
        Origins { deny_countries: Vec::new(), deny_frontier_countries: vec!["CN".to_string()], deny_developers: Vec::new() }
    }
}

impl Origins {
    /// The config's `origins` (None: the default). A list left out of the object keeps its default. Err names the
    /// field (a malformed rule stops the gateway at start).
    pub fn from_config(v: Option<&Value>) -> Result<Origins, String> {
        let mut rule = Origins::default();
        let Some(v) = v else { return Ok(rule) };
        let o = v.as_object().ok_or("the gateway config's origins must be an object with deny_countries, deny_frontier_countries and deny_developers")?;
        if let Some(k) = o.keys().find(|k| !["deny_countries", "deny_frontier_countries", "deny_developers"].contains(&k.as_str())) {
            return Err(format!("the gateway config's origins has no field {k}"));
        }
        let list = |k: &str, ok: &dyn Fn(&str) -> bool, what: &str| -> Result<Option<Vec<String>>, String> {
            let Some(x) = o.get(k) else { return Ok(None) };
            let items = x.as_array().filter(|a| a.len() <= ORIGIN_LIST_MAX).and_then(|a| a.iter().map(|i| i.as_str().filter(|s| ok(*s)).map(str::to_string)).collect::<Option<Vec<_>>>());
            items.map(Some).ok_or_else(|| format!("the gateway config's origins.{k} must be a list of at most 64 {what}"))
        };
        let countries = "two-letter country codes in capitals";
        if let Some(l) = list("deny_countries", &country_ok, countries)? {
            rule.deny_countries = l;
        }
        if let Some(l) = list("deny_frontier_countries", &country_ok, countries)? {
            rule.deny_frontier_countries = l;
        }
        if let Some(l) = list("deny_developers", &|s: &str| printable_ascii(s, 64), "developer names of 1 to 64 printable ASCII characters")? {
            rule.deny_developers = l;
        }
        Ok(rule)
    }

    /// Whether the rule refuses the card (alternative code `origin`). A card without an origin is refused (it is
    /// `needs-origin` and never usable anyway).
    pub fn denies(&self, card: &Card) -> bool {
        if card.origin.is_none() {
            return true;
        }
        let listed = |list: &[String], c: &str| list.iter().any(|x| x == c);
        card.origin_countries().iter().any(|c| listed(&self.deny_countries, c) || (!card.org() && listed(&self.deny_frontier_countries, c)))
            || card.origin_developers().iter().any(|d| self.deny_developers.iter().any(|x| x.eq_ignore_ascii_case(d)))
    }
}

/// What the gateway measured about a card (`cards/<id>.state.json`).
#[derive(Clone, Debug, Default)]
pub struct CardState {
    pub bench: Option<Value>,
    pub quarantined: bool,
    pub degraded: bool,
}

/// The status the console shows: `retired` past `retire_after`, `quarantined` after a digest change (until a new
/// benchmark and re-approval), `pending` until approved, `degraded` when throughput fell more than 20%. R7.1: a card
/// stored before R7 without `origin` is `needs-origin` until the admin adds it with `card-add`.
pub fn status(card: &Card, st: &CardState, now: i64) -> &'static str {
    if now > card.retire_after {
        "retired"
    } else if card.origin.is_none() {
        "needs-origin"
    } else if st.quarantined {
        "quarantined"
    } else if card.approval_status != "approved" {
        "pending"
    } else if st.degraded {
        "degraded"
    } else {
        "approved"
    }
}

/// The card files of a state folder.
pub struct CardStore {
    dir: PathBuf,
}

impl CardStore {
    pub fn new(state_dir: &Path) -> CardStore {
        CardStore { dir: state_dir.join("cards") }
    }

    fn card_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn state_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.state.json"))
    }

    /// Check and store a card (replacing one of the same id).
    pub fn put(&self, v: &Value) -> Result<Card, String> {
        let card = check_card(v)?;
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("cannot make {}: {e}", self.dir.display()))?;
        let text = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
        crate::meet_tls::write_atomic(&self.card_path(&card.card_id), &text).map_err(|e| format!("cannot write the card: {e}"))?;
        Ok(card)
    }

    pub fn get(&self, id: &str) -> Result<Card, String> {
        if !slug_ok(id, 64) {
            return Err("no such card".into());
        }
        let data = std::fs::read(self.card_path(id)).map_err(|_| format!("no card {id}"))?;
        let v: Value = serde_json::from_slice(&data).map_err(|_| format!("the card {id} is not JSON"))?;
        check_stored(&v).map_err(|e| format!("the card {id} is refused: {e}"))
    }

    /// Every readable card, sorted by id; the refused ones with their reason.
    pub fn all(&self) -> (Vec<Card>, Vec<(String, String)>) {
        let mut ids: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().map(str::to_string)).filter(|n| n.ends_with(".json") && !n.ends_with(".state.json")).map(|n| n.trim_end_matches(".json").to_string()).collect())
            .unwrap_or_default();
        ids.sort();
        let (mut ok, mut bad) = (Vec::new(), Vec::new());
        for id in ids {
            match self.get(&id) {
                Ok(c) => ok.push(c),
                Err(e) => bad.push((id, e)),
            }
        }
        (ok, bad)
    }

    pub fn state(&self, id: &str) -> CardState {
        let v: Value = std::fs::read(self.state_path(id)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or(Value::Null);
        CardState { bench: v.get("bench").filter(|b| b.is_object()).cloned(), quarantined: v["quarantined"].as_bool().unwrap_or(false), degraded: v["degraded"].as_bool().unwrap_or(false) }
    }

    pub fn set_state(&self, id: &str, st: &CardState) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let v = json!({"bench": st.bench.clone().unwrap_or(Value::Null), "quarantined": st.quarantined, "degraded": st.degraded});
        crate::meet_tls::write_atomic(&self.state_path(id), v.to_string().as_bytes()).map_err(|e| format!("cannot write the card state: {e}"))
    }
}

#[cfg(test)]
pub(crate) mod testcards {
    use serde_json::{json, Value};

    fn ev(value: Value, source: &str) -> Value {
        json!({"value": value, "source": source, "observed_at": 1795000000, "sample_size": 10})
    }

    /// An approved org card (70B, kv fp8, 4000/60 t/s) at `endpoint`.
    pub fn org_card(id: &str, endpoint: &str, for_classes: &[&str]) -> Value {
        json!({
            "card_id": id, "tier": "org", "provider": "local", "endpoint": endpoint, "enclave": false,
            "exact_model_id": "meta-llama/Llama-3.3-70B-Instruct",
            "origin": {"developer": "Meta", "country": "US", "weights": "open"},
            "weights_digest": format!("sha256:{}", "ab".repeat(32)),
            "precision": {"weights": "fp8-e4m3", "activations": "fp8-e4m3", "kv_cache": "fp8"},
            "runtime": {"name": "vllm", "version": "0.8.0"},
            "hardware": {"gpu": "H100", "count": 2, "vram_mb_each": 81920, "tp": 2, "pp": 1},
            "arch": {"layers": 80, "kv_heads": 8, "head_dim": 128},
            "limits": ev(json!({"context_tokens": 131072, "output_tokens": 4096}), "tested"),
            "throughput": ev(json!({"prefill_tps": 4000, "decode_tps": 60, "at_concurrency": 1}), "tested"),
            "slots": 16,
            "quality": {"lucid-ask": ev(json!({"answers_pct": 90, "citations_pct": 98}), "tested")},
            "license": {"commercial_runtime_use": "allowed"},
            "approval": {"status": "approved", "by": "admin@acme.example", "at": "2026-11-01", "for_classes": for_classes},
            "retire_after": "2027-10-01",
        })
    }

    /// An approved frontier card with zero retention.
    pub fn frontier_card(id: &str, provider: &str, endpoint: &str, for_classes: &[&str]) -> Value {
        json!({
            "card_id": id, "tier": "frontier", "provider": provider, "endpoint": endpoint,
            "exact_model_id": "claude-sonnet-4-5-20250929",
            "origin": {"developer": "Anthropic", "country": "US", "weights": "closed"},
            "limits": ev(json!({"context_tokens": 200000, "output_tokens": 8192}), "advertised"),
            "throughput": ev(json!({"prefill_tps": 5000, "decode_tps": 80, "at_concurrency": 1}), "tested"),
            "quality": {"lucid-ask": ev(json!({"answers_pct": 95, "citations_pct": 99}), "tested")},
            "data_handling": {"retention": "zero", "training_use": "none", "region": "us", "terms_ref": "https://example.com/terms"},
            "price": {"usd_per_mtok_in": 3000000, "usd_per_mtok_out": 15000000},
            "license": {"commercial_runtime_use": "allowed"},
            "approval": {"status": "approved", "by": "admin@acme.example", "at": "2026-11-01", "for_classes": for_classes},
            "retire_after": "2027-10-01",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::testcards::*;
    use super::*;

    #[test]
    fn good_cards_read_and_their_fields_are_kept() {
        let c = check_card(&org_card("llama-70b-fp8", "https://vllm.acme.example:8000/v1", &["internal"])).unwrap();
        assert_eq!((c.arch, c.kv_cache.as_str(), c.slots, c.limits.int("context_tokens")), (Some((80, 8, 128)), "fp8", 16, Some(131072)));
        assert_eq!(c.approval_gap(), "");
        let f = check_card(&frontier_card("claude", "anthropic", "https://api.anthropic.com", &["public", "internal"])).unwrap();
        assert_eq!((f.price, f.retention_zero, f.model_key().as_str()), ((3000000, 15000000), true, "anthropic/claude-sonnet-4-5-20250929"));
    }

    #[test]
    fn cards_missing_or_misusing_a_field_are_refused() {
        let base = org_card("a", "https://h:1/v1", &[]);
        let refuse = |edit: &dyn Fn(&mut Value), words: &str| {
            let mut v = base.clone();
            edit(&mut v);
            assert_eq!(check_card(&v).unwrap_err(), words);
        };
        refuse(&|v: &mut Value| v["card_id"] = json!("A_B"), "card_id must be 1 to 64 of a-z, 0-9 and -");
        refuse(&|v: &mut Value| v["endpoint"] = json!("http://h:1/v1"), "endpoint must be an https:// URL of at most 256 characters");
        refuse(&|v: &mut Value| v["exact_model_id"] = json!("llama3:latest"), "exact_model_id must be 1 to 128 printable ASCII characters and name an exact model, not latest");
        refuse(&|v: &mut Value| { v.as_object_mut().unwrap().remove("weights_digest"); }, "weights_digest must be sha256: and 64 hex");
        refuse(&|v: &mut Value| v["precision"]["kv_cache"] = json!("fp4"), "precision must be {weights, activations, kv_cache} from the contract's lists");
        refuse(&|v: &mut Value| v["arch"]["layers"] = json!(0), "arch must be {layers, kv_heads, head_dim}, integers 1 to 4096");
        refuse(&|v: &mut Value| v["slots"] = json!(2000), "slots must be 1 to 1024");
        refuse(&|v: &mut Value| v["price"] = json!({"usd_per_mtok_in": 1, "usd_per_mtok_out": 1}), "org cards have no price");
        refuse(&|v: &mut Value| v["retire_after"] = json!("2028-01-01"), "retire_after must be at most 12 months after approval.at");
        refuse(&|v: &mut Value| v["license"]["commercial_runtime_use"] = json!("research"), "license.commercial_runtime_use must be allowed");
        refuse(&|v: &mut Value| v["provider"] = json!("openai"), "provider must be local for an org card, or anthropic, openai, azure or amazon-bedrock for a frontier card");
        let mut f = frontier_card("f", "openai", "https://api.openai.com/v1", &[]);
        f.as_object_mut().unwrap().remove("price");
        assert_eq!(check_card(&f).unwrap_err(), "price must be {usd_per_mtok_in, usd_per_mtok_out}");
    }

    #[test]
    fn untested_results_block_approval_and_status_follows_the_state() {
        let mut v = org_card("a", "https://h:1/v1", &[]);
        v["throughput"]["source"] = json!("advertised");
        let c = check_card(&v).unwrap();
        assert_eq!(c.approval_gap(), "the card's throughput is not tested");
        let ok = check_card(&org_card("b", "https://h:1/v1", &[])).unwrap();
        let now = 1_795_000_000;
        assert_eq!(status(&ok, &CardState::default(), now), "approved");
        assert_eq!(status(&ok, &CardState { quarantined: true, ..CardState::default() }, now), "quarantined");
        assert_eq!(status(&ok, &CardState { degraded: true, ..CardState::default() }, now), "degraded");
        assert_eq!(status(&ok, &CardState::default(), ok.retire_after + 1), "retired");
    }

    #[test]
    fn the_store_keeps_cards_and_their_state() {
        let dir = crate::meet_tls::testpki::dir("ai-cards");
        let store = CardStore::new(&dir);
        store.put(&org_card("one", "https://h:1/v1", &["internal"])).unwrap();
        assert!(store.put(&json!({"card_id": "two"})).is_err());
        assert_eq!(store.all().0.len(), 1);
        store.set_state("one", &CardState { quarantined: true, ..CardState::default() }).unwrap();
        assert!(store.state("one").quarantined);
        assert!(store.get("../x").is_err());
    }

    /// R7.1 and R7.6: `card-add` refuses a card without `origin` (or with a bad one) with its sentence; a card stored
    /// before R7 without it still loads, as `needs-origin`.
    #[test]
    fn origin_is_required_on_card_add_and_a_stored_card_without_it_needs_origin() {
        let mut v = org_card("old", "https://h:1/v1", &["internal"]);
        v.as_object_mut().unwrap().remove("origin");
        assert_eq!(check_card(&v).unwrap_err(), ORIGIN_SHAPE);
        let bad = |edit: &dyn Fn(&mut Value), words: &str| {
            let mut c = org_card("a", "https://h:1/v1", &[]);
            edit(&mut c);
            assert_eq!(check_card(&c).unwrap_err(), words);
        };
        bad(&|c: &mut Value| c["origin"] = json!("Meta"), ORIGIN_SHAPE);
        bad(&|c: &mut Value| c["origin"]["developer"] = json!(""), ORIGIN_SHAPE);
        bad(&|c: &mut Value| c["origin"]["license"] = json!("x"), ORIGIN_SHAPE);
        bad(&|c: &mut Value| c["origin"]["country"] = json!("us"), ORIGIN_COUNTRY);
        bad(&|c: &mut Value| c["origin"]["country"] = json!("USA"), ORIGIN_COUNTRY);
        bad(&|c: &mut Value| c["origin"]["weights"] = json!("public"), ORIGIN_WEIGHTS);
        bad(&|c: &mut Value| c["origin"]["base"] = json!({"developer": "Meta"}), ORIGIN_SHAPE);
        bad(&|c: &mut Value| c["origin"]["base"] = json!({"developer": "Meta", "country": "U1"}), ORIGIN_COUNTRY);
        // a card file written before R7: it loads, is `needs-origin`, and is never approved or usable
        let dir = crate::meet_tls::testpki::dir("ai-cards-needs-origin");
        let store = CardStore::new(&dir);
        assert_eq!(store.put(&v).unwrap_err(), ORIGIN_SHAPE);
        std::fs::create_dir_all(dir.join("cards")).unwrap();
        std::fs::write(dir.join("cards").join("old.json"), serde_json::to_vec(&v).unwrap()).unwrap();
        let (ok, refused) = store.all();
        assert_eq!((ok.len(), refused.len()), (1, 0));
        let old = store.get("old").unwrap();
        assert_eq!((old.origin.clone(), status(&old, &CardState::default(), 1_795_000_000)), (None, "needs-origin"));
        // the admin adds the origin with card-add; the card is usable again without a new benchmark
        let fixed = store.put(&org_card("old", "https://h:1/v1", &["internal"])).unwrap();
        assert_eq!(status(&fixed, &CardState::default(), 1_795_000_000), "approved");
    }

    /// R7.1: `base.country` counts as an origin country, `base.developer` as a developer.
    #[test]
    fn the_base_model_counts_as_an_origin() {
        let mut v = org_card("tuned", "https://h:1/v1", &["internal"]);
        v["origin"] = json!({"developer": "Acme Labs", "country": "US", "weights": "open", "base": {"developer": "DeepSeek", "country": "CN"}});
        let c = check_card(&v).unwrap();
        assert_eq!(c.origin_countries(), vec!["US", "CN"]);
        assert_eq!(c.origin_developers(), vec!["Acme Labs", "DeepSeek"]);
        assert_eq!(c.raw["origin"]["weights"], json!("open"));
    }

    /// R7.2 and R7.6: the default refuses a frontier card from CN and keeps an org card from CN; `deny_countries`
    /// refuses both; `deny_developers` matches the base developer whatever its case.
    #[test]
    fn the_origin_rule_denies_by_country_tier_and_developer() {
        let cn = json!({"developer": "Z.ai", "country": "CN", "weights": "open"});
        let mut org = org_card("glm", "https://h:1/v1", &["internal"]);
        org["origin"] = cn.clone();
        let org = check_card(&org).unwrap();
        let mut fr = frontier_card("glm-api", "openai", "https://api.z.example/v1", &["internal"]);
        fr["origin"] = cn;
        let fr = check_card(&fr).unwrap();
        let us = check_card(&frontier_card("claude", "anthropic", "https://api.anthropic.com", &["internal"])).unwrap();
        let rule = Origins::from_config(None).unwrap();
        assert_eq!(rule, Origins::default());
        assert_eq!((rule.denies(&org), rule.denies(&fr), rule.denies(&us)), (false, true, false));
        let high = Origins::from_config(Some(&json!({"deny_countries": ["CN"]}))).unwrap();
        assert_eq!(high.deny_frontier_countries, vec!["CN".to_string()], "a list left out keeps its default");
        assert_eq!((high.denies(&org), high.denies(&fr), high.denies(&us)), (true, true, false));
        let mut tuned = org_card("tuned", "https://h:1/v1", &["internal"]);
        tuned["origin"] = json!({"developer": "Acme Labs", "country": "US", "weights": "open", "base": {"developer": "DeepSeek", "country": "CN"}});
        let tuned = check_card(&tuned).unwrap();
        let federal = Origins::from_config(Some(&json!({"deny_countries": [], "deny_frontier_countries": [], "deny_developers": ["deepseek"]}))).unwrap();
        assert!(federal.denies(&tuned) && !federal.denies(&org) && !federal.denies(&fr));
        // a malformed rule names its field
        let e = |v: Value| Origins::from_config(Some(&v)).unwrap_err();
        assert_eq!(e(json!({"deny_countries": ["cn"]})), "the gateway config's origins.deny_countries must be a list of at most 64 two-letter country codes in capitals");
        assert!(e(json!({"deny_frontier_countries": vec!["CN"; 65]})).contains("origins.deny_frontier_countries"));
        assert!(e(json!({"deny_developers": [""]})).contains("origins.deny_developers"));
        assert_eq!(e(json!({"allow": []})), "the gateway config's origins has no field allow");
    }

    /// R7.3: `cluster` is for org cards only, with its limits.
    #[test]
    fn a_cluster_is_for_org_cards_and_checked() {
        let mut v = org_card("sparks-glm", "https://ai.acme.example/api", &["internal"]);
        v["cluster"] = json!({"name": "sparks", "est_ready_minutes": 13, "load": "gateway"});
        let c = check_card(&v).unwrap();
        assert_eq!(c.cluster, Some(Cluster { name: "sparks".into(), models_url: String::new(), est_ready_minutes: 13, gateway_load: true }));
        assert!(c.gateway_load());
        let refuse = |edit: &dyn Fn(&mut Value), words: &str| {
            let mut x = v.clone();
            edit(&mut x);
            assert_eq!(check_card(&x).unwrap_err(), words);
        };
        refuse(&|x: &mut Value| x["cluster"]["name"] = json!("Sparks"), "cluster.name must be 1 to 64 of a-z, 0-9 and -");
        refuse(&|x: &mut Value| x["cluster"]["models_url"] = json!("http://ai.acme.example/api/models"), "cluster.models_url must be an https:// URL of at most 256 characters");
        refuse(&|x: &mut Value| x["cluster"]["est_ready_minutes"] = json!(241), "cluster.est_ready_minutes must be 1 to 240");
        refuse(&|x: &mut Value| x["cluster"]["load"] = json!("prometheus"), "cluster.load must be metrics or gateway");
        refuse(&|x: &mut Value| x["cluster"]["nodes"] = json!(3), CLUSTER_SHAPE);
        let mut f = frontier_card("f", "openai", "https://api.openai.com/v1", &[]);
        f["cluster"] = json!({"name": "sparks", "est_ready_minutes": 13, "load": "gateway"});
        assert_eq!(check_card(&f).unwrap_err(), "frontier cards have no cluster");
    }
}
