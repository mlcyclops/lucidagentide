// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Settled answer shaping: section split (`answer_sections.ts`, P-CHAT.A) and inline tool chips
//! (`answer_chips.ts`, P-CHAT.B). Pure, no egui. Offsets are byte offsets into the answer text.

use lucid_ui_kit::widgets::linediff::{diff_stat, line_diff, patch_stat};

// ---- sections -----------------------------------------------------------------------------------

/// One collapsible section of a settled answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnswerSection {
    /// Heading text, or `None` for the intro / an hr-delimited block.
    pub title: Option<String>,
    /// Heading level 1..=3, or 0 for a title-less block.
    pub level: u8,
    /// Markdown body (heading line excluded), trimmed.
    pub body: String,
}

fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

fn is_hr(line: &str) -> bool {
    let t = line.trim_end();
    ['-', '\u{2500}', '*', '_']
        .iter()
        .any(|&c| t.chars().count() >= 3 && t.chars().all(|x| x == c))
}

/// `\s*#*\s*$`
fn heading_tail(s: &str) -> bool {
    s.trim_start().trim_start_matches('#').trim().is_empty()
}

/// `^(#{1,3})\s+(.+?)\s*#*\s*$` with regex backtracking semantics: (level, trimmed title).
fn heading(line: &str) -> Option<(u8, String)> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if hashes == 0 {
        return None;
    }
    // `#{1,3}` may take fewer than all leading hashes, but then `\s+` would see a `#`: so 1..=3 only.
    if hashes > 3 {
        return None;
    }
    let s = &line[hashes..];
    let ws: Vec<usize> = s
        .char_indices()
        .take_while(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .collect();
    // Greedy `\s+` first, then give back whitespace.
    for &p in ws.iter().rev() {
        let body = &s[p..];
        for (i, c) in body.char_indices() {
            let end = i + c.len_utf8();
            if heading_tail(&body[end..]) {
                // Quirk kept: a title like `C#` loses its trailing `#` ("## C#" -> "C").
                return Some((
                    u8::try_from(hashes).unwrap_or(3),
                    body[..end].trim().to_owned(),
                ));
            }
        }
    }
    None
}

/// Split finished answer markdown into ordered sections on `#`..`###` headings and horizontal rules,
/// fence-aware. One section means "render as-is" (see [`should_sectionize`]).
#[must_use]
pub fn sectionize_answer(md: &str) -> Vec<AnswerSection> {
    let text = md.replace("\r\n", "\n");
    let mut out = Vec::new();
    let mut cur: (Option<String>, u8) = (None, 0);
    let mut buf: Vec<&str> = Vec::new();
    let mut in_fence = false;
    let flush = |out: &mut Vec<AnswerSection>, cur: &(Option<String>, u8), buf: &mut Vec<&str>| {
        let body = buf.join("\n").trim().to_owned();
        // Quirk kept: an empty-string title counts as no title (JS truthiness).
        if !body.is_empty() || cur.0.as_deref().is_some_and(|t| !t.is_empty()) {
            out.push(AnswerSection {
                title: cur.0.clone(),
                level: cur.1,
                body,
            });
        }
        buf.clear();
    };
    for line in text.split('\n') {
        if is_fence(line) {
            in_fence = !in_fence;
            buf.push(line);
            continue;
        }
        if in_fence {
            buf.push(line);
            continue;
        }
        if let Some((level, title)) = heading(line) {
            flush(&mut out, &cur, &mut buf);
            cur = (Some(title), level);
            continue;
        }
        if is_hr(line) {
            flush(&mut out, &cur, &mut buf);
            cur = (None, 0);
            continue;
        }
        buf.push(line);
    }
    flush(&mut out, &cur, &mut buf);
    out
}

/// True when the answer has structure worth an accordion: more than one section, one with a heading.
#[must_use]
pub fn should_sectionize(sections: &[AnswerSection]) -> bool {
    sections.len() > 1 && sections.iter().any(|s| s.title.is_some())
}

// ---- chips --------------------------------------------------------------------------------------

/// A tool step's authored code, enough to size a diffstat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChipCode {
    /// The file it is for.
    pub path: Option<String>,
    /// Written file content (all adds).
    pub content: Option<String>,
    /// Edit old text.
    pub old_text: Option<String>,
    /// Edit new text.
    pub new_text: Option<String>,
    /// Hashline patch.
    pub patch: Option<String>,
}

impl ChipCode {
    /// There is code to show, not only a path.
    #[must_use]
    pub fn shows(&self) -> bool {
        self.content.is_some()
            || self.patch.is_some()
            || self.old_text.is_some()
            || self.new_text.is_some()
    }
}

/// Chip category; drives icon and accent.
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChipKind {
    /// Read a file.
    Read,
    /// Search / list.
    Search,
    /// Edit / patch.
    Edit,
    /// Write / create.
    Write,
    /// Shell / eval.
    Run,
    /// Web fetch.
    Fetch,
    /// Delegation.
    Task,
    /// Anything else.
    Other,
}

impl ChipKind {
    /// The accent class name (`.tchip.<kind>` in the stylesheet).
    #[must_use]
    pub fn accent(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Search => "search",
            Self::Edit => "edit",
            Self::Write => "write",
            Self::Run => "run",
            Self::Fetch => "fetch",
            Self::Task => "task",
            Self::Other => "other",
        }
    }
}

fn has_any(n: &str, words: &[&str]) -> bool {
    words.iter().any(|w| n.contains(w))
}

/// Classify a tool name. Edit/write win before the read/search set.
#[must_use]
pub fn classify_tool(name: &str) -> ChipKind {
    let n = name.to_lowercase();
    if has_any(&n, &["edit", "patch", "apply"]) {
        ChipKind::Edit
    } else if has_any(&n, &["write", "notebook", "create"]) {
        ChipKind::Write
    } else if has_any(&n, &["read", "grep", "glob", "search", "find", "list"])
        || n.starts_with("ls")
    {
        if n.contains("read") {
            ChipKind::Read
        } else {
            ChipKind::Search
        }
    } else if has_any(&n, &["bash", "shell", "run", "exec", "command", "eval"]) {
        ChipKind::Run
    } else if has_any(&n, &["fetch", "web", "http", "browse"]) {
        ChipKind::Fetch
    } else if has_any(&n, &["task", "agent", "subagent", "delegate"]) {
        ChipKind::Task
    } else {
        ChipKind::Other
    }
}

/// The icon name a chip shows, keyed on the raw tool word (`phaseIcon` in app.ts).
// Quirk kept: the icon uses app.ts `phaseIcon`, whose rules differ from `classify_tool` (e.g. `eval` is "eye",
// `edit`/`write` share "folder").
#[must_use]
pub fn phase_icon(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if has_any(&n, &["read", "grep", "glob", "search", "find", "list"]) || n.starts_with("ls") {
        "search"
    } else if has_any(
        &n,
        &["edit", "write", "notebook", "patch", "apply", "create"],
    ) {
        "folder"
    } else if has_any(&n, &["bash", "shell", "run", "exec", "command"]) {
        "bolt"
    } else if has_any(&n, &["fetch", "web", "http", "browse"]) {
        "runs"
    } else {
        "eye"
    }
}

/// Added/removed line counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diffstat {
    /// Added lines.
    pub add: usize,
    /// Removed lines.
    pub del: usize,
}

/// A compact tool chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolChip {
    /// Category.
    pub kind: ChipKind,
    /// Tool word shown bold.
    pub k: String,
    /// Whitespace-collapsed, truncated detail.
    pub detail: String,
    /// Diffstat for edit/write/patch steps.
    pub diffstat: Option<Diffstat>,
    /// The call did not run.
    pub failed: bool,
}

const CHIP_DETAIL_MAX: usize = 64;

fn count_lines(s: &str) -> usize {
    let t = s.strip_suffix('\n').unwrap_or(s);
    if t.is_empty() {
        0
    } else {
        t.split('\n').count()
    }
}

fn chip_diffstat(code: Option<&ChipCode>) -> Option<Diffstat> {
    let code = code?;
    if let Some(p) = &code.patch {
        let s = patch_stat(p);
        return Some(Diffstat {
            add: s.add,
            del: s.del,
        });
    }
    if let Some(c) = &code.content {
        return Some(Diffstat {
            add: count_lines(c),
            del: 0,
        });
    }
    if code.old_text.is_some() || code.new_text.is_some() {
        let s = diff_stat(&line_diff(
            code.old_text.as_deref().unwrap_or(""),
            code.new_text.as_deref().unwrap_or(""),
        ));
        return Some(Diffstat {
            add: s.add,
            del: s.del,
        });
    }
    None
}

/// Collapse whitespace runs to one space (JS `.replace(/\s+/g, " ")` on a trimmed string).
pub(crate) fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a tool call ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum ToolOutcome {
    /// It ran.
    Ran,
    /// It did not run (amber chip).
    Failed,
}

/// Build a chip from a tool event.
#[must_use]
pub fn tool_chip(
    name: &str,
    detail: &str,
    code: Option<&ChipCode>,
    outcome: ToolOutcome,
) -> ToolChip {
    let failed = outcome == ToolOutcome::Failed;
    let raw = collapse_ws(detail);
    // Truncation counts chars, not UTF-16 units as the TS does (differs only for astral chars).
    let d = if raw.chars().count() > CHIP_DETAIL_MAX {
        let head: String = raw.chars().take(CHIP_DETAIL_MAX - 1).collect();
        format!("{}\u{2026}", head.trim_end())
    } else {
        raw
    };
    // Quirk kept: an all-whitespace name trims to "" (only the empty name becomes "tool").
    let k = if name.is_empty() { "tool" } else { name.trim() };
    ToolChip {
        kind: classify_tool(name),
        k: k.to_owned(),
        detail: d,
        diffstat: chip_diffstat(code),
        failed,
    }
}

/// A tool call captured during streaming: answer length when it fired, its chip, an opaque payload.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolMark<T> {
    /// Byte offset into the answer when the tool ran.
    pub offset: usize,
    /// The chip.
    pub chip: ToolChip,
    /// Payload round-tripped to the drilldown.
    pub data: T,
}

/// One ordered piece of a settled turn.
#[derive(Clone, Debug, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum TurnPart<T> {
    /// Answer prose (trimmed markdown).
    Prose(String),
    /// A tool chip between blocks.
    Chip {
        /// The chip.
        chip: ToolChip,
        /// Its payload.
        data: T,
    },
}

/// Interleave chips into a settled answer at fence-aware block boundaries. Each anchor snaps up to the
/// next safe cut; chips at the same cut keep their offset order, then input order.
#[must_use]
pub fn interleave_chips<T>(md: &str, marks: Vec<ToolMark<T>>) -> Vec<TurnPart<T>> {
    let text = md.replace("\r\n", "\n");
    if marks.is_empty() {
        let b = text.trim();
        return if b.is_empty() {
            Vec::new()
        } else {
            vec![TurnPart::Prose(b.to_owned())]
        };
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut line_start = Vec::with_capacity(lines.len());
    let mut o = 0;
    for ln in &lines {
        line_start.push(o);
        o += ln.len() + 1;
    }
    let mut fence = vec![false; lines.len()];
    let mut in_f = false;
    for (i, ln) in lines.iter().enumerate() {
        if is_fence(ln) {
            fence[i] = true;
            in_f = !in_f;
        } else {
            fence[i] = in_f;
        }
    }
    let mut cuts = vec![0];
    for i in 1..lines.len() {
        if !fence[i] && !fence[i - 1] && lines[i - 1].trim().is_empty() {
            cuts.push(line_start[i]);
        }
    }
    cuts.push(text.len());
    let snap = |off: usize| {
        let o = off.min(text.len());
        cuts.iter().copied().find(|&c| c >= o).unwrap_or(text.len())
    };
    let mut sorted: Vec<(usize, ToolMark<T>)> =
        marks.into_iter().map(|m| (snap(m.offset), m)).collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.offset.cmp(&b.1.offset)));

    let mut parts = Vec::new();
    let mut cursor = 0;
    let mut last_cut = None;
    for (cut, m) in sorted {
        if last_cut != Some(cut) {
            let prose = text[cursor..cut].trim();
            if !prose.is_empty() {
                parts.push(TurnPart::Prose(prose.to_owned()));
            }
            cursor = cut;
            last_cut = Some(cut);
        }
        parts.push(TurnPart::Chip {
            chip: m.chip,
            data: m.data,
        });
    }
    let tail = text[cursor..].trim();
    if !tail.is_empty() {
        parts.push(TurnPart::Prose(tail.to_owned()));
    }
    parts
}

/// True when interleaving produced at least one chip.
#[must_use]
pub fn should_interleave<T>(parts: &[TurnPart<T>]) -> bool {
    parts.iter().any(|p| matches!(p, TurnPart::Chip { .. }))
}

/// True only when a chip sits between prose blocks (not just leading or trailing).
#[must_use]
pub fn chips_interleave<T>(parts: &[TurnPart<T>]) -> bool {
    let is_prose = |p: &TurnPart<T>| matches!(p, TurnPart::Prose(_));
    let (Some(first), Some(last)) = (
        parts.iter().position(is_prose),
        parts.iter().rposition(is_prose),
    ) else {
        return false;
    };
    parts
        .iter()
        .enumerate()
        .any(|(i, p)| !is_prose(p) && i > first && i < last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(s: &[AnswerSection]) -> Vec<Option<&str>> {
        s.iter().map(|x| x.title.as_deref()).collect()
    }

    #[test]
    fn splits_on_atx_headings_with_intro() {
        let s = sectionize_answer(
            "Here is the summary.\n\n## Problem\nIt broke.\n\n## What I changed\nFixed it.\n\n### Detail\nnote",
        );
        assert_eq!(
            titles(&s),
            [
                None,
                Some("Problem"),
                Some("What I changed"),
                Some("Detail")
            ]
        );
        assert_eq!(s.iter().map(|x| x.level).collect::<Vec<_>>(), [0, 2, 2, 3]);
        assert_eq!(s[0].body, "Here is the summary.");
        assert_eq!(s[1].body, "It broke.");
        assert!(should_sectionize(&s));
    }

    #[test]
    fn splits_on_horizontal_rules() {
        let s = sectionize_answer(
            "alpha\n\n\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\n\nbravo\n\n---\n\ncharlie",
        );
        assert_eq!(
            s.iter().map(|x| x.body.as_str()).collect::<Vec<_>>(),
            ["alpha", "bravo", "charlie"]
        );
        assert!(s.iter().all(|x| x.title.is_none()));
        assert!(!should_sectionize(&s));
    }

    #[test]
    fn fence_aware() {
        let s = sectionize_answer(
            "## Real\nbefore\n\n```bash\n# not a heading\nmake build\n```\n\n## Also real\nafter",
        );
        assert_eq!(titles(&s), [Some("Real"), Some("Also real")]);
        assert!(s[0].body.contains("# not a heading"));
        assert!(s[0].body.contains("```bash"));
    }

    #[test]
    fn headingless_blob_is_one_section() {
        let s = sectionize_answer("just a short answer with `code` and a list:\n- a\n- b");
        assert_eq!(s.len(), 1);
        assert!(s[0].title.is_none());
        assert!(!should_sectionize(&s));
    }

    #[test]
    fn empty_input_no_sections() {
        assert_eq!(sectionize_answer(""), []);
        assert_eq!(sectionize_answer("   \n\n  "), []);
    }

    #[test]
    fn trailing_hashes_trimmed() {
        let s = sectionize_answer("##   Verification   ##\nall green");
        assert_eq!(s[0].title.as_deref(), Some("Verification"));
        assert_eq!(s[0].level, 2);
        assert!(heading("#### four").is_none());
        assert_eq!(heading("## C#"), Some((2, "C".to_owned())));
    }

    #[test]
    fn golden_matches_ts() {
        use serde_json::Value as Json;
        let g = serde_json::from_str::<Json>(include_str!(
            "../../../../../fixtures/lucid-ui/chat/answer.json"
        ))
        .expect("golden parses");
        let arr = |j: &Json, k: &str| j.get(k).and_then(Json::as_array).expect(k).clone();
        let st = |j: &Json, k: &str| j.get(k).and_then(Json::as_str).map(str::to_owned);
        for c in arr(&g, "sections") {
            let md = st(&c, "md").expect("md");
            let want: Vec<AnswerSection> = arr(&c, "out")
                .iter()
                .map(|s| AnswerSection {
                    title: st(s, "title"),
                    level: s.get("level").and_then(Json::as_f64).map_or(0, |l| {
                        if l >= 3.0 {
                            3
                        } else if l >= 2.0 {
                            2
                        } else {
                            u8::from(l >= 1.0)
                        }
                    }),
                    body: st(s, "body").expect("body"),
                })
                .collect();
            assert_eq!(sectionize_answer(&md), want, "{md:?}");
        }
        for c in arr(&g, "tools") {
            let name = st(&c, "name").expect("name");
            let chip = tool_chip(&name, " d ", None, ToolOutcome::Ran);
            assert_eq!(
                Some(chip.kind.accent().to_owned()),
                st(&c, "kind"),
                "{name:?}"
            );
            assert_eq!(Some(chip.k), st(&c, "k"), "{name:?}");
        }
        let chip = tool_chip("read", "x", None, ToolOutcome::Ran);
        for c in arr(&g, "interleave") {
            let md = st(&c, "md").expect("md");
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "small test offsets"
            )]
            let marks = arr(&c, "offsets")
                .iter()
                .enumerate()
                .map(|(i, o)| mark(o.as_f64().unwrap_or(0.0) as usize, &chip, i))
                .collect();
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "small test indices"
            )]
            let want: Vec<TurnPart<usize>> = arr(&c, "out")
                .iter()
                .map(|p| {
                    p.as_str().map_or_else(
                        || TurnPart::Chip {
                            chip: chip.clone(),
                            data: p.as_f64().unwrap_or(0.0) as usize,
                        },
                        |s| TurnPart::Prose(s.to_owned()),
                    )
                })
                .collect();
            assert_eq!(interleave_chips(&md, marks), want, "{md:?}");
        }
    }

    #[test]
    fn classify() {
        use ChipKind::*;
        for (n, k) in [
            ("edit", Edit),
            ("ast_edit", Edit),
            ("write", Write),
            ("notebook_edit", Edit),
            ("read", Read),
            ("search", Search),
            ("grep", Search),
            ("bash", Run),
            ("eval", Run),
            ("web_search", Search),
            ("fetch", Fetch),
            ("task", Task),
            ("mcp__weird__thing", Other),
        ] {
            assert_eq!(classify_tool(n), k, "{n}");
        }
    }

    fn code(f: impl FnOnce(&mut ChipCode)) -> ChipCode {
        let mut c = ChipCode::default();
        f(&mut c);
        c
    }

    #[test]
    fn tool_chip_diffstat_and_detail() {
        let c = code(|c| {
            c.old_text = Some("a\nb\nc".into());
            c.new_text = Some("a\nB\nc\nd".into());
        });
        let edit = tool_chip("edit", "app.ts", Some(&c), ToolOutcome::Ran);
        assert_eq!(edit.kind, ChipKind::Edit);
        assert_eq!(edit.k, "edit");
        assert_eq!(edit.diffstat, Some(Diffstat { add: 2, del: 1 }));
        let c = code(|c| c.content = Some("l1\nl2\nl3\n".into()));
        assert_eq!(
            tool_chip("write", "new.ts", Some(&c), ToolOutcome::Ran).diffstat,
            Some(Diffstat { add: 3, del: 0 })
        );
        let c = code(|c| c.patch = Some("@@\n+added\n-removed\n context".into()));
        assert_eq!(
            tool_chip("apply_patch", "x", Some(&c), ToolOutcome::Ran).diffstat,
            Some(Diffstat { add: 1, del: 1 })
        );
        let search = tool_chip(
            "search",
            "  needle   in   haystack  ",
            None,
            ToolOutcome::Ran,
        );
        assert_eq!(search.diffstat, None);
        assert_eq!(search.detail, "needle in haystack");
        let long = tool_chip("bash", &"x".repeat(200), None, ToolOutcome::Ran);
        assert_eq!(long.detail.chars().count(), 64);
        assert!(long.detail.ends_with('\u{2026}'));
        assert!(tool_chip("bash", "make", None, ToolOutcome::Failed).failed);
    }

    fn kinds<T>(p: &[TurnPart<T>]) -> Vec<&'static str> {
        p.iter()
            .map(|x| {
                if matches!(x, TurnPart::Prose(_)) {
                    "prose"
                } else {
                    "chip"
                }
            })
            .collect()
    }

    fn mark<T>(offset: usize, chip: &ToolChip, data: T) -> ToolMark<T> {
        ToolMark {
            offset,
            chip: chip.clone(),
            data,
        }
    }

    #[test]
    fn no_marks() {
        assert_eq!(
            interleave_chips::<()>("hello world", vec![]),
            [TurnPart::Prose("hello world".into())]
        );
        assert_eq!(interleave_chips::<()>("   \n\n ", vec![]), []);
    }

    #[test]
    fn lead_and_trail() {
        let chip = tool_chip("read", "app.ts", None, ToolOutcome::Ran);
        let md = "first para\n\nsecond para";
        let lead = interleave_chips(md, vec![mark(0, &chip, 1)]);
        assert_eq!(kinds(&lead), ["chip", "prose"]);
        assert_eq!(lead[1], TurnPart::Prose(md.into()));
        let trail = interleave_chips(md, vec![mark(9999, &chip, 1)]);
        assert_eq!(kinds(&trail), ["prose", "chip"]);
        assert_eq!(trail[0], TurnPart::Prose(md.into()));
    }

    #[test]
    fn mid_paragraph_snaps_forward() {
        let chip = tool_chip("edit", "x", None, ToolOutcome::Ran);
        let parts = interleave_chips("alpha line\n\nbravo line", vec![mark(5, &chip, "d")]);
        assert_eq!(
            parts,
            [
                TurnPart::Prose("alpha line".into()),
                TurnPart::Chip { chip, data: "d" },
                TurnPart::Prose("bravo line".into()),
            ]
        );
    }

    #[test]
    fn fence_never_split() {
        let chip = tool_chip("bash", "run", None, ToolOutcome::Ran);
        let md = "intro\n\n```ts\nconst a = 1;\nconst b = 2;\n```\n\nafter";
        let parts = interleave_chips(md, vec![mark(md.find("const a").unwrap_or(0), &chip, 0)]);
        assert!(parts.iter().any(|p| matches!(p, TurnPart::Prose(m) if m.contains("```ts\nconst a = 1;\nconst b = 2;\n```"))));
        assert_eq!(kinds(&parts), ["prose", "chip", "prose"]);
        assert_eq!(parts[2], TurnPart::Prose("after".into()));
    }

    #[test]
    fn multiple_marks_keep_order() {
        let c1 = tool_chip("read", "a", None, ToolOutcome::Ran);
        let c2 = tool_chip("search", "b", None, ToolOutcome::Ran);
        let c3 = tool_chip("edit", "c", None, ToolOutcome::Ran);
        let parts = interleave_chips(
            "para one\n\npara two",
            vec![mark(0, &c1, 1), mark(0, &c2, 2), mark(9999, &c3, 3)],
        );
        assert_eq!(kinds(&parts), ["chip", "chip", "prose", "chip"]);
        let data: Vec<i32> = parts
            .iter()
            .filter_map(|p| {
                if let TurnPart::Chip { data, .. } = p {
                    Some(*data)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(data, [1, 2, 3]);
    }

    #[test]
    fn prose_keeps_markdown() {
        let chip = tool_chip("read", "x", None, ToolOutcome::Ran);
        let md = "## Problem\nit broke\n\n## Fix\ndone";
        assert_eq!(
            interleave_chips(md, vec![mark(9999, &chip, 0)])[0],
            TurnPart::Prose(md.into())
        );
    }

    #[test]
    fn should_interleave_only_with_chip() {
        let chip = tool_chip("read", "x", None, ToolOutcome::Ran);
        assert!(!should_interleave(&interleave_chips::<i32>(
            "just prose",
            vec![]
        )));
        assert!(should_interleave(&interleave_chips(
            "prose",
            vec![mark(0, &chip, 0)]
        )));
    }

    #[test]
    fn chips_interleave_only_when_sandwiched() {
        let chip = tool_chip("read", "x", None, ToolOutcome::Ran);
        assert!(!chips_interleave(&interleave_chips(
            "one short line",
            vec![mark(9999, &chip, 0)]
        )));
        let md = "para one\n\npara two";
        assert!(chips_interleave(&interleave_chips(
            md,
            vec![mark(md.find("para two").unwrap_or(0), &chip, 0)]
        )));
        assert!(!chips_interleave(&interleave_chips(
            "solo",
            vec![mark(0, &chip, 0)]
        )));
        assert!(!chips_interleave(&interleave_chips::<i32>(
            "just prose",
            vec![]
        )));
        assert!(!chips_interleave(&[TurnPart::Chip { chip, data: 0 }]));
    }
}
