// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a file attachment is, from its name: kind, label, extractor, limits.

/// Broad kind of an attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum AttachKind {
    /// PDF document.
    Pdf,
    /// Word document.
    Word,
    /// Spreadsheet.
    Sheet,
    /// Slide deck.
    Slides,
    /// Markdown text.
    Markdown,
    /// Plain text.
    Text,
    /// Source code.
    Code,
    /// Structured data.
    Data,
    /// Web page.
    Web,
    /// Image.
    Image,
    /// Anything else.
    Other,
}

impl AttachKind {
    /// The wire string the TypeScript side uses.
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
}

/// How a kind's text is obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum AttachExtract {
    /// PDF document.
    Pdf,
    /// Word document, unzipped.
    Docx,
    /// Excel workbook, unzipped.
    Xlsx,
    /// `PowerPoint` deck, unzipped.
    Pptx,
    /// Read as UTF-8 text.
    Utf8,
    /// Image.
    Image,
}

impl AttachExtract {
    /// The wire string the TypeScript side uses.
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

/// Kind, display label and extractor for one file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachKindInfo {
    /// Broad kind.
    pub kind: AttachKind,
    /// Display label.
    pub label: String,
    /// Extractor to use.
    pub extract: AttachExtract,
}

use AttachExtract::{Docx, Image as ImgX, Pdf as PdfX, Pptx, Utf8, Xlsx};
use AttachKind as K;

static EXT: &[(&str, AttachKind, &str, AttachExtract)] = &[
    ("pdf", K::Pdf, "PDF document", PdfX),
    ("docx", K::Word, "Word document", Docx),
    ("xlsx", K::Sheet, "Excel workbook", Xlsx),
    ("csv", K::Sheet, "CSV spreadsheet", Utf8),
    ("tsv", K::Sheet, "TSV spreadsheet", Utf8),
    ("pptx", K::Slides, "PowerPoint presentation", Pptx),
    ("md", K::Markdown, "Markdown document", Utf8),
    ("markdown", K::Markdown, "Markdown document", Utf8),
    ("txt", K::Text, "Plain text", Utf8),
    ("log", K::Text, "Log file", Utf8),
    ("rtf", K::Text, "Rich text", Utf8),
    ("json", K::Data, "JSON data", Utf8),
    ("jsonl", K::Data, "JSON Lines data", Utf8),
    ("yaml", K::Data, "YAML data", Utf8),
    ("yml", K::Data, "YAML data", Utf8),
    ("toml", K::Data, "TOML data", Utf8),
    ("xml", K::Data, "XML data", Utf8),
    ("ini", K::Data, "INI settings", Utf8),
    ("sql", K::Data, "SQL script", Utf8),
    ("html", K::Web, "HTML page", Utf8),
    ("htm", K::Web, "HTML page", Utf8),
    ("css", K::Web, "CSS stylesheet", Utf8),
    ("svg", K::Web, "SVG drawing", Utf8),
    ("ts", K::Code, "TypeScript source", Utf8),
    ("tsx", K::Code, "TypeScript React source", Utf8),
    ("js", K::Code, "JavaScript source", Utf8),
    ("jsx", K::Code, "JavaScript React source", Utf8),
    ("mjs", K::Code, "JavaScript module", Utf8),
    ("py", K::Code, "Python source", Utf8),
    ("rs", K::Code, "Rust source", Utf8),
    ("go", K::Code, "Go source", Utf8),
    ("java", K::Code, "Java source", Utf8),
    ("kt", K::Code, "Kotlin source", Utf8),
    ("cs", K::Code, "C# source", Utf8),
    ("c", K::Code, "C source", Utf8),
    ("h", K::Code, "C header", Utf8),
    ("cpp", K::Code, "C++ source", Utf8),
    ("hpp", K::Code, "C++ header", Utf8),
    ("rb", K::Code, "Ruby source", Utf8),
    ("php", K::Code, "PHP source", Utf8),
    ("swift", K::Code, "Swift source", Utf8),
    ("sh", K::Code, "Shell script", Utf8),
    ("ps1", K::Code, "PowerShell script", Utf8),
    ("bat", K::Code, "Batch script", Utf8),
    ("png", K::Image, "PNG image", ImgX),
    ("jpg", K::Image, "JPEG image", ImgX),
    ("jpeg", K::Image, "JPEG image", ImgX),
    ("webp", K::Image, "WebP image", ImgX),
    ("gif", K::Image, "GIF image", ImgX),
];

static REFUSED: &[(&str, &str)] = &[
    (
        "doc",
        "Save it as .docx and add it again: the old Word format cannot be read safely.",
    ),
    (
        "xls",
        "Save it as .xlsx or .csv and add it again: the old Excel format cannot be read safely.",
    ),
    (
        "ppt",
        "Save it as .pptx and add it again: the old PowerPoint format cannot be read safely.",
    ),
    ("exe", "Programs cannot be attached."),
    ("dll", "Programs cannot be attached."),
    ("msi", "Installers cannot be attached."),
    (
        "zip",
        "Archives cannot be attached: add the files inside it instead.",
    ),
    (
        "7z",
        "Archives cannot be attached: add the files inside it instead.",
    ),
    (
        "rar",
        "Archives cannot be attached: add the files inside it instead.",
    ),
];

/// Known extensions (lower case, no dot) in source order: `(ext, kind, label, extract)`.
pub fn ext_table() -> &'static [(&'static str, AttachKind, &'static str, AttachExtract)] {
    EXT
}

/// Refused extensions and the reason shown to the user, in source order.
pub fn refused_table() -> &'static [(&'static str, &'static str)] {
    REFUSED
}

/// Attachment limits; a managed policy may lower them, never raise them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachLimits {
    /// Most files per message.
    pub files: u32,
    /// Most bytes per file.
    pub bytes: u64,
    /// Prompt characters allowed per file.
    pub prompt_chars_per_file: u32,
    /// Prompt characters allowed across all files.
    pub prompt_chars_total: u32,
    /// Most characters extracted from one file.
    pub extract_chars: u32,
    /// Days an attachment is kept.
    pub retention_days: u32,
    /// Most files taken from one folder.
    pub folder_files: u32,
}

/// Default limits, equal to the TypeScript `ATTACH_LIMITS`.
pub const ATTACH_LIMITS: AttachLimits = AttachLimits {
    files: 10,
    bytes: 25 * 1024 * 1024,
    prompt_chars_per_file: 40_000,
    prompt_chars_total: 120_000,
    extract_chars: 4_000_000,
    retention_days: 7,
    folder_files: 25,
};

/// Lower-case extension of the last `/` or `\` segment, without the dot (empty when none).
pub fn attach_ext(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    match base.rfind('.') {
        Some(dot) if dot > 0 && dot < base.len() - 1 => base[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// What a file is, from its name. Unknown extensions are `Other` (accepted only as UTF-8 text).
pub fn attach_kind_of(name: &str) -> AttachKindInfo {
    let ext = attach_ext(name);
    match EXT.iter().find(|e| e.0 == ext) {
        Some(&(_, kind, label, extract)) => AttachKindInfo {
            kind,
            label: label.to_string(),
            extract,
        },
        None => AttachKindInfo {
            kind: K::Other,
            label: if ext.is_empty() {
                "File".to_string()
            } else {
                format!(".{ext} file")
            },
            extract: Utf8,
        },
    }
}

/// Why a file cannot be attached by its name alone.
pub fn attach_refusal(name: &str) -> Option<&'static str> {
    let ext = attach_ext(name);
    REFUSED.iter().find(|e| e.0 == ext).map(|e| e.1)
}

/// JS `Number.prototype.toFixed` for `x >= 1`: exact decimal ties round up, not half-even.
fn to_fixed(x: f64, digits: usize) -> String {
    // x >= 1 has at most 52 fractional bits, so 60 decimals print its exact value.
    let exact = format!("{x:.60}");
    let frac = exact.split_once('.').map_or("", |(_, f)| f);
    let tie = frac.as_bytes()[digits] == b'5' && frac[digits + 1..].bytes().all(|b| b == b'0');
    // One ulp up is never a tie and cannot cross another rounding boundary.
    let x = if tie {
        f64::from_bits(x.to_bits() + 1)
    } else {
        x
    };
    format!("{x:.digits$}")
}

/// JS number to string for `0 <= n < 1024`.
fn js_small(n: f64) -> String {
    if n == 0.0 {
        "0".to_string()
    } else if n < 1e-6 {
        format!("{n:e}")
    } else {
        format!("{n}")
    }
}

/// A byte count for people ("812 B", "14.2 KB", "3.1 MB"); empty for NaN, infinite or negative.
pub fn format_bytes(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        return String::new();
    }
    if n < 1024.0 {
        return format!("{} B", js_small(n));
    }
    if n < 1024.0 * 1024.0 {
        let digits = usize::from(n < 10.0 * 1024.0);
        return format!("{} KB", to_fixed(n / 1024.0, digits));
    }
    format!("{} MB", to_fixed(n / 1024.0 / 1024.0, 1))
}
