// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_monitor.ts` (CREATOR-0, ADR-0283): CPU, GPU and memory telemetry, plus Creator
//! job admission.
//!
//! Telemetry fails open: a dead collector or a torn payload is `None` and an honest note, never a number.
//! Admission is evidence based: it refuses only on measured sustained pressure or a known unmet VRAM need.
//!
//! Nothing here opens a socket or starts a process. `nvidia-smi` runs through [`GpuExec`] with a fixed argv,
//! and a remote target's text or JSON is handed in by the caller.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;

use lucid_base::system_profile::{CpuInfo, ProcGroup, ProfileIo, busy_pct, cpu_totals, fmt_mb};
use regex::Regex;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use url::Url;

use crate::jsutil::{js_round, js_trim, ser_num, ser_opt_num, slice_utf16};
use crate::whisper_manager::js_number;

/// Older than this and a reading is labeled stale.
pub const FRESH_MS: f64 = 8_000.0;
/// Older than this and a reading stops counting as evidence.
pub const BLIND_MS: f64 = 30_000.0;
/// The load line Creator refuses at.
pub const CREATOR_PRESSURE_PCT: f64 = 90.0;
/// How long the load line must hold before a new job is refused.
pub const CREATOR_SUSTAIN_MS: f64 = 30_000.0;
/// Where the odometer turns amber. Presentation only.
pub const CREATOR_WARM_PCT: f64 = 70.0;
/// Most samples kept in the history ring.
pub const CREATOR_HISTORY_MAX: usize = 240;

/// The only GPU command LUCID runs. Fixed argv, CSV out, no units, nothing interpolated.
pub const NVIDIA_SMI_ARGS: [&str; 3] = [
    "nvidia-smi",
    "--query-gpu=index,name,utilization.gpu,memory.total,memory.used,temperature.gpu,power.draw,power.limit",
    "--format=csv,noheader,nounits",
];

/// DCGM exporter fields LUCID reads.
pub const DCGM_FIELDS: [&str; 5] = [
    "DCGM_FI_DEV_GPU_UTIL",
    "DCGM_FI_DEV_FB_USED",
    "DCGM_FI_DEV_FB_FREE",
    "DCGM_FI_DEV_GPU_TEMP",
    "DCGM_FI_DEV_POWER_USAGE",
];

/// One core's reading.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreReading {
    /// Core index.
    pub id: u32,
    /// 0..100 over the window, `None` when the window carried no evidence.
    #[serde(serialize_with = "ser_opt_num")]
    pub busy_pct: Option<f64>,
}

/// CPU telemetry of one target.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuTelemetry {
    /// Model name.
    pub model: String,
    /// Core count.
    #[serde(serialize_with = "ser_num")]
    pub cores: f64,
    /// Clock speed in MHz.
    #[serde(rename = "speedMHz", serialize_with = "ser_num")]
    pub speed_mhz: f64,
    /// All cores together.
    #[serde(serialize_with = "ser_opt_num")]
    pub busy_pct: Option<f64>,
    /// Each core.
    pub per_core: Vec<CoreReading>,
}

/// Memory telemetry of one target.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MemTelemetry {
    /// Total MB.
    #[serde(rename = "totalMB", serialize_with = "ser_num")]
    pub total_mb: f64,
    /// Free MB.
    #[serde(rename = "freeMB", serialize_with = "ser_num")]
    pub free_mb: f64,
    /// Used percent.
    #[serde(rename = "usedPct", serialize_with = "ser_opt_num")]
    pub used_pct: Option<f64>,
}

/// GPU maker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum GpuVendor {
    /// NVIDIA.
    Nvidia,
    /// AMD.
    Amd,
    /// Apple.
    Apple,
    /// Intel.
    Intel,
    /// Not reported.
    Unknown,
}

/// Where a GPU reading came from. [`GpuSource::None`] means nothing answered, not that the GPU is idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum GpuSource {
    /// Local `nvidia-smi`.
    NvidiaSmi,
    /// A DCGM exporter scrape.
    DcgmExporter,
    /// A LUCID JSON agent.
    LucidAgent,
    /// No reading.
    None,
}

/// One GPU. Every `None` is a counter the source did not report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuDeviceTelemetry {
    /// Device index.
    #[serde(serialize_with = "ser_num")]
    pub index: f64,
    /// Device name.
    pub name: String,
    /// Maker.
    pub vendor: GpuVendor,
    /// Busy percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub busy_pct: Option<f64>,
    /// Total VRAM MB.
    #[serde(rename = "memTotalMB", serialize_with = "ser_opt_num")]
    pub mem_total_mb: Option<f64>,
    /// Used VRAM MB.
    #[serde(rename = "memUsedMB", serialize_with = "ser_opt_num")]
    pub mem_used_mb: Option<f64>,
    /// VRAM percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub mem_pct: Option<f64>,
    /// Temperature in Celsius.
    #[serde(serialize_with = "ser_opt_num")]
    pub temp_c: Option<f64>,
    /// Power draw in watts.
    #[serde(serialize_with = "ser_opt_num")]
    pub power_w: Option<f64>,
    /// Power cap in watts.
    #[serde(serialize_with = "ser_opt_num")]
    pub power_cap_w: Option<f64>,
}

/// GPU telemetry of one target.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GpuTelemetry {
    /// A source answered with devices.
    pub available: bool,
    /// Which source.
    pub source: GpuSource,
    /// The devices.
    pub devices: Vec<GpuDeviceTelemetry>,
    /// One honest line when there is nothing to show.
    pub note: String,
}

impl GpuTelemetry {
    fn unavailable(note: &str) -> Self {
        Self {
            available: false,
            source: GpuSource::None,
            devices: Vec::new(),
            note: note.to_string(),
        }
    }
}

/// How old a reading is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Freshness {
    /// Live.
    Fresh,
    /// Labeled as old.
    Stale,
    /// No longer evidence.
    Blind,
}

/// Where a target runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TargetKind {
    /// This machine.
    Local,
    /// A registered remote host.
    Remote,
}

/// One monitored machine.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetTelemetry {
    /// Target id.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Local or remote.
    pub kind: TargetKind,
    /// Sample time, epoch ms.
    #[serde(serialize_with = "ser_num")]
    pub sampled_at: f64,
    /// Sample age in ms.
    #[serde(serialize_with = "ser_num")]
    pub age_ms: f64,
    /// Freshness at read time.
    pub freshness: Freshness,
    /// CPU, `None` when unread.
    pub cpu: Option<CpuTelemetry>,
    /// Memory, `None` when unread.
    pub mem: Option<MemTelemetry>,
    /// GPU.
    pub gpu: GpuTelemetry,
    /// Process groups.
    #[serde(serialize_with = "ser_procs")]
    pub procs: Vec<ProcGroup>,
    /// Non-empty when the collector failed. Nothing treats it as load.
    pub error: String,
}

fn ser_procs<S: Serializer>(list: &[ProcGroup], s: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Row<'a> {
        name: &'a str,
        count: u32,
        #[serde(rename = "memMB")]
        mem_mb: u64,
        cpu_sec: Option<i64>,
    }
    s.collect_seq(list.iter().map(|p| Row {
        name: &p.name,
        count: p.count,
        mem_mb: p.mem_mb,
        cpu_sec: p.cpu_sec,
    }))
}

/// Label a reading's age.
pub fn freshness_of(sampled_at: f64, now: f64) -> Freshness {
    let age = now - sampled_at;
    if !sampled_at.is_finite() || sampled_at <= 0.0 || age >= BLIND_MS {
        Freshness::Blind
    } else if age >= FRESH_MS {
        Freshness::Stale
    } else {
        Freshness::Fresh
    }
}

/// A JS `Math.max(0, Math.min(100, Math.round(x)))`; NaN stays NaN and is written as `null`.
fn clamp_pct(x: f64) -> f64 {
    js_round(x).clamp(0.0, 100.0)
}

// ── local CPU ────────────────────────────────────────────────────────────────

/// Busy percent per core across two readings. An empty or regressed window is `None` for that core.
pub fn per_core_busy(prev: &[CpuInfo], next: &[CpuInfo]) -> Vec<CoreReading> {
    prev.iter()
        .zip(next)
        .zip(0_u32..)
        .map(|((a, b), id)| CoreReading {
            id,
            busy_pct: busy_pct(
                cpu_totals(std::slice::from_ref(a)),
                cpu_totals(std::slice::from_ref(b)),
            )
            .map(f64::from),
        })
        .collect()
}

/// A byte count as a JS number of MB, rounded.
fn mb(bytes: u64) -> f64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "TS holds byte counts as a Number"
    )]
    let bytes = bytes as f64;
    js_round(bytes / (1024.0 * 1024.0))
}

/// Two-point CPU sample with per-core detail, plus RAM. A failed reading is `(None, None)`.
pub fn sample_creator_cpu(
    io: &mut impl ProfileIo,
    delay_ms: u64,
) -> (Option<CpuTelemetry>, Option<MemTelemetry>) {
    let Ok(a) = io.cpus() else {
        return (None, None);
    };
    io.sleep(delay_ms);
    let Ok(b) = io.cpus() else {
        return (None, None);
    };
    let total = mb(io.totalmem());
    let free = mb(io.freemem());
    let cpu = CpuTelemetry {
        model: a.first().map_or("", |c| js_trim(&c.model)).to_string(),
        cores: f64::from(u32::try_from(a.len()).unwrap_or(u32::MAX)),
        speed_mhz: a.first().map_or(0.0, |c| f64::from(c.speed)),
        busy_pct: busy_pct(cpu_totals(&a), cpu_totals(&b)).map(f64::from),
        per_core: per_core_busy(&a, &b),
    };
    let mem = MemTelemetry {
        total_mb: total,
        free_mb: free,
        used_pct: (total > 0.0).then(|| clamp_pct((total - free) / total * 100.0)),
    };
    (Some(cpu), Some(mem))
}

// ── local GPU ────────────────────────────────────────────────────────────────

/// Runs a fixed argv and returns its stdout. The implementor owns the process, its timeout and the bound on
/// its output.
pub trait GpuExec {
    /// Run `argv[0]` with the rest as arguments, without a shell.
    ///
    /// # Errors
    ///
    /// A missing binary, a non-zero exit or a timeout.
    fn exec(&mut self, argv: &[&str]) -> std::io::Result<String>;
}

impl<F: FnMut(&[&str]) -> std::io::Result<String>> GpuExec for F {
    fn exec(&mut self, argv: &[&str]) -> std::io::Result<String> {
        self(argv)
    }
}

/// A CSV field as a number; `[N/A]` and `Not Supported` are `None`, never 0.
fn field(raw: Option<&&str>) -> Option<f64> {
    let v = js_trim(raw.copied().unwrap_or(""));
    let lower = v.to_ascii_lowercase();
    let unbracketed = lower.strip_prefix('[').unwrap_or(&lower);
    let unbracketed = unbracketed.strip_suffix(']').unwrap_or(unbracketed);
    if v.is_empty() || matches!(unbracketed, "n/a" | "na") || lower.contains("not supported") {
        return None;
    }
    Some(js_number(v)).filter(|n| n.is_finite())
}

fn vram_pct(total: Option<f64>, used: Option<f64>) -> Option<f64> {
    match (total, used) {
        (Some(total), Some(used)) if total > 0.0 => Some(clamp_pct(used / total * 100.0)),
        _ => None,
    }
}

/// Parse `nvidia-smi --query-gpu=... --format=csv,noheader,nounits`. Torn lines contribute nothing.
pub fn parse_nvidia_smi(text: &str) -> Vec<GpuDeviceTelemetry> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let raw = js_trim(line);
        if raw.is_empty() {
            continue;
        }
        let f: Vec<&str> = raw.split(',').map(js_trim).collect();
        if f.len() < 3 {
            continue;
        }
        let name = f[1];
        let Some(index) = field(f.first()) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let mem_total_mb = field(f.get(3));
        let mem_used_mb = field(f.get(4));
        out.push(GpuDeviceTelemetry {
            index,
            name: name.to_string(),
            vendor: GpuVendor::Nvidia,
            busy_pct: field(f.get(2)),
            mem_total_mb,
            mem_used_mb,
            mem_pct: vram_pct(mem_total_mb, mem_used_mb),
            temp_c: field(f.get(5)),
            power_w: field(f.get(6)),
            power_cap_w: field(f.get(7)),
        });
    }
    out
}

/// The local GPU sample. `platform` is a Node `process.platform` name; it only picks the note when
/// `nvidia-smi` cannot run.
pub fn sample_local_gpu(exec: &mut impl GpuExec, platform: &str) -> GpuTelemetry {
    let Ok(text) = exec.exec(&NVIDIA_SMI_ARGS) else {
        return GpuTelemetry::unavailable(match platform {
            "darwin" => {
                "Apple GPU counters need elevated powermetrics, so GPU load is not read on this Mac."
            }
            "win32" | "linux" => {
                "No nvidia-smi on PATH. AMD and Intel GPU load is not collected in this build."
            }
            _ => "GPU telemetry is not collected on this platform.",
        });
    };
    let devices = parse_nvidia_smi(&text);
    if devices.is_empty() {
        return GpuTelemetry::unavailable("nvidia-smi answered with no devices.");
    }
    GpuTelemetry {
        available: true,
        source: GpuSource::NvidiaSmi,
        devices,
        note: String::new(),
    }
}

// ── remote targets ───────────────────────────────────────────────────────────

/// A registered remote host. `Debug` hides the URL and the credential name: before
/// [`validate_remote_target`] either may hold a secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTargetDef {
    /// Stable id.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Base URL of a DCGM exporter or a LUCID JSON agent.
    pub url: String,
    /// `dcgm-exporter` or `lucid-agent`; anything else is refused.
    pub kind: String,
    /// Vault credential name for a bearer token. Never a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_ref: Option<String>,
    /// Whether it is sampled.
    pub enabled: bool,
}

impl fmt::Debug for RemoteTargetDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteTargetDef")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("url", &"<redacted>")
            .field("kind", &self.kind)
            .field("vault_ref", &self.vault_ref.as_ref().map(|_| "<redacted>"))
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// The verdict of [`validate_remote_target`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetValidation {
    /// No error.
    pub ok: bool,
    /// Why not.
    pub errors: Vec<String>,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

// Same pattern as `SECRET_SHAPE` in `desktop/creator_registry.ts`, which lucid-policy has not ported yet.
static SECRET_SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(sk-[A-Za-z0-9-]{12,}|xi-api-key|Bearer\s+[A-Za-z0-9._-]{12,}|[A-Za-z0-9_-]{32,}\.[A-Za-z0-9_-]{12,})",
    )
});
static TARGET_ID: LazyLock<Regex> = LazyLock::new(|| regex("^[a-z0-9][a-z0-9_-]{1,48}$"));
static VAULT_REF: LazyLock<Regex> = LazyLock::new(|| regex("^[a-z0-9][a-z0-9_-]{1,64}$"));

/// Check a remote target before anything may contact it. Only `http` and `https` without credentials pass.
pub fn validate_remote_target(def: &RemoteTargetDef) -> TargetValidation {
    let mut errors = Vec::new();
    if !TARGET_ID.is_match(&def.id) {
        errors.push("id must be lowercase letters, digits, dash or underscore (2-49 chars)");
    }
    if js_trim(&def.label).is_empty() {
        errors.push("label is required");
    }
    match Url::parse(&def.url) {
        Err(_) => errors.push("url must be a valid URL"),
        Ok(u) => {
            if !matches!(u.scheme(), "http" | "https") {
                errors.push("url must be http or https");
            }
            if !u.username().is_empty() || u.password().is_some_and(|p| !p.is_empty()) {
                errors.push(
                    "credentials must never be embedded in a URL - store a vault credential instead",
                );
            }
        }
    }
    if !matches!(def.kind.as_str(), "dcgm-exporter" | "lucid-agent") {
        errors.push("kind must be dcgm-exporter or lucid-agent");
    }
    if let Some(name) = def.vault_ref.as_deref().filter(|n| !n.is_empty())
        && (!VAULT_REF.is_match(name) || SECRET_SHAPE.is_match(name))
    {
        errors.push("vaultRef must be a credential NAME, not a value");
    }
    TargetValidation {
        ok: errors.is_empty(),
        errors: errors.into_iter().map(str::to_string).collect(),
    }
}

/// One Prometheus sample.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PromSample {
    /// Label pairs.
    pub labels: BTreeMap<String, String>,
    /// The value, always finite.
    #[serde(serialize_with = "ser_num")]
    pub value: f64,
}

/// JS `\s` as a character class.
const WS: &str = r"[\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]";

static PROM_LINE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{{[^}}]*\}})?{WS}+(-?[0-9.eE+]+|[+-]?Inf|NaN){WS}*(?:[0-9]+)?$"
    ))
});
static PROM_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"^{WS}*([a-zA-Z_][a-zA-Z0-9_]*){WS}*={WS}*"((?:[^"\\]|\\[^\n\r\u{{2028}}\u{{2029}}])*)"{WS}*$"#
    ))
});

/// Read the Prometheus text format for the `wanted` metric names. Comments, torn lines, NaN and Inf are
/// skipped.
pub fn parse_prometheus_text(text: &str, wanted: &[&str]) -> BTreeMap<String, Vec<PromSample>> {
    let mut out: BTreeMap<String, Vec<PromSample>> = BTreeMap::new();
    for line in text.split('\n') {
        let raw = js_trim(line);
        if raw.is_empty() || raw.starts_with('#') {
            continue;
        }
        let Some(m) = PROM_LINE.captures(raw) else {
            continue;
        };
        let name = &m[1];
        if !wanted.contains(&name) {
            continue;
        }
        let value = js_number(&m[3]);
        if !value.is_finite() {
            continue;
        }
        let block = m.get(2).map_or("", |g| g.as_str());
        let block = block.strip_prefix('{').unwrap_or(block);
        let block = block.strip_suffix('}').unwrap_or(block);
        let labels = block
            .split(',')
            .filter_map(|pair| PROM_LABEL.captures(pair))
            .map(|l| {
                let value = l[2].replace("\\\"", "\"").replace("\\\\", "\\");
                (l[1].to_string(), value)
            })
            .collect();
        out.entry(name.to_string())
            .or_default()
            .push(PromSample { labels, value });
    }
    out
}

#[derive(Default)]
struct DcgmGpu {
    key: String,
    name: String,
    util: Option<f64>,
    used: Option<f64>,
    free: Option<f64>,
    temp: Option<f64>,
    power: Option<f64>,
}

/// The device a sample belongs to, by the exporter's `gpu` label, in first-seen order.
fn dcgm_gpu<'a>(gpus: &'a mut Vec<DcgmGpu>, labels: &BTreeMap<String, String>) -> &'a mut DcgmGpu {
    let key = ["gpu", "GPU", "device"]
        .iter()
        .find_map(|k| labels.get(*k))
        .map_or("0", String::as_str);
    let at = if let Some(at) = gpus.iter().position(|g| g.key == key) {
        let gpu = &mut gpus[at];
        if gpu.name.is_empty()
            && let Some(model) = labels.get("modelName")
        {
            gpu.name.clone_from(model);
        }
        at
    } else {
        let name = labels
            .get("modelName")
            .or_else(|| labels.get("model_name"))
            .map_or_else(|| format!("GPU {key}"), String::clone);
        gpus.push(DcgmGpu {
            key: key.to_string(),
            name,
            ..DcgmGpu::default()
        });
        gpus.len() - 1
    };
    &mut gpus[at]
}

/// Numbers ascending, then the keys that are not numbers in first-seen order.
fn by_number(a: &str, b: &str) -> Ordering {
    let (x, y) = (js_number(a), js_number(b));
    x.partial_cmp(&y)
        .unwrap_or_else(|| x.is_nan().cmp(&y.is_nan()))
}

/// Fold a DCGM exporter scrape into GPU telemetry.
pub fn gpu_from_dcgm(text: &str) -> GpuTelemetry {
    let metrics = parse_prometheus_text(text, &DCGM_FIELDS);
    let mut gpus: Vec<DcgmGpu> = Vec::new();
    for (field, name) in DCGM_FIELDS.iter().enumerate() {
        for sample in metrics.get(*name).into_iter().flatten() {
            let gpu = dcgm_gpu(&mut gpus, &sample.labels);
            let slot = match field {
                0 => &mut gpu.util,
                1 => &mut gpu.used,
                2 => &mut gpu.free,
                3 => &mut gpu.temp,
                _ => &mut gpu.power,
            };
            *slot = Some(sample.value);
        }
    }
    if gpus.is_empty() {
        return GpuTelemetry::unavailable(
            "The exporter answered but published no DCGM GPU fields.",
        );
    }
    gpus.sort_by(|a, b| by_number(&a.key, &b.key));
    let devices = gpus
        .into_iter()
        .zip(0_u32..)
        .map(|(g, i)| {
            let total = g.used.zip(g.free).map(|(used, free)| used + free);
            let index = js_number(&g.key);
            GpuDeviceTelemetry {
                index: if index.is_finite() {
                    index
                } else {
                    f64::from(i)
                },
                name: g.name,
                vendor: GpuVendor::Nvidia,
                busy_pct: g.util.map(clamp_pct),
                mem_total_mb: total.map(js_round),
                mem_used_mb: g.used.map(js_round),
                mem_pct: vram_pct(total, g.used),
                temp_c: g.temp.map(js_round),
                power_w: g.power.map(js_round),
                power_cap_w: None,
            }
        })
        .collect();
    GpuTelemetry {
        available: true,
        source: GpuSource::DcgmExporter,
        devices,
        note: String::new(),
    }
}

/// Read a LUCID JSON agent's answer for the target `id`. Every field is optional; a missing or non-numeric
/// one stays `None`.
pub fn telemetry_from_agent_json(raw: &Value, id: &str, label: &str, now: f64) -> TargetTelemetry {
    let num = |v: &Value| v.as_f64().filter(|n| n.is_finite());
    let (c, mm, g) = (&raw["cpu"], &raw["mem"], &raw["gpu"]);
    let cores = num(&c["cores"]).unwrap_or(0.0);
    let cpu_busy = num(&c["busyPct"]);
    let total = num(&mm["totalMB"]).unwrap_or(0.0);
    let free = num(&mm["freeMB"]).unwrap_or(0.0);
    let devices: Vec<GpuDeviceTelemetry> = g["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .zip(0_u32..)
        .map(|(d, i)| {
            let mem_total_mb = num(&d["memTotalMB"]);
            let mem_used_mb = num(&d["memUsedMB"]);
            let vendor = d["vendor"].as_str().unwrap_or("").to_lowercase();
            GpuDeviceTelemetry {
                index: num(&d["index"]).unwrap_or_else(|| f64::from(i)),
                name: d["name"]
                    .as_str()
                    .map(js_trim)
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| format!("GPU {i}"), |n| slice_utf16(n, 80)),
                vendor: match vendor.as_str() {
                    "nvidia" => GpuVendor::Nvidia,
                    "amd" => GpuVendor::Amd,
                    "apple" => GpuVendor::Apple,
                    "intel" => GpuVendor::Intel,
                    _ => GpuVendor::Unknown,
                },
                busy_pct: num(&d["busyPct"]),
                mem_total_mb,
                mem_used_mb,
                mem_pct: vram_pct(mem_total_mb, mem_used_mb),
                temp_c: num(&d["tempC"]),
                power_w: num(&d["powerW"]),
                power_cap_w: num(&d["powerCapW"]),
            }
        })
        .collect();
    TargetTelemetry {
        id: id.to_string(),
        label: label.to_string(),
        kind: TargetKind::Remote,
        sampled_at: now,
        age_ms: 0.0,
        freshness: Freshness::Fresh,
        cpu: (cores > 0.0 || cpu_busy.is_some()).then(|| CpuTelemetry {
            model: slice_utf16(c["model"].as_str().unwrap_or(""), 80),
            cores,
            speed_mhz: num(&c["speedMHz"]).unwrap_or(0.0),
            busy_pct: cpu_busy,
            per_core: Vec::new(),
        }),
        mem: (total > 0.0).then(|| MemTelemetry {
            total_mb: total,
            free_mb: free,
            used_pct: Some(clamp_pct((total - free) / total * 100.0)),
        }),
        gpu: if devices.is_empty() {
            GpuTelemetry::unavailable("The agent answered with no GPU devices.")
        } else {
            GpuTelemetry {
                available: true,
                source: GpuSource::LucidAgent,
                devices,
                note: String::new(),
            }
        },
        procs: Vec::new(),
        error: String::new(),
    }
}

// ── pressure window and admission ────────────────────────────────────────────

/// One point of the pressure history.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorSample {
    /// Epoch ms.
    #[serde(serialize_with = "ser_num")]
    pub at: f64,
    /// CPU percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub cpu_pct: Option<f64>,
    /// Memory percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub mem_pct: Option<f64>,
    /// Busiest GPU percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub gpu_pct: Option<f64>,
    /// Fullest VRAM percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub vram_pct: Option<f64>,
}

/// Which reading of a [`CreatorSample`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CreatorMetric {
    /// `cpuPct`.
    CpuPct,
    /// `memPct`.
    MemPct,
    /// `gpuPct`.
    GpuPct,
    /// `vramPct`.
    VramPct,
}

/// The worst reading across devices.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuPeak {
    /// Highest busy percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub busy_pct: Option<f64>,
    /// Highest VRAM percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub vram_pct: Option<f64>,
}

fn highest(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.flatten().reduce(f64::max)
}

/// The highest busy and VRAM percent of any device.
pub fn gpu_peak(gpu: &GpuTelemetry) -> GpuPeak {
    GpuPeak {
        busy_pct: highest(gpu.devices.iter().map(|d| d.busy_pct)),
        vram_pct: highest(gpu.devices.iter().map(|d| d.mem_pct)),
    }
}

/// The history point of one target reading.
pub fn sample_of(t: &TargetTelemetry) -> CreatorSample {
    let peak = gpu_peak(&t.gpu);
    CreatorSample {
        at: t.sampled_at,
        cpu_pct: t.cpu.as_ref().and_then(|c| c.busy_pct),
        mem_pct: t.mem.as_ref().and_then(|m| m.used_pct),
        gpu_pct: peak.busy_pct,
        vram_pct: peak.vram_pct,
    }
}

/// Append a reading and drop what the window no longer needs. A clock that went backwards starts over, so it
/// cannot invent a streak.
pub fn push_creator_sample(
    mut history: Vec<CreatorSample>,
    sample: CreatorSample,
    sustain_ms: f64,
) -> Vec<CreatorSample> {
    if history.last().is_some_and(|newest| sample.at < newest.at) {
        history.clear();
    } else {
        let keep_from = sample.at - sustain_ms * 2.0;
        history.retain(|s| s.at >= keep_from);
    }
    history.push(sample);
    let excess = history.len().saturating_sub(CREATOR_HISTORY_MAX);
    history.drain(..excess);
    history
}

/// Unbroken ms at or above `line_pct` up to the newest reading. A cool or missing reading breaks the streak.
pub fn hot_ms_for(history: &[CreatorSample], metric: CreatorMetric, line_pct: f64) -> f64 {
    let value = |s: &CreatorSample| match metric {
        CreatorMetric::CpuPct => s.cpu_pct,
        CreatorMetric::MemPct => s.mem_pct,
        CreatorMetric::GpuPct => s.gpu_pct,
        CreatorMetric::VramPct => s.vram_pct,
    };
    let cool = |s: &CreatorSample| value(s).is_none_or(|v| v < line_pct);
    let Some((newest, older)) = history.split_last() else {
        return 0.0;
    };
    if older.is_empty() || cool(newest) {
        return 0.0;
    }
    let start = older
        .iter()
        .rev()
        .take_while(|s| !cool(s))
        .last()
        .map_or(newest.at, |s| s.at);
    (newest.at - start).max(0.0)
}

/// The band a percentage falls in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PressureLevel {
    /// No reading.
    Unknown,
    /// Below the warm line.
    Cool,
    /// At or above the warm line.
    Warm,
    /// At or above the pressure line.
    Hot,
}

/// The band of `pct`.
pub fn pressure_level(pct: Option<f64>) -> PressureLevel {
    match pct {
        None => PressureLevel::Unknown,
        Some(p) if p >= CREATOR_PRESSURE_PCT => PressureLevel::Hot,
        Some(p) if p >= CREATOR_WARM_PCT => PressureLevel::Warm,
        Some(_) => PressureLevel::Cool,
    }
}

/// What a Creator job says it needs. `None` means no known requirement, not zero.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CreatorJobNeed {
    /// What the user calls the job.
    pub label: String,
    /// It runs on the GPU.
    pub gpu: bool,
    /// VRAM it needs, MB.
    #[serde(
        rename = "vramMB",
        serialize_with = "ser_opt_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub vram_mb: Option<f64>,
}

/// The verdict on starting a job.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorAdmission {
    /// It may start.
    pub ok: bool,
    /// Why not, or empty.
    pub reason: String,
    /// Newest CPU percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub cpu_pct: Option<f64>,
    /// Newest memory percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub mem_pct: Option<f64>,
    /// Newest GPU percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub gpu_pct: Option<f64>,
    /// Newest VRAM percent.
    #[serde(serialize_with = "ser_opt_num")]
    pub vram_pct: Option<f64>,
    /// How long the CPU has been hot.
    #[serde(serialize_with = "ser_num")]
    pub cpu_hot_ms: f64,
    /// How long memory has been hot.
    #[serde(serialize_with = "ser_num")]
    pub mem_hot_ms: f64,
    /// How long the GPU has been hot.
    #[serde(serialize_with = "ser_num")]
    pub gpu_hot_ms: f64,
    /// The load line used.
    #[serde(serialize_with = "ser_num")]
    pub pressure_pct: f64,
    /// The sustain window used.
    #[serde(serialize_with = "ser_num")]
    pub sustain_ms: f64,
    /// A GPU job that no reading could check. It still passes, and the caller must show this.
    pub gpu_evidence_missing: bool,
}

/// The numbers the UI echoes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorPolicy {
    /// Load line.
    #[serde(serialize_with = "ser_num")]
    pub pressure_pct: f64,
    /// Amber line.
    #[serde(serialize_with = "ser_num")]
    pub warm_pct: f64,
    /// Sustain window, ms.
    #[serde(serialize_with = "ser_num")]
    pub sustain_ms: f64,
}

impl Default for CreatorPolicy {
    fn default() -> Self {
        Self {
            pressure_pct: CREATOR_PRESSURE_PCT,
            warm_pct: CREATOR_WARM_PCT,
            sustain_ms: CREATOR_SUSTAIN_MS,
        }
    }
}

/// What `GET /api/creator/resources` returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CreatorResourcesData {
    /// Monitored machines.
    pub targets: Vec<TargetTelemetry>,
    /// Recent samples.
    pub history: Vec<CreatorSample>,
    /// Admission verdict.
    pub admission: CreatorAdmission,
    /// Policy.
    pub policy: CreatorPolicy,
}

/// Refuse a new Creator job only on measured sustained pressure or a known VRAM shortfall. Missing evidence
/// never refuses. TS defaults `line_pct` to [`CREATOR_PRESSURE_PCT`] and `sustain_ms` to
/// [`CREATOR_SUSTAIN_MS`].
pub fn creator_admission(
    history: &[CreatorSample],
    need: &CreatorJobNeed,
    gpu: &GpuTelemetry,
    line_pct: f64,
    sustain_ms: f64,
) -> CreatorAdmission {
    let newest = history.last();
    let mut verdict = CreatorAdmission {
        ok: true,
        reason: String::new(),
        cpu_pct: newest.and_then(|s| s.cpu_pct),
        mem_pct: newest.and_then(|s| s.mem_pct),
        gpu_pct: newest.and_then(|s| s.gpu_pct),
        vram_pct: newest.and_then(|s| s.vram_pct),
        cpu_hot_ms: hot_ms_for(history, CreatorMetric::CpuPct, line_pct),
        mem_hot_ms: hot_ms_for(history, CreatorMetric::MemPct, line_pct),
        gpu_hot_ms: hot_ms_for(history, CreatorMetric::GpuPct, line_pct),
        pressure_pct: line_pct,
        sustain_ms,
        gpu_evidence_missing: need.gpu && !gpu.available,
    };
    if let Some(reason) = refusal(&verdict, need, gpu) {
        verdict.ok = false;
        verdict.reason = reason;
    }
    verdict
}

fn refusal(v: &CreatorAdmission, need: &CreatorJobNeed, gpu: &GpuTelemetry) -> Option<String> {
    let label = &need.label;
    let secs = |ms: f64| js_round(ms / 1000.0);
    if let Some(vram) = need.vram_mb.filter(|n| *n != 0.0 && !n.is_nan())
        && gpu.available
        && let Some(best) = highest(gpu.devices.iter().map(|d| d.mem_total_mb))
        && best < vram
    {
        return Some(format!(
            "{label} needs about {} of VRAM and the largest GPU here reports {} - pick a smaller model or a remote target",
            fmt_mb(vram),
            fmt_mb(best)
        ));
    }
    let held = format!(
        "held {}%+ for {}s is not a burst",
        v.pressure_pct,
        secs(v.sustain_ms)
    );
    let at = |pct: Option<f64>| js_round(pct.unwrap_or(v.pressure_pct));
    if v.mem_hot_ms >= v.sustain_ms {
        Some(format!(
            "system memory has been at {}% for {}s ({held}) - let the current work drain before starting {label}",
            at(v.mem_pct),
            secs(v.mem_hot_ms)
        ))
    } else if v.cpu_hot_ms >= v.sustain_ms {
        Some(format!(
            "system CPU has been at {}% for {}s ({held}) - let the current work drain before starting {label}",
            at(v.cpu_pct),
            secs(v.cpu_hot_ms)
        ))
    } else if v.gpu_hot_ms >= v.sustain_ms {
        Some(format!(
            "the GPU has been at {}% for {}s ({held}) - let the current render finish before starting {label}",
            at(v.gpu_pct),
            secs(v.gpu_hot_ms)
        ))
    } else {
        None
    }
}
