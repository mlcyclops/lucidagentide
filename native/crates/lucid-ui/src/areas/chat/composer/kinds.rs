// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-ATTACH.1 (ADR-0598): what a file attachment is, pure. Port of `desktop/attach_kinds.ts`:
//! the extension table, the refused formats, the hard limits, the byte formatter and the
//! engine's staged-attachment shape. Golden pairs: `native/fixtures/lucid-ui/chat/gen_kinds.ts`.

use serde_json::Value as Json;

/// What a file is (`AttachKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum AttachKind {
    /// PDF.
    Pdf,
    /// Word.
    Word,
    /// Spreadsheet.
    Sheet,
    /// Slides.
    Slides,
    /// Markdown.
    Markdown,
    /// Plain text.
    Text,
    /// Source code.
    Code,
    /// Structured data.
    Data,
    /// Web page or style.
    Web,
    /// Image.
    Image,
    /// Anything else (accepted only as UTF-8 text).
    Other,
}

impl AttachKind {
    /// The TS string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Word => "word",
            Self::Sheet => "sheet",
            Self::Slides => "slides",
            Self::Markdown => "markdown",
            Self::Text => "text",
            Self::Code => "code",
            Self::Data => "data",
            Self::Web => "web",
            Self::Image => "image",
            Self::Other => "other",
        }
    }

    /// The kind named `s`; an unknown string is [`Self::Other`].
    #[must_use]
    pub fn parse(s: &str) -> Self {
        [
            Self::Pdf,
            Self::Word,
            Self::Sheet,
            Self::Slides,
            Self::Markdown,
            Self::Text,
            Self::Code,
            Self::Data,
            Self::Web,
            Self::Image,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
        .unwrap_or(Self::Other)
    }
}

/// How a kind's text is obtained on the engine (`AttachExtract`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum AttachExtract {
    /// PDF text.
    Pdf,
    /// Word XML.
    Docx,
    /// Excel XML.
    Xlsx,
    /// `PowerPoint` XML.
    Pptx,
    /// The bytes as UTF-8.
    Utf8,
    /// The image path.
    Image,
}

impl AttachExtract {
    /// The TS string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Utf8 => "utf8",
            Self::Image => "image",
        }
    }
}

/// One row of the extension table (`AttachKindInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachKindInfo {
    /// The kind.
    pub kind: AttachKind,
    /// The label people read ("PDF document").
    pub label: String,
    /// How its text is extracted.
    pub extract: AttachExtract,
}

/// The known extension `ext` (lower case, no dot), or `None` (`ATTACH_EXT`).
#[must_use]
pub fn known_ext(ext: &str) -> Option<(AttachKind, &'static str, AttachExtract)> {
    use AttachExtract as X;
    use AttachKind as K;
    Some(match ext {
        "pdf" => (K::Pdf, "PDF document", X::Pdf),
        "docx" => (K::Word, "Word document", X::Docx),
        "xlsx" => (K::Sheet, "Excel workbook", X::Xlsx),
        "csv" => (K::Sheet, "CSV spreadsheet", X::Utf8),
        "tsv" => (K::Sheet, "TSV spreadsheet", X::Utf8),
        "pptx" => (K::Slides, "PowerPoint presentation", X::Pptx),
        "md" | "markdown" => (K::Markdown, "Markdown document", X::Utf8),
        "txt" => (K::Text, "Plain text", X::Utf8),
        "log" => (K::Text, "Log file", X::Utf8),
        "rtf" => (K::Text, "Rich text", X::Utf8),
        "json" => (K::Data, "JSON data", X::Utf8),
        "jsonl" => (K::Data, "JSON Lines data", X::Utf8),
        "yaml" | "yml" => (K::Data, "YAML data", X::Utf8),
        "toml" => (K::Data, "TOML data", X::Utf8),
        "xml" => (K::Data, "XML data", X::Utf8),
        "ini" => (K::Data, "INI settings", X::Utf8),
        "sql" => (K::Data, "SQL script", X::Utf8),
        "html" | "htm" => (K::Web, "HTML page", X::Utf8),
        "css" => (K::Web, "CSS stylesheet", X::Utf8),
        "svg" => (K::Web, "SVG drawing", X::Utf8),
        "ts" => (K::Code, "TypeScript source", X::Utf8),
        "tsx" => (K::Code, "TypeScript React source", X::Utf8),
        "js" => (K::Code, "JavaScript source", X::Utf8),
        "jsx" => (K::Code, "JavaScript React source", X::Utf8),
        "mjs" => (K::Code, "JavaScript module", X::Utf8),
        "py" => (K::Code, "Python source", X::Utf8),
        "rs" => (K::Code, "Rust source", X::Utf8),
        "go" => (K::Code, "Go source", X::Utf8),
        "java" => (K::Code, "Java source", X::Utf8),
        "kt" => (K::Code, "Kotlin source", X::Utf8),
        "cs" => (K::Code, "C# source", X::Utf8),
        "c" => (K::Code, "C source", X::Utf8),
        "h" => (K::Code, "C header", X::Utf8),
        "cpp" => (K::Code, "C++ source", X::Utf8),
        "hpp" => (K::Code, "C++ header", X::Utf8),
        "rb" => (K::Code, "Ruby source", X::Utf8),
        "php" => (K::Code, "PHP source", X::Utf8),
        "swift" => (K::Code, "Swift source", X::Utf8),
        "sh" => (K::Code, "Shell script", X::Utf8),
        "ps1" => (K::Code, "PowerShell script", X::Utf8),
        "bat" => (K::Code, "Batch script", X::Utf8),
        "png" => (K::Image, "PNG image", X::Image),
        "jpg" | "jpeg" => (K::Image, "JPEG image", X::Image),
        "webp" => (K::Image, "WebP image", X::Image),
        "gif" => (K::Image, "GIF image", X::Image),
        _ => return None,
    })
}

/// Hard limits (`ATTACH_LIMITS`); a managed policy may lower them, never raise.
pub mod limits {
    /// Files per message, images included.
    pub const FILES: usize = 10;
    /// Bytes per file.
    pub const BYTES: u64 = 25 * 1024 * 1024;
    /// Extracted characters kept per file in a prompt.
    pub const PROMPT_CHARS_PER_FILE: u64 = 40_000;
    /// Extracted characters across all files in one prompt.
    pub const PROMPT_CHARS_TOTAL: u64 = 120_000;
    /// Characters extracted and scanned per file at most.
    pub const EXTRACT_CHARS: u64 = 4_000_000;
    /// Days a staged copy is kept.
    pub const RETENTION_DAYS: u32 = 7;
    /// Files staged from one folder.
    pub const FOLDER_FILES: usize = 25;
}

/// The lower-case extension of a file name, without the dot ("" when none) (`attachExt`).
#[must_use]
pub fn attach_ext(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or_default();
    match base.rfind('.') {
        Some(dot) if dot > 0 && dot < base.len() - 1 => base[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// What a file is, from its name (`attachKindOf`).
#[must_use]
pub fn attach_kind_of(name: &str) -> AttachKindInfo {
    let ext = attach_ext(name);
    match known_ext(&ext) {
        Some((kind, label, extract)) => AttachKindInfo {
            kind,
            label: label.to_owned(),
            extract,
        },
        None => AttachKindInfo {
            kind: AttachKind::Other,
            label: if ext.is_empty() {
                "File".to_owned()
            } else {
                format!(".{ext} file")
            },
            extract: AttachExtract::Utf8,
        },
    }
}

/// Why a file cannot be attached by its name alone, or `None` (`attachRefusal`).
#[must_use]
pub fn attach_refusal(name: &str) -> Option<&'static str> {
    const ARCHIVE: &str = "Archives cannot be attached: add the files inside it instead.";
    const PROGRAM: &str = "Programs cannot be attached.";
    Some(match attach_ext(name).as_str() {
        "doc" => "Save it as .docx and add it again: the old Word format cannot be read safely.",
        "xls" => {
            "Save it as .xlsx or .csv and add it again: the old Excel format cannot be read safely."
        }
        "ppt" => {
            "Save it as .pptx and add it again: the old PowerPoint format cannot be read safely."
        }
        "exe" | "dll" => PROGRAM,
        "msi" => "Installers cannot be attached.",
        "zip" | "7z" | "rar" => ARCHIVE,
        _ => return None,
    })
}

/// `n / d` to one decimal, ties up (JS `toFixed(1)` on these exact ratios).
fn fixed1(n: u64, d: u64) -> String {
    let tenths = (u128::from(n) * 20 + u128::from(d)) / (u128::from(d) * 2);
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// A byte count for people ("812 B", "14.2 KB", "3.1 MB") (`formatBytes`).
#[must_use]
pub fn format_bytes(n: u64) -> String {
    const K: u64 = 1024;
    if n < K {
        format!("{n} B")
    } else if n < K * K {
        if n < 10 * K {
            format!("{} KB", fixed1(n, K))
        } else {
            format!("{} KB", (n + K / 2) / K)
        }
    } else {
        format!("{} MB", fixed1(n, K * K))
    }
}

/// `n` with US thousands separators (`toLocaleString("en-US")`).
#[must_use]
pub fn en_us(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A staged attachment as the engine reports it (`StagedAttachment`). Paths are display data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedAttachment {
    /// Engine id; rides the next send.
    pub id: String,
    /// File name.
    pub name: String,
    /// Extension.
    pub ext: String,
    /// Kind.
    pub kind: AttachKind,
    /// Kind label.
    pub label: String,
    /// Size.
    pub bytes: u64,
    /// Where the user's file came from.
    pub source_path: Option<String>,
    /// The managed copy.
    pub staged_path: String,
    /// Characters of text extracted.
    pub chars: u64,
    /// More text exists than goes into a prompt.
    pub truncated: bool,
    /// Page count, when known.
    pub pages: Option<u64>,
    /// Invisible characters removed before the scan.
    pub hidden_removed: Option<u64>,
}

impl StagedAttachment {
    /// Reads the engine's JSON; `None` when `id` or `name` is missing.
    #[must_use]
    pub fn from_json(v: &Json) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
        let n = |k: &str| v.get(k).and_then(Json::as_u64);
        let name = s("name")?;
        Some(Self {
            id: s("id")?,
            ext: s("ext").unwrap_or_else(|| attach_ext(&name)),
            kind: AttachKind::parse(&s("kind").unwrap_or_default()),
            label: s("label").unwrap_or_else(|| attach_kind_of(&name).label),
            bytes: n("bytes").unwrap_or(0),
            source_path: s("sourcePath").filter(|p| !p.is_empty()),
            staged_path: s("stagedPath").unwrap_or_default(),
            chars: n("chars").unwrap_or(0),
            truncated: v.get("truncated").and_then(Json::as_bool) == Some(true),
            pages: n("pages").filter(|p| *p > 0),
            hidden_removed: n("hiddenRemoved").filter(|p| *p > 0),
            name,
        })
    }
}

/// The managed policy as the bars see it (`AttachPolicyView`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachPolicy {
    /// Attachments allowed at all.
    pub enabled: bool,
    /// Files per message.
    pub files: usize,
    /// Bytes per file.
    pub bytes: u64,
    /// Days a copy is kept.
    pub retention_days: u32,
}

impl AttachPolicy {
    /// Off (fail-closed: an engine that has not answered).
    pub const OFF: Self = Self {
        enabled: false,
        files: 0,
        bytes: 0,
        retention_days: limits::RETENTION_DAYS,
    };

    /// The engine's policy clamped to the hard limits (`effectivePolicy`): a policy can lower a
    /// limit, never raise it. `None` reads as [`Self::OFF`].
    #[must_use]
    pub fn effective(raw: Option<&Json>) -> Self {
        let Some(p) = raw else { return Self::OFF };
        let num = |k: &str| p.get(k).and_then(Json::as_f64).unwrap_or(0.0).floor();
        let clamp = |x: f64, hi: u64| -> u64 {
            if x.is_nan() || x <= 0.0 {
                0
            } else if x >= 9.0e15 {
                hi
            } else {
                // ponytail: x is a finite non-negative integer below 2^53 here.
                format!("{x:.0}").parse::<u64>().map_or(hi, |v| v.min(hi))
            }
        };
        let files = usize::try_from(clamp(
            num("files"),
            u64::try_from(limits::FILES).unwrap_or(0),
        ))
        .unwrap_or(0);
        let bytes = clamp(num("bytes"), limits::BYTES);
        let days = clamp(num("retentionDays"), u64::from(u32::MAX));
        Self {
            enabled: p.get("enabled").and_then(Json::as_bool) == Some(true)
                && files > 0
                && bytes > 0,
            files,
            bytes,
            retention_days: u32::try_from(days)
                .ok()
                .filter(|d| *d > 0)
                .unwrap_or(limits::RETENTION_DAYS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_fixture() {
        let fx: Json = serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/chat/kinds.json"
        ))
        .expect("kinds.json");
        for c in fx["names"].as_array().expect("names") {
            let name = c["name"].as_str().expect("name");
            assert_eq!(attach_ext(name), c["ext"].as_str().expect("ext"), "{name}");
            let k = attach_kind_of(name);
            assert_eq!(k.kind.as_str(), c["kind"]["kind"], "{name}");
            assert_eq!(
                k.label,
                c["kind"]["label"].as_str().expect("label"),
                "{name}"
            );
            assert_eq!(k.extract.as_str(), c["kind"]["extract"], "{name}");
            assert_eq!(attach_refusal(name), c["refusal"].as_str(), "{name}");
        }
        for c in fx["bytes"].as_array().expect("bytes") {
            let n = c["n"].as_u64().expect("n");
            assert_eq!(format_bytes(n), c["out"].as_str().expect("out"), "{n}");
        }
        for c in fx["policy"].as_array().expect("policy") {
            let raw = c.get("in").filter(|v| !v.is_null());
            let p = AttachPolicy::effective(raw);
            let w = &c["out"];
            assert_eq!(p.enabled, w["enabled"].as_bool().expect("enabled"), "{c}");
            assert_eq!(u64::try_from(p.files).ok(), w["files"].as_u64(), "{c}");
            assert_eq!(Some(p.bytes), w["bytes"].as_u64(), "{c}");
            assert_eq!(
                Some(u64::from(p.retention_days)),
                w["retentionDays"].as_u64()
            );
        }
        assert_eq!(en_us(1_234_567), "1,234,567");
        assert_eq!(en_us(999), "999");
    }
}
