// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Obsidian vault export and the CUI archive of `harness/export/vault_export.ts`, and the audit lines of the
//! export actions of `desktop/personal.ts`.
//!
//! Pure: a graph in, the files to write out. The caller writes them (inside the destination only), records the export
//! in the store and appends the audit line. CUI is in the vault only when its scope is asked for; the archive holds
//! CUI alone.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::LazyLock;

use icu_normalizer::DecomposingNormalizer;
use regex::Regex;
use sha2::{Digest, Sha256};

use super::adapters::is_js_space;
use super::json::{Object, Text, Value};
use super::ops::{Scope, snowflake};
use super::{Entity, Fact, Graph, now_iso};

const PLACEHOLDER: &str = "REQUIRED \u{2014} complete per your CUI/records program";

/// The kinds in the order of the index, with their folder and label.
const KINDS: [(&str, &str, &str); 9] = [
    ("user:preference", "Preferences", "Preference"),
    ("user:decision", "Decisions", "Decision"),
    ("user:goal", "Goals", "Goal"),
    ("user:interest", "Interests", "Interest"),
    ("user:skill", "Skills", "Skill"),
    ("user:behavior", "Behaviors", "Behavior"),
    ("user:personality", "Personality", "Trait"),
    ("user:relationship", "Relationships", "Relationship"),
    ("user:link", "Links", "Link"),
];

/// One file to write, under the destination folder.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct VaultFile {
    /// The path inside the destination, with `/`.
    pub path: String,
    /// The content.
    pub content: String,
}

impl std::fmt::Debug for VaultFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Path and content hold stored text.
        write!(f, "VaultFile({} bytes)", self.content.len())
    }
}

/// What an export holds (`VaultSummary`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Summary {
    /// The notes.
    pub entities: usize,
    /// The facts in them.
    pub facts: usize,
    /// The files.
    pub files: usize,
    /// The compartments asked for.
    pub scopes: Vec<Scope>,
    /// Whether CUI is among them.
    pub included_cui: bool,
    /// SHA-256 over every path and content, by path.
    pub payload_sha256: String,
}

/// A built export.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Build {
    /// The files.
    pub files: Vec<VaultFile>,
    /// What they hold.
    pub summary: Summary,
}

/// A built CUI archive.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Archive {
    /// The files and what they hold.
    pub build: Build,
    /// SHA-256 over the inventory of the manifest.
    pub manifest_sha256: String,
}

/// `CuiDesignation`: what the CUI officer fills in. What is absent is marked as required.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the fields of the TypeScript interface"
)]
pub struct Designation {
    /// The banner; `CUI` when blank.
    pub banner: Option<Text>,
    /// Category markings.
    pub categories: Option<Vec<Text>>,
    /// Designating agency.
    pub designating_agency: Option<Text>,
    /// Controlled by.
    pub controlled_by: Option<Text>,
    /// Point of contact.
    pub poc: Option<Text>,
    /// Dissemination controls.
    pub dissemination_controls: Option<Vec<Text>>,
    /// Decontrol event or date.
    pub decontrol: Option<Text>,
    /// Records schedule item.
    pub records_schedule: Option<Text>,
    /// Disposition.
    pub disposition: Option<Text>,
    /// Retention.
    pub retention: Option<Text>,
    /// Who exports.
    pub reviewer: Option<Text>,
}

impl Designation {
    /// The designation of a request. `None` when a member has another type than it should have.
    pub fn from_json(object: &Object) -> Option<Self> {
        let text = |key: &str| match object.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(s)) => Some(Some(s.clone())),
            Some(_) => None,
        };
        let list = |key: &str| match object.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| match item {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map(Some),
            Some(_) => None,
        };
        Some(Self {
            banner: text("banner")?,
            categories: list("categories")?,
            designating_agency: text("designatingAgency")?,
            controlled_by: text("controlledBy")?,
            poc: text("poc")?,
            dissemination_controls: list("disseminationControls")?,
            decontrol: text("decontrol")?,
            records_schedule: text("recordsSchedule")?,
            disposition: text("disposition")?,
            retention: text("retention")?,
            reviewer: text("reviewer")?,
        })
    }
}

// ── safety ───────────────────────────────────────────────────────────────────

/// A code point that is never written as it is: controls but newline and tab, invisible, bidirectional and tag
/// characters.
fn dangerous(c: u32) -> bool {
    (c < 0x20 && c != 0x0A && c != 0x09)
        || c == 0x7F
        || matches!(
            c,
            0x200B..=0x200D | 0x2060 | 0xFEFF | 0x180E | 0x202A..=0x202E | 0x2066..=0x2069 | 0x061C | 0xE0000..=0xE007F
        )
}

/// `escapeMarkdown` of `safe_export.ts`: Markdown's characters escaped, dangerous code points spelled out. Half a
/// surrogate pair becomes U+FFFD, as it does in the written file.
pub fn escape_markdown(text: &Text) -> String {
    let mut out = String::new();
    for c in text.code_points() {
        if dangerous(c) {
            // Writing to a String cannot fail.
            let _ = write!(out, "\\u{{{c:x}}}");
        } else {
            let c = char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER);
            if "\\`*_{}[]()#+-!|<>".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

fn escape(text: &str) -> String {
    escape_markdown(&Text::from(text))
}

/// `isSafeUrl`: a strict http(s) URL without a dangerous code point, which may become a link.
pub fn is_safe_url(url: &Text) -> bool {
    let url = url.to_string_lossy();
    let rest = ["http://", "https://"].iter().find_map(|scheme| {
        url.get(..scheme.len())
            .filter(|head| head.eq_ignore_ascii_case(scheme))
            .and_then(|_| url.get(scheme.len()..))
    });
    rest.is_some_and(|rest| {
        !rest.is_empty()
            && !rest
                .chars()
                .any(|c| is_js_space(c) || ")>]<\"'`\\".contains(c))
            && !url.chars().any(|c| dangerous(c.into()))
    })
}

/// A link when the URL is safe, else escaped text. What is shown is always escaped.
fn link(url: &Text) -> String {
    let shown = escape_markdown(url);
    if is_safe_url(url) {
        format!("[{shown}]({})", url.to_string_lossy())
    } else {
        shown
    }
}

/// A quoted YAML scalar.
fn yaml(text: &Text) -> String {
    let escaped = escape_markdown(text)
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// The name of an entity's file, which links between notes use.
fn slug(name: &Text, id: &Text) -> String {
    static OTHER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\p{L}\p{N} _-]").expect("the pattern is fixed"));
    let decomposed = DecomposingNormalizer::new_nfkd()
        .normalize(&name.to_string_lossy())
        .into_owned();
    let kept = OTHER.replace_all(&decomposed, "");
    // Runs of spaces and hyphens become one hyphen.
    let mut dashed = String::with_capacity(kept.len());
    for c in kept.chars() {
        if c == ' ' || c == '-' {
            if !dashed.ends_with('-') {
                dashed.push('-');
            }
        } else {
            dashed.push(c);
        }
    }
    let trimmed = dashed.strip_prefix('-').unwrap_or(&dashed);
    let trimmed = trimmed.strip_suffix('-').unwrap_or(trimmed);
    let head: Vec<u16> = trimmed.encode_utf16().take(48).collect();
    let mut base = String::from_utf16_lossy(&head);
    if base.is_empty() {
        base.push_str("entity");
    }
    // A short, stable part of the id keeps two entities apart.
    let tail = id.slice_utf16(id.len_utf16().saturating_sub(6), id.len_utf16());
    format!("{base}-{}", tail.to_string_lossy())
}

// ── order ────────────────────────────────────────────────────────────────────

/// ASCII punctuation and symbols in the order of the root collation.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// The weights of a text, compared level by level: the base characters, then the marks on each, then the case.
#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
struct CollationKey {
    base: Vec<(u8, u32)>,
    marks: Vec<Vec<u32>>,
    upper: Vec<bool>,
}

fn collation_key(s: &str) -> CollationKey {
    static MARK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\p{M}$").expect("the pattern is fixed"));
    let mut key = CollationKey::default();
    for c in DecomposingNormalizer::new_nfd().normalize(s).chars() {
        // Controls and invisible characters do not count.
        if (c.is_control() && !is_js_space(c))
            || matches!(u32::from(c), 0xAD | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
        {
            continue;
        }
        if MARK.is_match(c.encode_utf8(&mut [0; 4])) {
            // Acute sorts before grave, then breve, circumflex, caron, ring, diaeresis.
            let rank = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}"
                .chars()
                .position(|m| m == c)
                .and_then(|i| u32::try_from(i).ok())
                .unwrap_or_else(|| u32::from(c));
            if let Some(last) = key.marks.last_mut() {
                last.push(rank);
            }
            continue;
        }
        // Letters that differ from a plainer spelling at the second level only.
        let variant = match c {
            'ø' => Some(("o", false)),
            'Ø' => Some(("o", true)),
            'ł' => Some(("l", false)),
            'Ł' => Some(("l", true)),
            'đ' | 'ð' => Some(("d", false)),
            'Đ' | 'Ð' => Some(("d", true)),
            'æ' => Some(("ae", false)),
            'Æ' => Some(("ae", true)),
            'œ' => Some(("oe", false)),
            'Œ' => Some(("oe", true)),
            'ß' => Some(("ss", false)),
            'ẞ' => Some(("ss", true)),
            _ => None,
        };
        let mut one = [0; 4];
        let (spelled, upper) =
            variant.unwrap_or_else(|| (c.encode_utf8(&mut one), c.is_uppercase()));
        for (n, letter) in spelled.chars().enumerate() {
            let lower = letter.to_lowercase().next().unwrap_or(letter);
            let alike = match letter {
                '\u{2018}' | '\u{2019}' => '\'',
                '\u{201C}' | '\u{201D}' => '"',
                '\u{2010}'..='\u{2015}' => '-',
                _ => lower,
            };
            let weight = if is_js_space(letter) {
                (0, u32::from(letter))
            } else if let Some(rank) = PUNCTUATION.find(alike).and_then(|i| u32::try_from(i).ok()) {
                (1, rank * 2 + u32::from(alike != lower))
            } else if letter.is_numeric() {
                (3, letter.to_digit(10).unwrap_or_else(|| u32::from(letter)))
            } else if letter.is_alphabetic() {
                (4, u32::from(alike))
            } else {
                (2, u32::from(letter))
            };
            key.base.push(weight);
            key.marks.push(if n == 0 && variant.is_some() {
                vec![u32::MAX]
            } else {
                Vec::new()
            });
            key.upper.push(upper);
        }
    }
    key
}

/// `a.localeCompare(b)` as ICU's root order gives it for the scripts names are likely in: space, punctuation,
/// digits, letters; then accents; then case, lower first. Not the whole of ICU (only the special letters listed in
/// `collation_key`, no reordering of scripts beyond code point order).
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    collation_key(a).cmp(&collation_key(b))
}

// ── notes ────────────────────────────────────────────────────────────────────

/// The lines as the content of a file.
fn document(lines: &[String]) -> String {
    let mut content = lines.join("\n");
    content.push('\n');
    content
}

fn sha256(text: &str) -> String {
    crate::js::hex(&Sha256::digest(text.as_bytes()))
}

fn by_path(files: &[VaultFile]) -> Vec<&VaultFile> {
    let mut sorted: Vec<&VaultFile> = files.iter().collect();
    sorted.sort_by(|a, b| locale_compare(&a.path, &b.path));
    sorted
}

/// One hash over the whole export, the fingerprint the audit records.
fn payload_sha(files: &[VaultFile]) -> String {
    let mut hash = Sha256::new();
    for (n, file) in by_path(files).into_iter().enumerate() {
        // The TypeScript source joins the files with a NUL.
        if n > 0 {
            hash.update([0]);
        }
        hash.update(file.path.as_bytes());
        hash.update(b"\n");
        hash.update(file.content.as_bytes());
    }
    crate::js::hex(&hash.finalize())
}

/// `${value}` of a number field.
fn template(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => crate::js::number_text(*n),
        Some(Value::String(s)) => s.to_string_lossy().into_owned(),
        Some(Value::Array(_) | Value::Object(_)) => "[object Object]".into(),
    }
}

/// `Math.round((confidence ?? 0) * 100)%`.
fn percent(confidence: Option<&Value>) -> String {
    let n = match confidence {
        None | Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => *n,
        Some(Value::String(s)) => s.to_string_lossy().trim().parse().unwrap_or(f64::NAN),
        Some(_) => f64::NAN,
    };
    let n = n * 100.0;
    // `Math.round`: halves go up.
    let rounded = if n - n.floor() >= 0.5 {
        n.floor() + 1.0
    } else {
        n.floor()
    };
    format!("{}%", crate::js::number_text(rounded))
}

/// The folder and label of a kind.
fn kind_of(kind: &Text) -> (&'static str, &'static str) {
    KINDS
        .iter()
        .find(|(k, ..)| kind == k)
        .map_or(("Other", "Fact"), |&(_, dir, label)| (dir, label))
}

/// The active facts of the scopes, per entity.
fn facts_by_entity<'a>(graph: &'a Graph, scopes: &[Scope]) -> HashMap<&'a Text, Vec<&'a Fact>> {
    let mut by_entity: HashMap<&Text, Vec<&Fact>> = HashMap::new();
    for fact in &graph.facts {
        if fact.status() == "active" && scopes.iter().any(|s| fact.scope() == s.as_str()) {
            by_entity.entry(fact.entity_id()).or_default().push(fact);
        }
    }
    by_entity
}

struct Rendered {
    entities: usize,
    facts: usize,
    files: Vec<VaultFile>,
}

/// The slug and the name of each exported entity, by id.
type Names<'a> = HashMap<&'a Text, (String, &'a Text)>;

/// The lines of the note of one entity: front matter, facts, and the links to other exported entities.
fn note(
    entity: &Entity,
    facts: &[&Fact],
    related: Option<&Vec<(&Text, &Text)>>,
    names: &Names<'_>,
    marking: Option<&str>,
) -> Vec<String> {
    let (dir, label) = kind_of(entity.kind());
    let mut scopes: Vec<&Text> = facts.iter().map(|f| f.scope()).collect();
    scopes.sort_by(|a, b| a.utf16().cmp(b.utf16()));
    scopes.dedup();
    let scopes: Vec<String> = scopes.into_iter().map(yaml).collect();
    let mut lines: Vec<String> = Vec::new();
    if let Some(banner) = marking {
        lines.extend([banner.into(), String::new()]);
    }
    lines.extend([
        "---".into(),
        format!("title: {}", yaml(entity.name())),
        format!("kind: {}", yaml(entity.kind())),
        format!("trust: {}", yaml(entity.trust_label())),
        format!("confidence: {}", template(entity.0.get("confidence"))),
        format!("entity_id: {}", yaml(entity.id())),
        format!("scopes: [{}]", scopes.join(", ")),
        format!("tags: [personal-kg, {}]", dir.to_ascii_lowercase()),
        "---".into(),
        String::new(),
        format!("# {}", escape_markdown(entity.name())),
        String::new(),
        format!(
            "> {label} \u{b7} trust **{}**",
            escape_markdown(entity.trust_label())
        ),
        String::new(),
        "## Facts".into(),
        String::new(),
    ]);
    let is_link = entity.kind() == "user:link";
    for fact in facts {
        let body = if is_link && is_safe_url(fact.statement()) {
            link(fact.statement())
        } else {
            escape_markdown(fact.statement())
        };
        let mark = if marking.is_some() { "(CUI) " } else { "" };
        let provenance = fact
            .source_session_id()
            .filter(|s| !s.is_empty())
            .map_or_else(String::new, |s| {
                format!(" \u{b7} session `{}`", escape_markdown(s))
            });
        lines.push(format!(
            "- {mark}{body} _({} \u{b7} {})_{provenance}",
            escape_markdown(fact.trust_label()),
            percent(fact.0.get("confidence")),
        ));
    }
    // A link entity also gives its URL as a link.
    if is_link && is_safe_url(entity.name()) {
        lines.extend([String::new(), format!("**Link:** {}", link(entity.name()))]);
    }
    if let Some(related) = related {
        lines.extend([String::new(), "## Related".into(), String::new()]);
        for (to, relation) in related {
            if let Some((file, name)) = names.get(to) {
                lines.push(format!(
                    "- {} \u{2192} [[{file}|{}]]",
                    escape_markdown(relation),
                    escape_markdown(name)
                ));
            }
        }
    }
    if let Some(banner) = marking {
        lines.extend([String::new(), "---".into(), String::new(), banner.into()]);
    }
    lines
}

/// One note per entity that has a fact in the scopes. `marking` is the CUI banner: it wraps each note and marks
/// each fact.
fn render(graph: &Graph, scopes: &[Scope], marking: Option<&str>) -> Rendered {
    let by_entity = facts_by_entity(graph, scopes);
    let kept: Vec<&Entity> = graph
        .entities
        .iter()
        .filter(|e| by_entity.contains_key(e.id()))
        .collect();
    let mut names = Names::new();
    for entity in &kept {
        names.insert(
            entity.id(),
            (slug(entity.name(), entity.id()), entity.name()),
        );
    }
    let mut edges: HashMap<&Text, Vec<(&Text, &Text)>> = HashMap::new();
    for l in &graph.links {
        if names.contains_key(l.from_entity_id()) && names.contains_key(l.to_entity_id()) {
            edges
                .entry(l.from_entity_id())
                .or_default()
                .push((l.to_entity_id(), l.relation()));
        }
    }

    let mut files = Vec::with_capacity(kept.len());
    let mut fact_count = 0;
    for entity in &kept {
        let Some(facts) = by_entity.get(entity.id()) else {
            continue;
        };
        let Some((file, _)) = names.get(entity.id()) else {
            continue;
        };
        fact_count += facts.len();
        let (dir, _) = kind_of(entity.kind());
        let lines = note(entity, facts, edges.get(entity.id()), &names, marking);
        files.push(VaultFile {
            path: format!("{dir}/{file}.md"),
            content: document(&lines),
        });
    }
    Rendered {
        entities: kept.len(),
        facts: fact_count,
        files,
    }
}

/// `buildVault`: a note per entity and the `_index.md` map. CUI is in it only when its scope is among `scopes`.
/// `now` is the ISO time of the export.
pub fn build_vault(graph: &Graph, scopes: &[Scope], now: &str) -> Build {
    let included_cui = scopes.contains(&Scope::Cui);
    let Rendered {
        entities,
        facts,
        files,
    } = render(graph, scopes, None);

    let by_entity = facts_by_entity(graph, scopes);
    let listed: Vec<String> = scopes.iter().map(|s| format!("`{}`", s.as_str())).collect();
    let mut index: Vec<String> = vec![
        "---".into(),
        "title: \"Personal knowledge graph\"".into(),
        "tags: [personal-kg, index]".into(),
        "---".into(),
        String::new(),
        "# Personal knowledge graph".into(),
        String::new(),
        format!(
            "> Exported {} from LucidAgentIDE \u{b7} compartments: {}",
            escape(now),
            listed.join(", ")
        ),
        String::new(),
        if included_cui {
            "> [!warning] This vault INCLUDES CUI-compartment notes. Handle per your CUI policy."
                .into()
        } else {
            "> [!note] CUI-compartment knowledge is excluded from this vault by design (ADR-0012)."
                .into()
        },
        String::new(),
    ];
    for (kind, dir, _) in KINDS {
        let mut items: Vec<(&Entity, usize)> = graph
            .entities
            .iter()
            .filter(|e| e.kind() == kind)
            .filter_map(|e| by_entity.get(e.id()).map(|f| (e, f.len())))
            .collect();
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| {
            locale_compare(&a.0.name().to_string_lossy(), &b.0.name().to_string_lossy())
        });
        index.extend([format!("## {dir}"), String::new()]);
        for (entity, count) in items {
            index.push(format!(
                "- [[{}|{}]] \u{b7} {count} fact{}",
                slug(entity.name(), entity.id()),
                escape_markdown(entity.name()),
                if count == 1 { "" } else { "s" }
            ));
        }
        index.push(String::new());
    }
    let mut all = vec![VaultFile {
        path: "_index.md".into(),
        content: document(&index),
    }];
    all.extend(files);
    let summary = Summary {
        entities,
        facts,
        files: all.len(),
        scopes: scopes.to_vec(),
        included_cui,
        payload_sha256: payload_sha(&all),
    };
    Build {
        files: all,
        summary,
    }
}

// ── CUI archive ──────────────────────────────────────────────────────────────

/// `JSON.stringify(value, null, 2)`.
fn pretty(value: &Value, indent: usize, out: &mut String) {
    let line = |out: &mut String, indent: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', indent));
    };
    match value {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                line(out, indent + 2);
                pretty(item, indent + 2, out);
            }
            line(out, indent);
            out.push(']');
        }
        Value::Object(object) if object.iter().next().is_some() => {
            out.push('{');
            for (n, (key, item)) in object.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                line(out, indent + 2);
                Value::String(key.clone()).write(out);
                out.push_str(": ");
                pretty(item, indent + 2, out);
            }
            line(out, indent);
            out.push('}');
        }
        scalar => scalar.write(out),
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count of entries in memory is far below 2^53"
)]
fn count(n: usize) -> Value {
    Value::Number(n as f64)
}

fn strings(items: &[Text]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

/// The designation value, or that it is still required.
fn or_required(value: Option<&Text>) -> Text {
    value.cloned().unwrap_or_else(|| PLACEHOLDER.into())
}

/// The cover sheet, after the SF-901 form.
fn cover_sheet(
    d: &Designation,
    banner: &Text,
    categories: &[Text],
    now: &str,
    held: &Rendered,
) -> String {
    let shown = |value: &Option<Text>| escape_markdown(&or_required(value.as_ref()));
    let banner_line = banner.to_string_lossy().into_owned();
    let marks: Vec<String> = categories
        .iter()
        .map(|c| format!("`{}`", escape_markdown(c)))
        .collect();
    let controls = match &d.dissemination_controls {
        Some(c) if !c.is_empty() => c.iter().map(escape_markdown).collect::<Vec<_>>().join(", "),
        _ => escape("NONE \u{2014} set per policy"),
    };
    let (entities, facts) = (held.entities, held.facts);
    document(&[
        banner_line.clone(),
        String::new(),
        "# CONTROLLED UNCLASSIFIED INFORMATION \u{2014} Archive cover sheet".into(),
        String::new(),
        "This package contains Controlled Unclassified Information (CUI). Handle, store, and"
            .into(),
        "transmit per 32 CFR Part 2002 and your agency CUI program. Do not post to public".into(),
        "systems. Destroy or decontrol per the records schedule below.".into(),
        String::new(),
        "## Designation".into(),
        format!("- Banner: **{}**", escape_markdown(banner)),
        format!("- Category marking(s): {}", marks.join(", ")),
        format!("- Designating agency: {}", shown(&d.designating_agency)),
        format!("- Controlled by: {}", shown(&d.controlled_by)),
        format!("- Dissemination controls: {controls}"),
        format!("- Decontrol (event/date): {}", shown(&d.decontrol)),
        format!("- Point of contact: {}", shown(&d.poc)),
        String::new(),
        "## Records management (NARA)".into(),
        format!("- Records schedule: {}", shown(&d.records_schedule)),
        format!("- Disposition: {}", shown(&d.disposition)),
        format!("- Retention: {}", shown(&d.retention)),
        "- Transfer format: markdown + JSON (Obsidian-compatible vault)".into(),
        String::new(),
        format!(
            "> Exported {} from LucidAgentIDE \u{b7} scope: `cui` only \u{b7} {entities} entit{}, {facts} fact{}.",
            escape(now),
            if entities == 1 { "y" } else { "ies" },
            if facts == 1 { "" } else { "s" }
        ),
        String::new(),
        banner_line,
    ])
}

/// The manifest file of `files` and the hash over its inventory.
fn manifest_of(
    d: &Designation,
    banner: Text,
    categories: &[Text],
    now: &str,
    held: &Rendered,
    files: &[VaultFile],
) -> (VaultFile, String) {
    let inventory = Value::Array(
        by_path(files)
            .into_iter()
            .map(|f| {
                Value::Object(
                    Object::new()
                        .with("path", f.path.as_str())
                        .with("sha256", sha256(&f.content))
                        .with("bytes", count(f.content.len())),
                )
            })
            .collect(),
    );
    let mut compact = String::new();
    inventory.write(&mut compact);
    let manifest_sha256 = sha256(&compact);

    let required = |value: &Option<Text>| or_required(value.as_ref());
    let cui = Object::new()
        .with("banner", banner)
        .with("categories", strings(categories))
        .with("designating_agency", required(&d.designating_agency))
        .with("controlled_by", required(&d.controlled_by))
        .with("poc", required(&d.poc))
        .with(
            "dissemination_controls",
            strings(d.dissemination_controls.as_deref().unwrap_or_default()),
        )
        .with("decontrol", required(&d.decontrol));
    let records = Object::new()
        .with("authority", "NARA")
        .with("records_schedule", required(&d.records_schedule))
        .with("disposition", required(&d.disposition))
        .with("retention", required(&d.retention))
        .with("transfer_format", "markdown+json (Obsidian vault)");
    let export = Object::new()
        .with("exported_at", now)
        .with(
            "exported_by",
            d.reviewer.clone().map_or(Value::Null, Value::String),
        )
        .with("tool", "LucidAgentIDE P9.4")
        .with("scope", "cui");
    let counts = Object::new()
        .with("entities", count(held.entities))
        .with("facts", count(held.facts))
        .with("files", count(files.len()));
    let manifest = Value::Object(
        Object::new()
            .with("format", "lucid-cui-archive.v1")
            .with("notice", "Controlled Unclassified Information. Tool-marked scaffolding; designation values must be completed and verified by an authorized CUI/records officer (32 CFR 2002; NARA records schedule).")
            .with("cui", cui)
            .with("records_management", records)
            .with("export", export)
            .with("counts", counts)
            .with("inventory", inventory)
            .with(
                "integrity",
                Object::new().with("algorithm", "SHA-256").with("manifest_sha256", manifest_sha256.as_str()),
            ),
    );
    let mut content = String::new();
    pretty(&manifest, 0, &mut content);
    content.push('\n');
    let file = VaultFile {
        path: "_CUI_MANIFEST.json".into(),
        content,
    };
    (file, manifest_sha256)
}

/// `buildCuiArchive`: the CUI notes with banner and portion marks, a cover sheet, and a manifest with a SHA-256
/// inventory. The tool marks and packages; it does not certify a designation.
pub fn build_cui_archive(graph: &Graph, now: &str, designation: &Designation) -> Archive {
    let banner = designation
        .banner
        .as_ref()
        .map(super::adapters::trim)
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "CUI".into());
    let categories = match &designation.categories {
        Some(c) if !c.is_empty() => c.clone(),
        _ => vec![PLACEHOLDER.into()],
    };
    let mut held = render(graph, &[Scope::Cui], Some(&banner.to_string_lossy()));
    let mut files = vec![VaultFile {
        path: "_CUI_COVER_SHEET.md".into(),
        content: cover_sheet(designation, &banner, &categories, now, &held),
    }];
    files.append(&mut held.files);
    let (manifest, manifest_sha256) =
        manifest_of(designation, banner, &categories, now, &held, &files);
    files.insert(0, manifest);
    let summary = Summary {
        entities: held.entities,
        facts: held.facts,
        files: files.len(),
        scopes: vec![Scope::Cui],
        included_cui: true,
        payload_sha256: payload_sha(&files),
    };
    Archive {
        build: Build { files, summary },
        manifest_sha256,
    }
}

// ── audit ────────────────────────────────────────────────────────────────────

/// The audited actions of the personal store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set (invariant 8)")]
pub enum AuditEvent {
    /// A vault export.
    VaultExported,
    /// A CUI archive.
    CuiArchived,
    /// CUI facts moved into their own store.
    CuiMigrated,
    /// The CUI store destroyed.
    CuiDestroyed,
    /// A chat export imported.
    FactsImported,
}

impl AuditEvent {
    /// Its name in `EventName`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VaultExported => "personal_vault_exported",
            Self::CuiArchived => "personal_cui_archived",
            Self::CuiMigrated => "personal_cui_migrated",
            Self::CuiDestroyed => "personal_cui_destroyed",
            Self::FactsImported => "personal_facts_imported",
        }
    }
}

/// One line of the audit file, newline and all, as `Telemetry.emit` writes it. `fields` are counts and hashes:
/// never content, never a destination.
pub fn audit_line(event: AuditEvent, fields: &Object) -> String {
    let mut record = Object::new()
        .with("event_id", snowflake())
        .with("ts", now_iso())
        .with("event", event.as_str())
        .with("run_id", snowflake())
        .with("session_id", "personal");
    for (key, value) in fields.iter() {
        record.set(key.clone(), value.clone());
    }
    let mut line = String::new();
    record.write(&mut line);
    line.push('\n');
    line
}

/// The audit fields of a vault export or a CUI archive.
pub fn export_audit_fields(summary: &Summary, manifest_sha256: Option<&str>) -> Object {
    let scopes = summary
        .scopes
        .iter()
        .map(|s| Value::from(s.as_str()))
        .collect();
    let mut fields = Object::new()
        .with("scopes", Value::Array(scopes))
        .with("included_cui", summary.included_cui)
        .with("entities", count(summary.entities))
        .with("facts", count(summary.facts))
        .with("files", count(summary.files))
        .with("payload_sha256", summary.payload_sha256.as_str());
    if let Some(manifest) = manifest_sha256 {
        fields.set("manifest_sha256", manifest);
    }
    fields
}

/// The entry of the store's export trail (`recordExport`), for [`super::ops::record_export`]. `dest` is where the
/// files went.
pub fn export_event(
    summary: &Summary,
    manifest_sha256: Option<&str>,
    dest: &str,
    reviewer: Option<&Text>,
) -> Object {
    let scopes = summary
        .scopes
        .iter()
        .map(|s| Value::from(s.as_str()))
        .collect();
    let mut event = Object::new()
        .with(
            "kind",
            if manifest_sha256.is_some() {
                "cui-archive"
            } else {
                "vault"
            },
        )
        .with("scopes", Value::Array(scopes))
        .with("entity_count", count(summary.entities))
        .with("fact_count", count(summary.facts))
        .with("file_count", count(summary.files))
        .with("payload_sha256", summary.payload_sha256.as_str());
    if let Some(manifest) = manifest_sha256 {
        event.set("manifest_sha256", manifest);
    }
    event.set("dest", dest);
    if let Some(reviewer) = reviewer {
        event.set("reviewer", reviewer.clone());
    }
    event.set("included_cui", summary.included_cui);
    event
}
