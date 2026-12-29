// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engineering update and its two renderings (port of `harness/brief/engineering_update.ts`): parse PROGRESS.md
//! and DECISIONS.md, build the update, write the brief and the two-host podcast script for an audience.

use std::sync::LazyLock;

use lucid_session::util::{collapse_ws, is_js_ws, js_trim, len_utf16, slice_utf16};
use lucid_workspace::repo_activity::{EngineeringUpdate, UpdateItem};
use regex::{Captures, Regex};
use serde::Serialize;

use super::compliance::{haystack, keywords, render_compliance_section};
use super::{WS, capitalized, pattern, replace, scrub_codes, without_lead_code};

/// What the update reads of a goal loop's After-Action Report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct AarLike {
    /// How the loop ended; anything but `met` is a risk.
    pub outcome: Option<String>,
    /// Why.
    pub outcome_reason: Option<String>,
    /// Iterations run.
    pub iterations: Option<u32>,
    /// Calls per tool.
    pub tool_calls: Vec<(String, u32)>,
    /// Lines changed; `None` when not measured.
    pub loc: Option<LineDelta>,
    /// What went wrong, one text per error.
    pub errors: Vec<String>,
    /// The reason of each blocked call.
    pub blocks: Vec<Option<String>>,
}

/// Lines a run added and removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct LineDelta {
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
}

// ── parsing inputs ──────────────────────────────────────────────────────────────────────────────────

/// One entry of PROGRESS.md.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ProgressEntry {
    /// The heading, or the first bold text.
    pub title: String,
    /// `**shipped:**`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shipped: Option<String>,
    /// `**stubbed:**`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stubbed: Option<String>,
    /// `**next:**`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// `YYYY-MM-DD` from `**shipped (date):**`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// Where JavaScript's `^` and `$` with the `m` flag see a line end.
const fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The first position at or after `at` that is not whitespace.
fn after_ws(s: &str, at: usize) -> usize {
    s.len() - s[at..].trim_start_matches(is_js_ws).len()
}

/// Where a separator that starts at the line start `at` ends: `^\s*---\s*$`, else the empty one before `## `.
fn separator_end(md: &str, at: usize) -> Option<usize> {
    let rule = after_ws(md, at);
    if md[rule..].starts_with("---") {
        let tail = rule + 3;
        let end = after_ws(md, tail);
        if end == md.len() {
            return Some(end);
        }
        if let Some(line_end) = md[tail..end].rfind(is_line_end) {
            return Some(tail + line_end);
        }
    }
    md[at..]
        .strip_prefix("##")
        .is_some_and(|rest| rest.starts_with(is_js_ws))
        .then_some(at)
}

/// `md.split(/^\s*---\s*$|^(?=##\s)/m)`.
fn blocks(md: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(c) = md[at..].chars().next() {
        if (at == 0 || md[..at].ends_with(is_line_end))
            && let Some(end) = separator_end(md, at)
            && end != from
        {
            out.push(&md[from..at]);
            (from, at) = (end, end);
            continue;
        }
        at += c.len_utf8();
    }
    out.push(&md[from..]);
    out
}

/// `**name:**` or `**name (note):**` and the text up to the next bullet or blank end.
fn field_pattern(name: &str) -> Regex {
    pattern(&format!(
        r"\*\*(?i-u:{name})(?:{WS}*\(([^)]*)\))?:\*\*{WS}*((?s:.)*?)(?:\n{WS}*-{WS}*\*\*|\n{WS}*$|$)"
    ))
}

/// Parses PROGRESS.md, in both of its formats, into entries in file order (newest last). A block that lacks a field
/// still parses.
pub fn parse_progress(md: &str) -> Vec<ProgressEntry> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?:\A|[\n\r\x{{2028}}\x{{2029}}])##{WS}+([^\n\r\x{{2028}}\x{{2029}}]+)"
        ))
    });
    static BOLD: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\*\*([^\n\r\x{2028}\x{2029}]+?)\*\*"));
    static SHIPPED: LazyLock<Regex> = LazyLock::new(|| field_pattern("shipped"));
    static STUBBED: LazyLock<Regex> = LazyLock::new(|| field_pattern("stubbed"));
    static NEXT: LazyLock<Regex> = LazyLock::new(|| field_pattern("next"));
    static DATE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?-u:\b)([0-9]{4}-[0-9]{2}-[0-9]{2})(?-u:\b)"));

    let clean = |s: &str| js_trim(&collapse_ws(s)).to_owned();
    blocks(md)
        .into_iter()
        .filter_map(|block| {
            let heading = HEADING
                .captures(block)
                .filter(|_| block.trim_start_matches(is_js_ws).starts_with("##"));
            let title = heading.or_else(|| BOLD.captures(block))?;
            let field = |re: &Regex| re.captures(block).map(|m| clean(&m[2]));
            let shipped = SHIPPED.captures(block);
            let date = shipped
                .as_ref()
                .and_then(|m| m.get(1))
                .and_then(|note| DATE.captures(note.as_str()))
                .map(|d| d[1].to_owned());
            let entry = ProgressEntry {
                title: clean(&title[1]),
                shipped: shipped.map(|m| clean(&m[2])),
                stubbed: field(&STUBBED),
                next: field(&NEXT),
                date,
            };
            [&entry.shipped, &entry.stubbed, &entry.next]
                .iter()
                .any(|f| f.as_deref().is_some_and(|t| !t.is_empty()))
                .then_some(entry)
        })
        .collect()
}

/// One decision of DECISIONS.md.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct AdrEntry<'a> {
    /// `ADR-n`.
    pub id: String,
    /// The heading's text, without a trailing `(date, status)`.
    pub title: String,
    /// The `**Status:**` line, else the heading's `(date, status)`, else empty.
    pub status: String,
    /// What its text says it depends on: `ADR-n` or `#n`.
    pub depends_on: Vec<String>,
    /// Its whole section.
    pub body: &'a str,
}

/// Parses the ADR headings of DECISIONS.md with their status and dependencies.
pub fn parse_adrs(md: &str) -> Vec<AdrEntry<'_>> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?:\A|[\n\r\x{{2028}}\x{{2029}}])(##){WS}+(ADR-[0-9]+){WS}*[-\x{{2013}}]+{WS}*([^\n\r\x{{2028}}\x{{2029}}]+)"
        ))
    });
    static STATUS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i-u:\*\*Status:\*\*){WS}*([^\n\r\x{{2028}}\x{{2029}}]+)"
        ))
    });
    static HEAD_STATUS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"{WS}*\(([^()]*(?-u:\b)[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}(?-u:\b)[^()]*)\){WS}*$"
        ))
    });
    static DEPENDS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i-u:DEPENDS ON|Blocked by|depends on)(?-u:\b)[^.\n]*?((?i-u:ADR)-[0-9]+|#[0-9]+)",
        )
    });

    let heads: Vec<Captures<'_>> = HEAD.captures_iter(md).collect();
    let start = |h: &Captures<'_>| h.get(1).map_or(md.len(), |m| m.start());
    heads
        .iter()
        .enumerate()
        .map(|(i, head)| {
            let body = &md[start(head)..heads.get(i + 1).map_or(md.len(), start)];
            let mut title = js_trim(&head[3]);
            let status = if let Some(m) = STATUS.captures(body) {
                js_trim(&m[1]).to_owned()
            } else if let Some(m) = HEAD_STATUS.captures(title) {
                let status = m.get(1).map_or("", |s| js_trim(s.as_str())).to_owned();
                title = js_trim(&title[..m.get(0).map_or(title.len(), |all| all.start())]);
                status
            } else {
                String::new()
            };
            AdrEntry {
                id: head[2].to_owned(),
                title: title.to_owned(),
                status,
                depends_on: DEPENDS
                    .captures_iter(body)
                    .map(|m| m[1].to_owned())
                    .collect(),
                body,
            }
        })
        .collect()
}

/// `s` cut to `max` UTF-16 units, the last one an ellipsis. A cut inside a surrogate pair leaves U+FFFD, as the half
/// pair TypeScript keeps does once written as UTF-8.
fn clip(s: &str, max: usize) -> String {
    if len_utf16(s) <= max {
        return s.to_owned();
    }
    let keep = max.saturating_sub(1);
    let cut = slice_utf16(s, keep);
    if len_utf16(cut) < keep {
        format!("{cut}\u{fffd}\u{2026}")
    } else {
        format!("{}\u{2026}", cut.trim_end_matches(is_js_ws))
    }
}

/// What [`build_engineering_update`] reads.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct UpdateArgs<'a> {
    /// Repo, branch or date.
    pub label: &'a str,
    /// The text of PROGRESS.md.
    pub progress_md: &'a str,
    /// The text of DECISIONS.md.
    pub decisions_md: &'a str,
    /// The latest loop run.
    pub aar: Option<&'a AarLike>,
    /// How many of the last PROGRESS entries count; `None` is 6, and 0 is all of them.
    pub recent_window: Option<usize>,
    /// `YYYY-MM-DD` start of the report period. When the log dates its entries, every entry dated in the period counts
    /// (up to 20); else `recent_window` does.
    pub since_date: Option<&'a str>,
}

/// The last `n` of `all`; `n == 0` is all of them, as `Array.prototype.slice(-0)`.
fn last<T>(all: &[T], n: usize) -> &[T] {
    match n {
        0 => all,
        n => &all[all.len().saturating_sub(n)..],
    }
}

fn update_item(title: String, detail: String, source: &str) -> UpdateItem {
    UpdateItem {
        title,
        detail: Some(detail),
        source: source.to_owned(),
    }
}

/// Builds the structured update from a repo's logs.
pub fn build_engineering_update(args: &UpdateArgs<'_>) -> EngineeringUpdate {
    let progress = parse_progress(args.progress_md);
    let since = args
        .since_date
        .filter(|s| !s.is_empty() && progress.iter().any(|e| e.date.is_some()));
    let recent = match since {
        Some(since) => {
            let dated: Vec<&ProgressEntry> = progress
                .iter()
                .filter(|e| e.date.as_deref().is_some_and(|d| d >= since))
                .collect();
            last(&dated, 20).to_vec()
        }
        None => last(&progress, args.recent_window.unwrap_or(6))
            .iter()
            .collect(),
    };

    let mut u = EngineeringUpdate::default();
    args.label.clone_into(&mut u.label);
    for e in recent.into_iter().rev() {
        let said = |field: &Option<String>| {
            field
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| clip(t, 240))
        };
        if let Some(detail) = said(&e.shipped) {
            u.recently_shipped
                .push(update_item(e.title.clone(), detail, "PROGRESS.md"));
        }
        if let Some(detail) = said(&e.stubbed) {
            u.tech_debt
                .push(update_item(e.title.clone(), detail, "PROGRESS.md"));
        }
        if let Some(detail) = said(&e.next) {
            let title = format!("Next: {}", e.title);
            u.upcoming_decisions
                .push(update_item(title, detail, "PROGRESS.md"));
        }
    }

    for a in parse_adrs(args.decisions_md) {
        let status = a.status.to_ascii_lowercase();
        let says = |words: &[&str]| words.iter().any(|w| status.contains(w));
        if says(&["proposed", "scope/plan", "deferred", "finding", "(design)"]) {
            let title = format!("{} - {}", a.id, clip(&a.title, 90));
            u.upcoming_decisions
                .push(update_item(title, clip(&a.status, 120), &a.id));
        }
        if says(&["finding", "deferred"]) {
            let title = format!("{} - deferred/finding", a.id);
            u.tech_debt
                .push(update_item(title, clip(&a.title, 120), &a.id));
        }
        for dep in &a.depends_on {
            let title = format!("{} depends on {dep}", a.id);
            u.load_bearing_dependencies
                .push(update_item(title, clip(&a.title, 100), &a.id));
        }
    }

    if let Some(run) = args.aar {
        add_run(&mut u, run);
    }
    u
}

fn add_run(u: &mut EngineeringUpdate, run: &AarLike) {
    if !run.errors.is_empty() {
        let title = format!("{} error(s) in the last loop run", run.errors.len());
        u.risks
            .push(update_item(title, clip(&run.errors.join("; "), 200), "AAR"));
    }
    if !run.blocks.is_empty() {
        let title = format!(
            "{} security/risk block(s) in the last loop run",
            run.blocks.len()
        );
        let reasons: Vec<&str> = run
            .blocks
            .iter()
            .map(|b| b.as_deref().unwrap_or("blocked"))
            .collect();
        u.risks
            .push(update_item(title, clip(&reasons.join("; "), 200), "AAR"));
    }
    if let Some(outcome) = run
        .outcome
        .as_deref()
        .filter(|o| !o.is_empty() && *o != "met")
    {
        let title = format!("Last loop ended \"{outcome}\"");
        let reason = run.outcome_reason.as_deref().unwrap_or_default();
        u.risks.push(update_item(title, clip(reason, 160), "AAR"));
    }
    let tools: u64 = run.tool_calls.iter().map(|(_, n)| u64::from(*n)).sum();
    let loc = run.loc.map_or_else(
        || "LOC n/a".to_owned(),
        |l| format!("+{}/-{} LOC", l.added, l.removed),
    );
    let detail = format!(
        "{} iter \u{b7} {tools} tool calls \u{b7} {loc}",
        run.iterations.unwrap_or(0)
    );
    u.recently_shipped.push(update_item(
        "Latest automated run".to_owned(),
        detail,
        "AAR",
    ));
}

/// One update from several repos' updates, labelled with every repo's name. With more than one repo each item's title
/// starts with its repo.
pub fn merge_updates(parts: &[(&str, &EngineeringUpdate)]) -> EngineeringUpdate {
    let mut out = EngineeringUpdate::default();
    out.label = parts
        .iter()
        .map(|(repo, _)| *repo)
        .collect::<Vec<_>>()
        .join(", ");
    if out.label.is_empty() {
        "no repository".clone_into(&mut out.label);
    }
    for (repo, u) in parts {
        let tagged = |items: &[UpdateItem]| -> Vec<UpdateItem> {
            items
                .iter()
                .map(|it| {
                    let mut it = it.clone();
                    if parts.len() > 1 {
                        it.title = format!("{repo}: {}", it.title);
                    }
                    it
                })
                .collect()
        };
        out.recently_shipped.extend(tagged(&u.recently_shipped));
        out.load_bearing_dependencies
            .extend(tagged(&u.load_bearing_dependencies));
        out.tech_debt.extend(tagged(&u.tech_debt));
        out.upcoming_decisions.extend(tagged(&u.upcoming_decisions));
        out.risks.extend(tagged(&u.risks));
    }
    out
}

// ── written brief ───────────────────────────────────────────────────────────────────────────────────

/// Whom a brief is written for. It changes what the brief holds, not only its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the four TS roles")]
pub enum BriefRole {
    /// Everything, with ADR and increment codes and sources.
    Developer,
    /// Only what touches security, with the control crosswalk.
    Security,
    /// What shipped, the decisions waiting and the risks.
    Manager,
    /// The headlines, titles only.
    Executive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Shipped,
    Dependencies,
    Debt,
    Decisions,
    Risks,
}

impl Section {
    const fn title(self) -> &'static str {
        match self {
            Self::Shipped => "Recently shipped",
            Self::Dependencies => "Load-bearing dependencies",
            Self::Debt => "Tech debt",
            Self::Decisions => "Upcoming decisions",
            Self::Risks => "Risks",
        }
    }

    const fn empty(self) -> &'static str {
        match self {
            Self::Shipped => "Nothing recorded.",
            Self::Dependencies => "No cross-increment dependencies recorded.",
            Self::Debt => "No deferred/stubbed work recorded. \u{1f389}",
            Self::Decisions => "No open decisions recorded.",
            Self::Risks => "No risks recorded.",
        }
    }

    fn items(self, u: &EngineeringUpdate) -> &[UpdateItem] {
        match self {
            Self::Shipped => &u.recently_shipped,
            Self::Dependencies => &u.load_bearing_dependencies,
            Self::Debt => &u.tech_debt,
            Self::Decisions => &u.upcoming_decisions,
            Self::Risks => &u.risks,
        }
    }
}

#[derive(Debug)]
struct View {
    order: &'static [Section],
    keep: Option<fn(&UpdateItem) -> bool>,
    /// 0 is no cap.
    cap: usize,
    /// Codes are scrubbed and sources left out.
    plain: bool,
    titles_only: bool,
    label: &'static str,
    intro: &'static str,
}

static DEFAULT_VIEW: View = View {
    order: &[
        Section::Shipped,
        Section::Dependencies,
        Section::Debt,
        Section::Decisions,
        Section::Risks,
    ],
    keep: None,
    cap: 0,
    plain: false,
    titles_only: false,
    label: "",
    intro: "",
};

static DEVELOPER: View = View {
    order: &[
        Section::Debt,
        Section::Dependencies,
        Section::Shipped,
        Section::Decisions,
        Section::Risks,
    ],
    keep: None,
    cap: 0,
    plain: false,
    titles_only: false,
    label: "Developer",
    intro: "Engineering view - the full picture with ADR references: load-bearing work, the debt we're carrying, what shipped, and open technical decisions.",
};

static SECURITY: View = View {
    order: &[
        Section::Risks,
        Section::Decisions,
        Section::Dependencies,
        Section::Shipped,
    ],
    keep: Some(is_security_item),
    cap: 0,
    plain: true,
    titles_only: false,
    label: "Security",
    intro: "Security view - only the security-relevant work: risks, the decisions that gate our posture, and the dependencies that widen the blast radius. No ADR IDs.",
};

static MANAGER: View = View {
    order: &[Section::Shipped, Section::Decisions, Section::Risks],
    keep: None,
    cap: 10,
    plain: true,
    titles_only: false,
    label: "Manager",
    intro: "Delivery view - what shipped, the decisions waiting on you, and the risks to the plan. Plain language, no ADR references.",
};

static EXECUTIVE: View = View {
    order: &[Section::Shipped, Section::Risks, Section::Decisions],
    keep: None,
    cap: 4,
    plain: true,
    titles_only: true,
    label: "Executive",
    intro: "Executive view - the headline outcomes, the risks, and the decisions that need leadership. No technical detail or ADR references.",
};

impl View {
    const fn of(role: Option<BriefRole>) -> &'static Self {
        match role {
            None => &DEFAULT_VIEW,
            Some(BriefRole::Developer) => &DEVELOPER,
            Some(BriefRole::Security) => &SECURITY,
            Some(BriefRole::Manager) => &MANAGER,
            Some(BriefRole::Executive) => &EXECUTIVE,
        }
    }

    /// The section's items this view shows.
    fn select<'u>(&self, u: &'u EngineeringUpdate, section: Section) -> Vec<&'u UpdateItem> {
        let cap = if self.cap == 0 { usize::MAX } else { self.cap };
        section
            .items(u)
            .iter()
            .filter(|it| self.keep.is_none_or(|keep| keep(it)))
            .take(cap)
            .collect()
    }
}

/// Whether an item touches security, by the words of its title, detail and source.
fn is_security_item(it: &UpdateItem) -> bool {
    static SECURITY_WORDS: LazyLock<Regex> = LazyLock::new(|| {
        keywords(
            r"secur|\bgate\b|egress|\bauth\b|vulnerab|codeql|quarantin|\bscan|credential|\bvault\b|\bcui\b|\bfips\b|sovereign|permission|sandbox|inject|isolat|encrypt|blast.?radius|whitelist|\bnetwork\b|privacy|approval|attribut|audit|trust|exfiltrat|malicious|threat",
        )
    });
    SECURITY_WORDS.is_match(&haystack(it))
}

/// A title in plain English: no leading code, no codes, a capital first.
fn strip_code(title: &str) -> String {
    let t = scrub_codes(&without_lead_code(title));
    if !t.is_empty() {
        return capitalized(&t);
    }
    let scrubbed = scrub_codes(title);
    if scrubbed.is_empty() {
        title.to_owned()
    } else {
        scrubbed
    }
}

fn push_section(out: &mut Vec<String>, u: &EngineeringUpdate, section: Section, v: &View) {
    out.push(format!("## {}", section.title()));
    out.push(String::new());
    let items = v.select(u, section);
    if items.is_empty() {
        out.push(format!("_{}_", section.empty()));
        out.push(String::new());
        return;
    }
    for it in items {
        let title = if v.plain {
            strip_code(&it.title)
        } else {
            it.title.clone()
        };
        let detail = match it.detail.as_deref() {
            Some(d) if !v.titles_only => {
                if v.plain {
                    scrub_codes(d)
                } else {
                    d.to_owned()
                }
            }
            _ => String::new(),
        };
        let dash = if detail.is_empty() { "" } else { " - " };
        let source = if v.plain {
            String::new()
        } else {
            format!(" _({})_", it.source)
        };
        out.push(format!("- **{title}**{dash}{detail}{source}"));
    }
    out.push(String::new());
}

/// `n.toLocaleString("en-US")`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// `3 commits`, `1 commit`.
fn counted(n: impl TryInto<u64>, word: &str) -> String {
    let n = n.try_into().unwrap_or(u64::MAX);
    format!("{} {word}{}", grouped(n), if n == 1 { "" } else { "s" })
}

/// A text that is there: TypeScript reads an empty one as absent.
fn said(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !t.is_empty())
}

/// The summed activity of the repos that were read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ActivityTotals {
    /// Distinct commits.
    pub commits: usize,
    /// Merged PRs.
    pub prs_merged: usize,
    /// Open PRs.
    pub prs_open: usize,
}

/// The summed activity of every repo in the update, or `None` when none was measured.
pub fn activity_totals(u: &EngineeringUpdate) -> Option<ActivityTotals> {
    u.activity
        .iter()
        .flatten()
        .filter(|a| said(a.not_read.as_deref()).is_none())
        .fold(None, |total, a| {
            let t: ActivityTotals = total.unwrap_or_default();
            Some(ActivityTotals {
                commits: t.commits + a.commits,
                prs_merged: t.prs_merged + a.prs_merged,
                prs_open: t.prs_open + a.prs_open,
            })
        })
}

/// "Activity in the last N days", one line per repo.
fn push_activity(out: &mut Vec<String>, u: &EngineeringUpdate) {
    let days = u.period_days.unwrap_or(7);
    out.push(format!("## Activity in the last {}", counted(days, "day")));
    out.push(String::new());
    for a in u.activity.iter().flatten() {
        let repo = &a.repo;
        if let Some(why) = said(a.not_read.as_deref()) {
            out.push(format!("- **{repo}**: not read: {why}"));
            continue;
        }
        let gap = said(a.gap.as_deref())
            .map(|g| format!(" Could not read {g}"))
            .unwrap_or_default();
        if a.commits == 0 && a.prs_merged == 0 && a.prs_open == 0 {
            out.push(if gap.is_empty() {
                format!("- **{repo}**: no commits or pull requests in this period.")
            } else {
                format!("- **{repo}**:{gap}")
            });
            continue;
        }
        let merged = counted(a.prs_merged, "pull request");
        let prs = if a.prs_known {
            format!("{merged} merged, {} open", a.prs_open)
        } else {
            format!("{merged} merged (from merge commits)")
        };
        let es = if a.branches == 1 { "" } else { "es" };
        out.push(format!(
            "- **{repo}**: {} on {} branch{es}, {prs}, +{} / -{} lines in {}.{gap}",
            counted(a.commits, "commit"),
            a.branches,
            grouped(a.added),
            grouped(a.removed),
            counted(a.files, "file"),
        ));
    }
    out.push(String::new());
}

/// Renders the written update as markdown for `role`; `None` is the full view without a role's title and intro.
pub fn render_engineering_brief(u: &EngineeringUpdate, role: Option<BriefRole>) -> String {
    let v = View::of(role);
    let space = if v.label.is_empty() { "" } else { " " };
    let mut out = vec![
        format!("# {}{space}Engineering Update - {}", v.label, u.label),
        String::new(),
    ];
    if role.is_some() {
        out.push(format!("_{}_", v.intro));
        out.push(String::new());
    }
    // Only the sections this view shows are counted, and measured activity leads.
    let counts: Vec<String> = v
        .order
        .iter()
        .map(|&s| format!("{} {}", v.select(u, s).len(), s.title().to_lowercase()))
        .collect();
    let measured = activity_totals(u)
        .map(|t| {
            format!(
                "{} \u{b7} {} merged \u{b7} ",
                counted(t.commits, "commit"),
                counted(t.prs_merged, "PR")
            )
        })
        .unwrap_or_default();
    out.push(format!("> {measured}{}", counts.join(" \u{b7} ")));
    out.push(String::new());
    if u.activity.as_ref().is_some_and(|a| !a.is_empty()) {
        push_activity(&mut out, u);
    }
    for &s in v.order {
        push_section(&mut out, u, s, v);
    }
    if role == Some(BriefRole::Security) {
        out.push(render_compliance_section(u));
    }
    out.join("\n")
}

// ── TTS-ready podcast script ────────────────────────────────────────────────────────────────────────

/// One thing a host says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct PodcastTurn {
    /// Who.
    pub speaker: String,
    /// What, as speech reads it.
    pub text: String,
}

/// A two-host dialogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct PodcastScript {
    /// Its title.
    pub title: String,
    /// In order.
    pub turns: Vec<PodcastTurn>,
}

/// What an audio backend answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct PodcastResult {
    /// Which backend.
    pub backend_id: &'static str,
    /// The script it was given.
    pub script: PodcastScript,
    /// What it did.
    pub note: &'static str,
}

/// The answer with no audio backend configured: the script itself, so a report never fails for a missing cloud key.
pub fn script_only(script: PodcastScript) -> PodcastResult {
    PodcastResult {
        backend_id: "script-only",
        script,
        note: "script-only: no audio backend configured (NotebookLM/ElevenLabs/Podcastfy not wired)",
    }
}

const ANCHOR: &str = "Host";
const ANALYST: &str = "Engineer";

/// Makes text speakable: markdown and codes go, symbols become words or pauses, and the acronyms that mangle worst are
/// spelled out.
pub fn speakable(s: &str) -> String {
    static MARKDOWN: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
        [
            (pattern(r"```(?s:.)*?```"), " "),
            (pattern("`([^`]*)`"), "$1"),
            (pattern(r"\*\*?([^*]+)\*\*?"), "$1"),
            (pattern("[_~]"), " "),
        ]
    });
    static HEADING: LazyLock<Regex> = LazyLock::new(|| pattern(&format!("#{{1,6}}{WS}+")));
    static WORDS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
            (
                r"(?-u:\b)(?i-u:POA&M)(?-u:\b)".to_owned(),
                "plan of action and milestones",
            ),
            (r"(?-u:\b)AAR(?-u:\b)".to_owned(), "after-action report"),
            (r"(?-u:\b)TTS(?-u:\b)".to_owned(), "text to speech"),
            (r"(?-u:\b)STT(?-u:\b)".to_owned(), "speech to text"),
            (r"(?-u:\b)KG(?-u:\b)".to_owned(), "knowledge graph"),
            (
                r"(?-u:\b)CUI(?-u:\b)".to_owned(),
                "controlled unclassified information",
            ),
            (r"(?-u:\b)(?i-u:ADR)-[0-9]+(?-u:\b)".to_owned(), ""),
            (
                r"(?-u:\b)P-[A-Z]+(?:\.[A-Za-z0-9]+)*(?-u:\b)".to_owned(),
                "",
            ),
            (r"(?-u:\b)[A-Z]{2,}-[0-9]+(?-u:\b)".to_owned(), ""),
            (r"#[0-9]+(?-u:\b)".to_owned(), ""),
            (
                r"(?-u:\b)v?[0-9]+\.[0-9]+(?:\.[0-9]+)*(?-u:\b)".to_owned(),
                "",
            ),
            (format!("{WS}*[\u{b7}|\u{2022}]{WS}*"), ", "),
            (format!("{WS}*[\u{2192}\u{279c}]{WS}*"), " to "),
            (format!("{WS}*/{WS}*"), " "),
            ("&".to_owned(), " and "),
            (r"\+".to_owned(), " plus "),
            ("%".to_owned(), " percent"),
            (format!("\\({WS}*[,;/\u{b7}-]*{WS}*\\)"), ""),
            (format!("{WS}+([,.;:!?])"), "$1"),
        ]
        .into_iter()
        .map(|(p, to)| (pattern(&p), to))
        .collect()
    });
    static SPACES: LazyLock<Regex> = LazyLock::new(|| pattern(&format!("{WS}{{2,}}")));

    let t = MARKDOWN
        .iter()
        .fold(s.to_owned(), |t, (re, to)| replace(t, re, to));
    // Heading hashes go where a line starts.
    let t = HEADING
        .replace_all(&t, |m: &Captures<'_>| {
            let at = m.get(0).map_or(0, |all| all.start());
            if at == 0 || t[..at].ends_with(is_line_end) {
                String::new()
            } else {
                m[0].to_owned()
            }
        })
        .into_owned();
    let t = WORDS.iter().fold(t, |t, (re, to)| replace(t, re, to));
    // A space after `, . ; :` when something follows.
    let mut spaced = String::with_capacity(t.len());
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        spaced.push(c);
        if matches!(c, ',' | '.' | ';' | ':') && chars.peek().is_some_and(|&n| !is_js_ws(n)) {
            spaced.push(' ');
        }
    }
    let spaced = replace(spaced, &SPACES, " ");
    let mut out = js_trim(&spaced).to_owned();
    if !out.is_empty() && !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// The turns of a script, each made speakable.
#[derive(Debug, Default)]
struct Turns(Vec<PodcastTurn>);

impl Turns {
    fn say(&mut self, speaker: &str, text: &str) {
        self.0.push(PodcastTurn {
            speaker: speaker.to_owned(),
            text: speakable(text),
        });
    }
}

/// The welcome, the view's framing and what was measured. Returns whether nothing speaks against calling the cycle
/// quiet: no commits measured, and every repo read.
fn open_show(turns: &mut Turns, u: &EngineeringUpdate, role: Option<BriefRole>) -> bool {
    let v = View::of(role);
    let name = role_name(role);
    let angle = if role.is_some() {
        format!(", from a {} angle", name.to_lowercase())
    } else {
        String::new()
    };
    turns.say(
        ANCHOR,
        &format!(
            "Welcome to the {name} Engineering Update for {}. I'm here with our engineering lead to walk through where things stand{angle}.",
            u.label
        ),
    );
    if role.is_some() {
        turns.say(ANALYST, v.intro);
    }
    // What git measured leads, so the audio never calls a busy period quiet.
    let act = activity_totals(u);
    if let Some(t) = act.filter(|t| t.commits > 0 || t.prs_merged > 0) {
        let open = if t.prs_open > 0 {
            format!(", with {} still open", t.prs_open)
        } else {
            String::new()
        };
        turns.say(
            ANALYST,
            &format!(
                "In the last {} days: {} and {} merged{open}.",
                u.period_days.unwrap_or(7),
                counted(t.commits, "commit"),
                counted(t.prs_merged, "pull request"),
            ),
        );
    }
    let unread: Vec<&str> = u
        .activity
        .iter()
        .flatten()
        .filter(|a| said(a.not_read.as_deref()).is_some() || said(a.gap.as_deref()).is_some())
        .map(|a| a.repo.as_str())
        .collect();
    if !unread.is_empty() {
        turns.say(
            ANALYST,
            &format!(
                "This update does not cover all of {}: LUCID could not read it.",
                unread.join(", ")
            ),
        );
    }
    act.is_none_or(|t| t.commits == 0) && unread.is_empty()
}

/// Whom the script names; without a role it is the Executive update.
const fn role_name(role: Option<BriefRole>) -> &'static str {
    match role {
        None => EXECUTIVE.label,
        Some(_) => View::of(role).label,
    }
}

/// Builds the two-host dialogue: it leads with what shipped and lands on the decisions.
pub fn build_podcast_script(u: &EngineeringUpdate, role: Option<BriefRole>) -> PodcastScript {
    let v = View::of(role);
    let name = role_name(role);
    let mut turns = Turns::default();
    let quiet = open_show(&mut turns, u, role);

    let shows = |s: Section| v.order.contains(&s);
    // The titles of a section the view shows, `max` of them; `None` when it has nothing to say.
    let list = |section: Section, max: usize| {
        let items = v.select(u, section);
        let titles: Vec<String> = items
            .iter()
            .take(max)
            .map(|i| {
                if v.plain {
                    strip_code(&i.title)
                } else {
                    i.title.clone()
                }
            })
            .collect();
        (shows(section) && !items.is_empty()).then(|| titles.join("; "))
    };

    if let Some(shipped) = list(Section::Shipped, 4) {
        turns.say(
            ANALYST,
            &format!("The headline is what shipped: {shipped}."),
        );
        turns.say(
            ANCHOR,
            if shows(Section::Dependencies) {
                "Good momentum. What's holding the weight underneath all that?"
            } else {
                "Good momentum."
            },
        );
    } else if shows(Section::Shipped) && quiet {
        turns.say(
            ANALYST,
            "Quiet cycle on shipping, so let's focus on what's coming.",
        );
    }
    if let Some(dependencies) = list(Section::Dependencies, 4) {
        turns.say(
            ANALYST,
            &format!(
                "On load-bearing dependencies: {dependencies}. If any of those move, the work stacked on them moves with it."
            ),
        );
    }
    if let Some(debt) = list(Section::Debt, 4) {
        turns.say(ANCHOR, "Let's be honest about the debt.");
        turns.say(
            ANALYST,
            &format!(
                "Tech debt we're carrying forward: {debt}. None of it is on fire, but it's the interest we'll pay later."
            ),
        );
    }
    if let Some(decisions) = list(Section::Decisions, 5) {
        turns.say(ANCHOR, "So what needs a decision?");
        turns.say(
            ANALYST,
            &format!(
                "The open calls are: {decisions}. Those are the forks where leadership input changes the next increment."
            ),
        );
    }
    if let Some(risks) = list(Section::Risks, 4) {
        turns.say(ANCHOR, "Anything that should worry us?");
        let kind = if role == Some(BriefRole::Security) {
            "Security risks"
        } else {
            "Risks"
        };
        turns.say(ANALYST, &format!("{kind} to flag: {risks}."));
    }
    turns.say(
        ANCHOR,
        &format!(
            "That's the {} update. We'll check back next cycle.",
            name.to_lowercase()
        ),
    );
    PodcastScript {
        title: format!("{name} Engineering Update - {}", u.label),
        turns: turns.0,
    }
}

/// A script as readable text.
pub fn render_script(s: &PodcastScript) -> String {
    let mut out = vec![format!("# {}", s.title), String::new()];
    out.extend(
        s.turns
            .iter()
            .map(|t| format!("**{}:** {}", t.speaker, t.text)),
    );
    out.join("\n")
}
