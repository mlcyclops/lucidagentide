//! Is this machine fit for heavy features (port of desktop/system_profile.ts)? Evidence-only: an unknown
//! reading never raises the level, and a zeroed snapshot is "ok" (fail-open).
//!
//! `node:os` and `node:child_process` are injected, as the TS already does through `ProfileIo` and `ExecIo`;
//! the real defaults are not ported (std has no per-core CPU times API).

use std::collections::HashMap;

use serde_json::Value;

use crate::exe_path::powershell_exe;
use crate::jsnode::{is_js_space, js_trim};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemSnapshot {
    pub cpu_model: String,
    pub cores: u32,
    /// Reported clock of core 0 (0 = unknown).
    pub speed_mhz: u32,
    /// 0..=100 sampled over the delta window; None = could not sample.
    pub cpu_busy_pct: Option<u32>,
    pub mem_total_mb: u64,
    pub mem_free_mb: u64,
}

/// One `os.cpus()` entry. `times` keeps the platform's key order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuInfo {
    pub model: String,
    pub speed: u32,
    pub times: Vec<(String, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CpuTotals {
    pub busy: f64,
    pub total: f64,
}

/// JS `Math.round`: halves go toward +infinity.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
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
    Some(js_round(db / dt * 100.0).clamp(0.0, 100.0) as u32)
}

pub trait ProfileIo {
    fn cpus(&mut self) -> std::io::Result<Vec<CpuInfo>>;
    /// Bytes.
    fn totalmem(&mut self) -> u64;
    /// Bytes.
    fn freemem(&mut self) -> u64;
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
    let mb = |n: u64| js_round(n as f64 / (1024.0 * 1024.0)) as u64;
    SystemSnapshot {
        cpu_model: a.first().map_or("", |c| js_trim(&c.model)).to_string(),
        cores: a.len() as u32,
        speed_mhz: a.first().map_or(0, |c| c.speed),
        cpu_busy_pct: busy_pct(t0, cpu_totals(&b)),
        mem_total_mb: mb(io.totalmem()),
        mem_free_mb: mb(io.freemem()),
    }
}

/// Closed set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemLevel {
    Ok,
    Strained,
    /// Heavy features (KG render, Code Graph ingest) should pause.
    Blocked,
}

impl SystemLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            SystemLevel::Ok => "ok",
            SystemLevel::Strained => "strained",
            SystemLevel::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemVerdict {
    pub level: SystemLevel,
    pub weak_cpu: bool,
    /// Human one-liners for the notice, empty when ok.
    pub reasons: Vec<String>,
}

/// Weak-processor line: few cores or a slow reported clock.
pub const WEAK_CORES: u32 = 4;
pub const WEAK_SPEED_MHZ: u32 = 2000;
/// Load lines. HIGH only blocks on a weak CPU; CRIT blocks everywhere.
pub const CPU_HIGH_PCT: u32 = 85;
pub const CPU_CRIT_PCT: u32 = 95;
/// Memory headroom lines: low = the larger of 1.5 GB or 10% of RAM; crit = under 768 MB free.
pub const MEM_LOW_MB: u64 = 1536;
pub const MEM_LOW_FRAC: f64 = 0.10;
pub const MEM_CRIT_MB: u64 = 768;

pub fn assess_system(s: &SystemSnapshot) -> SystemVerdict {
    let weak_cpu =
        (s.cores > 0 && s.cores <= WEAK_CORES) || (s.speed_mhz > 0 && s.speed_mhz < WEAK_SPEED_MHZ);
    let mut reasons = Vec::new();
    let mem_known = s.mem_total_mb > 0;
    let mem_low_line = if mem_known {
        MEM_LOW_MB.max(js_round(s.mem_total_mb as f64 * MEM_LOW_FRAC) as u64)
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
            fmt_mb(s.mem_free_mb as f64),
            fmt_mb(s.mem_total_mb as f64)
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcRow {
    pub name: String,
    pub mem_mb: u64,
    pub cpu_sec: Option<i64>,
}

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
                mem_mb: js_round(ws / (1024.0 * 1024.0)) as u64,
                cpu_sec: r
                    .get("CPU")
                    .and_then(Value::as_f64)
                    .map(|c| js_round(c) as i64),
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
            mem_mb: mem_mb as u64,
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
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) if digits(d) => (d.parse::<f64>().ok()?, r),
        Some(_) => return None,
        None => (0.0, s),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [m, s] => (0.0, *m, *s),
        [h, m, s] if digits(h) => (h.parse::<f64>().ok()?, *m, *s),
        _ => return None,
    };
    let sec_ok = match sec.split_once('.') {
        None => digits(sec),
        Some((a, b)) => digits(a) && digits(b),
    };
    if !digits(m) || !sec_ok {
        return None;
    }
    let total =
        days * 86400.0 + h * 3600.0 + m.parse::<f64>().ok()? * 60.0 + sec.parse::<f64>().ok()?;
    Some(js_round(total) as i64)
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
