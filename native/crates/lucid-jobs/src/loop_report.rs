// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/loop_report.ts` (ADR-0054, ADR-0067): the loop's After-Action Report and the
//! pure collectors behind it. No I/O and no clock; `goal_memory` writes the file.
//!
//! The regexes are written out by hand. Counts are `u32` (the TS numbers are whole and small);
//! tool tallies are a `Vec` because the TS object keeps insertion order, which breaks sort ties.

use crate::js;
use crate::loop_estimate::format_tokens;
use lucid_base::number::to_fixed;
use lucid_policy::exec_policy::{DialType, LoopDial};
use lucid_policy::managed_config::RiskTier;
use std::collections::HashSet;
use std::fmt::{self, Display, Write as _};

/// Why an unattended tool call was stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum BlockReason {
    /// Above the per-type dial.
    RiskDial,
    /// The T4 set.
    Catastrophic,
    /// The organization's policy.
    ManagedDeny,
    /// The Unicode scanner.
    SecurityGate,
    /// The whitelist call budget.
    CallBudget,
}

impl BlockReason {
    /// Every reason, in report order.
    pub const ALL: [Self; 5] = [
        Self::RiskDial,
        Self::Catastrophic,
        Self::ManagedDeny,
        Self::SecurityGate,
        Self::CallBudget,
    ];

    /// The name shown in the report.
    pub fn label(self) -> &'static str {
        match self {
            Self::RiskDial => "Risk dial",
            Self::Catastrophic => "Catastrophic (T4)",
            Self::ManagedDeny => "Denied by your organization's policy",
            Self::SecurityGate => "Security gate (scanner)",
            Self::CallBudget => "Whitelist call budget",
        }
    }
}

/// A tool call the loop blocked. `Debug` leaves out the tool text.
#[derive(Clone, PartialEq, Eq)]
pub struct LoopBlock {
    /// 1-based iteration.
    pub iter: u32,
    /// The tool.
    pub tool: String,
    /// Its risk tier.
    pub tier: RiskTier,
    /// Which layer stopped it.
    pub reason: BlockReason,
}

impl fmt::Debug for LoopBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopBlock")
            .field("iter", &self.iter)
            .field("tier", &self.tier)
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// One error seen during the run. `Debug` leaves out the text.
#[derive(Clone, PartialEq, Eq)]
pub struct LoopError {
    /// 1-based iteration.
    pub iter: u32,
    /// What failed.
    pub detail: String,
}

impl fmt::Debug for LoopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopError")
            .field("iter", &self.iter)
            .finish_non_exhaustive()
    }
}

/// One iteration's numbers. `Debug` leaves out the checker's text.
#[derive(Clone, PartialEq, Eq)]
pub struct IterStat {
    /// 1-based iteration.
    pub n: u32,
    /// Tool calls the maker made.
    pub tools: u32,
    /// Errors recorded.
    pub errors: u32,
    /// The checker passed this round.
    pub done: bool,
    /// The checker's one-line reason.
    pub reason: String,
}

impl fmt::Debug for IterStat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IterStat")
            .field("n", &self.n)
            .field("tools", &self.tools)
            .field("errors", &self.errors)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

/// Lines of code changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocStat {
    /// Lines added.
    pub added: u32,
    /// Lines removed.
    pub removed: u32,
    /// Files touched.
    pub files: u32,
}

/// How a loop ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum LoopOutcome {
    /// The condition was met.
    Met,
    /// A cap or a stall stopped it.
    Stopped,
    /// The user stopped it.
    Cancelled,
    /// It failed.
    Error,
}

impl LoopOutcome {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::Stopped => "stopped",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
        }
    }

    fn badge(self) -> &'static str {
        match self {
            Self::Met => "✅ Goal met",
            Self::Stopped => "⏹️ Stopped",
            Self::Cancelled => "🛑 Cancelled",
            Self::Error => "❗ Error",
        }
    }
}

/// Everything collected during one run. `Debug` leaves out the goal, commands, errors and URLs,
/// which can quote secrets.
#[derive(Clone, PartialEq)]
pub struct LoopMetrics {
    /// The goal.
    pub goal: String,
    /// The stop condition.
    pub condition: String,
    /// The verification command.
    pub command: Option<String>,
    /// How it ended.
    pub outcome: LoopOutcome,
    /// Why.
    pub outcome_reason: String,
    /// Iterations run.
    pub iterations: u32,
    /// Iteration cap.
    pub max_iters: u32,
    /// Wall time in milliseconds.
    pub duration_ms: f64,
    /// Tool calls by normalized type, in first-seen order.
    pub tool_calls: Vec<(String, u32)>,
    /// Lines changed; `None` outside a git repo.
    pub loc: Option<LocStat>,
    /// Every error.
    pub errors: Vec<LoopError>,
    /// Every blocked call.
    pub blocks: Vec<LoopBlock>,
    /// The dial this run used.
    pub dial: Option<LoopDial>,
    /// Unique URLs the maker touched.
    pub websites: Vec<String>,
    /// Per-iteration numbers.
    pub per_iteration: Vec<IterStat>,
    /// Dollars spent; `None` without usage telemetry.
    pub spend_usd: Option<f64>,
    /// Peak context fill in tokens.
    pub peak_context_tokens: Option<f64>,
    /// The budget cap in force.
    pub budget_usd: Option<f64>,
}

impl fmt::Debug for LoopMetrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopMetrics")
            .field("outcome", &self.outcome)
            .field("iterations", &self.iterations)
            .field("max_iters", &self.max_iters)
            .field("errors", &self.errors.len())
            .field("blocks", &self.blocks.len())
            .field("websites", &self.websites.len())
            .finish_non_exhaustive()
    }
}

impl LoopMetrics {
    pub(crate) fn total_tools(&self) -> u64 {
        self.tool_calls.iter().map(|(_, v)| u64::from(*v)).sum()
    }
}

/// Group a raw omp tool kind into a small set of types; unknown kinds pass through slugged.
pub fn normalize_tool_name(raw: &str) -> String {
    let lower = raw.to_lowercase();
    let n = js::trim(&lower);
    let any = |words: &[&str]| words.iter().any(|w| n.contains(w));
    // `a.?b`: at most one UTF-16 unit, not a line end, between the two words.
    let near = |a: &str, b: &str| {
        n.match_indices(a).any(|(i, _)| {
            n.get(i + a.len()..).is_some_and(|rest| {
                let mut after = rest.chars();
                rest.starts_with(b)
                    || after
                        .next()
                        .is_some_and(|c| c.len_utf16() == 1 && !js::is_line_end(c))
                        && after.as_str().starts_with(b)
            })
        })
    };
    let rm_word = || {
        n.match_indices("rm").any(|(i, _)| {
            n.get(i + 2..).is_some_and(|rest| {
                !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        })
    };
    let kind = if n.is_empty() {
        "other"
    } else if near("web", "search") || any(&["google", "brave", "ddg"]) {
        "web-search"
    } else if any(&["fetch", "http", "curl", "url", "browse"]) {
        "web-fetch"
    } else if any(&[
        "edit", "write", "patch", "apply", "create", "insert", "replace",
    ]) {
        "edit"
    } else if any(&[
        "bash", "shell", "exec", "command", "run", "terminal", "process",
    ]) {
        "shell"
    } else if any(&["grep", "glob", "search", "find", "ripgrep", "rg"]) {
        "search"
    } else if any(&["read", "cat", "open", "view"]) {
        "read"
    } else if any(&["delete", "remove"]) || rm_word() {
        "delete"
    } else if any(&["task", "agent", "subagent", "delegate", "spawn"]) {
        "subagent"
    } else {
        return slug_kind(n);
    };
    kind.to_owned()
}

/// Runs outside `[a-z0-9-]` become one `-`, outer dashes go, at most 24 characters.
fn slug_kind(n: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in n.chars() {
        let keep = c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if keep {
            out.push(c);
        } else if !in_run {
            out.push('-');
        }
        in_run = !keep;
    }
    let cut: String = out.trim_matches('-').chars().take(24).collect();
    if cut.is_empty() {
        "other".to_owned()
    } else {
        cut
    }
}

/// The length of the `https?://...` match at the start of `s`.
fn url_len(s: &str) -> Option<usize> {
    let scheme = |s: &str, word: &str| {
        s.get(..word.len())
            .filter(|head| head.eq_ignore_ascii_case(word))
            .map(|_| word.len())
    };
    let mut at = scheme(s, "http")?;
    at += s.get(at..).and_then(|r| scheme(r, "s")).unwrap_or(0);
    at += s.get(at..).and_then(|r| scheme(r, "://"))?;
    let body = s.get(at..)?;
    let len = body
        .find(|c| js::is_ws(c) || "\"'`)<>]}".contains(c))
        .unwrap_or(body.len());
    (len > 0).then_some(at + len)
}

/// The `http(s)` URLs in `text`: trailing punctuation trimmed, at most 200 UTF-16 units each,
/// deduplicated ignoring case. The TS default `cap` is 50; a `cap` of 0 still yields one, as in TS.
pub fn extract_urls(text: &str, cap: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut resume = 0;
    for (start, _) in text.char_indices() {
        if start < resume {
            continue;
        }
        let Some(found) = text
            .get(start..)
            .and_then(|rest| url_len(rest).and_then(|len| rest.get(..len)))
        else {
            continue;
        };
        resume = start + found.len();
        let url = js::head(
            found.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']),
            200,
        );
        if seen.insert(url.to_lowercase()) {
            out.push(url.to_owned());
            if out.len() >= cap {
                break;
            }
        }
    }
    out
}

/// Totals of `git diff --numstat` output. A binary file (`-`) counts as a file only.
pub fn parse_numstat(out: &str) -> LocStat {
    let field = |f: &str| f == "-" || !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit());
    // Digits only, so the parse fails on overflow alone.
    let count = |f: &str| {
        if f == "-" {
            0
        } else {
            f.parse().unwrap_or(u32::MAX)
        }
    };
    let mut loc = LocStat::default();
    for line in out.split('\n') {
        let mut parts = js::trim(line).splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !field(added) || !field(removed) || path.is_empty() || path.contains(js::is_line_end) {
            continue;
        }
        loc.files = loc.files.saturating_add(1);
        loc.added = loc.added.saturating_add(count(added));
        loc.removed = loc.removed.saturating_add(count(removed));
    }
    loc
}

/// A checker reason with digits and punctuation removed, to spot the same blocker again.
pub fn stall_signature(reason: &str) -> String {
    let mut flat = String::new();
    let mut in_digits = false;
    for c in reason.to_lowercase().chars() {
        let digit = c.is_ascii_digit();
        if !digit {
            flat.push(if c.is_ascii_lowercase() || c == '#' {
                c
            } else {
                ' '
            });
        } else if !in_digits {
            flat.push('#');
        }
        in_digits = digit;
    }
    flat.split_ascii_whitespace()
        .take(12)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A meter `width` cells wide (the TS default is 20).
pub fn bar(value: u32, max: u32, width: u32) -> String {
    let filled = if max > 0 {
        js::round(f64::from(value) / f64::from(max) * f64::from(width))
    } else {
        0.0
    };
    (0..width)
        .map(|i| if f64::from(i) < filled { '█' } else { '░' })
        .collect()
}

/// Dollars with two decimals; a tiny non-zero spend is `<$0.01`.
pub fn format_spend(usd: f64) -> String {
    if usd > 0.0 && usd < 0.01 {
        return "<$0.01".to_owned();
    }
    format!("${}", to_fixed(js::round(usd * 100.0) / 100.0, 2))
}

/// `0.8s`, `3m 12s` or `1h 04m`.
pub fn format_duration(ms: f64) -> String {
    let s = js::max(0.0, js::round(ms / 1000.0));
    if s < 60.0 {
        return format!("{}s", to_fixed(ms / 1000.0, usize::from(ms < 10_000.0)));
    }
    let two = |x: f64| format!("{:0>2}", js::number_to_string(x));
    let (m, rs) = ((s / 60.0).floor(), s % 60.0);
    if m < 60.0 {
        return format!("{}m {}s", js::number_to_string(m), two(rs));
    }
    let (h, rm) = ((m / 60.0).floor(), m % 60.0);
    format!("{}h {}m", js::number_to_string(h), two(rm))
}

/// A label safe inside a Mermaid string literal.
fn mermaid_label(s: &str) -> String {
    let clean = s.replace(['"', '\n', '\r', '[', ']', '{', '}'], " ");
    let joined = clean
        .split(js::is_ws)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match js::head(&joined, 32) {
        "" => "?".to_owned(),
        label => label.to_owned(),
    }
}

/// Text safe inside one Markdown table cell: backslashes first, then pipes, then line breaks.
pub(crate) fn md_cell(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('|', "\\|");
    let mut out = String::with_capacity(escaped.len());
    let mut in_break = false;
    for c in escaped.chars() {
        let line_break = c == '\r' || c == '\n';
        if !line_break {
            out.push(c);
        } else if !in_break {
            out.push(' ');
        }
        in_break = line_break;
    }
    out
}

/// The non-zero tallies, largest first; equal counts keep their order.
fn ranked(data: &[(String, u32)]) -> Vec<&(String, u32)> {
    let mut entries: Vec<_> = data.iter().filter(|(_, v)| *v > 0).collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.1));
    entries
}

/// A Mermaid pie chart, or `""` when there is nothing to plot.
pub fn mermaid_pie(title: &str, data: &[(String, u32)]) -> String {
    let rows: Vec<String> = ranked(data)
        .into_iter()
        .map(|(k, v)| format!("  \"{}\" : {v}", mermaid_label(k)))
        .collect();
    if rows.is_empty() {
        return String::new();
    }
    format!(
        "```mermaid\npie showData title {}\n{}\n```",
        mermaid_label(title),
        rows.join("\n")
    )
}

/// A Mermaid bar chart, or `""` when every value is zero. The TS default `y_title` is `Count`.
pub fn mermaid_bar<L: Display>(
    title: &str,
    x_labels: &[L],
    values: &[u32],
    y_title: &str,
) -> String {
    let Some(max) = values.iter().copied().max().filter(|&m| m > 0) else {
        return String::new();
    };
    let xs: Vec<String> = x_labels
        .iter()
        .map(|x| format!("\"{}\"", mermaid_label(&x.to_string())))
        .collect();
    let bars: Vec<String> = values.iter().map(u32::to_string).collect();
    format!(
        "```mermaid\nxychart-beta\n  title \"{}\"\n  x-axis [{}]\n  y-axis \"{}\" 0 --> {max}\n  bar [{}]\n```",
        mermaid_label(title),
        xs.join(", "),
        mermaid_label(y_title),
        bars.join(", ")
    )
}

/// The Blocks section: the dial posture, a tally by reason and tier, and the first 50 calls.
pub fn render_blocks(blocks: &[LoopBlock], dial: Option<&LoopDial>) -> String {
    let mut out: Vec<String> = Vec::new();
    match dial.filter(|d| !d.is_empty()) {
        Some(dial) => {
            let posture: Vec<String> = DialType::ALL
                .iter()
                .filter_map(|t| Some(format!("{}={}", t.as_str(), dial.get(t)?.as_str())))
                .collect();
            out.push(format!(
                "**Dial posture:** {}  _(a command auto-ran only if its tier ≤ its type's dial; T4 always blocked)_",
                posture.join(" · ")
            ));
        }
        None => out.push(
            "**Dial posture:** default - safest (T0 only; everything riskier blocked).".to_owned(),
        ),
    }
    out.push(String::new());
    if blocks.is_empty() {
        out.push("_Nothing blocked. ✅_".to_owned());
        return out.join("\n");
    }
    let by_reason: Vec<String> = BlockReason::ALL
        .into_iter()
        .filter_map(|r| {
            let n = blocks.iter().filter(|b| b.reason == r).count();
            (n > 0).then(|| format!("{}: **{n}**", r.label()))
        })
        .collect();
    let by_tier: Vec<String> = RiskTier::ALL
        .into_iter()
        .filter_map(|t| {
            let n = blocks.iter().filter(|b| b.tier == t).count();
            (n > 0).then(|| format!("{}: {n}", t.as_str()))
        })
        .collect();
    out.push(format!(
        "**{}** call{} blocked - {}.",
        blocks.len(),
        if blocks.len() == 1 { "" } else { "s" },
        by_reason.join(" · ")
    ));
    out.push(String::new());
    out.push(format!("By tier: {}.", by_tier.join(" · ")));
    out.push(String::new());
    out.push("| Iter | Tool | Tier | Reason |".to_owned());
    out.push("|---|---|---|---|".to_owned());
    for b in blocks.iter().take(50) {
        out.push(format!(
            "| {} | {} | {} | {} |",
            b.iter,
            md_cell(js::head(&b.tool, 60)),
            b.tier.as_str(),
            b.reason.label()
        ));
    }
    if blocks.len() > 50 {
        out.push(format!("| … | | | _{} more_ |", blocks.len() - 50));
    }
    out.join("\n")
}

/// The one-line summary for the event payload and the banner.
pub fn summarize_loop(m: &LoopMetrics) -> String {
    let loc = m.loc.map_or_else(
        || "LOC n/a".to_owned(),
        |l| format!("+{}/-{} LOC", l.added, l.removed),
    );
    let mut out = format!(
        "{} iter · {} tool calls · {loc} · {} errors",
        m.iterations,
        m.total_tools(),
        m.errors.len()
    );
    // Writing to a `String` cannot fail.
    if !m.blocks.is_empty() {
        let _ = write!(out, " · {} blocked", m.blocks.len());
    }
    let _ = write!(out, " · {} sites", m.websites.len());
    if let Some(spend) = m.spend_usd {
        let _ = write!(out, " · {}", format_spend(spend));
    }
    out
}

fn saturate(n: impl TryInto<u32>) -> u32 {
    n.try_into().unwrap_or(u32::MAX)
}

fn push_all(out: &mut Vec<String>, lines: &[&str]) {
    out.extend(lines.iter().map(|&l| l.to_owned()));
}

/// The full After-Action Report. The same metrics always give the same bytes.
pub fn render_loop_report(m: &LoopMetrics) -> String {
    let mut out = header(m);
    scoreboard(m, &mut out);
    tool_section(m, &mut out);
    loc_section(m, &mut out);
    error_section(m, &mut out);
    push_all(&mut out, &["## Blocks", ""]);
    out.push(render_blocks(&m.blocks, m.dial.as_ref()));
    out.push(String::new());
    website_section(m, &mut out);
    iteration_section(m, &mut out);
    out.join("\n")
}

fn header(m: &LoopMetrics) -> Vec<String> {
    let mut out = vec![
        format!("# After-Action Report: {}", m.goal),
        String::new(),
        format!("**{}** - {}", m.outcome.badge(), m.outcome_reason),
        String::new(),
        "| | |".to_owned(),
        "|---|---|".to_owned(),
        format!("| Iterations | {} of {} |", m.iterations, m.max_iters),
        format!("| Duration | {} |", format_duration(m.duration_ms)),
        format!(
            "| Stop condition | {} |",
            if m.condition.is_empty() {
                "-"
            } else {
                &m.condition
            }
        ),
        format!(
            "| Verification | {} |",
            m.command.as_deref().filter(|c| !c.is_empty()).map_or_else(
                || "checker judgment (no command)".to_owned(),
                |c| format!("`{c}`")
            )
        ),
    ];
    if let Some(spend) = m.spend_usd {
        let cap = m
            .budget_usd
            .filter(|&b| b > 0.0)
            .map_or_else(String::new, |b| format!(" of {} cap", format_spend(b)));
        // JS truthiness: zero and NaN add nothing.
        let peak = m
            .peak_context_tokens
            .filter(|&p| p != 0.0 && !p.is_nan())
            .map_or_else(String::new, |p| {
                format!(" · peak context {}", format_tokens(p))
            });
        out.push(format!("| Spend | {}{cap}{peak} |", format_spend(spend)));
    }
    out.push(String::new());
    out
}

fn scoreboard(m: &LoopMetrics, out: &mut Vec<String>) {
    let tools = m.total_tools();
    let (added, removed) = m.loc.map_or((0, 0), |l| (l.added, l.removed));
    let (errors, websites) = (saturate(m.errors.len()), saturate(m.websites.len()));
    let scale = [saturate(tools), added, removed, errors, websites]
        .into_iter()
        .fold(1, u32::max);
    let row = |name: &str, value: u32, shown: String| {
        format!("{name:<14}{}  {shown}", bar(value, scale, 20))
    };
    push_all(out, &["## Scoreboard", "", "```text"]);
    out.push(row("Tool calls", saturate(tools), tools.to_string()));
    out.push(row("Lines added", added, format!("+{added}")));
    out.push(row("Lines removed", removed, format!("-{removed}")));
    out.push(row("Errors", errors, m.errors.len().to_string()));
    out.push(row("Websites", websites, m.websites.len().to_string()));
    push_all(out, &["```", ""]);
}

fn tool_section(m: &LoopMetrics, out: &mut Vec<String>) {
    push_all(out, &["## Tool calls by type", ""]);
    let pie = mermaid_pie("Tool calls by type", &m.tool_calls);
    if pie.is_empty() {
        out.push("_No tool calls recorded._".to_owned());
    } else {
        out.push(pie);
        push_all(out, &["", "| Tool | Calls |", "|---|---|"]);
        out.extend(
            ranked(&m.tool_calls)
                .into_iter()
                .map(|(k, v)| format!("| {k} | {v} |")),
        );
    }
    out.push(String::new());
}

fn loc_section(m: &LoopMetrics, out: &mut Vec<String>) {
    push_all(out, &["## Lines of code changed", ""]);
    match m.loc {
        Some(loc) => {
            let chart = mermaid_bar(
                "Lines of code changed",
                &["Added", "Removed"],
                &[loc.added, loc.removed],
                "Lines",
            );
            out.push(if chart.is_empty() {
                "_No lines changed._".to_owned()
            } else {
                chart
            });
            out.push(String::new());
            out.push(format!(
                "Net **+{} / -{}** across **{}** file{}.",
                loc.added,
                loc.removed,
                loc.files,
                if loc.files == 1 { "" } else { "s" }
            ));
        }
        None => out.push("_Not a git workspace - line-change tracking unavailable._".to_owned()),
    }
    out.push(String::new());
}

fn error_section(m: &LoopMetrics, out: &mut Vec<String>) {
    push_all(out, &["## Errors recorded", ""]);
    if m.errors.is_empty() {
        out.push("_No errors recorded. 🎉_".to_owned());
    } else {
        let xs: Vec<u32> = m.per_iteration.iter().map(|it| it.n).collect();
        let values: Vec<u32> = m.per_iteration.iter().map(|it| it.errors).collect();
        let chart = mermaid_bar("Errors recorded per iteration", &xs, &values, "Errors");
        if !chart.is_empty() {
            out.push(chart);
            out.push(String::new());
        }
        push_all(out, &["| Iter | Error |", "|---|---|"]);
        out.extend(
            m.errors
                .iter()
                .take(50)
                .map(|e| format!("| {} | {} |", e.iter, md_cell(js::head(&e.detail, 160)))),
        );
        if m.errors.len() > 50 {
            out.push(format!("| … | _{} more_ |", m.errors.len() - 50));
        }
    }
    out.push(String::new());
}

fn website_section(m: &LoopMetrics, out: &mut Vec<String>) {
    push_all(out, &["## Websites visited", ""]);
    if m.websites.is_empty() {
        out.push("_None._".to_owned());
    } else {
        push_all(out, &["| # | URL |", "|---|---|"]);
        out.extend(
            m.websites
                .iter()
                .enumerate()
                .map(|(i, u)| format!("| {} | {} |", i + 1, u.replace('|', "%7C"))),
        );
    }
    out.push(String::new());
}

fn iteration_section(m: &LoopMetrics, out: &mut Vec<String>) {
    push_all(
        out,
        &[
            "## Per-iteration log",
            "",
            "| Iter | Tools | Errors | Checker |",
            "|---|---|---|---|",
        ],
    );
    out.extend(m.per_iteration.iter().map(|it| {
        format!(
            "| {} | {} | {} | {} - {} |",
            it.n,
            it.tools,
            it.errors,
            if it.done { "✅ met" } else { "… not yet" },
            md_cell(js::head(&it.reason, 120))
        )
    }));
    out.push(String::new());
}
