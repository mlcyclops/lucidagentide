// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `tools/session_metrics.ts` (P-NVIM.3, ADR-0155): the DuckDB-FREE session, context,
//! KV-cache and spend metrics the fail-closed `lucid` launcher computes for `lucid stats`, read
//! from an omp session `.jsonl` transcript (plus the sqlite rate-limit budget, read by
//! [`rate_limits`]). The GUI Memory inspector's numbers and the editor statusline's show the
//! same file the same way.
//!
//! Not ported here: the incremental session-file index (`tools/session_files.ts`) is reduced to
//! the one synchronous walk `find_session` and `session_path_by_id` need; the async batched walk,
//! the OS watcher and the hot-file re-stat serve callers that poll, which the CLI does not.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

/// Model context windows (tokens), keyed by the SHORT model id (provider prefix stripped). Kept in
/// sync with `desktop/renderer/app.ts` `MODEL_CTX` (that comment points here too). omp's reported
/// window is unreliable for the `AskSage` gateway models, so this map is the source of truth for the
/// denominator.
pub const CTX_WINDOW: &[(&str, u64)] = &[
    // P-MODEL.2: keep in sync with desktop/renderer/app.ts MODEL_CTX.
    ("claude-fable-5-2", 1_000_000),
    ("claude-mythos-5-2", 1_000_000), // P-MODEL.10: omp 18.18.6 catalog, 1M ctx, 128K out
    ("claude-fable-5-1", 1_000_000),
    ("claude-mythos-5-1", 1_000_000),
    ("gpt-6-astra", 1_000_000),
    ("claude-fable-5", 1_000_000),
    ("claude-opus-5-5", 1_000_000),
    ("claude-opus-5", 1_000_000),
    ("claude-opus-4-8", 1_000_000),
    ("claude-opus-4-7", 1_000_000),
    ("claude-opus-4-6", 1_000_000),
    ("claude-sonnet-4-6", 1_000_000),
    ("claude-sonnet-4-5", 1_000_000),
    ("claude-haiku-4-5", 200_000),
    ("claude-sonnet-5-5", 1_000_000),
    ("claude-haiku-5-5", 1_000_000),
    ("gpt-5.2", 256_000),
    ("gpt-5.5", 256_000),
    ("gpt-5.4", 256_000),
    ("gpt-5.1", 256_000),
    ("gpt-5", 256_000),
    ("gpt-5-mini", 256_000),
    ("gpt-4.1", 1_000_000),
    ("gpt-o3", 200_000),
    ("gpt-o3-mini", 200_000),
    ("gpt-o4-mini", 200_000),
    ("google-claude-45-opus", 200_000),
    ("google-claude-45-sonnet", 200_000),
    ("aws-bedrock-claude-45-sonnet-gov", 200_000),
    ("claude-opus-4", 200_000),
    ("claude-sonnet-4", 200_000),
    ("google-gemini-3.1-pro-com", 1_000_000),
    ("google-gemini-3.5-flash-gov", 1_000_000),
    ("google-gemini-2.5-pro", 1_000_000),
    ("google-gemini-2.5-flash", 1_000_000),
    // P-MODEL.8: Gemini 4 Argon and 3.8 Flash on the API-key route (`google/…`): 1M input per
    // Google's /v1beta/models (outputTokenLimit 32,768 for Argon, 65,536 for Flash).
    ("gemini-4-argon", 1_000_000),
    ("gemini-3.8-flash", 1_000_000),
    // Gemini 4 Neon / Hydrogen / Carbon (omp 19.4.1 google catalog): 1,048,576 context, 262,144 max
    // output. Amazon Ergo 1.0 (OpenRouter `amazon/ergo-1.0`): 1,048,576 context, 131,072 max output.
    ("gemini-4-neon", 1_048_576),
    ("gemini-4-hydrogen", 1_048_576),
    ("gemini-4-carbon", 1_048_576),
    ("amazon/ergo-1.0", 1_048_576),
    // P-MODEL.12 (ADR-0828): GPT-6.3 Astra's window depends on the route, so only route-qualified
    // keys: 922K on Codex (acp_config.yml opens it), 272K on the OpenAI API without extended
    // context. Other routes take omp's own value.
    ("openai-codex/gpt-6.3-astra", 922_000),
    ("openai/gpt-6.3-astra", 272_000),
    ("rag", 256_000),
];

/// `anthropic/…` and the `AskSage` gateway prefixes are stripped; a bare id that still names a route
/// (`openai-codex/…`) is kept whole.
#[must_use]
pub fn short_model_id(m: &str) -> &str {
    m.strip_prefix("anthropic/")
        .unwrap_or(m)
        .strip_prefix("asksage-")
        .and_then(|rest| rest.split_once('/'))
        .map_or_else(
            || m.strip_prefix("anthropic/").unwrap_or(m),
            |(_, after)| after,
        )
}

fn ctx_table() -> HashMap<&'static str, u64> {
    CTX_WINDOW.iter().copied().collect()
}

/// The window for a model id: the short id, the whole id, then the bare id after any provider
/// prefix (the `google/gemini-4-argon` row is otherwise never hit); `200_000` as the fallback, the
/// same default the TS table's miss takes.
#[must_use]
pub fn ctx_window(model: &str) -> u64 {
    let table = ctx_table();
    let short = short_model_id(model);
    if let Some(w) = table.get(short) {
        return *w;
    }
    if let Some(w) = table.get(model) {
        return *w;
    }
    let bare = model.split_once('/').map_or(model, |(_, after)| after);
    *table.get(bare).unwrap_or(&200_000)
}

/// A parsed session's window. The route-qualified id first, so a window that depends on the route
/// (GPT-6.3 Astra) is read for the route the session ran on; [`ctx_window`] falls back to the bare
/// id otherwise.
#[must_use]
pub fn session_ctx_window(model: &str, provider: Option<&str>) -> u64 {
    if let Some(provider) = provider.filter(|_| !model.contains('/')) {
        ctx_window(&format!("{provider}/{model}"))
    } else {
        ctx_window(model)
    }
}

/// One assistant turn's usage.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Turn {
    /// Input + cacheRead + cacheWrite: the context occupancy that turn.
    pub prompt: f64,
    /// Output tokens that turn.
    pub output: f64,
    /// Prompt tokens served from the KV cache (billed at a fraction of the input rate).
    pub cache_read: f64,
    /// Prompt tokens written to the KV cache this turn.
    pub cache_write: f64,
    /// Fresh (uncached) input tokens.
    pub input: f64,
    /// The turn's cost in dollars, from omp's `usage.cost.total`.
    pub cost: f64,
}

/// A parsed transcript's head facts and per-turn usage.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    /// The transcript the facts were read from.
    pub path: PathBuf,
    /// The workspace the session ran in (`session.cwd`).
    pub cwd: String,
    /// The session record's timestamp.
    pub started: String,
    /// The model of the last `model_change` or assistant message.
    pub model: String,
    /// The provider of the last assistant message (omp's `message.provider`), when it named one.
    pub provider: Option<String>,
    /// One entry per assistant message that carried usage.
    pub turns: Vec<Turn>,
}

/// Bytes read to find a transcript's first line.
const FIRST_LINE_BYTES: usize = 64 * 1024;

/// Newest session whose `session.cwd` matches `cwd`; else newest overall. The caller's cwd in the
/// TS is `process.cwd()`; here it arrives as an argument.
#[must_use]
pub fn find_session(root: &Path, cwd: &str, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Path::new(p).exists().then(|| PathBuf::from(p));
    }
    let files = session_files_newest_first(root);
    for p in &files {
        if let Some(first) = first_line(p)
            && let Ok(v) = lucid_base::json::parse(&first)
            && v.get("type").and_then(Value::as_str) == Some("session")
            && v.get("cwd").and_then(Value::as_str) == Some(cwd)
        {
            return Some(p.clone());
        }
    }
    files.first().cloned()
}

/// Resolve an omp session id (Snowflake) to its on-disk `.jsonl` transcript, if present. Session
/// files are named `<timestamp>_<sessionId>.jsonl`, so the id is matched within the filename and
/// the most-recently-modified hit is returned (the list is already newest-first, so the first hit).
#[must_use]
pub fn session_path_by_id(root: &Path, id: Option<&str>) -> Option<PathBuf> {
    let id = id.filter(|id| !id.is_empty())?;
    session_files_newest_first(root).into_iter().find(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().contains(id))
    })
}

fn session_files_newest_first(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<(PathBuf, f64)> = Vec::new();
    let Ok(tops) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    for top in tops.flatten() {
        if !top.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(top.path()) else {
            continue; // unreadable folder
        };
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if !name.ends_with(".jsonl") {
                continue;
            }
            let p = e.path();
            if let Ok(st) = std::fs::metadata(&p)
                && st.is_file()
            {
                out.push((p, mtime_ms(&st)));
            }
        }
    }
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out.into_iter().map(|(p, _)| p).collect()
}

#[cfg(unix)]
fn mtime_ms(st: &std::fs::Metadata) -> f64 {
    use std::os::unix::fs::MetadataExt;
    // i64 seconds/nanos are far inside f64's 52-bit mantissa; `as` is the only lossless-enough form.
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "mtime i64 to f64; the value fits"
    )]
    fn to_f64(v: i64) -> f64 {
        v as f64
    }
    to_f64(st.mtime()) * 1_000.0 + to_f64(st.mtime_nsec()) / 1_000_000.0
}

#[cfg(not(unix))]
fn mtime_ms(st: &std::fs::Metadata) -> f64 {
    st.modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64() * 1_000.0)
}

/// The file's first line, from a bounded head (never the whole file).
fn first_line(p: &Path) -> Option<String> {
    let mut f = File::open(p).ok()?;
    let mut buf = vec![0u8; FIRST_LINE_BYTES];
    let read = f.read(&mut buf).ok()?;
    let s = String::from_utf8_lossy(&buf[..read]);
    Some(s.split('\n').next()?.to_owned())
}

/// Parse one transcript: the `session` record's cwd and timestamp, the model of the last
/// `model_change` or assistant message (with its provider), and one [`Turn`] per `message` line
/// that carries usage. A line that does not parse is skipped, as in the TS.
#[must_use]
pub fn parse_session(path: &Path) -> Session {
    let mut s = Session {
        path: path.to_path_buf(),
        cwd: "?".to_owned(),
        started: "?".to_owned(),
        model: "?".to_owned(),
        ..Session::default()
    };
    let Ok(bytes) = std::fs::read(path) else {
        return s;
    };
    let content = String::from_utf8_lossy(&bytes);
    for line in content.split('\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(o) = lucid_base::json::parse(line) else {
            continue;
        };
        match o.get("type").and_then(Value::as_str) {
            Some("session") => {
                if let Some(cwd) = o.get("cwd").and_then(Value::as_str) {
                    cwd.clone_into(&mut s.cwd);
                }
                if let Some(ts) = o.get("timestamp").and_then(Value::as_str) {
                    ts.clone_into(&mut s.started);
                }
            }
            Some("model_change") => {
                if let Some(m) = o
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                {
                    m.clone_into(&mut s.model);
                    s.provider = None;
                }
            }
            _ => {
                if o.get("type").and_then(Value::as_str) != Some("message") {
                    continue;
                }
                let Some(message) = o.get("message") else {
                    continue;
                };
                // TS tests `o.message?.usage` for truth: null, false, 0 and "" are no usage.
                let Some(usage) = message.get("usage").filter(|u| match u {
                    Value::Null => false,
                    Value::Bool(b) => *b,
                    Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
                    Value::String(t) => !t.is_empty(),
                    Value::Array(_) | Value::Object(_) => true,
                }) else {
                    continue;
                };
                if let Some(m) = message
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                {
                    m.clone_into(&mut s.model);
                    s.provider = message
                        .get("provider")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                }
                let input = json_num(usage.get("input"));
                let cache_read = json_num(usage.get("cacheRead"));
                let cache_write = json_num(usage.get("cacheWrite"));
                let cost = usage
                    .get("cost")
                    .and_then(|c| c.get("total"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                s.turns.push(Turn {
                    prompt: input + cache_read + cache_write,
                    output: json_num(usage.get("output")),
                    cache_read,
                    cache_write,
                    input,
                    cost,
                });
            }
        }
    }
    s
}

fn json_num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

// ── rate-limit budget (omp agent.db) ──────────────────────────────────────────

/// One provider label's budget row.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// The provider label omp reports ("5 hours", "7 days").
    pub label: String,
    /// 0..1 of the window consumed.
    pub used: f64,
    /// omp's status string ("ok", "exhausted").
    pub status: String,
    /// Epoch ms, normalized from omp's seconds-epoch; `None` when omp gave no reset.
    pub resets_at: Option<f64>,
}

/// Fix (2026-08-25): make the last-seen figures HONEST before anyone renders or warns on them.
/// `usage_history` only grows when omp actually talks to a provider, so the newest row per label
/// can be arbitrarily old — an OAuth account hit `exhausted` in late July, its 7-day window reset
/// Aug 6, no newer row was ever written, and the GUI toasted "at 100%" on every launch for weeks.
/// A row whose window ALREADY RESET carries no current information: drop it. Also normalizes omp's
/// seconds-epoch `resets_at` to ms, and dedupes label ties (two rows can share `max(recorded_at)`).
#[must_use]
pub fn live_budgets(rows: &[Budget], now_ms: f64) -> Vec<Budget> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in rows {
        let resets_at = r.resets_at.map(|t| if t < 1e12 { t * 1000.0 } else { t });
        if resets_at.is_some_and(|t| t <= now_ms) {
            continue; // the window ended - the figure is history, not status
        }
        if !seen.insert(r.label.clone()) {
            continue; // ties on max(recorded_at); rows arrive used-desc, keep the hottest
        }
        out.push(Budget {
            label: r.label.clone(),
            used: r.used,
            status: r.status.clone(),
            resets_at,
        });
    }
    out
}

/// The newest row per label of omp's `usage_history` (readonly), or `None` when there is no
/// `~/.omp/agent/agent.db` or it cannot be read. Rows come back used-desc, as the TS query orders
/// them. Not cached: the launcher calls this once per run (the GUI's 8 s TTL cache serves its
/// poll clock, which a one-shot CLI does not have).
#[must_use]
pub fn rate_limits(home: &Path) -> Option<Vec<Budget>> {
    let p = home.join(".omp/agent/agent.db");
    if !p.exists() {
        return None;
    }
    let db = rusqlite::Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .ok()?;
    let mut stmt = db
        .prepare(
            "select label, used_fraction as used, status, resets_at as resetsAt \
             from usage_history u \
             where recorded_at = (select max(recorded_at) from usage_history u2 where u2.label = u.label) \
             order by used_fraction desc",
        )
        .ok()?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Budget {
                label: row.get(0)?,
                used: row.get::<_, Option<f64>>(1)?.unwrap_or(0.0),
                status: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                resets_at: row.get::<_, Option<f64>>(3)?,
            })
        })
        .ok()
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>().ok())?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    Some(live_budgets(&rows, now_ms))
}

// ── lean session stats (P-NVIM.3, ADR-0155) ──────────────────────────────────

/// The GUI Memory-inspector numbers (spend + KV-cache % + context-fill) for the current or
/// most-recent omp session, computed from the session `.jsonl` ONLY (no `DuckDB`, no omp subprocess)
/// so `lucid stats` can be polled cheaply from an editor statusline.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStats {
    /// The transcript path, with the home directory shown as `~`.
    pub path: String,
    /// The model of the session's last assistant message.
    pub model: String,
    /// Assistant messages counted.
    pub turns: usize,
    /// The model's context window (tokens), the denominator of `context_fill`.
    pub window: u64,
    /// The last turn's context occupancy.
    pub current: f64,
    /// The largest turn occupancy seen.
    pub peak: f64,
    /// `current / window`, 0 when the window is unknown.
    pub context_fill: f64,
    /// Per-turn context occupancy (input+cacheRead+cacheWrite) — feeds the editor sparkline.
    pub prompts: Vec<f64>,
    /// Cache token totals and the hit fraction.
    pub cache: CacheTotals,
    /// The session's cost in dollars.
    pub cost: f64,
    /// The session record's timestamp.
    pub started: String,
}

/// Cache token totals and the hit fraction over all of them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CacheTotals {
    /// Prompt tokens served from the cache, all turns.
    pub read: f64,
    /// Prompt tokens written to the cache, all turns.
    pub write: f64,
    /// Fresh (uncached) input tokens, all turns.
    pub fresh: f64,
    /// `read / (read + write + fresh)`, 0 with no tokens.
    pub hit: f64,
}

/// Aggregate [`Session`] turns into the statusline numbers. `home` replaces itself with `~` in the
/// reported path; `cwd` is the workspace the "current session" is picked for.
#[must_use]
pub fn session_stats(
    home: &Path,
    root: &Path,
    cwd: &str,
    session_arg: Option<&str>,
) -> Option<SessionStats> {
    let sp = find_session(root, cwd, session_arg)?;
    let s = parse_session(&sp);
    let win = session_ctx_window(&s.model, s.provider.as_deref());
    let prompts: Vec<f64> = s.turns.iter().map(|t| t.prompt).collect();
    let read = s.turns.iter().map(|t| t.cache_read).sum();
    let write = s.turns.iter().map(|t| t.cache_write).sum();
    let fresh = s.turns.iter().map(|t| t.input).sum();
    let cost = s.turns.iter().map(|t| t.cost).sum();
    let denom = read + write + fresh;
    let hit = if denom > 0.0 { read / denom } else { 0.0 };
    let current = prompts.last().copied().unwrap_or(0.0);
    let home_str = home.to_string_lossy();
    Some(SessionStats {
        path: sp
            .to_string_lossy()
            .strip_prefix(home_str.as_ref())
            .map_or_else(
                || sp.to_string_lossy().into_owned(),
                |rest| format!("~{rest}"),
            ),
        model: s.model,
        turns: s.turns.len(),
        window: win,
        current,
        peak: prompts
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
            .max(0.0),
        context_fill: if win > 0 {
            current / f64::from(u32::try_from(win).unwrap_or(u32::MAX))
        } else {
            0.0
        },
        prompts,
        cache: CacheTotals {
            read,
            write,
            fresh,
            hit,
        },
        cost,
        started: s.started,
    })
}

fn pct(x: f64) -> String {
    let rounded = (x * 100.0).round();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a fraction 0..1 rounded; i64 never truncates it"
    )]
    {
        format!("{}%", rounded as i64)
    }
}

fn ktok(n: f64) -> String {
    if n >= 1000.0 {
        let digits = usize::from(n < 100_000.0);
        format!("{}k", lucid_base::number::to_fixed(n / 1000.0, digits))
    } else {
        format!("{n}")
    }
}

/// Human-readable one-screen summary for `lucid stats` (no `--json`).
#[must_use]
pub fn format_stats(s: Option<&SessionStats>, budgets: Option<&[Budget]>) -> String {
    let Some(s) = s else {
        return "lucid: no omp session found yet (start one with `lucid`).\n".to_owned();
    };
    let mut lines = vec![
        "Lucid session metrics".to_owned(),
        format!("  model    {}   ·   turns {}", s.model, s.turns),
        format!("  spend    ${}", lucid_base::number::to_fixed(s.cost, 4)),
        format!(
            "  cache    {} hit  (read {} · write {} · fresh {})",
            pct(s.cache.hit),
            ktok(s.cache.read),
            ktok(s.cache.write),
            ktok(s.cache.fresh)
        ),
        format!(
            "  context  {}  ({} / {}, peak {})",
            pct(s.context_fill),
            ktok(s.current),
            ktok(f64::from(u32::try_from(s.window).unwrap_or(u32::MAX))),
            ktok(s.peak)
        ),
    ];
    if let Some(bs) = budgets.filter(|b| !b.is_empty()).map(|b| {
        b.iter()
            .map(|x| format!("{} {}", x.label, pct(x.used)))
            .collect::<Vec<_>>()
            .join(" · ")
    }) {
        lines.push(format!("  budgets  {bs}"));
    }
    lines.push(format!("  session  {}", s.path));
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_session(dir: &Path, name: &str, lines: &[String], age_s: Option<u64>) -> PathBuf {
        use std::io::Write;
        use std::time::SystemTime;
        let p = dir.join(name);
        let mut f = File::create(&p).expect("create");
        for l in lines {
            writeln!(f, "{l}").expect("write");
        }
        if let Some(age) = age_s {
            let t = SystemTime::now() - std::time::Duration::from_secs(age);
            let file = File::options().write(true).open(&p).expect("open");
            file.set_modified(t).expect("set mtime");
        }
        p
    }

    fn two_turn_fixture(dir: &Path) -> PathBuf {
        write_session(
            dir,
            "session.jsonl",
            &[
                serde_json::json!({"type":"session","cwd":"/x","timestamp":"2026-01-01T00:00:00Z"}).to_string(),
                serde_json::json!({"type":"model_change","model":"claude-haiku-4-5"}).to_string(),
                serde_json::json!({"type":"message","message":{"model":"claude-haiku-4-5","usage":{"input":1000,"cacheRead":9000,"cacheWrite":500,"output":200,"cost":{"total":0.05}}}}).to_string(),
                serde_json::json!({"type":"message","message":{"usage":{"input":500,"cacheRead":9500,"cacheWrite":0,"output":100,"cost":{"total":0.03}}}}).to_string(),
            ],
            None,
        )
    }

    #[test]
    fn session_stats_computes_spend_kv_cache_hit_and_context_fill() {
        let d = std::env::temp_dir().join(format!("lucid-sess-metrics-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        let s = parse_session(&p);
        assert_eq!(s.model, "claude-haiku-4-5");
        assert_eq!(s.turns.len(), 2);
        assert!((s.turns.iter().map(|t| t.cost).sum::<f64>() - 0.08).abs() < 1e-10);
        let read: f64 = s.turns.iter().map(|t| t.cache_read).sum();
        assert_eq!(read, 18_500.0);
        assert_eq!(s.turns[1].prompt, 10_000.0);

        let stats = session_stats(&d, &d, "/x", Some(&p.to_string_lossy())).expect("stats");
        assert_eq!(stats.model, "claude-haiku-4-5");
        assert_eq!(stats.turns, 2);
        assert!((stats.cost - 0.08).abs() < 1e-10);
        assert!((stats.cache.hit - 18_500.0 / 20_500.0).abs() < 1e-12);
        assert_eq!(stats.current, 10_000.0);
        assert_eq!(stats.peak, 10_500.0);
        assert_eq!(stats.prompts, vec![10_500.0, 10_000.0]);
        assert_eq!(stats.window, 200_000);
        assert!((stats.context_fill - 10_000.0 / 200_000.0).abs() < 1e-12);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn session_stats_none_for_missing_session() {
        assert!(
            session_stats(
                Path::new("/"),
                Path::new("/"),
                "/x",
                Some("/no/such/session.jsonl")
            )
            .is_none()
        );
    }

    #[test]
    fn format_stats_renders_spend_cache_and_context() {
        let d = std::env::temp_dir().join(format!("lucid-sess-fmt-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        let stats = session_stats(&d, &d, "/x", Some(&p.to_string_lossy())).expect("stats");
        let out = format_stats(Some(&stats), None);
        assert!(out.contains("$0.0800"), "{out}");
        assert!(out.contains("90% hit"), "{out}");
        assert!(out.contains("5%"), "{out}");
        assert!(format_stats(None, None).contains("no omp session"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn format_stats_includes_rate_limit_budgets() {
        let d = std::env::temp_dir().join(format!("lucid-sess-bud-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        let stats = session_stats(&d, &d, "/x", Some(&p.to_string_lossy())).expect("stats");
        let budgets = [Budget {
            label: "Claude 5 Hour".into(),
            used: 0.17,
            status: "ok".into(),
            resets_at: None,
        }];
        let out = format_stats(Some(&stats), Some(&budgets));
        assert!(out.contains("budgets"), "{out}");
        assert!(out.contains("Claude 5 Hour 17%"), "{out}");
        std::fs::remove_dir_all(&d).ok();
    }

    // ── liveBudgets (fix 2026-08-25): the "always at 100%" stale-quota bug ────────────────
    const NOW: f64 = 1_787_600_000_000.0;

    fn budget(label: &str, used: f64, resets_at: Option<f64>) -> Budget {
        Budget {
            label: label.into(),
            used,
            status: "ok".into(),
            resets_at,
        }
    }

    #[test]
    fn live_budgets_drops_a_row_whose_window_already_reset() {
        let stale = [budget("7 days", 1.0, Some(1_785_961_000.0))]; // seconds, weeks past
        assert_eq!(
            live_budgets(&stale, NOW),
            Vec::new(),
            "a reset window is history, not status"
        );
    }

    #[test]
    fn live_budgets_keeps_a_live_window_and_normalizes_seconds_to_ms() {
        let live = [budget("5 hours", 0.93, Some((NOW + 3_600_000.0) / 1000.0))];
        let out = live_budgets(&live, NOW);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].resets_at, Some(NOW + 3_600_000.0));
    }

    #[test]
    fn live_budgets_keeps_a_null_reset_row() {
        let out = live_budgets(&[budget("7 days", 0.95, None)], NOW);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].resets_at, None);
    }

    #[test]
    fn live_budgets_dedupes_label_ties_keeping_the_hottest() {
        let a = budget("7 days", 0.9, Some((NOW + 1000.0) / 1000.0));
        let b = budget("7 days", 0.4, Some((NOW + 1000.0) / 1000.0));
        let out = live_budgets(&[a, b], NOW);
        assert_eq!(out.len(), 1);
        assert!((out[0].used - 0.9).abs() < 1e-12);
    }

    #[test]
    fn live_budgets_passes_an_already_ms_reset_through() {
        let out = live_budgets(&[budget("x", 0.5, Some(NOW + 5000.0))], NOW);
        assert_eq!(out[0].resets_at, Some(NOW + 5000.0));
    }

    #[test]
    fn ctx_window_reads_the_short_id_then_bare_id() {
        assert_eq!(ctx_window("anthropic/claude-haiku-4-5"), 200_000);
        assert_eq!(ctx_window("claude-haiku-4-5"), 200_000);
        assert_eq!(ctx_window("google/gemini-4-argon"), 1_000_000);
        assert_eq!(ctx_window("gemini-4-argon"), 1_000_000);
        assert_eq!(ctx_window("asksage-gateway/claude-haiku-4-5"), 200_000);
        assert_eq!(ctx_window("openai-codex/gpt-6.3-astra"), 922_000);
        assert_eq!(ctx_window("unknown-model"), 200_000);
        assert_eq!(
            session_ctx_window("gpt-6.3-astra", Some("openai-codex")),
            922_000
        );
        assert_eq!(session_ctx_window("gpt-6.3-astra", Some("openai")), 272_000);
        assert_eq!(session_ctx_window("claude-haiku-4-5", None), 200_000);
    }

    #[test]
    fn parse_session_skips_unparsable_lines_and_reads_provider() {
        let d = std::env::temp_dir().join(format!("lucid-sess-parse-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = write_session(
            &d,
            "s.jsonl",
            &[
                "{broken".to_owned(),
                serde_json::json!({"type":"session","cwd":"/w","timestamp":"t1"}).to_string(),
                serde_json::json!({"type":"model_change","model":"claude-sonnet-4-5"}).to_string(),
                serde_json::json!({"type":"message","message":{"model":"claude-sonnet-4-5","provider":"anthropic","usage":{"input":10,"cacheRead":0,"cacheWrite":0,"output":1,"cost":{"total":0.01}}}}).to_string(),
            ],
            None,
        );
        let s = parse_session(&p);
        assert_eq!(s.cwd, "/w");
        assert_eq!(s.started, "t1");
        assert_eq!(s.model, "claude-sonnet-4-5");
        assert_eq!(s.provider.as_deref(), Some("anthropic"));
        assert_eq!(s.turns.len(), 1);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn find_session_prefers_the_cwd_match_over_the_newest() {
        let d = std::env::temp_dir().join(format!("lucid-sess-find-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let ws1 = d.join("enc-a");
        let ws2 = d.join("enc-b");
        std::fs::create_dir_all(&ws1).expect("dir");
        std::fs::create_dir_all(&ws2).expect("dir");
        let a = write_session(
            &ws1,
            "a.jsonl",
            &[serde_json::json!({"type":"session","cwd":"/other"}).to_string()],
            Some(60),
        );
        let b = write_session(
            &ws2,
            "b.jsonl",
            &[serde_json::json!({"type":"session","cwd":"/x"}).to_string()],
            Some(600),
        );
        assert_eq!(find_session(&d, "/x", None), Some(b));
        assert_eq!(find_session(&d, "/nowhere", None), Some(a)); // newest overall
        assert_eq!(find_session(&d, "/x", Some("missing")), None);
        write_session(
            &ws2,
            "c.jsonl",
            &[serde_json::json!({"type":"session","cwd":"/x"}).to_string()],
            Some(1),
        );
        assert_eq!(
            find_session(&d, "/x", None).and_then(|p| p.file_name().map(std::ffi::OsStr::to_owned)),
            Some(std::ffi::OsString::from("c.jsonl"))
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn session_path_by_id_matches_within_the_filename() {
        let d = std::env::temp_dir().join(format!("lucid-sess-id-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let ws = d.join("enc");
        std::fs::create_dir_all(&ws).expect("dir");
        let hit = write_session(
            &ws,
            "2026-01-01T00-00-00-000Z_12345.jsonl",
            &[serde_json::json!({"type":"session","cwd":"/x"}).to_string()],
            Some(60),
        );
        write_session(
            &ws,
            "2026-01-01T00-00-00-000Z_99999.jsonl",
            &[serde_json::json!({"type":"session","cwd":"/x"}).to_string()],
            Some(600),
        );
        assert_eq!(session_path_by_id(&d, Some("12345")), Some(hit));
        assert_eq!(session_path_by_id(&d, Some("00000")), None);
        assert_eq!(session_path_by_id(&d, None), None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn rate_limits_drops_reset_windows_normalizes_and_dedupes() {
        let d = std::env::temp_dir().join(format!("lucid-sess-rl-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".omp/agent")).expect("dir");
        let db = rusqlite::Connection::open(d.join(".omp/agent/agent.db")).expect("db");
        db.execute_batch(
            "create table usage_history (label text, used_fraction real, status text, resets_at real, recorded_at integer);
             insert into usage_history values ('7 days', 1.0, 'exhausted', 1785961000, 5);
             insert into usage_history values ('5 hours', 0.9, 'ok', 4000000000, 7);
             insert into usage_history values ('5 hours', 0.4, 'ok', 4000000000, 7);",
        )
        .expect("seed");
        drop(db);
        let out = rate_limits(&d).expect("rows");
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].label, "5 hours");
        assert!((out[0].used - 0.9).abs() < 1e-12);
        assert_eq!(out[0].resets_at, Some(4_000_000_000_000.0));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn stats_json_uses_the_camel_case_names_the_editor_reads() {
        let d = std::env::temp_dir().join(format!("lucid-sess-json-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        let stats = session_stats(&d, &d, "/x", Some(&p.to_string_lossy())).expect("stats");
        let v = serde_json::to_value(&stats).expect("json");
        assert!(v.get("contextFill").is_some(), "{v}");
        let b = serde_json::to_value(budget("x", 0.5, None)).expect("json");
        assert!(b.get("resetsAt").is_some(), "{b}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn parse_session_keeps_turns_when_a_byte_is_not_utf8() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("lucid-sess-utf8-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        File::options()
            .append(true)
            .open(&p)
            .expect("open")
            .write_all(b"{\"type\":\"message\",\"x\":\"\xe2\x82")
            .expect("write");
        assert_eq!(parse_session(&p).turns.len(), 2);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn format_stats_ends_with_the_session_path() {
        let d = std::env::temp_dir().join(format!("lucid-sess-last-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        let stats = session_stats(&d, &d, "/x", Some(&p.to_string_lossy())).expect("stats");
        let out = format_stats(Some(&stats), None);
        assert!(
            out.ends_with(&format!("  session  {}\n", stats.path)),
            "{out}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn parse_session_skips_null_usage_and_empty_model() {
        let d = std::env::temp_dir().join(format!("lucid-sess-null-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = write_session(
            &d,
            "s.jsonl",
            &[
                serde_json::json!({"type":"message","message":{"model":"claude-haiku-4-5","usage":{"input":10}}}).to_string(),
                serde_json::json!({"type":"message","message":{"model":"","usage":{"input":5}}}).to_string(),
                serde_json::json!({"type":"model_change","model":""}).to_string(),
                serde_json::json!({"type":"message","message":{"usage":null}}).to_string(),
            ],
            None,
        );
        let s = parse_session(&p);
        assert_eq!(s.turns.len(), 2);
        assert_eq!(s.model, "claude-haiku-4-5");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn ktok_and_spend_round_ties_as_javascript_does() {
        assert_eq!(ktok(1250.0), "1.3k");
        assert_eq!(ktok(500.0), "500");
        assert_eq!(ktok(250_500.0), "251k");
    }

    #[test]
    fn empty_id_and_missing_head_facts_match_the_original() {
        let d = std::env::temp_dir().join(format!("lucid-sess-empty-{}", std::process::id()));
        let ws = d.join("enc");
        std::fs::create_dir_all(&ws).expect("dir");
        let p = write_session(&ws, "a_1.jsonl", &["{}".to_owned()], None);
        assert_eq!(session_path_by_id(&d, Some("")), None);
        let s = parse_session(&p);
        assert_eq!(
            (s.cwd.as_str(), s.started.as_str(), s.model.as_str()),
            ("?", "?", "?")
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn format_stats_shows_the_home_as_a_tilde() {
        let d = std::env::temp_dir().join(format!("lucid-sess-tilde-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        let p = two_turn_fixture(&d);
        let stats = session_stats(&d, &d, "/x", Some(&p.to_string_lossy())).expect("stats");
        assert!(stats.path.starts_with('~'), "{}", stats.path);
        std::fs::remove_dir_all(&d).ok();
    }
}
