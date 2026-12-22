//! Is this machine fit for heavy features (port of `desktop/system_profile.ts`)? Evidence-only: an unknown
//! reading never raises the level, and a zeroed snapshot is "ok" (fail-open).
//!
//! `node:os` and `node:child_process` are injected, as the TS already does through `ProfileIo` and `ExecIo`;
//! the real defaults are not ported (std has no per-core CPU times API).

use std::collections::HashMap;

use serde_json::Value;

use crate::exe_path::powershell_exe;
use crate::jsnode::{is_js_space, js_trim};

/// One machine reading, TS `SystemSnapshot`. Zeroed fields mean unknown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemSnapshot {
    /// Trimmed model string of core 0 ("" = unknown).
    pub cpu_model: String,
    /// Logical core count (0 = unknown).
    pub cores: u32,
    /// Reported clock of core 0 (0 = unknown).
    pub speed_mhz: u32,
    /// 0..=100 sampled over the delta window; None = could not sample.
    pub cpu_busy_pct: Option<u32>,
    /// Total RAM in MB (0 = unknown).
    pub mem_total_mb: u64,
    /// Free RAM in MB.
    pub mem_free_mb: u64,
}

/// One `os.cpus()` entry. `times` keeps the platform's key order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuInfo {
    /// Core model string.
    pub model: String,
    /// Reported clock in MHz.
    pub speed: u32,
    /// Cumulative times in ms by state (`user`, `idle`, ...).
    pub times: Vec<(String, f64)>,
}

/// Summed CPU times across every core, TS `{ busy, total }`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CpuTotals {
    /// Everything but `idle`, in ms.
    pub busy: f64,
    /// All states, in ms.
    pub total: f64,
}

/// JS `Math.round`: halves go toward +infinity.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// u64 into a JS Number (f64), as TS holds every byte or MB count.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "TS keeps these counts as a Number (f64) and std has no lossless u64 to f64 conversion"
)]
fn u64_to_num(n: u64) -> f64 {
    n as f64
}

/// A rounded, non-negative JS Number into u64: saturating `as` (NaN is 0), the integer the TS Number holds.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "std has no f64 to integer TryFrom; callers pass already-rounded non-negative values"
)]
fn num_to_u64(x: f64) -> u64 {
    x as u64
}

/// A rounded JS Number in 0..=100 (or NaN, giving 0) into u32: saturating `as`, the integer TS holds.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "std has no f64 to integer TryFrom; callers pass an already-rounded clamped percentage"
)]
fn num_to_u32(x: f64) -> u32 {
    x as u32
}

/// A rounded JS Number into i64: saturating `as` (NaN is 0), the integer the TS Number holds.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "std has no f64 to integer TryFrom; callers pass already-rounded values"
)]
fn num_to_i64(x: f64) -> i64 {
    x as i64
}

/// Aggregate every time of every core into one busy/total pair; busy is everything but `idle`.
pub fn cpu_totals(list: &[CpuInfo]) -> CpuTotals {
    let mut t = CpuTotals::default();
    for c in list {
        for (k, v) in &c.times {
            t.total += v;
            if k != "idle" {
                t.busy += v;
            }
        }
    }
    t
}

/// Busy% across two aggregate readings. None when the window is empty or regressed.
pub fn busy_pct(prev: CpuTotals, next: CpuTotals) -> Option<u32> {
    let dt = next.total - prev.total;
    if dt.is_nan() || dt <= 0.0 {
        return None;
    }
    let db = next.busy - prev.busy;
    Some(num_to_u32(js_round(db / dt * 100.0).clamp(0.0, 100.0)))
}

/// The injected `node:os` surface, TS `ProfileIo`.
pub trait ProfileIo {
    /// TS `os.cpus()`.
    ///
    /// # Errors
    ///
    /// Any failure to read CPU info; [`sample_system`] then returns a zeroed snapshot.
    fn cpus(&mut self) -> std::io::Result<Vec<CpuInfo>>;
    /// Bytes.
    fn totalmem(&mut self) -> u64;
    /// Bytes.
    fn freemem(&mut self) -> u64;
    /// Block for `ms` milliseconds between the two CPU readings.
    fn sleep(&mut self, ms: u64);
}

/// Two-point CPU sample (`delay_ms` window) plus RAM and specs. Never fails: a failed sample returns a
/// zeroed snapshot, which [`assess_system`] treats as "no evidence".
pub fn sample_system(io: &mut impl ProfileIo, delay_ms: u64) -> SystemSnapshot {
    let Ok(a) = io.cpus() else {
        return SystemSnapshot::default();
    };
    let t0 = cpu_totals(&a);
    io.sleep(delay_ms);
    let Ok(b) = io.cpus() else {
        return SystemSnapshot::default();
    };
    let mb = |n: u64| num_to_u64(js_round(u64_to_num(n) / (1024.0 * 1024.0)));
    SystemSnapshot {
        cpu_model: a.first().map_or("", |c| js_trim(&c.model)).to_string(),
        // JS `length` is exact; a core count past u32::MAX cannot occur, saturate rather than wrap.
        cores: u32::try_from(a.len()).unwrap_or(u32::MAX),
        speed_mhz: a.first().map_or(0, |c| c.speed),
        cpu_busy_pct: busy_pct(t0, cpu_totals(&b)),
        mem_total_mb: mb(io.totalmem()),
        mem_free_mb: mb(io.freemem()),
    }
}

/// Closed set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum SystemLevel {
    /// Fine for heavy features, TS `"ok"`.
    Ok,
    /// Loaded but not blocking, TS `"strained"`.
    Strained,
    /// Heavy features (KG render, Code Graph ingest) should pause.
    Blocked,
}

impl SystemLevel {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            SystemLevel::Ok => "ok",
            SystemLevel::Strained => "strained",
            SystemLevel::Blocked => "blocked",
        }
    }
}

/// The assessment of one snapshot, TS `SystemVerdict`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemVerdict {
    /// Overall level.
    pub level: SystemLevel,
    /// Few cores or a slow clock.
    pub weak_cpu: bool,
    /// Human one-liners for the notice, empty when ok.
    pub reasons: Vec<String>,
}

/// Weak-processor line: few cores or a slow reported clock.
pub const WEAK_CORES: u32 = 4;
/// Weak-processor clock line in MHz.
pub const WEAK_SPEED_MHZ: u32 = 2000;
/// Load lines. HIGH only blocks on a weak CPU; CRIT blocks everywhere.
pub const CPU_HIGH_PCT: u32 = 85;
/// CPU busy% at or above which every machine is blocked.
pub const CPU_CRIT_PCT: u32 = 95;
/// Memory headroom lines: low = the larger of 1.5 GB or 10% of RAM; crit = under 768 MB free.
pub const MEM_LOW_MB: u64 = 1536;
/// Fraction of total RAM that also counts as the low line.
pub const MEM_LOW_FRAC: f64 = 0.10;
/// Free MB below which every machine is blocked.
pub const MEM_CRIT_MB: u64 = 768;

/// TS `assessSystem`: the level and reasons for a snapshot. Unknown readings never raise the level.
pub fn assess_system(s: &SystemSnapshot) -> SystemVerdict {
    let weak_cpu =
        (s.cores > 0 && s.cores <= WEAK_CORES) || (s.speed_mhz > 0 && s.speed_mhz < WEAK_SPEED_MHZ);
    let mut reasons = Vec::new();
    let mem_known = s.mem_total_mb > 0;
    let mem_low_line = if mem_known {
        MEM_LOW_MB.max(num_to_u64(js_round(
            u64_to_num(s.mem_total_mb) * MEM_LOW_FRAC,
        )))
    } else {
        0
    };
    let cpu_high = s.cpu_busy_pct.is_some_and(|p| p >= CPU_HIGH_PCT);
    let cpu_crit = s.cpu_busy_pct.is_some_and(|p| p >= CPU_CRIT_PCT);
    let mem_low = mem_known && s.mem_free_mb < mem_low_line;
    let mem_crit = mem_known && s.mem_free_mb < MEM_CRIT_MB;

    if cpu_high {
        let plural = if s.cores == 1 { "" } else { "s" };
        reasons.push(format!(
            "CPU is at {}% across {} core{plural}",
            s.cpu_busy_pct.unwrap_or(0),
            s.cores
        ));
    }
    if mem_low {
        reasons.push(format!(
            "only {} of {} RAM is free",
            fmt_mb(u64_to_num(s.mem_free_mb)),
            fmt_mb(u64_to_num(s.mem_total_mb))
        ));
    }
    if weak_cpu && (cpu_high || mem_low) {
        reasons.push("this processor is below the comfortable line for graph builds".to_string());
    }

    if cpu_crit || mem_crit || (weak_cpu && (cpu_high || mem_low)) {
        return SystemVerdict {
            level: SystemLevel::Blocked,
            weak_cpu,
            reasons,
        };
    }
    if cpu_high || mem_low {
        return SystemVerdict {
            level: SystemLevel::Strained,
            weak_cpu,
            reasons,
        };
    }
    SystemVerdict {
        level: SystemLevel::Ok,
        weak_cpu,
        reasons: Vec::new(),
    }
}

/// 1536 becomes "1.5 GB", 8192 "8 GB", 900 "900 MB".
pub fn fmt_mb(mb: f64) -> String {
    if mb >= 1024.0 {
        let g = mb / 1024.0;
        let shown = if g >= 10.0 {
            js_round(g)
        } else {
            js_round(g * 10.0) / 10.0
        };
        return format!("{shown} GB");
    }
    format!("{} MB", js_round(mb).max(0.0) + 0.0)
}

/// One parsed process line, TS `ProcRow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcRow {
    /// Display name, never including arguments.
    pub name: String,
    /// Resident memory in MB.
    pub mem_mb: u64,
    /// Cumulative CPU seconds, None when unreported.
    pub cpu_sec: Option<i64>,
}

/// Rows aggregated by name, TS `ProcGroup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcGroup {
    /// Process or service name (external text: a renderer must escape it).
    pub name: String,
    /// Instances aggregated (browsers spawn dozens).
    pub count: u32,
    /// Summed working set.
    pub mem_mb: u64,
    /// Summed cumulative CPU seconds where the platform reports it.
    pub cpu_sec: Option<i64>,
}

/// Parse `Get-Process | Select ProcessName,Id,CPU,WorkingSet64 | ConvertTo-Json`. Tolerates a single object
/// or an array; anything torn is empty.
pub fn parse_ps_processes(json_text: &str) -> Vec<ProcRow> {
    let Ok(v) = serde_json::from_str::<Value>(json_text) else {
        return Vec::new();
    };
    let items = match v {
        Value::Array(a) => a,
        other => vec![other],
    };
    items
        .iter()
        .filter_map(|r| {
            let name = r.get("ProcessName").and_then(Value::as_str).unwrap_or("");
            let ws = r.get("WorkingSet64").and_then(Value::as_f64).unwrap_or(0.0);
            if name.is_empty() || ws <= 0.0 {
                return None;
            }
            Some(ProcRow {
                name: name.to_string(),
                mem_mb: num_to_u64(js_round(ws / (1024.0 * 1024.0))),
                cpu_sec: r
                    .get("CPU")
                    .and_then(Value::as_f64)
                    .map(|c| num_to_i64(js_round(c))),
            })
        })
        .collect()
}

/// Parse `ps -axo rss=,time=,command=` (rss in KB, no header). Torn lines contribute nothing.
pub fn parse_unix_processes(text: &str) -> Vec<ProcRow> {
    let mut out = Vec::new();
    for ln in text.split('\n') {
        // /^(\d+)\s+(\S+)\s+(.+)$/ on the trimmed line
        let ln = js_trim(ln);
        let n = ln.bytes().take_while(u8::is_ascii_digit).count();
        let (rss, rest) = ln.split_at(n);
        let rest_trim = rest.trim_start_matches(is_js_space);
        if n == 0 || rest_trim.len() == rest.len() {
            continue;
        }
        let tlen = rest_trim.find(is_js_space).unwrap_or(rest_trim.len());
        let (time, cmd) = rest_trim.split_at(tlen);
        let cmd_trim = cmd.trim_start_matches(is_js_space);
        if cmd_trim.len() == cmd.len()
            || cmd_trim.is_empty()
            || cmd_trim.contains(['\r', '\u{2028}', '\u{2029}'])
        {
            continue;
        }
        let mem_mb = js_round(rss.parse::<f64>().unwrap_or(0.0) / 1024.0);
        if mem_mb <= 0.0 {
            continue;
        }
        out.push(ProcRow {
            name: unix_proc_name(js_trim(cmd_trim)),
            mem_mb: num_to_u64(mem_mb),
            cpu_sec: parse_cpu_time(time),
        });
    }
    out
}

/// Display name from a full ps command line, never including arguments (they can carry secrets): the
/// OUTERMOST `Foo.app/Contents/` bundle directory in the executable path, a bare `[kthread]` name, else
/// the executable's basename.
pub fn unix_proc_name(cmd: &str) -> String {
    let chars: Vec<(usize, char)> = cmd.char_indices().collect();
    // /\s-/
    let dash = chars
        .windows(2)
        .find(|w| is_js_space(w[0].1) && w[1].1 == '-')
        .map(|w| w[0].0);
    let exe_path = dash.map_or(cmd, |d| &cmd[..d]);
    if let Some(app) = exe_path.strip_prefix('/').and_then(app_bundle_name) {
        return app.to_string();
    }
    if cmd.starts_with('[')
        && cmd.ends_with(']')
        && cmd.len() >= 2
        && !cmd[1..cmd.len() - 1].contains(|c: char| c == ']' || is_js_space(c))
    {
        return cmd.to_string();
    }
    let exe = cmd.split(is_js_space).next().unwrap_or("");
    let base = &exe[exe.rfind('/').map_or(0, |i| i + 1)..];
    if base.is_empty() {
        exe.to_string()
    } else {
        base.to_string()
    }
}

/// `^\/(?:[^/]+?\/)*?([^/]+?)\.app\/Contents\/` with the leading `/` already removed: the first (outermost)
/// segment that is `X.app` and is followed by `Contents/`.
fn app_bundle_name(path: &str) -> Option<&str> {
    let segs: Vec<&str> = path.split('/').collect();
    for (i, seg) in segs.iter().enumerate() {
        if seg.is_empty() {
            return None;
        }
        if let Some(name) = seg.strip_suffix(".app").filter(|n| !n.is_empty())
            && segs.get(i + 1) == Some(&"Contents")
            && i + 2 < segs.len()
        {
            return Some(name);
        }
    }
    None
}

/// ps `time`: `[[dd-]hh:]mm:ss[.xx]` to whole seconds; anything else is None.
pub fn parse_cpu_time(s: &str) -> Option<i64> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (days, rest) = match s.split_once('-') {
        Some((day_str, rest_str)) if digits(day_str) => (day_str.parse::<f64>().ok()?, rest_str),
        Some(_) => return None,
        None => (0.0, s),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (hours, mins, secs) = match parts.as_slice() {
        [mins, secs] => (0.0, *mins, *secs),
        [hours, mins, secs] if digits(hours) => (hours.parse::<f64>().ok()?, *mins, *secs),
        _ => return None,
    };
    let secs_ok = match secs.split_once('.') {
        None => digits(secs),
        Some((whole, frac)) => digits(whole) && digits(frac),
    };
    if !digits(mins) || !secs_ok {
        return None;
    }
    let total = days * 86400.0
        + hours * 3600.0
        + mins.parse::<f64>().ok()? * 60.0
        + secs.parse::<f64>().ok()?;
    Some(num_to_i64(js_round(total)))
}

/// Aggregate rows by process name (chrome x 40 is one line), sort by memory descending, keep the top N.
pub fn aggregate_procs(rows: &[ProcRow], top: usize) -> Vec<ProcGroup> {
    let mut groups: Vec<ProcGroup> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for r in rows {
        let i = *index.entry(r.name.as_str()).or_insert_with(|| {
            groups.push(ProcGroup {
                name: r.name.clone(),
                count: 0,
                mem_mb: 0,
                cpu_sec: None,
            });
            groups.len() - 1
        });
        let g = &mut groups[i];
        g.count += 1;
        g.mem_mb += r.mem_mb;
        if let Some(c) = r.cpu_sec {
            g.cpu_sec = Some(g.cpu_sec.unwrap_or(0) + c);
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.mem_mb));
    groups.truncate(top);
    groups
}

/// Read-only process listing via a FIXED argv (nothing user-controlled reaches the command line).
/// Fail-quiet: any exec failure is empty.
#[expect(
    clippy::implicit_hasher,
    reason = "env feeds exe_path::powershell_exe, which takes the default-hasher HashMap"
)]
pub fn top_processes(
    platform: &str,
    env: &HashMap<String, String>,
    mut exec: impl FnMut(&[String]) -> std::io::Result<String>,
    top: usize,
) -> Vec<ProcGroup> {
    if platform == "win32" {
        let argv = [
            powershell_exe(env),
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            "Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 40 ProcessName,CPU,WorkingSet64 | ConvertTo-Json -Compress".to_string(),
        ];
        return exec(&argv).map_or_else(
            |_| Vec::new(),
            |out| aggregate_procs(&parse_ps_processes(&out), top),
        );
    }
    let argv = [
        "ps".to_string(),
        "-axo".to_string(),
        "rss=,time=,command=".to_string(),
    ];
    exec(&argv).map_or_else(
        |_| Vec::new(),
        |out| aggregate_procs(&parse_unix_processes(&out), top),
    )
}
