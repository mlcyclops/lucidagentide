// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/job_report.ts` (P-SCHED.REPORT1, ADR-0860): the HTML report of a scheduled run.
//!
//! The agent ends its last message with one fenced `lucid-report` block of JSON
//! ([`report_instructions`] says how); LUCID draws the page from it. The page is byte for byte the
//! TypeScript's for the same run, answer and time zone, diagrams included.
//!
//! Pure except [`save_report`], [`new_report_in`], [`open_report`] and [`spawn_detached`].

#![expect(
    clippy::fn_params_excessive_bools,
    clippy::format_collect,
    clippy::too_many_lines,
    reason = "markup and function bounds follow the TypeScript templates"
)]

mod layout;
mod page;
mod rough;
mod spec;
mod svg;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use jiff::{Timestamp, Zoned, tz::TimeZone};
use lucid_session::util::{js_trim, len_utf16};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use url::Url;

use crate::js;
use crate::redact::redact_secrets;

/// The language of the fenced block that holds a report.
pub const REPORT_FENCE: &str = "lucid-report";
/// The most answer text kept for one run.
pub const ANSWER_MAX: usize = 600_000;

const MAX_STATS: usize = 6;
const MAX_ITEMS: usize = 40;
const MAX_TABLES: usize = 8;
const MAX_COLUMNS: usize = 10;
const MAX_ROWS: usize = 200;
const MAX_CHARTS: usize = 6;
const MAX_POINTS: usize = 40;
const MAX_DIAGRAMS: usize = 4;
const MAX_LINKS: usize = 8;
const SHORT: usize = 160;
const LONG: usize = 2_000;

/// How urgent an item that waits on the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Severity {
    /// First on the page.
    High,
    /// The default.
    Medium,
    /// Last.
    Low,
}

impl Severity {
    const fn word(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

/// An absolute http(s) link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportLink {
    /// What it is called.
    pub label: String,
    /// Where it goes.
    pub url: String,
}

/// Something done or waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportItem {
    /// One line.
    pub title: String,
    /// More about it.
    pub detail: String,
    /// Its links.
    pub links: Vec<ReportLink>,
}

/// Something that waits on the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttentionItem {
    /// One line.
    pub title: String,
    /// More about it.
    pub detail: String,
    /// Its links.
    pub links: Vec<ReportLink>,
    /// How urgent.
    pub severity: Severity,
    /// The command to run or sentence to say.
    pub action: String,
}

/// One big number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportStat {
    /// What it counts.
    pub label: String,
    /// The number, as text.
    pub value: String,
    /// A few words under it.
    pub note: String,
}

/// A table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportTable {
    /// Its heading.
    pub title: String,
    /// The column names.
    pub columns: Vec<String>,
    /// The rows, each as wide as `columns`.
    pub rows: Vec<Vec<String>>,
}

/// How a chart is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ChartKind {
    /// Horizontal bars.
    Bar,
    /// A line over an area.
    Line,
    /// A ring of slices.
    Donut,
}

/// One value of a chart.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartPoint {
    /// Its name.
    pub label: String,
    /// Its finite value.
    pub value: f64,
}

/// A chart of real numbers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportChart {
    /// Its heading.
    pub title: String,
    /// How it is drawn.
    #[serde(rename = "type")]
    pub kind: ChartKind,
    /// The unit of the values.
    pub unit: String,
    /// The values.
    pub data: Vec<ChartPoint>,
}

/// A diagram, as a lucid-sketch spec.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportDiagram {
    /// Its heading.
    pub heading: String,
    /// One sentence about it.
    pub description: String,
    /// The spec, every string masked; `null` when there is none.
    pub spec: Value,
}

/// The agent's report, every field checked and clipped.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct JobReport {
    /// The verdict in one sentence.
    pub headline: String,
    /// What happened and what it means.
    pub summary: String,
    /// Big numbers.
    pub stats: Vec<ReportStat>,
    /// What waits on the user.
    pub attention: Vec<AttentionItem>,
    /// What the run did.
    pub done: Vec<ReportItem>,
    /// What happens next.
    pub next: Vec<String>,
    /// Tables.
    pub tables: Vec<ReportTable>,
    /// Charts.
    pub charts: Vec<ReportChart>,
    /// Diagrams.
    pub diagrams: Vec<ReportDiagram>,
}

/// What LUCID knows about the run itself.
#[derive(Debug, Clone, Copy)]
pub struct ReportRun<'a> {
    /// The agent's name.
    pub agent: &'a str,
    /// The job's name.
    pub job_name: &'a str,
    /// The instructions it was given.
    pub prompt: &'a str,
    /// The folder it ran in.
    pub folder: &'a str,
    /// The model, when the job names one.
    pub model: Option<&'a str>,
    /// Start, in Unix milliseconds.
    pub started_at: f64,
    /// End, in Unix milliseconds.
    pub ended_at: f64,
    /// `ok`, `error`, `timeout` or another `RunOutcome` word.
    pub outcome: &'a str,
    /// Why it failed.
    pub error: Option<&'a str>,
}

/// The page for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedReport {
    /// The self-contained page.
    pub html: String,
    /// Its headline, for the run's record.
    pub headline: String,
}

/// An answer split at its last report block.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedReport {
    /// The report; `None` when there is no readable block.
    pub report: Option<JobReport>,
    /// The answer without the block.
    pub rest: String,
}

/// What is appended to the job's prompt when it asks for a report.
pub fn report_instructions() -> &'static str {
    page::INSTRUCTIONS
}

// ---------------------------------------------------------------- reading the agent's block

/// `s.slice(0, units)` as the page file gets it: a surrogate pair split by the cut leaves U+FFFD.
fn cut(s: &str, units: usize) -> Cow<'_, str> {
    let head = js::head(s, units);
    if head.len() < s.len() && len_utf16(head) < units {
        Cow::Owned(format!("{head}\u{fffd}"))
    } else {
        Cow::Borrowed(head)
    }
}

/// `String(v)`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map_or_else(String::new, js::number_to_string),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|i| {
                if i.is_null() {
                    String::new()
                } else {
                    js_string(i)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\0'..='\u{8}'
            | '\u{b}'..='\u{1f}'
            | '\u{7f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// Text as the page may show it: secrets masked, control and bidi characters gone, clipped.
fn clipped(s: &str, max: usize) -> String {
    let mut s = redact_secrets(s);
    s.retain(|c| !is_hidden(c));
    let s = js_trim(&s);
    if len_utf16(s) > max {
        format!("{}...", cut(s, max - 3))
    } else {
        s.to_owned()
    }
}

/// [`clipped`] for strings, numbers and booleans; anything else is empty.
fn text(v: Option<&Value>, max: usize) -> String {
    match v {
        Some(v @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => {
            clipped(&js_string(v), max)
        }
        _ => String::new(),
    }
}

/// `obj(v)[key]`.
fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| o.get(key))
}

/// `arr(v, max)`.
fn arr(v: Option<&Value>, max: usize) -> &[Value] {
    v.and_then(Value::as_array)
        .map_or(&[], |a| &a[..a.len().min(max)])
}

fn link(v: &Value) -> Option<ReportLink> {
    let raw = field(v, "url").filter(|u| !u.is_null()).map(js_string)?;
    let u = Url::parse(&raw).ok()?;
    let password = u.password().is_some_and(|p| !p.is_empty());
    if !matches!(u.scheme(), "https" | "http") || !u.username().is_empty() || password {
        return None;
    }
    let label = text(field(v, "label"), SHORT);
    Some(ReportLink {
        label: if label.is_empty() {
            u.host_str().unwrap_or("").to_owned()
        } else {
            label
        },
        url: u.into(),
    })
}

fn item(v: &Value) -> Option<ReportItem> {
    if v.is_string() {
        let title = text(Some(v), LONG);
        return (!title.is_empty()).then(|| ReportItem {
            title,
            detail: String::new(),
            links: Vec::new(),
        });
    }
    let title = text(field(v, "title"), LONG);
    (!title.is_empty()).then(|| ReportItem {
        title,
        detail: text(field(v, "detail"), LONG),
        links: arr(field(v, "links"), MAX_LINKS)
            .iter()
            .filter_map(link)
            .collect(),
    })
}

fn attention_item(v: &Value) -> Option<AttentionItem> {
    let it = item(v)?;
    Some(AttentionItem {
        title: it.title,
        detail: it.detail,
        links: it.links,
        severity: match field(v, "severity").and_then(Value::as_str) {
            Some("high") => Severity::High,
            Some("low") => Severity::Low,
            _ => Severity::Medium,
        },
        action: text(field(v, "action"), LONG),
    })
}

fn table_of(v: &Value) -> Option<ReportTable> {
    let columns: Vec<String> = arr(field(v, "columns"), MAX_COLUMNS)
        .iter()
        .map(|c| text(Some(c), SHORT))
        .collect();
    let rows: Vec<Vec<String>> = arr(field(v, "rows"), MAX_ROWS)
        .iter()
        .filter_map(Value::as_array)
        .map(|row| (0..columns.len()).map(|i| text(row.get(i), LONG)).collect())
        .collect();
    (!columns.is_empty() && !rows.is_empty()).then(|| ReportTable {
        title: text(field(v, "title"), SHORT),
        columns,
        rows,
    })
}

/// `Number(v)`; a value that is not there is not a number.
fn to_number(v: Option<&Value>) -> f64 {
    match v {
        None | Some(Value::Object(_)) => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js::string_to_number(s),
        Some(v @ Value::Array(_)) => js::string_to_number(&js_string(v)),
    }
}

fn chart_of(v: &Value) -> Option<ReportChart> {
    let kind = match field(v, "type").and_then(Value::as_str) {
        Some("line") => ChartKind::Line,
        Some("donut") => ChartKind::Donut,
        _ => ChartKind::Bar,
    };
    let data: Vec<ChartPoint> = arr(field(v, "data"), MAX_POINTS)
        .iter()
        .map(|p| ChartPoint {
            label: text(field(p, "label"), 60),
            value: to_number(field(p, "value")),
        })
        // A bar or a slice has no negative length.
        .filter(|p| p.value.is_finite() && (kind == ChartKind::Line || p.value >= 0.0))
        .collect();
    data.iter().any(|p| p.value != 0.0).then(|| ReportChart {
        title: text(field(v, "title"), SHORT),
        kind,
        unit: text(field(v, "unit"), 16),
        data,
    })
}

/// A sketch spec with every string masked.
fn mask_spec(v: &Value, depth: u32) -> Value {
    match v {
        Value::String(s) => Value::String(redact_secrets(s)),
        Value::Array(_) | Value::Object(_) if depth > 6 => Value::Null,
        Value::Array(a) => a
            .iter()
            .take(400)
            .map(|x| mask_spec(x, depth + 1))
            .collect(),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), mask_spec(x, depth + 1)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// The agent's object as a report; `None` when it says nothing.
pub fn normalize_report(raw: &Value) -> Option<JobReport> {
    let at = |key: &str| field(raw, key);
    let r = JobReport {
        headline: text(at("headline"), 300),
        summary: text(at("summary"), LONG),
        stats: arr(at("stats"), MAX_STATS)
            .iter()
            .map(|v| ReportStat {
                label: text(field(v, "label"), SHORT),
                value: text(field(v, "value"), 40),
                note: text(field(v, "note"), SHORT),
            })
            .filter(|s| !s.label.is_empty() && !s.value.is_empty())
            .collect(),
        attention: arr(at("attention"), MAX_ITEMS)
            .iter()
            .filter_map(attention_item)
            .collect(),
        done: arr(at("done"), MAX_ITEMS).iter().filter_map(item).collect(),
        next: arr(at("next"), MAX_ITEMS)
            .iter()
            .map(|v| text(Some(v), LONG))
            .filter(|s| !s.is_empty())
            .collect(),
        tables: arr(at("tables"), MAX_TABLES)
            .iter()
            .filter_map(table_of)
            .collect(),
        charts: arr(at("charts"), MAX_CHARTS)
            .iter()
            .filter_map(chart_of)
            .collect(),
        diagrams: arr(at("diagrams"), MAX_DIAGRAMS)
            .iter()
            .map(|v| ReportDiagram {
                heading: text(field(v, "heading"), SHORT),
                description: text(field(v, "description"), 600),
                spec: field(v, "spec").map_or(Value::Null, |s| mask_spec(s, 0)),
            })
            .collect(),
    };
    let says = !r.headline.is_empty()
        || !r.summary.is_empty()
        || !r.attention.is_empty()
        || !r.done.is_empty()
        || !r.tables.is_empty()
        || !r.charts.is_empty();
    says.then_some(r)
}

/// `\uXXXX` at `at`, as its code unit.
fn escaped_unit(b: &[u8], at: usize) -> Option<u32> {
    let hex = b.get(at..at + 6)?.strip_prefix(b"\\u")?;
    u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
}

/// Rewrites the two things `JSON.parse` takes and `serde_json` refuses: a lone surrogate escape
/// becomes U+FFFD (what it turns into in the page file), and a number past the `f64` range becomes
/// the word `String()` would give it.
fn readable_by_serde(json: &str) -> Cow<'_, str> {
    static NUMBER: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"^-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$").ok()
    });
    let b = json.as_bytes();
    let mut out = String::new();
    let (mut copied, mut i, mut in_string) = (0, 0, false);
    let replace = |out: &mut String, copied: &mut usize, from: usize, to: usize, with: &str| {
        out.push_str(&json[*copied..from]);
        out.push_str(with);
        *copied = to;
    };
    while i < b.len() {
        if in_string {
            match b[i] {
                b'"' => in_string = false,
                b'\\' => match escaped_unit(b, i) {
                    Some(0xd800..=0xdbff)
                        if matches!(escaped_unit(b, i + 6), Some(0xdc00..=0xdfff)) =>
                    {
                        i += 12;
                        continue;
                    }
                    Some(0xd800..=0xdfff) => {
                        replace(&mut out, &mut copied, i, i + 6, "\\ufffd");
                        i += 6;
                        continue;
                    }
                    _ => {
                        i += 2;
                        continue;
                    }
                },
                _ => {}
            }
            i += 1;
        } else if b[i] == b'-' || b[i].is_ascii_digit() {
            let end = b[i..]
                .iter()
                .position(|c| !matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
                .map_or(b.len(), |n| i + n);
            let token = &json[i..end];
            if token.parse::<f64>().is_ok_and(f64::is_infinite)
                && NUMBER.as_ref().is_some_and(|n| n.is_match(token))
            {
                let word = if token.starts_with('-') {
                    "\"-Infinity\""
                } else {
                    "\"Infinity\""
                };
                replace(&mut out, &mut copied, i, end, word);
            }
            i = end;
        } else {
            in_string = b[i] == b'"';
            i += 1;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(json);
    }
    out.push_str(&json[copied..]);
    Cow::Owned(out)
}

/// The LAST report block of an answer, and the answer without it.
pub fn parse_report(answer: &str) -> ParsedReport {
    static END: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\n[ \t]*```").ok());
    let fence = format!("```{REPORT_FENCE}");
    let Some(at) = answer.rfind(&fence) else {
        return ParsedReport {
            report: None,
            rest: js_trim(answer).to_owned(),
        };
    };
    let body = &answer[at + fence.len()..];
    // The closing fence starts a line; a fence inside a JSON string never does.
    let end = END.as_ref().and_then(|re| re.find(body));
    let json = end.map_or(body, |e| &body[..e.start()]);
    let report = serde_json::from_str::<Value>(&readable_by_serde(json))
        .ok()
        .and_then(|v| normalize_report(&v));
    let after = end.map_or("", |e| &body[e.end()..]);
    ParsedReport {
        report,
        rest: js_trim(&format!("{}{after}", &answer[..at])).to_owned(),
    }
}

// ---------------------------------------------------------------- the page

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escaped text with `code`, **bold** and line breaks, nothing else.
fn rich(s: &str) -> String {
    static MARKS: LazyLock<Option<(Regex, Regex)>> = LazyLock::new(|| {
        Regex::new(r"`([^`\n]+)`")
            .ok()
            .zip(Regex::new(r"\*\*([^*\n]+)\*\*").ok())
    });
    let mut out = esc(s);
    if let Some((code, bold)) = MARKS.as_ref() {
        out = code.replace_all(&out, "<code>$1</code>").into_owned();
        out = bold.replace_all(&out, "<b>$1</b>").into_owned();
    }
    out.replace('\n', "<br>")
}

fn link_row(links: &[ReportLink]) -> String {
    if links.is_empty() {
        return String::new();
    }
    let anchors: String = links
        .iter()
        .map(|l| {
            format!(
                "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",
                esc(&l.url),
                esc(&l.label)
            )
        })
        .collect();
    format!("<p class=\"links\">{anchors}</p>")
}

fn n1(v: f64) -> String {
    js::number_to_string(js::round(v * 10.0) / 10.0)
}

/// `v.toLocaleString("en-US", { maximumFractionDigits: places })`: the shortest digits of `v`,
/// rounded half away from zero, grouped by thousands.
fn locale_number(v: f64, places: usize) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if v.is_infinite() {
        return format!("{sign}\u{221e}");
    }
    // Rust prints the shortest round-trip digits, never with an exponent.
    let plain = format!("{}", v.abs());
    let (int, frac) = plain.split_once('.').unwrap_or((&plain, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(places)).collect();
    let kept_frac = frac.len().min(places);
    if frac.as_bytes().get(places).is_some_and(|&d| d >= b'5') {
        let mut carry = true;
        for d in digits.iter_mut().rev() {
            if *d == b'9' {
                *d = b'0';
            } else {
                *d += 1;
                carry = false;
                break;
            }
        }
        if carry {
            digits.insert(0, b'1');
        }
    }
    let int_len = digits.len() - kept_frac;
    let mut out = sign.to_owned();
    for (i, &d) in digits[..int_len].iter().enumerate() {
        if i > 0 && (int_len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(char::from(d));
    }
    let frac: String = digits[int_len..].iter().map(|&d| char::from(d)).collect();
    let frac = frac.trim_end_matches('0');
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    out
}

fn show(v: f64, unit: &str) -> String {
    let n = locale_number(v, 2);
    if unit.is_empty() {
        n
    } else if unit.starts_with(['%', '\u{b0}']) {
        format!("{n}{unit}")
    } else {
        format!("{n} {unit}")
    }
}

const SERIES: usize = 6;

fn count(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

fn bar_chart(c: &ReportChart) -> String {
    let max = c
        .data
        .iter()
        .fold(f64::NEG_INFINITY, |m, p| js::max(m, p.value));
    let spoken: Vec<String> = c
        .data
        .iter()
        .map(|p| format!("{} {}", p.label, show(p.value, &c.unit)))
        .collect();
    let mut out = format!(
        "<div class=\"bars\" role=\"img\" aria-label=\"{}\">",
        esc(&format!("{}: {}", c.title, spoken.join(", ")))
    );
    for p in &c.data {
        // Writing to a String cannot fail.
        let _ = write!(
            out,
            "<span class=\"bl\" title=\"{label}\">{label}</span><span class=\"bt\"><i style=\"width:{}%\"></i></span><span class=\"bv\">{}</span>",
            n1((p.value / max) * 100.0),
            esc(&show(p.value, &c.unit)),
            label = esc(&p.label),
        );
    }
    out.push_str("</div>");
    out
}

fn line_chart(c: &ReportChart) -> String {
    const W: f64 = 640.0;
    const H: f64 = 220.0;
    const L: f64 = 56.0;
    const R: f64 = 16.0;
    const T: f64 = 14.0;
    const B: f64 = 30.0;
    // `Math.min(0, ...vs)`: -0 is below +0.
    let lo = c.data.iter().fold(0.0_f64, |m, p| {
        if p.value < m || (p.value == 0.0 && p.value.is_sign_negative()) && m == 0.0 {
            p.value
        } else {
            m
        }
    });
    let hi = c.data.iter().fold(0.0, |m, p| js::max(m, p.value));
    let len = c.data.len();
    let x = |i: usize| {
        if len == 1 {
            (L + W - R) / 2.0
        } else {
            L + (count(i) * (W - L - R)) / (count(len) - 1.0)
        }
    };
    let y = |v: f64| T + ((hi - v) * (H - T - B)) / (hi - lo);
    let points: Vec<String> = c
        .data
        .iter()
        .enumerate()
        .map(|(i, p)| format!("{},{}", n1(x(i)), n1(y(p.value))))
        .collect();
    let points = points.join(" ");
    let every = len.div_ceil(7);
    let title = if c.title.is_empty() {
        "Line chart"
    } else {
        &c.title
    };
    let mut out = format!(
        "<svg class=\"line\" viewBox=\"0 0 640 220\" role=\"img\" aria-label=\"{}\">",
        esc(title)
    );
    // Writing to a String cannot fail, here and below.
    for f in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let v = lo + (hi - lo) * f;
        let _ = write!(
            out,
            "<line class=\"gl\" x1=\"56\" x2=\"624\" y1=\"{at}\" y2=\"{at}\"/><text x=\"48\" y=\"{}\" text-anchor=\"end\">{}</text>",
            n1(y(v) + 4.0),
            esc(&locale_number(v, 1)),
            at = n1(y(v)),
        );
    }
    let _ = write!(
        out,
        "<polygon class=\"ar\" points=\"{},{zero} {points} {},{zero}\"/><polyline class=\"ln\" points=\"{points}\"/>",
        n1(x(0)),
        n1(x(len - 1)),
        zero = n1(y(0.0)),
    );
    for (i, p) in c.data.iter().enumerate() {
        let _ = write!(
            out,
            "<circle cx=\"{}\" cy=\"{}\" r=\"4\"><title>{}</title></circle>",
            n1(x(i)),
            n1(y(p.value)),
            esc(&format!("{}: {}", p.label, show(p.value, &c.unit)))
        );
        if i % every == 0 {
            let _ = write!(
                out,
                "<text x=\"{}\" y=\"212\" text-anchor=\"middle\">{}</text>",
                n1(x(i)),
                esc(&cut(&p.label, 12))
            );
        }
    }
    out.push_str("</svg>");
    out
}

fn donut_chart(c: &ReportChart) -> String {
    const R: f64 = 60.0;
    let total = c.data.iter().fold(0.0, |s, p| s + p.value);
    let around = 2.0 * std::f64::consts::PI * R;
    let mut at = 0.0;
    let mut arcs = String::new();
    let mut list = String::new();
    // Writing to a String cannot fail.
    for (i, p) in c.data.iter().enumerate() {
        let len = (p.value / total) * around;
        let series = i % SERIES;
        let _ = write!(
            arcs,
            "<circle class=\"s{series}\" cx=\"80\" cy=\"80\" r=\"60\" stroke-dasharray=\"{} {}\" stroke-dashoffset=\"{}\"/>",
            n1(len),
            n1(around - len),
            n1(-at)
        );
        at += len;
        let _ = write!(
            list,
            "<li><i class=\"s{series}\"></i><span>{}</span><b>{}</b></li>",
            esc(&p.label),
            esc(&show(p.value, &c.unit))
        );
    }
    let title = if c.title.is_empty() {
        "Donut chart"
    } else {
        &c.title
    };
    format!(
        "<div class=\"donut\"><svg viewBox=\"0 0 160 160\" role=\"img\" aria-label=\"{}\"><g transform=\"rotate(-90 80 80)\">{arcs}</g><text x=\"80\" y=\"86\" text-anchor=\"middle\">{}</text></svg><ul>{list}</ul></div>",
        esc(title),
        esc(&locale_number(total, 1))
    )
}

fn chart(c: &ReportChart) -> String {
    let caption = if c.title.is_empty() {
        String::new()
    } else {
        format!("<figcaption>{}</figcaption>", esc(&c.title))
    };
    let drawn = match c.kind {
        ChartKind::Line => line_chart(c),
        ChartKind::Donut => donut_chart(c),
        ChartKind::Bar => bar_chart(c),
    };
    format!("<figure class=\"panel\">{caption}{drawn}</figure>")
}

/// Beyond these a diagram is not drawn: laying one out takes long, holds the next job up, and nobody reads it.
const DRAWN_NODES: usize = 40;
const DRAWN_EDGES: usize = 80;

fn diagram(d: &ReportDiagram, i: usize) -> String {
    let spec = spec::normalize_spec(&d.spec);
    if spec.nodes.is_empty() {
        return String::new();
    }
    let drawing = if spec.nodes.len() > DRAWN_NODES || spec.edges.len() > DRAWN_EDGES {
        format!(
            "<p class=\"muted\">This diagram is too large to draw here (more than {DRAWN_NODES} boxes or {DRAWN_EDGES} links).</p>"
        )
    } else {
        format!(
            "<div class=\"draw\">{}</div>",
            svg::render_svg(&spec, &format!("d{i}"))
        )
    };
    let mut out = String::from("<figure class=\"panel sketch\">");
    // Writing to a String cannot fail.
    if !d.heading.is_empty() {
        let _ = write!(out, "<figcaption>{}</figcaption>", esc(&d.heading));
    }
    if !d.description.is_empty() {
        let _ = write!(out, "<p class=\"muted\">{}</p>", esc(&d.description));
    }
    let _ = write!(out, "{drawing}</figure>");
    out
}

fn table(t: &ReportTable) -> String {
    let heading = if t.title.is_empty() {
        String::new()
    } else {
        format!("<h3>{}</h3>", esc(&t.title))
    };
    let head: String = t
        .columns
        .iter()
        .map(|c| format!("<th>{}</th>", esc(c)))
        .collect();
    let body: String = t
        .rows
        .iter()
        .map(|r| {
            let cells: String = r.iter().map(|c| format!("<td>{}</td>", rich(c))).collect();
            format!("<tr>{cells}</tr>")
        })
        .collect();
    format!(
        "{heading}<div class=\"scroll\"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>"
    )
}

fn duration(ms: f64) -> String {
    let m = (ms / 60_000.0).floor();
    let s = js::number_to_string;
    if m < 1.0 {
        format!("{} sec", s(js::max(1.0, js::round(ms / 1000.0))))
    } else if m < 60.0 {
        format!("{} min", s(m))
    } else {
        format!("{} h {} min", s((m / 60.0).floor()), s(m % 60.0))
    }
}

/// `new Date(ms)` in a zone; `None` for an invalid date, and for a year jiff does not hold.
fn date(ms: f64, tz: &TimeZone) -> Option<Zoned> {
    // `Date` drops the fraction of a millisecond.
    let whole: i64 = format!("{}", ms.trunc() + 0.0).parse().ok()?;
    Some(
        Timestamp::from_millisecond(whole)
            .ok()?
            .to_zoned(tz.clone()),
    )
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const INVALID_DATE: &str = "Invalid Date";

/// The three ways the page writes the start: `toLocaleString()`, the title's date and the hero line.
fn start_words(ms: f64, tz: &TimeZone) -> [String; 3] {
    let Some(d) = date(ms, tz) else {
        return [INVALID_DATE; 3].map(str::to_owned);
    };
    let half = if d.hour() < 12 { "AM" } else { "PM" };
    let hour = match d.hour() % 12 {
        0 => 12,
        h => h,
    };
    let (year, day, minute) = (d.year(), d.day(), d.minute());
    let month = usize::try_from(d.month())
        .ok()
        .and_then(|m| MONTHS.get(m - 1));
    let month = month.copied().unwrap_or_default();
    let weekday = usize::try_from(d.weekday().to_monday_zero_offset())
        .ok()
        .and_then(|w| WEEKDAYS.get(w))
        .copied()
        .unwrap_or_default();
    [
        format!(
            "{}/{day}/{year}, {hour}:{minute:02}:{:02} {half}",
            d.month(),
            d.second()
        ),
        format!("{month} {day}, {year}"),
        format!("{weekday}, {month} {day}, {year}, {hour}:{minute:02} {half}"),
    ]
}

fn section(id: &str, kick: &str, title: &str, body: &str) -> String {
    format!(
        "<section id=\"{id}\"><div class=\"wrap\"><div class=\"card\"><p class=\"kick\">{kick}</p><h2>{}</h2>{body}</div></div></section>",
        esc(title)
    )
}

fn fact(key: &str, value: &str) -> String {
    format!("<div><dt>{key}</dt><dd>{}</dd></div>", esc(value))
}

struct Part {
    id: &'static str,
    nav: &'static str,
    html: String,
}

/// The sections under "Needs you", in order.
fn parts(
    run: &ReportRun<'_>,
    r: &JobReport,
    own_words: Option<&str>,
    words: &str,
    started: &str,
) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut add = |id, nav, kick: &str, title: &str, body: String| {
        parts.push(Part {
            id,
            nav,
            html: section(id, kick, title, &body),
        });
    };
    let figs: String = r
        .diagrams
        .iter()
        .enumerate()
        .map(|(i, d)| diagram(d, i))
        .collect();
    if !r.done.is_empty() {
        let items: String = r
            .done
            .iter()
            .map(|d| {
                let detail = if d.detail.is_empty() {
                    String::new()
                } else {
                    format!("<p>{}</p>", rich(&d.detail))
                };
                format!(
                    "<li><b>{}</b>{detail}{}</li>",
                    rich(&d.title),
                    link_row(&d.links)
                )
            })
            .collect();
        let n = r.done.len();
        let thing = if n == 1 { "thing" } else { "things" };
        add(
            "done",
            "Done",
            "What was done",
            &format!("{n} {thing} finished"),
            format!("<ul class=\"done\">{items}</ul>"),
        );
    }
    if !r.charts.is_empty() || !r.tables.is_empty() {
        let mut body = String::new();
        if !r.charts.is_empty() {
            let charts: String = r.charts.iter().map(chart).collect();
            body = format!("<div class=\"figs\">{charts}</div>");
        }
        body.extend(r.tables.iter().map(table));
        add(
            "numbers",
            "Details",
            "Details",
            "The numbers behind it",
            body,
        );
    }
    if !figs.is_empty() {
        add(
            "picture",
            "Diagram",
            "Diagram",
            "How it fits together",
            figs,
        );
    }
    if !r.next.is_empty() {
        let items: String = r
            .next
            .iter()
            .map(|x| format!("<li>{}</li>", rich(x)))
            .collect();
        add(
            "next",
            "Next",
            "What next",
            "What happens from here",
            format!("<ul>{items}</ul>"),
        );
    }
    if let Some(rest) = own_words {
        let body = format!("<p>{}</p>", rich(&clipped(rest, 60_000)));
        add(
            "answer",
            "Answer",
            "In the agent's words",
            "Its answer",
            body,
        );
    }
    let model = run
        .model
        .filter(|m| !m.is_empty())
        .map_or_else(String::new, |m| fact("Model", m));
    let facts = format!(
        "<dl class=\"facts\">{}{}{}{model}{}</dl><details><summary>Instructions it was given</summary><pre>{}</pre></details>",
        fact("Result", words),
        fact("Started", started),
        fact("Took", &duration(run.ended_at - run.started_at)),
        fact("Folder", run.folder),
        esc(&clipped(run.prompt, 8_000)),
    );
    add("run", "This run", "This run", run.job_name, facts);
    parts
}

/// The "Needs you" cards.
fn asks(attention: &[AttentionItem], reported: bool) -> String {
    if attention.is_empty() {
        let words = if reported {
            "Nothing is waiting on you."
        } else {
            "The agent did not list anything that needs you. Check its answer below."
        };
        return format!("<p class=\"clear\">{words}</p>");
    }
    let cards: String = attention
        .iter()
        .map(|a| {
            let sev = a.severity.word();
            let detail = if a.detail.is_empty() {
                String::new()
            } else {
                format!("<p>{}</p>", rich(&a.detail))
            };
            let action = if a.action.is_empty() {
                String::new()
            } else {
                format!("<pre>{}</pre>", esc(&a.action))
            };
            format!(
                "<article class=\"ask {sev}\"><p class=\"sev\">{sev} priority</p><h3>{}</h3>{detail}{action}{}</article>",
                rich(&a.title),
                link_row(&a.links)
            )
        })
        .collect();
    format!("<div class=\"asks\">{cards}</div>")
}

/// The page for one run, from the agent's final answer and what LUCID measured. Times are shown in
/// `tz`, the machine's zone in the TypeScript.
pub fn render_report(run: &ReportRun<'_>, answer: &str, tz: &TimeZone) -> RenderedReport {
    let ParsedReport { report, rest } = parse_report(answer);
    let failed = run.outcome != "ok";
    let words = match run.outcome {
        "ok" => "Finished",
        "error" => "Stopped with an error",
        "timeout" => "Stopped at its time limit",
        other => other,
    };
    let reported = report.is_some();
    let mut r = report.unwrap_or_default();
    let agent = run.agent;
    let headline = match std::mem::take(&mut r.headline) {
        h if !h.is_empty() => h,
        _ if failed => format!("{words}. {agent} did not finish this run."),
        _ => format!("{agent} finished its run."),
    };
    let summary = match std::mem::take(&mut r.summary) {
        s if !s.is_empty() => s,
        _ if reported => String::new(),
        _ if rest.is_empty() => "The agent sent no answer for this run.".to_owned(),
        _ => "The agent did not send a structured report for this run, so its own answer is shown below.".to_owned(),
    };
    // The outcome is LUCID's own measurement: a run that failed always says so first.
    let mut attention = std::mem::take(&mut r.attention);
    if failed {
        let detail = clipped(run.error.unwrap_or(""), LONG);
        attention.insert(
            0,
            AttentionItem {
                title: words.to_owned(),
                detail: if detail.is_empty() {
                    "Open the agent in Fleet to see where it stopped.".to_owned()
                } else {
                    detail
                },
                severity: Severity::High,
                action: String::new(),
                links: Vec::new(),
            },
        );
    }
    attention.sort_by_key(|a| a.severity);
    let [started, title_date, hero_date] = start_words(run.started_at, tz);
    let own_words = (!reported && !rest.is_empty()).then_some(rest.as_str());
    let parts = parts(run, &r, own_words, words, &started);
    let stats = if r.stats.is_empty() {
        String::new()
    } else {
        let cells: String = r
            .stats
            .iter()
            .map(|s| {
                let note = if s.note.is_empty() {
                    String::new()
                } else {
                    format!("<i>{}</i>", esc(&s.note))
                };
                format!(
                    "<div class=\"stat\"><b>{}</b><span>{}</span>{note}</div>",
                    esc(&s.value),
                    esc(&s.label)
                )
            })
            .collect();
        format!("<div class=\"stats\">{cells}</div>")
    };
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(page::THEME_JS));
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'"
    );
    let title = esc(&format!("{agent}: {title_date}"));
    let css = page::CSS;
    let theme_js = page::THEME_JS;
    let agent = esc(agent);
    let nav: String = parts
        .iter()
        .map(|p| format!("<a href=\"#{}\">{}</a>", p.id, p.nav))
        .collect();
    let when = esc(&hero_date);
    let h1 = esc(&headline);
    let sum = if summary.is_empty() {
        String::new()
    } else {
        format!("<p class=\"sum\">{}</p>", rich(&summary))
    };
    let waiting = match attention.len() {
        0 => "All clear".to_owned(),
        1 => "1 item waiting on you".to_owned(),
        n => format!("{n} items waiting on you"),
    };
    let asks = asks(&attention, reported);
    let sections: Vec<&str> = parts.iter().map(|p| p.html.as_str()).collect();
    let sections = sections.join("\n");
    let html = format!(
        r##"<!DOCTYPE html>
<html lang="en-US" data-theme="light">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="{csp}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<title>{title}</title>
<style>{css}</style>
</head>
<body>
<header class="top"><div class="wrap"><div class="brand">{agent} <span>Report</span></div><nav><a href="#needs">Needs you</a>{nav}</nav><button type="button" id="theme" aria-pressed="false">Dark mode</button></div></header>
<div class="hero"><div class="wrap"><p class="when">{when}</p><h1>{h1}</h1>{sum}</div></div>
<main>
<section class="lift" id="needs"><div class="wrap"><div class="card"><p class="kick">Needs your attention</p><h2>{waiting}</h2>{stats}{asks}</div></div></section>
{sections}
</main>
<footer>Written by {agent}, drawn by LUCID Agent IDE. This page loads nothing from the network.</footer>
<script>{theme_js}</script>
</body>
</html>
"##
    );
    RenderedReport { html, headline }
}

// ---------------------------------------------------------------- files

/// `path.join` of normalized parts: no `.` entries, no doubled separators, `..` taken back.
fn normalized(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) => {}
                _ => out.push(".."),
            },
            other => out.push(other),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Where reports are kept, one folder per agent under it. `data_root` is `LUCID_DATA_ROOT`, `home`
/// the user's home folder.
pub fn reports_root(data_root: Option<&str>, home: &Path) -> PathBuf {
    let base = data_root
        .filter(|r| !r.is_empty())
        .map_or_else(|| home.join(".omp"), PathBuf::from);
    normalized(&base.join("job-reports"))
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if std::mem::take(&mut gap) && !out.is_empty() {
                out.push('-');
            }
            out.push(c);
        } else {
            gap = true;
        }
    }
    out.truncate(40);
    if out.is_empty() {
        out.push_str("agent");
    }
    out
}

/// Writes one run's page under `root` (see [`reports_root`]) and returns its path. The name carries
/// the start to the second and the job id.
///
/// # Errors
///
/// When the folder or the file cannot be written; the caller records that on the run.
pub fn save_report(
    root: &Path,
    agent: &str,
    job_id: &str,
    started_at: f64,
    html: &str,
    tz: &TimeZone,
) -> io::Result<PathBuf> {
    let stamp = date(started_at, tz).map_or_else(
        || "NaN-NaN-NaN_NaNNaNNaN".to_owned(),
        |d| {
            format!(
                "{}-{:02}-{:02}_{:02}{:02}{:02}",
                d.year(),
                d.month(),
                d.day(),
                d.hour(),
                d.minute(),
                d.second()
            )
        },
    );
    let dir = root.join(slug(agent));
    fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{stamp}_{}.html", slug(job_id)));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&file)?.write_all(html.as_bytes())?;
    Ok(file)
}

/// The newest HTML file changed at or after `since` (Unix milliseconds) in the folder's `reports`
/// folder: a report the agent wrote itself.
pub fn new_report_in(folder: &Path, since: f64) -> Option<PathBuf> {
    let dir = normalized(&folder.join("reports"));
    let mut best: Option<(PathBuf, f64)> = None;
    // Anything unreadable ends the search and keeps what it found.
    for entry in fs::read_dir(&dir).ok()? {
        let Ok(entry) = entry else { break };
        let Ok(kind) = entry.file_type() else { break };
        let name = entry.file_name();
        let html = Path::new(&name)
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("html") || x.eq_ignore_ascii_case("htm"));
        if !kind.is_file() || !html {
            continue;
        }
        let path = entry.path();
        let Ok(modified) = fs::metadata(&path).and_then(|m| m.modified()) else {
            break;
        };
        let at = modified
            .duration_since(UNIX_EPOCH)
            .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64())
            * 1000.0;
        if at >= since && best.as_ref().is_none_or(|b| at > b.1) {
            best = Some((path, at));
        }
    }
    best.map(|b| b.0)
}

/// The command that opens a file with its default app: a program by its own path and the file as
/// one argument. `platform` is Node's word (`win32`, `darwin`, `linux`), `env` reads a variable.
pub fn open_command(
    file: &str,
    platform: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let program = match platform {
        "win32" => {
            let set = |key| env(key).filter(|v| !v.is_empty());
            let root = set("SystemRoot")
                .or_else(|| set("windir"))
                .unwrap_or_else(|| "C:\\Windows".to_owned());
            format!("{root}\\explorer.exe")
        }
        "darwin" => "/usr/bin/open".to_owned(),
        _ => "/usr/bin/xdg-open".to_owned(),
    };
    vec![program, file.to_owned()]
}

/// Opens a report in the user's browser through `run` ([`spawn_detached`] in the engine).
/// `LUCID_JOB_REPORT_OPEN=0` opens nothing.
///
/// # Errors
///
/// When the program cannot be started.
pub fn open_report(
    file: &str,
    platform: &str,
    env: &dyn Fn(&str) -> Option<String>,
    run: impl FnOnce(&str, &[String]) -> io::Result<()>,
) -> io::Result<()> {
    if env("LUCID_JOB_REPORT_OPEN").as_deref() == Some("0") {
        return Ok(());
    }
    let command = open_command(file, platform, env);
    match command.split_first() {
        Some((program, args)) => run(program, args),
        None => Ok(()),
    }
}

/// Starts a program on its own, with no pipes, and does not wait for it.
///
/// # Errors
///
/// When the program cannot be started.
pub fn spawn_detached(program: &str, args: &[String]) -> io::Result<()> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0000_0208);
    let mut child = command.spawn()?;
    // Collects the exit status so that no finished process stays behind. A system with no thread to give keeps the
    // finished process until this program ends.
    let _ = std::thread::Builder::new()
        .name("detached program".into())
        .spawn(move || child.wait());
    Ok(())
}
