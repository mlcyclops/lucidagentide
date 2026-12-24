// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lane transcript model, DOM-free (port of `desktop/renderer/lane_transcript.ts`, the chip half of
//! `answer_chips.ts`, `tool_describe.ts`, `humanMs` of `turn_progress.ts`, and the seed half of `lane_view.ts`).
//! Tool rows and turns carry stable ids; the chevron's `open` flag lives on the row so a repaint keeps it.

use lucid_ui_kit::widgets::linediff::{
    DiffKind, DiffStat, PatchLineType, diff_stat, line_diff, patch_line_type, patch_stat,
};
use serde_json::Value as Json;

use super::super::model::dock::{self, Role, SeedRecord, SeedTool};

/// `LANE_INPUT_CAP`: a command shown in a drilldown, in characters.
pub(crate) const LANE_INPUT_CAP: usize = 4 * 1024;
/// `LANE_DIFF_ROWS_CAP`: diff rows shown in a drilldown.
pub(crate) const LANE_DIFF_ROWS_CAP: usize = 400;
/// `CHIP_DETAIL_MAX` in `answer_chips.ts`.
const CHIP_DETAIL_MAX: usize = 64;

/// A tool's authored code (`LaneToolCode`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolCode {
    /// File path.
    pub(crate) path: String,
    /// A written file's content.
    pub(crate) content: Option<String>,
    /// Old text of an edit.
    pub(crate) old_text: Option<String>,
    /// New text of an edit.
    pub(crate) new_text: Option<String>,
    /// An omp hashline patch.
    pub(crate) patch: Option<String>,
}

/// Where a tool call stands: a record says how it settled (`ok`), the stream also that it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolStatus {
    /// Running.
    Open,
    /// Finished.
    Done,
    /// Failed.
    Failed,
}

/// One tool call in a lane transcript (`LaneToolRow`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolRow {
    /// Minted id, stable for the card's life.
    pub(crate) id: String,
    /// Tool name.
    pub(crate) name: String,
    /// Tool title.
    pub(crate) detail: String,
    /// Authored code.
    pub(crate) code: Option<ToolCode>,
    /// The bounded command the engine carries.
    pub(crate) input: Option<String>,
    /// The agent's own intent line.
    pub(crate) intent: Option<String>,
    /// Settle state; `None` for a row with no call id.
    pub(crate) status: Option<ToolStatus>,
    /// Run length, ms.
    pub(crate) elapsed_ms: Option<u64>,
    /// The chevron is open.
    pub(crate) open: bool,
    /// The glance line and doing line, built once when the row is seeded (rows never change after).
    pub(crate) glance: Option<(Chip, String)>,
    /// The drilldown, built the first time the chevron opens.
    pub(crate) body: Option<ChipBody>,
}

/// One settled turn (`LaneTurnRow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TurnRow {
    /// Minted id.
    pub(crate) id: String,
    /// Role.
    pub(crate) role: Role,
    /// Text (markdown for a reply).
    pub(crate) text: String,
    /// Thinking, trimmed; `None` when blank.
    pub(crate) thinking: Option<String>,
    /// Tool calls, in order.
    pub(crate) tools: Vec<ToolRow>,
    /// Error the turn ended with.
    pub(crate) error: Option<String>,
    /// Count of images pasted onto a user turn (the record carries none; kept for the copy text).
    pub(crate) images: usize,
}

/// A chip kind (`ChipKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChipKind {
    /// Read a file.
    Read,
    /// Search.
    Search,
    /// Edit.
    Edit,
    /// Write.
    Write,
    /// Run a command.
    Run,
    /// Fetch.
    Fetch,
    /// Delegate.
    Task,
    /// Anything else.
    Other,
}

impl ChipKind {
    /// `VERB_BY_KIND`.
    fn verb(self) -> &'static str {
        match self {
            Self::Read => "Reading",
            Self::Search => "Searching",
            Self::Edit => "Editing",
            Self::Write => "Writing",
            Self::Run => "Running",
            Self::Fetch => "Fetching",
            Self::Task => "Delegating",
            Self::Other => "Working with",
        }
    }

    /// `NOUN_BY_KIND`.
    fn noun(self) -> &'static str {
        match self {
            Self::Read | Self::Edit | Self::Write => "a file",
            Self::Search => "the workspace",
            Self::Run => "a shell command",
            Self::Fetch => "a web resource",
            Self::Task => "to subagents",
            Self::Other => "a tool",
        }
    }
}

/// `classifyTool`: order matters, edit and write win before read and search.
pub(crate) fn classify_tool(name: &str) -> ChipKind {
    let n = name.to_lowercase();
    let any = |ws: &[&str]| ws.iter().any(|w| n.contains(w));
    if any(&["edit", "patch", "apply"]) {
        ChipKind::Edit
    } else if any(&["write", "notebook", "create"]) {
        ChipKind::Write
    } else if any(&["read", "grep", "glob", "search", "find", "list"]) || n.starts_with("ls") {
        if n.contains("read") {
            ChipKind::Read
        } else {
            ChipKind::Search
        }
    } else if any(&["bash", "shell", "run", "exec", "command", "eval"]) {
        ChipKind::Run
    } else if any(&["fetch", "web", "http", "browse"]) {
        ChipKind::Fetch
    } else if any(&["task", "agent", "subagent", "delegate"]) {
        ChipKind::Task
    } else {
        ChipKind::Other
    }
}

/// Whitespace folded to single spaces and trimmed.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn filled(s: Option<&str>) -> bool {
    s.is_some_and(|s| !s.trim().is_empty())
}

/// Non-phantom line count.
fn count_lines(s: &str) -> usize {
    let t = s.strip_suffix('\n').unwrap_or(s);
    if t.is_empty() {
        0
    } else {
        t.split('\n').count()
    }
}

/// The chip's glance line (`laneChip`, built on `toolChip`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chip {
    /// Kind, for the icon.
    pub(crate) kind: ChipKind,
    /// The tool word.
    pub(crate) k: String,
    /// Compact detail, at most 64 characters.
    pub(crate) detail: String,
    /// `+add -del`, for authored code.
    pub(crate) diffstat: Option<DiffStat>,
    /// The call failed.
    pub(crate) failed: bool,
    /// A chevron opens onto something.
    pub(crate) has_body: bool,
}

fn chip_diffstat(c: Option<&ToolCode>) -> Option<DiffStat> {
    let c = c?;
    if let Some(p) = &c.patch {
        return Some(patch_stat(p));
    }
    if let Some(t) = &c.content {
        let mut s = DiffStat::default();
        s.add = count_lines(t);
        return Some(s);
    }
    if c.old_text.is_some() || c.new_text.is_some() {
        let old = c.old_text.as_deref().unwrap_or("");
        let new = c.new_text.as_deref().unwrap_or("");
        return Some(diff_stat(&line_diff(old, new)));
    }
    None
}

/// `laneChip`.
pub(crate) fn lane_chip(t: &ToolRow) -> Chip {
    let raw = one_line(&t.detail);
    // Deliberate: counted in chars; the TS counts UTF-16 units.
    let detail = if raw.chars().count() > CHIP_DETAIL_MAX {
        let cut: String = raw.chars().take(CHIP_DETAIL_MAX - 1).collect();
        format!("{}\u{2026}", cut.trim_end())
    } else {
        raw
    };
    let k = t.name.trim();
    Chip {
        kind: classify_tool(&t.name),
        k: if k.is_empty() {
            "tool".into()
        } else {
            k.into()
        },
        detail,
        diffstat: chip_diffstat(t.code.as_ref()),
        failed: t.status == Some(ToolStatus::Failed),
        has_body: body_kind(t).is_some(),
    }
}

/// `SUBJECT_KEYS`.
const SUBJECT_KEYS: [&str; 7] = [
    "path",
    "file_path",
    "url",
    "command",
    "pattern",
    "query",
    "name",
];

/// `firstArgLine`.
fn first_arg_line(input: Option<&str>) -> String {
    let raw = input.unwrap_or("").trim();
    let mut t = raw
        .split('\n')
        .find(|l| !l.trim().is_empty())
        .map_or("", str::trim)
        .to_owned();
    if raw.starts_with('{') {
        t = serde_json::from_str::<Json>(raw)
            .ok()
            .and_then(|o| {
                SUBJECT_KEYS.iter().find_map(|k| {
                    o.get(k)
                        .and_then(Json::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.trim().lines().next().unwrap_or("").to_owned())
                })
            })
            .unwrap_or_default();
    }
    if t.chars().count() > 96 {
        format!("{}\u{2026}", t.chars().take(95).collect::<String>())
    } else {
        t
    }
}

/// `laneToolDoing` (`describeTool(...).doing`): the intent, a prose title, or a sentence from the kind.
pub(crate) fn lane_tool_doing(t: &ToolRow) -> String {
    let kind = classify_tool(&t.name);
    let verb = kind.verb();
    if let Some(i) = t.intent.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
        return i.to_owned();
    }
    let title = t.detail.trim();
    let bare = title.to_lowercase() == t.name.trim().to_lowercase();
    if !title.is_empty() && !bare && title.contains(char::is_whitespace) {
        return title.to_owned();
    }
    let path = t.code.as_ref().map_or("", |c| c.path.trim());
    let subject = if path.is_empty() {
        first_arg_line(t.input.as_deref())
    } else {
        path.to_owned()
    };
    if subject.is_empty() {
        format!("{verb} {}", kind.noun())
    } else {
        format!("{verb} {subject}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyKind {
    Diff,
    Input,
    Detail,
}

/// `codeSource`: patch, then content, then an old/new pair.
fn has_code(c: Option<&ToolCode>) -> bool {
    c.is_some_and(|c| {
        filled(c.patch.as_deref())
            || filled(c.content.as_deref())
            || filled(c.old_text.as_deref())
            || filled(c.new_text.as_deref())
    })
}

fn body_title(t: &ToolRow) -> String {
    let d = one_line(&t.detail);
    if d.is_empty() { one_line(&t.name) } else { d }
}

/// `bodyKind`: the one decision behind `has_body` and [`lane_chip_body`].
fn body_kind(t: &ToolRow) -> Option<BodyKind> {
    if has_code(t.code.as_ref()) {
        Some(BodyKind::Diff)
    } else if filled(t.input.as_deref()) {
        Some(BodyKind::Input)
    } else if !body_title(t).is_empty() {
        Some(BodyKind::Detail)
    } else {
        None
    }
}

/// One drilldown diff row, owned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Add, del or ctx.
    pub(crate) kind: DiffKind,
    /// The line.
    pub(crate) text: String,
}

/// The chevron drilldown (`LaneChipBody`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChipBody {
    /// Authored code as rows.
    Diff(Vec<Row>),
    /// The command, verbatim.
    Input(String),
    /// The tool title.
    Detail(String),
}

fn code_rows(c: &ToolCode) -> Vec<Row> {
    let own = |rows: Vec<lucid_ui_kit::widgets::linediff::DiffRow<'_>>| {
        rows.into_iter()
            .map(|r| Row {
                kind: r.kind,
                text: r.text.to_owned(),
            })
            .collect()
    };
    if let Some(p) = c.patch.as_deref().filter(|p| !p.trim().is_empty()) {
        let body = p.strip_suffix('\n').unwrap_or(p);
        return body
            .split('\n')
            .map(|l| Row {
                kind: match patch_line_type(l) {
                    PatchLineType::Add => DiffKind::Add,
                    PatchLineType::Del => DiffKind::Del,
                    _ => DiffKind::Ctx,
                },
                text: l.to_owned(),
            })
            .collect();
    }
    if let Some(t) = c.content.as_deref().filter(|t| !t.trim().is_empty()) {
        return own(line_diff("", t));
    }
    own(line_diff(
        c.old_text.as_deref().unwrap_or(""),
        c.new_text.as_deref().unwrap_or(""),
    ))
}

/// `capRows`: the cap keeps exactly [`LANE_DIFF_ROWS_CAP`] rows and spends the last on what it dropped.
fn cap_rows(mut rows: Vec<Row>) -> Vec<Row> {
    let total = rows.len();
    if total <= LANE_DIFF_ROWS_CAP {
        return rows;
    }
    rows.truncate(LANE_DIFF_ROWS_CAP - 1);
    rows.push(Row {
        kind: DiffKind::Ctx,
        text: format!(
            "[truncated: {} more rows not shown, an agent card caps a diff at {LANE_DIFF_ROWS_CAP} rows]",
            total - (LANE_DIFF_ROWS_CAP - 1)
        ),
    });
    rows
}

/// `capInput`: clipped visibly.
fn cap_input(input: &str) -> String {
    let v = input.trim();
    let n = v.chars().count();
    if n <= LANE_INPUT_CAP {
        return v.to_owned();
    }
    let head: String = v.chars().take(LANE_INPUT_CAP).collect();
    format!(
        "{head}\n[truncated: {} more characters not shown, an agent card caps an input at {LANE_INPUT_CAP} characters]",
        n - LANE_INPUT_CAP
    )
}

/// `laneChipBody`: code over input over the title; `None` only when there is nothing to reveal.
pub(crate) fn lane_chip_body(t: &ToolRow) -> Option<ChipBody> {
    Some(match body_kind(t)? {
        BodyKind::Diff => {
            ChipBody::Diff(cap_rows(t.code.as_ref().map(code_rows).unwrap_or_default()))
        }
        BodyKind::Input => ChipBody::Input(cap_input(t.input.as_deref().unwrap_or(""))),
        BodyKind::Detail => ChipBody::Detail(body_title(t)),
    })
}

fn indent(s: &str) -> String {
    s.split('\n')
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                format!("  {l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn diff_line(r: &Row) -> String {
    match r.kind {
        DiffKind::Add if !r.text.starts_with('+') => format!("  +{}", r.text),
        DiffKind::Del if !r.text.starts_with(['-', '\u{2212}']) => format!("  -{}", r.text),
        _ => format!("  {}", r.text),
    }
}

fn tool_copy_text(t: &ToolRow) -> String {
    let detail = one_line(&t.detail);
    let name = one_line(&t.name);
    let mut head = format!("[ran: {}]", if name.is_empty() { "tool" } else { &name });
    if !detail.is_empty() {
        head.push(' ');
        head.push_str(&detail);
    }
    match lane_chip_body(t) {
        Some(ChipBody::Diff(rows)) => {
            let body: Vec<String> = rows.iter().map(diff_line).collect();
            format!("{head}\n{}", body.join("\n"))
        }
        Some(ChipBody::Input(s)) => format!("{head}\n{}", indent(&s)),
        _ => head,
    }
}

fn turn_blocks(
    text: &str,
    thinking: Option<&str>,
    tools: &[ToolRow],
    error: Option<&str>,
    images: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(th) = thinking.filter(|t| !t.trim().is_empty()) {
        out.push(format!("[thinking]\n{}", indent(th.trim())));
    }
    out.extend(tools.iter().map(tool_copy_text));
    if !text.trim().is_empty() {
        out.push(text.trim().to_owned());
    }
    if images > 0 {
        out.push(format!(
            "[{images} image{} attached]",
            if images == 1 { "" } else { "s" }
        ));
    }
    if let Some(e) = error.filter(|e| !e.trim().is_empty()) {
        out.push(format!("[error] {}", one_line(e)));
    }
    out
}

/// `turnCopyText`: one turn as plain text; an empty turn is "".
pub(crate) fn turn_copy_text(t: &TurnRow) -> String {
    let blocks = turn_blocks(
        &t.text,
        t.thinking.as_deref(),
        &t.tools,
        t.error.as_deref(),
        t.images,
    );
    if blocks.is_empty() {
        return String::new();
    }
    format!("[{}]\n{}", t.role.as_str(), blocks.join("\n"))
}

/// `turnReplyText`: an answer copies its reply as written; anything else as [`turn_copy_text`].
pub(crate) fn turn_reply_text(t: &TurnRow) -> String {
    if t.role == Role::Assistant && !t.text.trim().is_empty() {
        t.text.trim().to_owned()
    } else {
        turn_copy_text(t)
    }
}

/// `transcriptCopyText` with no live block: the lane record holds settled turns only (see `mod.rs`).
pub(crate) fn transcript_copy_text(turns: &[TurnRow]) -> String {
    turns
        .iter()
        .map(turn_copy_text)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `humanMs`.
pub(crate) fn human_ms(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    if s < 60 {
        return format!("{s} s");
    }
    let (m, rs) = (s / 60, s % 60);
    if m < 60 {
        return if rs > 0 {
            format!("{m} m {rs} s")
        } else {
            format!("{m} m")
        };
    }
    format!("{} h {} m", m / 60, m % 60)
}

/// One transcript record with its rich parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    /// What the dock rules read.
    pub(crate) seed: SeedRecord,
    /// Thinking.
    pub(crate) thinking: Option<String>,
    /// Tool rows (ids not minted yet).
    pub(crate) tools: Vec<ToolRow>,
}

fn opt_str(v: &Json, k: &str) -> Option<String> {
    v.get(k).and_then(Json::as_str).map(str::to_owned)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a ms length; `as` saturates and maps NaN to 0"
)]
fn opt_ms(v: &Json, k: &str) -> Option<u64> {
    v.get(k)
        .and_then(Json::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n as u64)
}

pub(super) fn tool_of(v: &Json) -> ToolRow {
    ToolRow {
        name: opt_str(v, "name").unwrap_or_default(),
        detail: opt_str(v, "detail").unwrap_or_default(),
        code: v.get("code").filter(|c| c.is_object()).map(|c| ToolCode {
            path: opt_str(c, "path").unwrap_or_default(),
            content: opt_str(c, "content"),
            old_text: opt_str(c, "oldText"),
            new_text: opt_str(c, "newText"),
            patch: opt_str(c, "patch"),
        }),
        input: opt_str(v, "input").filter(|s| !s.is_empty()),
        intent: opt_str(v, "intent").filter(|s| !s.is_empty()),
        status: v.get("ok").and_then(Json::as_bool).map(|ok| {
            if ok {
                ToolStatus::Done
            } else {
                ToolStatus::Failed
            }
        }),
        elapsed_ms: opt_ms(v, "elapsedMs"),
        ..ToolRow::default()
    }
}

/// Parses a `GET /api/fleet/transcript` reply (`{ ok, data: { turns } }`); `None` when not `ok`.
pub(crate) fn parse_transcript(body: &str) -> Option<Vec<Record>> {
    let v: Json = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    let turns = v.get("data")?.get("turns")?.as_array()?;
    Some(
        turns
            .iter()
            .map(|t| {
                let tools: Vec<ToolRow> = t
                    .get("tools")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .map(tool_of)
                    .collect();
                Record {
                    seed: SeedRecord {
                        role: if t.get("role").and_then(Json::as_str) == Some("user") {
                            Role::User
                        } else {
                            Role::Assistant
                        },
                        text: opt_str(t, "text").unwrap_or_default(),
                        tools: tools
                            .iter()
                            .map(|r| SeedTool {
                                name: r.name.clone(),
                                detail: r.detail.clone(),
                            })
                            .collect(),
                        error: opt_str(t, "error").filter(|e| !e.is_empty()),
                    },
                    thinking: opt_str(t, "thinking"),
                    tools,
                }
            })
            .collect(),
    )
}

/// A lane's transcript as a card holds it (`LaneLog`, settled half).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LaneLog {
    /// Settled turns.
    pub(crate) turns: Vec<TurnRow>,
    /// The id counter; never reset while the lane lives.
    seq: u64,
}

impl LaneLog {
    pub(super) fn next_id(&mut self, prefix: &str) -> String {
        self.seq += 1;
        format!("{prefix}{}", self.seq)
    }

    /// `applySeed`: appends the records the card does not show yet (`seedTail`). A log that matches none of
    /// them takes none: a gap beats a duplicate.
    pub(crate) fn apply_seed(&mut self, records: &[Record]) {
        let local: Vec<dock::CardTurn> = self
            .turns
            .iter()
            .map(|t| dock::CardTurn {
                role: t.role,
                text: t.text.clone(),
                partial: false,
            })
            .collect();
        let seeds: Vec<SeedRecord> = records.iter().map(|r| r.seed.clone()).collect();
        let Some(from) = dock::seed_tail(&local, &seeds) else {
            return;
        };
        for r in records.iter().skip(from) {
            let thinking = r
                .thinking
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty());
            if dock::turn_key(r.seed.role, &r.seed.text).is_none()
                && r.seed.error.is_none()
                && r.tools.is_empty()
                && thinking.is_none()
            {
                continue;
            }
            let tools = r
                .tools
                .iter()
                .map(|t| ToolRow {
                    id: self.next_id("c"),
                    glance: Some((lane_chip(t), lane_tool_doing(t))),
                    ..t.clone()
                })
                .collect();
            let id = self.next_id("t");
            self.turns.push(TurnRow {
                id,
                role: r.seed.role,
                text: dock::seed_text(&r.seed),
                thinking: thinking.map(str::to_owned),
                tools,
                error: r.seed.error.clone(),
                images: 0,
            });
        }
    }

    /// `findTool` + `toggleLaneChip`: flips the chevron on the record so a repaint keeps it.
    pub(crate) fn toggle_chip(&mut self, id: &str) {
        if let Some(t) = self
            .turns
            .iter_mut()
            .flat_map(|t| t.tools.iter_mut())
            .find(|t| t.id == id)
        {
            t.open = !t.open;
            if t.open && t.body.is_none() {
                t.body = lane_chip_body(t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, detail: &str) -> ToolRow {
        ToolRow {
            id: "c1".into(),
            name: name.into(),
            detail: detail.into(),
            ..ToolRow::default()
        }
    }

    fn turn(role: Role, text: &str, tools: Vec<ToolRow>) -> TurnRow {
        TurnRow {
            id: "t1".into(),
            role,
            text: text.into(),
            thinking: None,
            tools,
            error: None,
            images: 0,
        }
    }

    fn read_tool() -> ToolRow {
        ToolRow {
            input: Some("read app.ts:1-40".into()),
            ..row("read", "app.ts")
        }
    }

    fn edit_tool() -> ToolRow {
        ToolRow {
            code: Some(ToolCode {
                path: "app.ts".into(),
                old_text: Some("old line".into()),
                new_text: Some("new line".into()),
                ..ToolCode::default()
            }),
            ..row("edit", "app.ts")
        }
    }

    #[test]
    fn chip_kinds_and_diffstat() {
        let w = ToolRow {
            code: Some(ToolCode {
                path: "a.ts".into(),
                content: Some("a\nb\n".into()),
                ..ToolCode::default()
            }),
            ..row("write", "a.ts")
        };
        let c = lane_chip(&w);
        assert_eq!(c.kind, ChipKind::Write);
        assert_eq!(c.diffstat.map(|d| (d.add, d.del)), Some((2, 0)));
        let b = lane_chip(&row("bash", "ls"));
        assert_eq!((b.kind, b.diffstat), (ChipKind::Run, None));
        assert_eq!(classify_tool("ls"), ChipKind::Search);
        assert_eq!(classify_tool("read_file"), ChipKind::Read);
    }

    #[test]
    fn body_kinds() {
        assert!(lane_chip_body(&row("", "")).is_none());
        assert!(!lane_chip(&row("", "")).has_body);
        assert_eq!(
            lane_chip_body(&row("task", "")),
            Some(ChipBody::Detail("task".into()))
        );
        let both = ToolRow {
            input: Some("  x  ".into()),
            ..row("bash", "t")
        };
        assert_eq!(lane_chip_body(&both), Some(ChipBody::Input("x".into())));
        let p = ToolRow {
            code: Some(ToolCode {
                patch: Some("[a.ts#1A2B]\n+added\n".into()),
                ..ToolCode::default()
            }),
            ..row("edit", "a.ts")
        };
        let Some(ChipBody::Diff(rows)) = lane_chip_body(&p) else {
            panic!("diff")
        };
        assert_eq!(rows.len(), 2, "no phantom row");
        assert_eq!(rows[0].kind, DiffKind::Ctx, "a header is ctx");
    }

    #[test]
    fn caps_are_visible() {
        let content = "l\n".repeat(1000);
        let big = ToolRow {
            code: Some(ToolCode {
                content: Some(content),
                ..ToolCode::default()
            }),
            ..row("write", "f")
        };
        let Some(ChipBody::Diff(rows)) = lane_chip_body(&big) else {
            panic!("diff")
        };
        assert_eq!(rows.len(), LANE_DIFF_ROWS_CAP);
        assert!(
            rows[LANE_DIFF_ROWS_CAP - 1]
                .text
                .starts_with("[truncated: 601 more rows")
        );
        let long = ToolRow {
            input: Some("x".repeat(10 * 1024)),
            ..row("bash", "b")
        };
        let Some(ChipBody::Input(s)) = lane_chip_body(&long) else {
            panic!("input")
        };
        assert!(s.ends_with("[truncated: 6144 more characters not shown, an agent card caps an input at 4096 characters]"));
    }

    #[test]
    fn copy_texts_like_ts() {
        let t = turn(Role::Assistant, "Read it.", vec![read_tool()]);
        assert_eq!(
            turn_copy_text(&t),
            "[assistant]\n[ran: read] app.ts\n  read app.ts:1-40\nRead it."
        );
        let e = turn(Role::Assistant, "", vec![edit_tool()]);
        assert_eq!(
            turn_copy_text(&e),
            "[assistant]\n[ran: edit] app.ts\n  -old line\n  +new line"
        );
        assert_eq!(
            turn_copy_text(&turn(
                Role::Assistant,
                "",
                vec![row("task", "spawn 3 agents")]
            )),
            "[assistant]\n[ran: task] spawn 3 agents"
        );
        assert_eq!(turn_copy_text(&turn(Role::User, "", vec![])), "");
        let mut err = turn(Role::Assistant, "Failed.", vec![]);
        err.thinking = Some("weighing\noptions".into());
        err.error = Some("provider closed the stream".into());
        assert_eq!(
            turn_copy_text(&err),
            "[assistant]\n[thinking]\n  weighing\n  options\nFailed.\n[error] provider closed the stream"
        );
        let mut img = turn(Role::User, "Look at this", vec![]);
        img.images = 1;
        assert_eq!(
            turn_copy_text(&img),
            "[user]\nLook at this\n[1 image attached]"
        );
        let all = transcript_copy_text(&[
            turn(Role::User, "Refactor the loader.", vec![]),
            turn(Role::Assistant, "Done.", vec![read_tool(), edit_tool()]),
        ]);
        assert_eq!(
            all,
            "[user]\nRefactor the loader.\n\n[assistant]\n[ran: read] app.ts\n  read app.ts:1-40\n[ran: edit] app.ts\n  -old line\n  +new line\nDone."
        );
        assert_eq!(transcript_copy_text(&[]), "");
        let table = "| Time | Section |\n|---|---|\n| 0:00 | Office |";
        let r = turn(Role::Assistant, &format!("\n{table}\n"), vec![read_tool()]);
        assert_eq!(turn_reply_text(&r), table);
        let p = turn(Role::User, "do it", vec![]);
        assert_eq!(turn_reply_text(&p), turn_copy_text(&p));
    }

    #[test]
    fn doing_line() {
        let i = ToolRow {
            intent: Some("Running the lane tests".into()),
            ..row("run", "bun test")
        };
        assert_eq!(lane_tool_doing(&i), "Running the lane tests");
        let c = ToolRow {
            input: Some("bun test desktop".into()),
            ..row("execute", "execute")
        };
        assert_eq!(lane_tool_doing(&c), "Running bun test desktop");
        let j = ToolRow {
            input: Some(r#"{"path":"a.ts"}"#.into()),
            ..row("read", "read")
        };
        assert_eq!(lane_tool_doing(&j), "Reading a.ts");
        assert_eq!(lane_tool_doing(&row("zzz", "")), "Working with a tool");
    }

    #[test]
    fn human_ms_like_ts() {
        assert_eq!(human_ms(400), "0 s");
        assert_eq!(human_ms(42_000), "42 s");
        assert_eq!(human_ms(120_000), "2 m");
        assert_eq!(human_ms(125_000), "2 m 5 s");
        assert_eq!(human_ms(3_725_000), "1 h 2 m");
    }

    #[test]
    fn seed_appends_only_new_records() {
        let body = r#"{"ok":true,"data":{"turns":[
            {"role":"user","text":"go"},
            {"role":"assistant","text":"[ran: ls]\nok","tools":[{"name":"bash","detail":"ls","ok":true,"elapsedMs":1200}]},
            {"role":"assistant","text":"","error":"boom"}]}}"#;
        let recs = parse_transcript(body).expect("ok");
        let mut log = LaneLog::default();
        log.apply_seed(&recs);
        assert_eq!(log.turns.len(), 3);
        assert_eq!(log.turns[1].text, "ok", "the [ran:] line went to a chip");
        assert_eq!(log.turns[1].tools[0].status, Some(ToolStatus::Done));
        log.apply_seed(&recs);
        assert_eq!(log.turns.len(), 3, "nothing painted twice");
        let id = log.turns[1].tools[0].id.clone();
        log.toggle_chip(&id);
        assert!(log.turns[1].tools[0].open);
        assert!(parse_transcript(r#"{"ok":false}"#).is_none());
    }
}
