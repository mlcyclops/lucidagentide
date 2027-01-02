// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Chat markdown: port of `desktop/renderer/markdown.ts` (+ `md_table_fit.ts`, `svg_sanitize.ts` rules).
//!
//! Pipeline, in the TS order: math extraction ([`math::extract_math`]) then [`math::emojify`] on the raw
//! text, then `pulldown-cmark` (GFM tables, strikethrough, task lists; soft breaks are line breaks like
//! marked's `breaks: true`) into a [`Doc`], then [`show`] draws it with egui. No HTML is ever rendered:
//! raw HTML shows as its literal text, and a link whose href `DOMPurify` would drop renders as plain text.

pub mod math;
pub mod prose;
pub mod sanitize;
pub mod table_fit;

#[cfg(test)]
mod tests;

use std::borrow::Cow;

use egui::{Align as EAlign, Id, Layout, RichText, Stroke, Ui};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

pub use math::{MathSpan, tex_to_unicode};
pub use sanitize::{link_href_allowed, svg_attr_allowed, svg_tag_allowed};
pub use table_fit::{compact_columns, is_compact_value};

/// JS `\s` / `String.prototype.trim` whitespace.
pub(crate) fn js_ws(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// JS `String.prototype.trim`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(js_ws)
}

/// A parsed reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    /// Top-level blocks in order.
    pub blocks: Vec<Block>,
}

/// Iterative teardown: the derived drop recurses once per nested quote/list level, so a reply of
/// thousands of `> ` or `- ` would overflow the stack.
impl Drop for Doc {
    fn drop(&mut self) {
        let mut stack = std::mem::take(&mut self.blocks);
        while let Some(b) = stack.pop() {
            match b {
                Block::Quote(inner) => stack.extend(inner),
                Block::List { items, .. } => stack.extend(items.into_iter().flatten()),
                _ => {}
            }
        }
    }
}

/// A block-level element.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Block {
    /// `#`..`######`.
    Heading {
        /// 1..=6.
        level: u8,
        /// Heading content.
        spans: Vec<Span>,
    },
    /// A paragraph (also the loose text of a tight list item).
    Paragraph(Vec<Span>),
    /// A fenced or indented code block.
    Code {
        /// First word of the fence info string, empty when none.
        lang: String,
        /// The code, math sentinels already replaced by their rendering.
        text: String,
    },
    /// An ordered (`start` set) or bullet list.
    List {
        /// First number of an ordered list.
        start: Option<u64>,
        /// Each item's blocks.
        items: Vec<Vec<Block>>,
        /// Its items are paragraphs of their own (blank lines between them).
        loose: bool,
    },
    /// `>` quote.
    Quote(Vec<Block>),
    /// A GFM table.
    Table(Table),
    /// `---`.
    Rule,
    /// A raw HTML block, shown as literal text (see PORTING.md).
    Html(String),
}

/// A GFM table with its `md_table_fit` classification.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Column alignment from the delimiter row.
    pub align: Vec<Align>,
    /// Header cells.
    pub head: Vec<Vec<Span>>,
    /// Body rows of cells.
    pub rows: Vec<Vec<Vec<Span>>>,
    /// Per column: holds compact data and must not wrap (`compactColumns` over the body text).
    pub compact: Vec<bool>,
}

/// Table column alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Align {
    /// No alignment given.
    None,
    /// `:--`.
    Left,
    /// `:-:`.
    Center,
    /// `--:`.
    Right,
}

/// A run of inline content with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// Text; for [`SpanKind::Math`] the `TeX` source.
    pub text: String,
    /// What the run is.
    pub kind: SpanKind,
    /// Inside `**`.
    pub strong: bool,
    /// Inside `*`.
    pub emphasis: bool,
    /// Inside `~~`.
    pub strike: bool,
    /// Sanitized link target; `None` for plain text or a link `DOMPurify` would strip.
    pub link: Option<String>,
}

/// Kind of inline run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpanKind {
    /// Ordinary text.
    Text,
    /// Backtick code.
    Code,
    /// Math; `display` for `$$`/`\[`/environments.
    Math {
        /// Display (block) math.
        display: bool,
    },
    /// A line break (soft or hard: marked runs with `breaks: true`).
    Break,
    /// A task list marker, drawn as a read-only checkbox. Only [`parse_document`] yields it.
    Task {
        /// `[x]`.
        done: bool,
    },
}

/// Parse a reply the way `renderMarkdown` does.
#[must_use]
pub fn parse(text: &str) -> Doc {
    let (marked, store) = math::extract_math(text);
    let src = math::emojify(&marked);
    build(
        &src,
        Builder {
            store: &store,
            ..Builder::default()
        },
    )
}

/// Parse a markdown file the way the preview does (`previewMarkdownHtml`, `preview_inline.ts`): no math
/// or emoji shortcodes, soft breaks join a paragraph, task markers stay, and only http(s), mailto,
/// anchor and relative links stay links.
#[must_use]
pub fn parse_document(text: &str) -> Doc {
    build(
        text,
        Builder {
            document: true,
            ..Builder::default()
        },
    )
}

/// `SAFE_HREF` of `preview_inline.ts`.
fn document_link_allowed(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:", "#", "/", "./", "../"]
        .iter()
        .any(|p| lower.starts_with(p))
}

fn build(src: &str, mut b: Builder<'_>) -> Doc {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for ev in Parser::new_ext(src, opts) {
        b.event(ev);
    }
    b.flush_inline();
    Doc {
        blocks: b.frames.pop().map(|f| f.blocks).unwrap_or_default(),
    }
}

/// What an open container frame is.
#[derive(Default)]
enum FrameKind {
    #[default]
    Root,
    Quote,
    List(Option<u64>, Vec<Vec<Block>>),
    Item,
}

#[derive(Default)]
struct Frame {
    kind: FrameKind,
    blocks: Vec<Block>,
    /// A list whose items hold real paragraphs.
    loose: bool,
}

/// Inline target being filled.
enum InlineKind {
    Paragraph,
    Heading(u8),
    Cell,
}

#[derive(Default)]
struct TableState {
    align: Vec<Align>,
    head: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    row: Vec<Vec<Span>>,
}

#[derive(Default)]
struct Builder<'a> {
    store: &'a [MathSpan],
    /// A file rather than a reply ([`parse_document`]).
    document: bool,
    frames: Vec<Frame>,
    inline: Option<(InlineKind, Vec<Span>)>,
    code: Option<(String, String)>,
    table: Option<TableState>,
    strong: u32,
    emphasis: u32,
    strike: u32,
    links: Vec<Option<String>>,
}

impl Builder<'_> {
    fn push_block(&mut self, b: Block) {
        if self.frames.is_empty() {
            self.frames.push(Frame::default());
        }
        if let Some(f) = self.frames.last_mut() {
            f.blocks.push(b);
        }
    }

    /// Close a tight list item's implicit paragraph before a nested block starts.
    fn flush_inline(&mut self) {
        if let Some((InlineKind::Paragraph, spans)) = self
            .inline
            .take_if(|(k, _)| matches!(k, InlineKind::Paragraph))
        {
            self.push_block(Block::Paragraph(spans));
        }
    }

    fn open(&mut self, kind: FrameKind) {
        self.flush_inline();
        if self.frames.is_empty() {
            self.frames.push(Frame::default());
        }
        self.frames.push(Frame {
            kind,
            ..Frame::default()
        });
    }

    fn close(&mut self) -> Frame {
        self.flush_inline();
        self.frames.pop().unwrap_or_default()
    }

    fn span(&mut self, text: String, kind: SpanKind) {
        if self.inline.is_none() {
            self.inline = Some((InlineKind::Paragraph, Vec::new()));
        }
        let link = self.links.last().cloned().flatten();
        let s = Span {
            text,
            kind,
            strong: self.strong > 0,
            emphasis: self.emphasis > 0,
            strike: self.strike > 0,
            link,
        };
        if let Some((_, v)) = self.inline.as_mut() {
            v.push(s);
        }
    }

    /// Text with math sentinels split out, and bare URLs linked outside links (marked GFM autolinks).
    fn text(&mut self, t: &str) {
        for (piece, m) in split_sentinels(t, self.store) {
            match m {
                Some(ms) => self.span(
                    ms.tex.clone(),
                    SpanKind::Math {
                        display: ms.display,
                    },
                ),
                None if self.links.is_empty() => {
                    for (chunk, url) in autolinks(&piece) {
                        self.links.push(url.filter(|u| link_href_allowed(u)));
                        self.span(chunk, SpanKind::Text);
                        self.links.pop();
                    }
                }
                None => self.span(piece, SpanKind::Text),
            }
        }
    }

    fn event(&mut self, ev: Event<'_>) {
        match ev {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => {
                if let Some((_, code)) = self.code.as_mut() {
                    code.push_str(&t);
                } else {
                    self.text(&t);
                }
            }
            Event::Code(t) => {
                let t = render_sentinels(&t, self.store);
                self.span(t, SpanKind::Code);
            }
            Event::SoftBreak if self.document => self.span(" ".to_owned(), SpanKind::Text),
            Event::SoftBreak | Event::HardBreak => self.span(String::new(), SpanKind::Break),
            Event::Rule => {
                self.flush_inline();
                self.push_block(Block::Rule);
            }
            Event::Html(h) => {
                if let Some((_, code)) = self.code.as_mut() {
                    code.push_str(&h);
                } else {
                    self.flush_inline();
                    match self.frames.last_mut().and_then(|f| f.blocks.last_mut()) {
                        Some(Block::Html(prev)) => prev.push_str(&h),
                        _ => self.push_block(Block::Html(h.into_string())),
                    }
                }
            }
            Event::InlineHtml(h) => {
                let lower = h.to_ascii_lowercase();
                if !self.document && matches!(lower.as_str(), "<br>" | "<br/>" | "<br />") {
                    self.span(String::new(), SpanKind::Break);
                } else {
                    self.span(h.into_string(), SpanKind::Text);
                }
            }
            Event::TaskListMarker(done) if self.document => {
                let text = if done { "[x] " } else { "[ ] " };
                self.span(text.to_owned(), SpanKind::Task { done });
            }
            // Task list checkboxes: marked emits <input>, which SANITIZE's FORBID_TAGS strips.
            Event::TaskListMarker(_)
            | Event::FootnoteReference(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                self.flush_inline();
                if let [.., list, item] = &mut self.frames[..]
                    && matches!(item.kind, FrameKind::Item)
                {
                    list.loose = true;
                }
                self.inline = Some((InlineKind::Paragraph, Vec::new()));
            }
            Tag::Heading { level, .. } => {
                self.flush_inline();
                self.inline = Some((InlineKind::Heading(heading_level(level)), Vec::new()));
            }
            Tag::BlockQuote(_) => self.open(FrameKind::Quote),
            Tag::CodeBlock(kind) => {
                self.flush_inline();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(start) => self.open(FrameKind::List(start, Vec::new())),
            Tag::Item => self.open(FrameKind::Item),
            Tag::Table(al) => {
                self.flush_inline();
                let align = al
                    .iter()
                    .map(|a| match a {
                        Alignment::None => Align::None,
                        Alignment::Left => Align::Left,
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::Right,
                    })
                    .collect();
                self.table = Some(TableState {
                    align,
                    ..TableState::default()
                });
            }
            Tag::TableCell => self.inline = Some((InlineKind::Cell, Vec::new())),
            Tag::Emphasis => self.emphasis += 1,
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => {
                let href = if self.document {
                    Cow::Borrowed(&*dest_url)
                } else {
                    keep_file_href(&dest_url)
                };
                let ok =
                    link_href_allowed(&href) && (!self.document || document_link_allowed(&href));
                self.links.push(ok.then(|| href.into_owned()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) => {
                if let Some((kind, spans)) = self.inline.take() {
                    let b = match kind {
                        InlineKind::Heading(level) => Block::Heading { level, spans },
                        InlineKind::Paragraph | InlineKind::Cell => Block::Paragraph(spans),
                    };
                    self.push_block(b);
                }
            }
            TagEnd::CodeBlock => {
                if let Some((lang, text)) = self.code.take() {
                    let text = render_sentinels(&text, self.store);
                    self.push_block(Block::Code { lang, text });
                }
            }
            TagEnd::BlockQuote(_) => {
                let f = self.close();
                self.push_block(Block::Quote(f.blocks));
            }
            TagEnd::Item => {
                let f = self.close();
                if let Some(Frame {
                    kind: FrameKind::List(_, items),
                    ..
                }) = self.frames.last_mut()
                {
                    items.push(f.blocks);
                }
            }
            TagEnd::List(_) => {
                let f = self.close();
                if let FrameKind::List(start, items) = f.kind {
                    self.push_block(Block::List {
                        start,
                        items,
                        loose: f.loose,
                    });
                }
            }
            TagEnd::TableCell => {
                let spans = self.inline.take().map(|(_, s)| s).unwrap_or_default();
                if let Some(t) = self.table.as_mut() {
                    t.row.push(spans);
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    t.head = std::mem::take(&mut t.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    let text: Vec<Vec<String>> = t
                        .rows
                        .iter()
                        .map(|r| {
                            r.iter()
                                .map(|c| c.iter().map(|s| s.text.as_str()).collect())
                                .collect()
                        })
                        .collect();
                    let compact = compact_columns(&text);
                    self.push_block(Block::Table(Table {
                        align: t.align,
                        head: t.head,
                        rows: t.rows,
                        compact,
                    }));
                }
            }
            TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                self.links.pop();
            }
            _ => {}
        }
    }
}

/// markdown.ts's `uponSanitizeAttribute` hook: a drive path or a `file://` address in a reply stays a link, as
/// `C%3A...` or `file%3A...`. It names no scheme then, so nothing opens it but the chat's question to the engine.
fn keep_file_href(href: &str) -> Cow<'_, str> {
    let Some((scheme, rest)) = href.split_once(':') else {
        return Cow::Borrowed(href);
    };
    let file = scheme.eq_ignore_ascii_case("file") && rest.starts_with("//");
    let drive = matches!(scheme.as_bytes(), [d] if d.is_ascii_alphabetic())
        && (rest.starts_with(['\\', '/'])
            || rest.get(..3).is_some_and(|r| r.eq_ignore_ascii_case("%5c")));
    if file || drive {
        Cow::Owned(format!("{scheme}%3A{rest}"))
    } else {
        Cow::Borrowed(href)
    }
}

fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Split `t` at `OPEN n CLOSE` sentinels; a sentinel with an unknown index is dropped (`?? ""` in TS).
fn split_sentinels<'s>(t: &str, store: &'s [MathSpan]) -> Vec<(String, Option<&'s MathSpan>)> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(i) = rest.find(math::OPEN) {
        let after = rest.get(i + math::OPEN.len_utf8()..).unwrap_or_default();
        let n = after.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 && after.get(n..).is_some_and(|r| r.starts_with(math::CLOSE)) {
            if i > 0 {
                out.push((rest.get(..i).unwrap_or_default().to_owned(), None));
            }
            if let Some(m) = after
                .get(..n)
                .and_then(|d| d.parse::<usize>().ok())
                .and_then(|k| store.get(k))
            {
                out.push((String::new(), Some(m)));
            }
            rest = after.get(n + math::CLOSE.len_utf8()..).unwrap_or_default();
        } else {
            out.push((
                rest.get(..i + math::OPEN.len_utf8())
                    .unwrap_or_default()
                    .to_owned(),
                None,
            ));
            rest = after;
        }
    }
    if !rest.is_empty() {
        out.push((rest.to_owned(), None));
    }
    out
}

/// Inside code, TS reinserts `KaTeX` HTML into the `<code>`; here the math's text rendering goes in.
fn render_sentinels(t: &str, store: &[MathSpan]) -> String {
    split_sentinels(t, store)
        .into_iter()
        .map(|(s, m)| {
            m.map_or(s, |m| {
                tex_to_unicode(&m.tex).unwrap_or_else(|_| m.tex.clone())
            })
        })
        .collect()
}

/// Bare `http://`, `https://` and `www.` URLs (marked GFM extended autolinks, simplified; PORTING.md).
fn autolinks(t: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i < t.len() {
        let rest = t.get(i..).unwrap_or_default();
        let boundary = t
            .get(..i)
            .and_then(|p| p.chars().next_back())
            .is_none_or(|c| !c.is_alphanumeric());
        let www = rest.starts_with("www.");
        if boundary && (rest.starts_with("http://") || rest.starts_with("https://") || www) {
            let mut end = rest
                .find(|c: char| c.is_whitespace() || c == '<')
                .unwrap_or(rest.len());
            let mut url = rest.get(..end).unwrap_or_default();
            // One count, then walk back: trailing punctuation goes, and a `)` goes while
            // closers outnumber openers (GFM extended autolink trimming).
            let opens = url.matches('(').count();
            let mut closes = url.matches(')').count();
            while let Some(c) = url.chars().next_back() {
                if c == ')' && opens < closes {
                    closes -= 1;
                } else if !matches!(
                    c,
                    '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"'
                ) {
                    break;
                }
                url = url.get(..url.len() - c.len_utf8()).unwrap_or_default();
            }
            end = url.len();
            let min = if www {
                5
            } else {
                rest.find("://").map_or(0, |p| p + 4)
            };
            if end >= min {
                if i > last {
                    out.push((t.get(last..i).unwrap_or_default().to_owned(), None));
                }
                let href = if www {
                    format!("http://{url}")
                } else {
                    url.to_owned()
                };
                out.push((url.to_owned(), Some(href)));
                i += end;
                last = i;
                continue;
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    if last < t.len() {
        out.push((t.get(last..).unwrap_or_default().to_owned(), None));
    }
    out
}

/// Draw a parsed reply. Links open nothing; use [`show_links`] to act on a click.
pub fn show(ui: &mut Ui, doc: &Doc) {
    show_links(ui, doc);
}

/// Draw a parsed reply and return the sanitized target of a link clicked this frame. Nothing is
/// opened here, so the caller routes it through its external-link policy (`AreaCtx::open_external`).
pub fn show_links(ui: &mut Ui, doc: &Doc) -> Option<String> {
    let root = ui.scope_id().with("lucid-md");
    ui.ctx().data_mut(|d| d.remove_temp::<String>(clicked_id()));
    ui.vertical(|ui| blocks(ui, &doc.blocks, root, 0));
    ui.ctx().data_mut(|d| d.remove_temp::<String>(clicked_id()))
}

/// A fenced code block the user asked to view ([`show_with_code_action`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeView {
    /// First word of the fence info string, empty when none.
    pub lang: String,
    /// The block's text.
    pub text: String,
}

/// [`show_links`] with a button labelled `action` on every code block that has text; also returns
/// the block whose button was pressed this frame.
pub fn show_with_code_action(
    ui: &mut Ui,
    doc: &Doc,
    action: &'static str,
) -> (Option<String>, Option<CodeView>) {
    ui.ctx().data_mut(|d| d.insert_temp(action_id(), action));
    let link = show_links(ui, doc);
    let code = ui.ctx().data_mut(|d| {
        d.remove::<&'static str>(action_id());
        d.remove_temp::<CodeView>(action_id())
    });
    (link, code)
}

/// Where the code action's label and the pressed block are kept during a `show`.
fn action_id() -> Id {
    Id::unique("lucid-md-code-action")
}

/// Where `inline` leaves the link clicked during the current `show`.
fn clicked_id() -> Id {
    Id::unique("lucid-md-clicked-link")
}

/// Deepest quote/list nesting drawn as widgets; deeper content shows as plain text so the
/// recursion (and egui's nested frames) stays bounded.
const MAX_RENDER_DEPTH: u32 = 32;

fn blocks(ui: &mut Ui, bs: &[Block], salt: Id, depth: u32) {
    if depth >= MAX_RENDER_DEPTH {
        ui.label(plain_text(bs));
        return;
    }
    for (i, b) in bs.iter().enumerate() {
        block(ui, b, salt.with(i), depth);
    }
}

fn block(ui: &mut Ui, b: &Block, id: Id, depth: u32) {
    match b {
        Block::Heading { level, spans } => {
            let scale = match level {
                1 => 1.6,
                2 => 1.4,
                3 => 1.2,
                4 => 1.1,
                _ => 1.0,
            };
            ui.add_space(4.0);
            inline(ui, spans, scale, Weight::Strong);
        }
        Block::Paragraph(spans) => inline(ui, spans, 1.0, Weight::Normal),
        Block::Code { lang, text } => {
            egui::Frame::new()
                .fill(ui.visuals().code.bg_color)
                .inner_margin(8.0)
                .corner_radius(4.0)
                .show(ui, |ui| {
                    let action = ui.ctx().data(|d| d.get_temp::<&'static str>(action_id()));
                    if let Some(action) = action.filter(|_| !js_trim(text).is_empty()) {
                        ui.with_layout(Layout::right_to_left(EAlign::Min), |ui| {
                            if ui.small_button(action).clicked() {
                                let view = CodeView {
                                    lang: lang.clone(),
                                    text: text.clone(),
                                };
                                ui.ctx().data_mut(|d| d.insert_temp(action_id(), view));
                            }
                        });
                    }
                    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(text.trim_end_matches('\n')).monospace(),
                            )
                            .extend(),
                        );
                    });
                });
        }
        Block::List { start, items, .. } => {
            for (n, item) in (start.unwrap_or(1)..).zip(items) {
                ui.horizontal_top(|ui| {
                    let marker = if start.is_some() {
                        format!("{n}.")
                    } else {
                        "•".to_owned()
                    };
                    ui.label(marker);
                    ui.vertical(|ui| blocks(ui, item, id.with(n), depth + 1));
                });
            }
        }
        Block::Quote(inner) => {
            let r = egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 0,
                    top: 2,
                    bottom: 2,
                })
                .show(ui, |ui| blocks(ui, inner, id, depth + 1));
            let rect = r.response.rect;
            ui.painter().vline(
                rect.left() + 2.0,
                rect.y_range(),
                Stroke::new(3.0, ui.visuals().weak_text_color()),
            );
        }
        Block::Table(t) => table(ui, t, id),
        Block::Rule => {
            ui.separator();
        }
        Block::Html(h) => {
            ui.label(RichText::new(h.trim_end()).monospace());
        }
    }
}

/// The text of `bs`, one block per line, walked with an explicit stack (no recursion).
fn plain_text(bs: &[Block]) -> String {
    let mut out = String::new();
    let mut stack: Vec<&Block> = bs.iter().rev().collect();
    let push_spans = |out: &mut String, spans: &[Span]| {
        for s in spans {
            out.push_str(&s.text);
        }
        out.push('\n');
    };
    while let Some(b) = stack.pop() {
        match b {
            Block::Heading { spans, .. } | Block::Paragraph(spans) => push_spans(&mut out, spans),
            Block::Code { text, .. } | Block::Html(text) => {
                out.push_str(text.trim_end());
                out.push('\n');
            }
            Block::List { items, .. } => {
                stack.extend(items.iter().rev().flat_map(|i| i.iter().rev()));
            }
            Block::Quote(inner) => stack.extend(inner.iter().rev()),
            Block::Table(t) => {
                for row in std::iter::once(&t.head).chain(&t.rows) {
                    for cell in row {
                        for s in cell {
                            out.push_str(&s.text);
                        }
                        out.push('\t');
                    }
                    out.push('\n');
                }
            }
            Block::Rule => {}
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn table(ui: &mut Ui, t: &Table, id: Id) {
    egui::Grid::new(id)
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            let row = |ui: &mut Ui, cells: &[Vec<Span>], weight: Weight| {
                for (c, cell) in cells.iter().enumerate() {
                    let compact = t.compact.get(c).copied().unwrap_or(false);
                    let align = match t.align.get(c) {
                        Some(Align::Right) => EAlign::Max,
                        Some(Align::Center) => EAlign::Center,
                        _ => EAlign::Min,
                    };
                    ui.with_layout(
                        Layout::left_to_right(EAlign::Center).with_main_align(align),
                        |ui| {
                            if compact {
                                // `.md-num`: never wrap.
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            }
                            inline(ui, cell, 1.0, weight);
                        },
                    );
                }
                ui.end_row();
            };
            row(ui, &t.head, Weight::Strong);
            for r in &t.rows {
                row(ui, r, Weight::Normal);
            }
        });
}

/// Text weight for a whole run of spans (headings and header cells are strong).
#[derive(Clone, Copy)]
enum Weight {
    Normal,
    Strong,
}

/// Draw inline spans wrapped; a display-math-only paragraph is centered on its own line.
fn inline(ui: &mut Ui, spans: &[Span], scale: f32, weight: Weight) {
    if let [
        s @ Span {
            kind: SpanKind::Math { display: true },
            ..
        },
    ] = spans
    {
        ui.vertical_centered(|ui| math_span(ui, s, scale * 1.15));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for s in spans {
            match s.kind {
                SpanKind::Break => ui.end_row(),
                SpanKind::Math { .. } => math_span(ui, s, scale),
                SpanKind::Task { done } => {
                    let mut checked = done;
                    let boxed = ui.add_enabled(false, egui::Checkbox::without_text(&mut checked));
                    boxed.widget_info(|| {
                        let name = if done { "Done task" } else { "Open task" };
                        egui::WidgetInfo::selected(egui::Role::CheckBox, false, done, name)
                    });
                    ui.add_space(4.0);
                }
                SpanKind::Text | SpanKind::Code => {
                    let size = ui
                        .style()
                        .text_styles
                        .get(&egui::TextStyle::Body)
                        .map_or(14.0, |f| f.size)
                        * scale;
                    let mut rt = RichText::new(&s.text).size(size);
                    if matches!(s.kind, SpanKind::Code) {
                        rt = rt.code();
                    }
                    if s.strong || matches!(weight, Weight::Strong) {
                        rt = rt.strong();
                    }
                    if s.emphasis {
                        rt = rt.italics();
                    }
                    if s.strike {
                        rt = rt.strikethrough();
                    }
                    match &s.link {
                        Some(url) => {
                            let r = ui.link(rt).on_hover_text(url);
                            if r.clicked() {
                                ui.ctx()
                                    .data_mut(|d| d.insert_temp(clicked_id(), url.clone()));
                            }
                        }
                        None => {
                            ui.label(rt);
                        }
                    }
                }
            }
        }
    });
}

/// Unicode math in italics, or the raw `TeX` code-styled when outside the subset.
fn math_span(ui: &mut Ui, s: &Span, scale: f32) {
    let size = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map_or(14.0, |f| f.size)
        * scale;
    let font = egui::FontId::proportional(size);
    // Fonts without the glyphs would draw tofu (or panic under a test policy): show the TeX instead.
    match tex_to_unicode(&s.text) {
        Ok(u) if ui.ctx().fonts_mut(|f| f.has_glyphs(&font, &u)) => {
            ui.label(RichText::new(u).italics().font(font))
        }
        _ => ui.label(RichText::new(&s.text).code().size(size)),
    };
}
