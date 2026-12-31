// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Attachments on the Ask Lucid prompt bar (prompt bar `ask-lucid`): the "+" menu, the drop
//! target, pasted images, the image chips and the file tray (`desktop/renderer/ask_lucid_panel.ts`
//! P-ASKLUCID.8 and P-ATTACH.1, `attach_ui.ts`, `attach_kinds.ts`, `composer_attachments.ts`).
//!
//! Images are kept on the bar as data URLs and go with the next question (`images`). Every other
//! file goes through the shared pipeline: `POST /api/attachments` copies, extracts and scans it,
//! and only a file the engine accepted rides the next question by id (`attachments`). Whether
//! attachments are allowed at all is the managed policy the engine reports; this module shows it.

use lucid_base::number::to_fixed;
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use egui::accesskit::Role as A11yRole;
use egui::{
    Button, ColorImage, Event, Frame, Image, Key, Margin, Modifiers, Rect, RichText, Sense,
    TextureHandle, TextureOptions, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::tip_text::tip_value;
use lucid_ui_kit::widgets::{Popover, icon_button, one_line_label, tooltip};
use serde_json::Value as Json;

use crate::areas::chat::composer::attach_menu::{
    PlusEvent, PlusItemId, PlusMenu, PlusMenuConfig, item_text, plus_button_tip,
};
use crate::areas::chat::composer::tray::off_thread;
use crate::areas::settings::form::clicked_once;
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError};

const KB: f64 = 1024.0;
const MB: f64 = KB * KB;

/// A count as a JS number (counts here are small).
fn num(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// A string as a JSON string, escaped as `JSON.stringify` does.
fn quote(s: &str) -> String {
    Json::from(s).to_string()
}

/// Images per question (`MAX_ATTACHMENTS`).
pub const MAX_ATTACHMENTS: usize = 6;
/// Decoded bytes per image (`MAX_ATTACHMENT_BYTES`, 12 MB).
pub const MAX_ATTACHMENT_BYTES: f64 = 12.0 * MB;
/// Files per message, images included, at most (`ATTACH_LIMITS.files`).
pub const LIMIT_FILES: f64 = 10.0;
/// Bytes per file at most (`ATTACH_LIMITS.bytes`, 25 MB).
pub const LIMIT_BYTES: f64 = 25.0 * MB;
/// Days a staged copy is kept by default (`ATTACH_LIMITS.retentionDays`).
pub const RETENTION_DAYS: f64 = 7.0;
/// The managed policy (`GET`).
pub const POLICY_PATH: &str = "/api/attachments/policy";
/// Stages one file (`POST`).
pub const STAGE_PATH: &str = "/api/attachments";
/// Drops one staged copy (`POST`).
pub const REMOVE_PATH: &str = "/api/attachments/remove";
/// The drop zone's hint.
pub const DROP_HINT: &str = "Drop files to ask about them";
/// The note when the user sends while files are still being staged.
pub const STILL_STAGING: &str =
    "Ask again in a moment: the files are still being copied and scanned.";
/// A file refused because attachments are off.
pub const OFF_REASON: &str = "File attachments are turned off by your organization's policy.";
/// The "+" button's accessible name.
pub const PLUS_LABEL: &str = "Add files and more";
/// The "+" menu's accessible name.
pub const MENU_LABEL: &str = "Add to this prompt";
/// The remove button of an image chip.
pub const REMOVE_IMAGE: &str = "Remove image";

/// Known extensions: kind and label (`ATTACH_EXT`).
const ATTACH_EXT: &[(&str, &str, &str)] = &[
    ("pdf", "pdf", "PDF document"),
    ("docx", "word", "Word document"),
    ("xlsx", "sheet", "Excel workbook"),
    ("csv", "sheet", "CSV spreadsheet"),
    ("tsv", "sheet", "TSV spreadsheet"),
    ("pptx", "slides", "PowerPoint presentation"),
    ("md", "markdown", "Markdown document"),
    ("markdown", "markdown", "Markdown document"),
    ("txt", "text", "Plain text"),
    ("log", "text", "Log file"),
    ("rtf", "text", "Rich text"),
    ("json", "data", "JSON data"),
    ("jsonl", "data", "JSON Lines data"),
    ("yaml", "data", "YAML data"),
    ("yml", "data", "YAML data"),
    ("toml", "data", "TOML data"),
    ("xml", "data", "XML data"),
    ("ini", "data", "INI settings"),
    ("sql", "data", "SQL script"),
    ("html", "web", "HTML page"),
    ("htm", "web", "HTML page"),
    ("css", "web", "CSS stylesheet"),
    ("svg", "web", "SVG drawing"),
    ("ts", "code", "TypeScript source"),
    ("tsx", "code", "TypeScript React source"),
    ("js", "code", "JavaScript source"),
    ("jsx", "code", "JavaScript React source"),
    ("mjs", "code", "JavaScript module"),
    ("py", "code", "Python source"),
    ("rs", "code", "Rust source"),
    ("go", "code", "Go source"),
    ("java", "code", "Java source"),
    ("kt", "code", "Kotlin source"),
    ("cs", "code", "C# source"),
    ("c", "code", "C source"),
    ("h", "code", "C header"),
    ("cpp", "code", "C++ source"),
    ("hpp", "code", "C++ header"),
    ("rb", "code", "Ruby source"),
    ("php", "code", "PHP source"),
    ("swift", "code", "Swift source"),
    ("sh", "code", "Shell script"),
    ("ps1", "code", "PowerShell script"),
    ("bat", "code", "Batch script"),
    ("png", "image", "PNG image"),
    ("jpg", "image", "JPEG image"),
    ("jpeg", "image", "JPEG image"),
    ("webp", "image", "WebP image"),
    ("gif", "image", "GIF image"),
];

/// Formats refused by name, with a reason the user can act on (`ATTACH_REFUSED_EXT`).
const ATTACH_REFUSED_EXT: &[(&str, &str)] = &[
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

/// The lower-case extension of a file name, without the dot, `""` when none (`attachExt`).
pub fn attach_ext(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    match base.rfind('.') {
        Some(dot) if dot > 0 && dot < base.len() - 1 => base[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// What a file is from its name: kind and label (`attachKindOf`). Unknown extensions are
/// `"other"`, labelled `.ext file` (or `File`).
pub fn attach_kind_of(name: &str) -> (&'static str, String) {
    let ext = attach_ext(name);
    match ATTACH_EXT.iter().find(|(e, ..)| *e == ext) {
        Some((_, kind, label)) => (kind, (*label).to_owned()),
        None if ext.is_empty() => ("other", "File".to_owned()),
        None => ("other", format!(".{ext} file")),
    }
}

/// Why a file cannot be attached by its name alone (`attachRefusal`).
pub fn attach_refusal(name: &str) -> Option<&'static str> {
    let ext = attach_ext(name);
    ATTACH_REFUSED_EXT
        .iter()
        .find(|(e, _)| *e == ext)
        .map(|(_, why)| *why)
}

/// A byte count for people: `812 B`, `14 KB`, `3.1 MB` (`formatBytes`, `toFixed` rounding half up).
pub fn format_bytes(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        return String::new();
    }
    if n < KB {
        format!("{n} B")
    } else if n < MB {
        format!("{} KB", to_fixed(n / KB, usize::from(n < 10.0 * KB)))
    } else {
        format!("{} MB", to_fixed(n / MB, 1))
    }
}

/// The managed attachment policy as the bars apply it (`EffectivePolicy`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Policy {
    /// Attachments are allowed (and the limits leave room for one).
    pub enabled: bool,
    /// Files per message, images included.
    pub files: f64,
    /// Bytes per file.
    pub bytes: f64,
    /// Days a staged copy is kept.
    pub retention_days: f64,
}

impl Policy {
    /// Attachments off: what an engine that did not answer reads as (fail-closed).
    pub const OFF: Self = Self {
        enabled: false,
        files: 0.0,
        bytes: 0.0,
        retention_days: RETENTION_DAYS,
    };
}

/// The policy the engine reported, clamped to the hard limits (`effectivePolicy`): a policy can
/// lower a limit, never raise it. `None` (no answer) is [`Policy::OFF`].
pub fn effective_policy(raw: Option<&Json>) -> Policy {
    let Some(p) = raw.filter(|p| p.is_object()) else {
        return Policy::OFF;
    };
    let num = |k: &str| p.get(k).and_then(Json::as_f64).unwrap_or(f64::NAN);
    // `Math.max(0, Math.min(floor(x), limit))`; NaN clamps to 0 here where JS would keep NaN and
    // then fail every comparison, which reads the same: nothing fits.
    let clamp = |x: f64, limit: f64| {
        let f = x.floor();
        if f.is_nan() || f <= 0.0 {
            0.0
        } else {
            f.min(limit)
        }
    };
    let files = clamp(num("files"), LIMIT_FILES);
    let bytes = clamp(num("bytes"), LIMIT_BYTES);
    let days = num("retentionDays");
    Policy {
        enabled: p.get("enabled") == Some(&Json::Bool(true)) && files > 0.0 && bytes > 0.0,
        files,
        bytes,
        retention_days: if days > 0.0 { days } else { RETENTION_DAYS },
    }
}

/// The type a browser gives an image file from its extension, `""` for anything else (the Rust
/// side has no `File.type`; the image path only needs these four).
pub fn image_mime_of(name: &str) -> &'static str {
    match attach_ext(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "",
    }
}

/// Whether a file takes the image path instead of the tray (`isRoutedImage`): a PNG, JPEG, WebP
/// or GIF type, and a name with no extension or an image one.
pub fn is_routed_image(name: &str, mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if !matches!(
        m.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    ) {
        return false;
    }
    let ext = attach_ext(name);
    ext.is_empty() || attach_kind_of(name).0 == "image"
}

/// The note for a drop that held folders (`folderDropNote(folders, false)`: Ask Lucid has no Add
/// folder); empty when none.
pub fn folder_drop_note(folders: usize) -> String {
    match folders {
        0 => String::new(),
        1 => "A folder was not added: drop the files themselves.".to_owned(),
        n => format!("{n} folders were not added: drop the files themselves."),
    }
}

/// The note for files that are not images when there is no file tray (ASK-049).
pub fn non_image_note(others: usize) -> String {
    let what = if others == 1 {
        "One file was".to_owned()
    } else {
        format!("{others} files were")
    };
    format!("{what} not attached: Ask Lucid takes images (PNG, JPEG, WebP or GIF) here.")
}

/// The note under a reply when no picture of the screen went (`shotSkipLine`); empty otherwise.
pub fn shot_skip_line(skip: Option<&str>) -> &'static str {
    match skip {
        Some("secret-on-screen") => {
            "No picture was sent: the screen shows something shaped like a key or token."
        }
        Some("screen-withheld") => {
            "No picture was sent: the screen did not pass the security scan."
        }
        Some("model-refused") => "No picture was sent: this model did not accept one.",
        _ => "",
    }
}

/// The note under a reply when the model could not look at the user's images (`attachedLine`).
pub fn attached_line(attached: Option<&str>) -> &'static str {
    if attached == Some("model-refused") {
        "This model cannot read images, so Lucid answered from your text alone. Pick a model that reads images to ask about a picture."
    } else {
        ""
    }
}

/// The question that goes: the trimmed text, else a line for images or files alone (ASK-052);
/// empty when there is nothing to ask.
pub fn question_text(raw: &str, images: usize, files: usize) -> String {
    let t = raw.trim();
    if !t.is_empty() {
        t.to_owned()
    } else if images > 0 {
        format!(
            "Look at the attached image{}.",
            if images > 1 { "s" } else { "" }
        )
    } else if files > 0 {
        format!(
            "Read the attached file{}.",
            if files > 1 { "s" } else { "" }
        )
    } else {
        String::new()
    }
}

/// An image on the bar (`Attachment`).
#[derive(Clone)]
pub struct Attached {
    /// Chip id.
    pub id: String,
    /// The data URL that goes with the question.
    pub data_url: Arc<str>,
    /// Its MIME type.
    pub mime_type: String,
    /// The file name, when it had one.
    pub name: Option<String>,
    /// Decoded bytes.
    pub bytes: f64,
    /// Pixels to draw the thumbnail from, when known (a pasted image).
    pub pixels: Option<Arc<ColorImage>>,
    tex: Option<TextureHandle>,
}

impl std::fmt::Debug for Attached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attached")
            .field("id", &self.id)
            .field("mime_type", &self.mime_type)
            .field("name", &self.name)
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

/// Checks an image data URL against the type, count and size limits (`acceptAttachment`).
///
/// # Errors
///
/// The reason it was refused, in the user's words.
pub fn accept_attachment(
    count: usize,
    data_url: String,
    id: String,
    name: &str,
) -> Result<Attached, String> {
    let Some((mime_type, b64)) = super::image_card::parse_image_data_url(&data_url) else {
        return Err("only PNG, JPEG, WebP or GIF images can be attached".to_owned());
    };
    if count >= MAX_ATTACHMENTS {
        return Err(format!("up to {MAX_ATTACHMENTS} images per message"));
    }
    let pad = if b64.ends_with("==") {
        2.0
    } else if b64.ends_with('=') {
        1.0
    } else {
        0.0
    };
    let bytes = ((num(b64.len()) * 3.0 / 4.0).floor() - pad).max(0.0);
    if bytes > MAX_ATTACHMENT_BYTES {
        return Err("each image must be under 12 MB".to_owned());
    }
    let name = name.trim();
    Ok(Attached {
        id,
        mime_type,
        name: (!name.is_empty()).then(|| name.to_owned()),
        bytes,
        data_url: data_url.into(),
        pixels: None,
        tex: None,
    })
}

/// A file the engine staged (`StagedAttachment`). Paths are display data.
#[derive(Debug, Clone, PartialEq)]
pub struct Staged {
    /// Staged id; this is what rides the question.
    pub id: String,
    /// File name.
    pub name: String,
    /// Extension.
    pub ext: String,
    /// Kind (`pdf`, `code`, ...).
    pub kind: String,
    /// Kind label.
    pub label: String,
    /// Size.
    pub bytes: f64,
    /// Where the file came from.
    pub source_path: Option<String>,
    /// The managed copy.
    pub staged_path: String,
    /// Characters of text extracted.
    pub chars: f64,
    /// More text exists than goes into a prompt.
    pub truncated: bool,
    /// Pages, when known.
    pub pages: Option<f64>,
    /// Invisible characters removed before the scan.
    pub hidden_removed: Option<f64>,
}

impl Staged {
    fn from_json(v: &Json) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
        let n = |k: &str| v.get(k).and_then(Json::as_f64);
        Some(Self {
            id: s("id")?,
            name: s("name").unwrap_or_default(),
            ext: s("ext").unwrap_or_default(),
            kind: s("kind").unwrap_or_default(),
            label: s("label").unwrap_or_default(),
            bytes: n("bytes").unwrap_or(0.0),
            source_path: s("sourcePath").filter(|p| !p.is_empty()),
            staged_path: s("stagedPath").unwrap_or_default(),
            chars: n("chars").unwrap_or(0.0),
            truncated: v.get("truncated") == Some(&Json::Bool(true)),
            pages: n("pages").filter(|p| *p != 0.0),
            hidden_removed: n("hiddenRemoved").filter(|p| *p != 0.0),
        })
    }
}

/// The `data` of an engine answer, as the bridge's `post`/`getData` return it: `None` when the call
/// failed, the body is not JSON, or it has no `data`.
fn data_of(res: Result<String, EngineError>) -> Option<Json> {
    let v: Json = serde_json::from_str(&res.ok()?).ok()?;
    v.get("data").filter(|d| !d.is_null()).cloned()
}

/// What `POST /api/attachments` answered (`StageResult`): `None` when the engine did not answer,
/// else the staged file or why not.
pub fn parse_stage_result(res: Result<String, EngineError>) -> Option<Result<Staged, String>> {
    let d = data_of(res)?;
    if d.get("ok") == Some(&Json::Bool(true)) {
        return d.get("attachment").and_then(Staged::from_json).map(Ok);
    }
    Some(Err(d
        .get("error")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()))
}

/// The body the tray posts to stage a file: `{name, dataBase64, mimeType?, sourcePath?}`, keys in
/// the bridge's order.
pub fn stage_request(name: &str, bytes: &[u8], mime: &str, source_path: Option<&str>) -> String {
    let mut out = format!(
        "{{\"name\":{},\"dataBase64\":\"{}\"",
        quote(name),
        base64(bytes)
    );
    if !mime.is_empty() {
        out.push_str(",\"mimeType\":");
        out.push_str(&quote(mime));
    }
    if let Some(p) = source_path {
        out.push_str(",\"sourcePath\":");
        out.push_str(&quote(p));
    }
    out.push('}');
    out
}

/// Standard base64 with padding (what `FileReader` and `Buffer.toString("base64")` give).
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= c.len() {
                let idx = u8::try_from((n >> shift) & 63).unwrap_or_default();
                out.push(char::from(T[usize::from(idx)]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A pasted image as a PNG data URL.
// ponytail: stored (uncompressed) deflate, so a large paste can pass the 12 MB image limit sooner
// than the browser's PNG would; a real encoder needs a dependency.
pub fn png_data_url(img: &ColorImage) -> String {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        let start = out.len();
        out.extend_from_slice(&kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let [width, height] = img.resolution();
    let mut raw = Vec::with_capacity(height * (width * 4 + 1));
    for row in img.pixels().chunks(width.max(1)) {
        raw.push(0);
        for p in row {
            raw.extend_from_slice(&p.to_srgba_unmultiplied());
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(0xFFFF).collect();
    for (i, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(i + 1 == blocks.len()));
        let len = u16::try_from(block.len()).unwrap_or(u16::MAX);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    if blocks.is_empty() {
        zlib.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &x in &raw {
        s1 = (s1 + u32::from(x)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    for edge in [width, height] {
        ihdr.extend_from_slice(&u32::try_from(edge).unwrap_or(u32::MAX).to_be_bytes());
    }
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, *b"IHDR", &ihdr);
    chunk(&mut png, *b"IDAT", &zlib);
    chunk(&mut png, *b"IEND", &[]);
    format!("data:image/png;base64,{}", base64(&png))
}

/// Where a file on the tray stands (`TrayState`, plus `sent` for a user bubble).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChipState {
    /// Being copied and scanned.
    Staging,
    /// Staged; goes with the next question.
    Ready,
    /// Refused; the user dismisses it.
    Blocked,
    /// Out with a question.
    Sending,
    /// Went with a question (a user bubble).
    Sent,
}

/// A file chip (`ChipView`).
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    /// File name.
    pub name: String,
    /// Extension.
    pub ext: String,
    /// Kind.
    pub kind: String,
    /// Kind label.
    pub label: String,
    /// Size.
    pub bytes: f64,
    /// Where it came from.
    pub source_path: Option<String>,
    /// State.
    pub state: ChipState,
    /// Why it was blocked.
    pub reason: Option<String>,
    /// The staged file, once the engine accepted it.
    pub staged: Option<Staged>,
}

impl Chip {
    fn of_name(name: &str, bytes: f64, source_path: Option<String>) -> Self {
        let (kind, label) = attach_kind_of(name);
        Self {
            name: name.to_owned(),
            ext: attach_ext(name),
            kind: kind.to_owned(),
            label,
            bytes,
            source_path,
            state: ChipState::Staging,
            reason: None,
            staged: None,
        }
    }

    fn of_staged(a: &Staged, state: ChipState) -> Self {
        Self {
            name: a.name.clone(),
            ext: a.ext.clone(),
            kind: a.kind.clone(),
            label: a.label.clone(),
            bytes: a.bytes,
            source_path: a.source_path.clone(),
            state,
            reason: None,
            staged: Some(a.clone()),
        }
    }

    /// The word after the name: the state, or the size (`STATE_WORD ?? formatBytes`).
    pub fn meta(&self) -> String {
        match self.state {
            ChipState::Staging => "Scanning".to_owned(),
            ChipState::Blocked => "Blocked".to_owned(),
            ChipState::Sending => "Sending".to_owned(),
            ChipState::Ready | ChipState::Sent => format_bytes(self.bytes),
        }
    }

    /// The chip's tooltip, a tip value (`chipTip`).
    pub fn tip(&self, retention_days: f64) -> String {
        let group = |n: f64| {
            let s = format!("{}", n.round());
            let mut out = String::new();
            for (i, c) in s.chars().enumerate() {
                if i > 0 && (s.len() - i) % 3 == 0 && c.is_ascii_digit() {
                    out.push(',');
                }
                out.push(c);
            }
            out
        };
        #[expect(clippy::float_cmp, reason = "JS `n === 1`")]
        let plural = |n: f64, one: &str, many: &str| {
            format!("{} {}", group(n), if n == 1.0 { one } else { many })
        };
        let mut lines = Vec::new();
        if self.source_path.is_some() || self.state != ChipState::Sent {
            lines.push(format!(
                "Source: {}",
                self.source_path
                    .as_deref()
                    .unwrap_or("Not available in the browser")
            ));
        }
        lines.push(if self.ext.is_empty() {
            format!("Type: {}", self.label)
        } else {
            format!("Type: .{} ({})", self.ext, self.label)
        });
        lines.push(format!("Size: {}", format_bytes(self.bytes)));
        let staged = self.staged.as_ref();
        if let Some(a) = staged.filter(|a| !a.staged_path.is_empty()) {
            lines.push(format!(
                "Copy: {} (kept {})",
                a.staged_path,
                plural(retention_days, "day", "days")
            ));
        }
        match (self.state, staged) {
            (ChipState::Blocked, _) => lines.push(format!(
                "Blocked: {}",
                self.reason
                    .as_deref()
                    .filter(|r| !r.is_empty())
                    .unwrap_or("It could not be attached.")
            )),
            (ChipState::Staging, _) => lines.push("Copying and scanning".to_owned()),
            (_, Some(a)) => {
                if let Some(p) = a.pages {
                    lines.push(format!("Pages: {}", group(p)));
                }
                lines.push(format!(
                    "Text: {}{}",
                    plural(a.chars, "character", "characters"),
                    if a.truncated {
                        " (the prompt carries the first part; the agent can read the rest from the copy)"
                    } else {
                        ""
                    }
                ));
                if let Some(h) = a.hidden_removed {
                    lines.push(format!(
                        "Cleaned: {} (zero-width or text-direction marks) removed before the scan",
                        plural(h, "invisible character", "invisible characters")
                    ));
                }
            }
            _ => {}
        }
        tip_value(&self.name, Some(&lines.join("\n")))
    }
}

/// What went with one question: the images and the staged files (shown in its user bubble).
#[derive(Debug, Clone, Default)]
pub struct Sent {
    /// Images.
    pub images: Vec<Attached>,
    /// Staged files.
    pub files: Vec<Staged>,
}

impl Sent {
    /// The ids of the files, for `settle`.
    pub fn file_ids(&self) -> Vec<String> {
        self.files.iter().map(|f| f.id.clone()).collect()
    }

    /// `body` (the question's JSON, ending in `,"stream":true}`) with `images` and `attachments`
    /// added before `stream`, as the bridge spreads them in.
    pub fn add_to_body(&self, body: String) -> String {
        if self.images.is_empty() && self.files.is_empty() {
            return body;
        }
        let tail = super::wire::STREAM_TAIL;
        debug_assert!(body.ends_with(tail), "a question body ends with {tail}");
        let Some(head) = body.strip_suffix(tail) else {
            return body;
        };
        let list = |items: Vec<&str>| Json::from(items).to_string();
        let mut out = head.to_owned();
        if !self.images.is_empty() {
            out.push_str(",\"images\":");
            out.push_str(&list(self.images.iter().map(|a| &*a.data_url).collect()));
        }
        if !self.files.is_empty() {
            out.push_str(",\"attachments\":");
            out.push_str(&list(self.files.iter().map(|a| a.id.as_str()).collect()));
        }
        out.push_str(tail);
        out
    }
}

/// A file the user added. Its bytes are read only once the checks on its name and size let it
/// through, and then off the UI thread.
#[derive(Debug)]
pub struct Incoming {
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub size: f64,
    /// Where it came from.
    pub source_path: Option<String>,
    data: Data,
}

#[derive(Debug)]
enum Data {
    /// Already in memory, or why it could not be read.
    Bytes(Result<Vec<u8>, String>),
    /// A dropped file, opened once when it was dropped: the bytes read later come from the
    /// same file whose size was checked, and never more than that size.
    File(std::fs::File, u64),
    /// An image pasted into the input.
    Pasted(Arc<ColorImage>),
}

impl Incoming {
    /// Bytes already in memory.
    pub fn from_bytes(name: String, bytes: Vec<u8>, source_path: Option<String>) -> Self {
        Self {
            name,
            size: num(bytes.len()),
            source_path,
            data: Data::Bytes(Ok(bytes)),
        }
    }

    /// An image pasted into the input (`Event::PasteImage`).
    fn pasted(img: Arc<ColorImage>) -> Self {
        Self {
            name: String::new(),
            size: 0.0,
            source_path: None,
            data: Data::Pasted(img),
        }
    }

    /// The file at `path`: opened and sized now, read later. `None` when it is no file that opens.
    fn opened(path: &Path) -> Option<Self> {
        // Asked before the open, which would wait on a pipe.
        std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)?;
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok().filter(std::fs::Metadata::is_file)?;
        Some(Self {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size: f64::from(u32::try_from(meta.len()).unwrap_or(u32::MAX)),
            source_path: path
                .is_absolute()
                .then(|| path.to_string_lossy().into_owned()),
            data: Data::File(file, meta.len()),
        })
    }

    /// A file that cannot be opened or sized, with what there is of it.
    fn closed(path: &Path, bytes: Result<Vec<u8>, String>) -> Self {
        Self {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size: bytes.as_ref().map_or(0.0, |b| num(b.len())),
            source_path: path
                .is_absolute()
                .then(|| path.to_string_lossy().into_owned()),
            data: Data::Bytes(bytes),
        }
    }

    /// A dropped file: its size from the file system, its bytes later. Where the size cannot be
    /// read (no real path), the bytes are read now to learn it.
    pub fn dropped(d: &egui::DroppedFileHandle) -> Self {
        Self::opened(d.path()).unwrap_or_else(|| Self::closed(d.path(), d.bytes()))
    }

    /// A file picked in the dialog or typed as a path.
    fn picked(path: &Path) -> Self {
        Self::opened(path)
            .unwrap_or_else(|| Self::closed(path, Err("It could not be opened.".to_owned())))
    }

    fn read(self) -> Result<Vec<u8>, String> {
        match self.data {
            Data::Bytes(b) => b,
            Data::Pasted(_) => Err("A pasted image has no file bytes.".to_owned()),
            Data::File(mut f, checked) => {
                use std::io::{Read as _, Seek as _};
                let mut out = Vec::new();
                f.rewind()
                    .and_then(|()| f.take(checked + 1).read_to_end(&mut out))
                    .map_err(|e| e.to_string())?;
                if u64::try_from(out.len()).unwrap_or(u64::MAX) > checked {
                    return Err("The file changed after it was added.".to_owned());
                }
                Ok(out)
            }
        }
    }

    fn size(&self) -> f64 {
        self.size
    }
}

type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

/// What is read off the UI thread; `None` when the file could not be read.
type Read = Receiver<Option<String>>;

/// The data URL of an image file.
fn image_url(f: Incoming) -> Option<String> {
    let mime = image_mime_of(&f.name);
    let bytes = f.read().ok()?;
    Some(format!("data:{mime};base64,{}", base64(&bytes)))
}

/// The `POST /api/attachments` body of `f`, under the chip's name.
fn file_body((name, f): (String, Incoming)) -> Option<String> {
    let source_path = f.source_path.clone();
    let bytes = f.read().ok()?;
    Some(stage_request(&name, &bytes, "", source_path.as_deref()))
}

fn call(ctx: &AreaCtx<'_>, c: EngineCall) -> Slot {
    let slot: Slot = Arc::default();
    let sink = Arc::clone(&slot);
    ctx.engine().call(
        c,
        Box::new(move |r| *sink.lock().expect("lock poisoned") = Some(r)),
    );
    slot
}

fn take(slot: &Slot) -> Option<Result<String, EngineError>> {
    slot.lock().expect("lock poisoned").take()
}

/// Drops the engine's copy of a staged file. Fire and forget: a copy left behind expires with its
/// retention.
fn remove_copy(id: &str, ctx: &AreaCtx<'_>) {
    let body = format!("{{\"id\":{}}}", quote(id));
    ctx.engine()
        .call(EngineCall::post(REMOVE_PATH, body), Box::new(|_| {}));
}

/// What the "+" menu asked for this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuPick {
    Files,
    Knowledge,
}

/// Whether a pick landed this frame, so the input takes the keyboard again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Picker {
    /// Nothing picked.
    Idle,
    /// Files were added.
    Added,
}

/// The attachment state of the Ask Lucid bar.
#[derive(Debug, Default)]
pub struct Attach {
    images: Vec<Attached>,
    tray: Vec<(u64, Chip)>,
    seq: u64,
    image_seq: u64,
    /// The policy once the engine answered (an unanswered ask is not cached).
    policy: Option<Policy>,
    asking: Option<Slot>,
    /// Files added before the policy was known.
    waiting: Vec<Incoming>,
    queue: VecDeque<(u64, Incoming)>,
    /// The request body of the next file, being read.
    reading: Option<(u64, Read)>,
    staging: Option<(u64, Slot)>,
    dropped: HashSet<u64>,
    /// Images being read, by name, in the order they were added.
    loading: VecDeque<(String, Read)>,
    notes: Vec<String>,
    menu_open: bool,
    mounted: bool,
    /// The system dialog of "Add files or photos", or the path field in its place.
    picker: PlusMenu,
}

impl Attach {
    /// The notes the bar produced since the last call (shown in the conversation).
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// The "+" menu is open (it takes Escape first).
    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    /// The path field has the keyboard (Escape is then its own).
    pub fn path_focused(&self) -> bool {
        self.picker.path_focused()
    }

    /// Images on the bar and on their way to it: a question with these alone is a question too.
    pub fn image_count(&self) -> usize {
        self.images.len() + self.loading.len()
    }

    /// Pictures or files the user has put on the question, read yet or not.
    #[must_use]
    pub fn unsent(&self) -> bool {
        !self.images().is_empty() || self.chips().next().is_some() || self.is_reading()
    }

    /// Images on the bar.
    pub fn images(&self) -> &[Attached] {
        &self.images
    }

    /// The file chips on the bar.
    pub fn chips(&self) -> impl Iterator<Item = &Chip> {
        self.tray.iter().map(|(_, c)| c)
    }

    /// Whether the policy allows attachments (the "+" button shows).
    pub fn allowed(&self) -> bool {
        self.policy.is_some_and(|p| p.enabled)
    }

    /// Asks the engine for the policy unless it answered or is being asked
    /// (`syncPlusButton`: on mount and whenever the input takes focus).
    pub fn ask_policy(&mut self, ctx: &AreaCtx<'_>) {
        if self.policy.is_none() && self.asking.is_none() {
            self.asking = Some(call(ctx, EngineCall::get(POLICY_PATH)));
            self.poll(ctx);
        }
    }

    /// Asks for the policy the first time the bar is drawn.
    pub fn mount(&mut self, ctx: &AreaCtx<'_>) {
        if !std::mem::replace(&mut self.mounted, true) {
            self.ask_policy(ctx);
        }
    }

    /// Lands what was read and what the engine answered: the policy, images, staging results.
    pub fn poll(&mut self, ctx: &AreaCtx<'_>) {
        self.land_images();
        if let Some(res) = self.asking.as_ref().and_then(take) {
            self.asking = None;
            let raw = data_of(res);
            let pol = effective_policy(raw.as_ref());
            if raw.is_some() {
                self.policy = Some(pol);
            }
            for f in std::mem::take(&mut self.waiting) {
                self.add_one(f, pol);
            }
        }
        // The next file's bytes, once read, go to the engine.
        loop {
            if let Some((key, slot)) = &self.staging {
                let key = *key;
                let Some(res) = take(slot) else { return };
                self.staging = None;
                self.staged(key, parse_stage_result(res), ctx);
            }
            // One at a time: a 25 MB file is posted whole.
            if let Some((key, read)) = &self.reading {
                let (key, body) = match read.try_recv() {
                    Err(TryRecvError::Empty) => return,
                    read => (*key, read.ok().flatten()),
                };
                self.reading = None;
                if self.dropped.remove(&key) {
                    continue;
                }
                match body {
                    Some(body) => {
                        self.staging = Some((key, call(ctx, EngineCall::post(STAGE_PATH, body))));
                    }
                    None => self.staged(
                        key,
                        Some(Err("The file could not be read.".to_owned())),
                        ctx,
                    ),
                }
                continue;
            }
            let Some((key, f)) = self.queue.pop_front() else {
                return;
            };
            // The chip's name ("Pasted file" for a nameless one), as the TS posts `item.name`.
            let name = self
                .tray
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(|| f.name.clone(), |(_, c)| c.name.clone());
            self.reading = off_thread(vec![(name, f)], file_body)
                .pop()
                .map(|read| (key, read));
        }
    }

    /// Puts the images that have been read on the bar, in order (`stageImages`).
    fn land_images(&mut self) {
        while let Some((_, read)) = self.loading.front() {
            let url = match read.try_recv() {
                Err(TryRecvError::Empty) => return,
                read => read.ok().flatten(),
            };
            let Some((name, _)) = self.loading.pop_front() else {
                return;
            };
            let shown = if name.is_empty() { "The image" } else { &name };
            let Some(url) = url else {
                self.notes.push(format!(
                    "\"{shown}\" was not attached: it could not be read."
                ));
                continue;
            };
            self.image_seq += 1;
            match accept_attachment(
                self.images.len(),
                url,
                format!("al_{}", self.image_seq),
                &name,
            ) {
                Ok(a) => self.images.push(a),
                Err(reason) => self
                    .notes
                    .push(format!("\"{shown}\" was not attached: {reason}.")),
            }
        }
    }

    fn staged(&mut self, key: u64, r: Option<Result<Staged, String>>, ctx: &AreaCtx<'_>) {
        if self.dropped.remove(&key) {
            if let Some(Ok(a)) = r {
                remove_copy(&a.id, ctx);
            }
            return;
        }
        let Some((_, chip)) = self.tray.iter_mut().find(|(k, _)| *k == key) else {
            return;
        };
        match r {
            None => {
                chip.state = ChipState::Blocked;
                chip.reason = Some(
                    "LUCID's engine did not answer. Remove the file and add it again.".to_owned(),
                );
            }
            Some(Err(e)) => {
                chip.state = ChipState::Blocked;
                chip.reason = Some(if e.is_empty() {
                    "It could not be attached.".to_owned()
                } else {
                    e
                });
            }
            Some(Ok(a)) => {
                let source = a.source_path.clone().or(chip.source_path.take());
                *chip = Chip::of_staged(&a, ChipState::Ready);
                chip.source_path = source;
            }
        }
    }

    /// Files staging or ready, plus images: what counts toward the per-message limit.
    fn used(&self) -> f64 {
        let files = self
            .tray
            .iter()
            .filter(|(_, c)| matches!(c.state, ChipState::Staging | ChipState::Ready))
            .count();
        num(self.image_count() + files)
    }

    /// Adds files (dropped, pasted or picked): images go to the image chips, the rest to the tray
    /// once the policy is known (`stageFiles` with the tray, `TrayModel.add`).
    pub fn add(&mut self, files: Vec<Incoming>, ctx: &AreaCtx<'_>) {
        if files.is_empty() {
            return;
        }
        if let Some(p) = self.policy {
            for f in files {
                self.add_one(f, p);
            }
        } else {
            self.waiting.extend(files);
            self.ask_policy(ctx);
        }
        self.poll(ctx);
    }

    fn add_one(&mut self, f: Incoming, pol: Policy) {
        let name = if f.name.is_empty() {
            "Pasted file".to_owned()
        } else {
            f.name.clone()
        };
        let blocked = |seq: &mut u64, reason: String| {
            *seq += 1;
            let mut c = Chip::of_name(&name, f.size(), f.source_path.clone());
            c.state = ChipState::Blocked;
            c.reason = Some(reason);
            (*seq, c)
        };
        let full = format!("Up to {} files per message, images included.", pol.files);
        // The engine enforces the image policy.
        // A paste has no file name; its pixels become a PNG.
        let pasted = matches!(f.data, Data::Pasted(_));
        if pasted || is_routed_image(&name, image_mime_of(&name)) {
            if pol.enabled && self.used() >= pol.files {
                let c = blocked(&mut self.seq, full);
                self.tray.push(c);
            } else {
                self.stage_image(f);
            }
            return;
        }
        let why = if let Some(r) = attach_refusal(&name) {
            Some(r.to_owned())
        } else if !pol.enabled {
            Some(OFF_REASON.to_owned())
        } else if f.size() > pol.bytes {
            Some(format!(
                "It is larger than the {} limit per file.",
                format_bytes(pol.bytes)
            ))
        } else if self.used() >= pol.files {
            Some(full)
        } else {
            None
        };
        if let Some(why) = why {
            let c = blocked(&mut self.seq, why);
            self.tray.push(c);
            return;
        }
        self.seq += 1;
        let c = Chip::of_name(&name, f.size(), f.source_path.clone());
        self.tray.push((self.seq, c));
        self.queue.push_back((self.seq, f));
    }

    /// An image file starts being read for the image chips (`stageImages`).
    fn stage_image(&mut self, f: Incoming) {
        if let Data::Pasted(img) = &f.data {
            self.paste_image(img);
            return;
        }
        if f.size() > MAX_ATTACHMENT_BYTES {
            self.notes.push(format!(
                "\"{}\" was not attached: each image must be under 12 MB.",
                f.name
            ));
            return;
        }
        // No more are read than the bar can take.
        if self.image_count() >= MAX_ATTACHMENTS {
            let shown = if f.name.is_empty() {
                "The image"
            } else {
                &f.name
            };
            self.notes.push(format!(
                "\"{shown}\" was not attached: up to {MAX_ATTACHMENTS} images per message."
            ));
            return;
        }
        let name = f.name.clone();
        self.loading.extend(
            off_thread(vec![f], image_url)
                .pop()
                .map(|read| (name, read)),
        );
    }

    /// A pasted image (`Event::PasteImage`), as a PNG data URL.
    fn paste_image(&mut self, img: &Arc<ColorImage>) {
        let url = png_data_url(img);
        self.image_seq += 1;
        match accept_attachment(self.images.len(), url, format!("al_{}", self.image_seq), "") {
            Ok(mut a) => {
                a.pixels = Some(Arc::clone(img));
                self.images.push(a);
            }
            Err(reason) => self
                .notes
                .push(format!("\"The image\" was not attached: {reason}.")),
        }
    }

    /// The user's remove on a chip: forget it, drop the engine's copy if it was staged.
    pub fn remove(&mut self, key: u64, ctx: &AreaCtx<'_>) {
        let Some(i) = self.tray.iter().position(|(k, _)| *k == key) else {
            return;
        };
        if self.tray[i].1.state == ChipState::Sending {
            return;
        }
        let (k, chip) = self.tray.remove(i);
        match chip.state {
            ChipState::Staging => {
                self.dropped.insert(k);
                self.queue.retain(|(q, _)| *q != k);
                let in_hand = self.staging.as_ref().is_some_and(|(s, _)| *s == k)
                    || self.reading.as_ref().is_some_and(|(r, _)| *r == k);
                if !in_hand {
                    self.dropped.remove(&k);
                }
            }
            ChipState::Ready => {
                if let Some(a) = chip.staged {
                    remove_copy(&a.id, ctx);
                }
            }
            _ => {}
        }
    }

    /// Files still being read, copied and scanned.
    // quirk: also counts files waiting on the policy read, so a send in that gap says
    // "Ask again in a moment".
    pub fn pending(&self) -> usize {
        self.tray
            .iter()
            .filter(|(_, c)| c.state == ChipState::Staging)
            .count()
            + self.waiting.len()
            + self.loading.len()
    }

    /// Staged files that go with the next question.
    pub fn file_count(&self) -> usize {
        self.tray
            .iter()
            .filter(|(_, c)| c.state == ChipState::Ready && c.staged.is_some())
            .count()
    }

    /// Takes what goes with a question: the images leave the bar, the ready files stay on it as
    /// sending until [`Self::answered`] or [`Self::unanswered`].
    pub fn take_for_send(&mut self) -> Sent {
        let mut files = Vec::new();
        for (_, c) in &mut self.tray {
            if c.state == ChipState::Ready
                && let Some(a) = &c.staged
            {
                c.state = ChipState::Sending;
                files.push(a.clone());
            }
        }
        Sent {
            images: std::mem::take(&mut self.images),
            files,
        }
    }

    /// The question was answered: its files leave the bar.
    pub fn answered(&mut self, sent: &Sent) {
        let ids: HashSet<String> = sent.file_ids().into_iter().collect();
        self.tray.retain(|(_, c)| !is_held(c, &ids));
    }

    /// The question was not answered: its files are ready again and its images come back first,
    /// as many as fit.
    pub fn unanswered(&mut self, sent: Sent) {
        let ids: HashSet<String> = sent.file_ids().into_iter().collect();
        let hit = |c: &Chip| is_held(c, &ids);
        for (_, c) in &mut self.tray {
            if hit(c) {
                c.state = ChipState::Ready;
            }
        }
        let mut back = sent.images;
        back.append(&mut self.images);
        back.truncate(MAX_ATTACHMENTS);
        self.images = back;
    }

    /// Takes this frame's dropped files and pasted images, and draws the drop hint while files
    /// hover over `zone`. Pastes land only while the input `input_id` has focus.
    pub fn input(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, zone: Rect, input_id: egui::Id) {
        let input_focused = ui.memory(|m| m.has_focus(input_id));
        let (hovering, dropped, pasted) = ui.input(|i| {
            // quirk: winit reports no pointer while a drag from the OS is over the window, so a
            // drop with no known position counts as this panel's.
            let here = i.pointer.hover_pos().is_none_or(|p| zone.contains(p));
            let pasted: Vec<Arc<ColorImage>> = if input_focused {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        Event::PasteImage(img) => Some(Arc::clone(img)),
                        _ => None,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let dropped = if here {
                i.raw.dropped_files.clone()
            } else {
                Vec::new()
            };
            (here && !i.raw.hovered_files.is_empty(), dropped, pasted)
        });
        // Pastes queue with the files: the policy's count holds for them, also before it answers.
        let pasted = pasted.into_iter().map(Incoming::pasted).collect();
        self.add(pasted, ctx);
        if !dropped.is_empty() {
            let mut folders = 0;
            let mut files = Vec::new();
            for d in dropped {
                let path = d.path();
                if path.is_dir() {
                    folders += 1;
                    continue;
                }
                files.push(Incoming::dropped(&d));
            }
            let note = folder_drop_note(folders);
            if !note.is_empty() {
                self.notes.push(note);
            }
            self.add(files, ctx);
        }
        if hovering {
            let accent = ctx
                .palette()
                .color("accent")
                .unwrap_or(ui.visuals().selection.stroke.color);
            let p = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                ui.scope_id().with("ask-lucid-drop"),
            ));
            p.rect_filled(
                zone,
                10.0,
                ui.visuals().extreme_bg_color.gamma_multiply(0.85),
            );
            p.rect_stroke(
                zone.shrink(2.0),
                10.0,
                (2.0, accent),
                egui::StrokeKind::Inside,
            );
            p.text(
                zone.center(),
                egui::Align2::CENTER_CENTER,
                DROP_HINT,
                egui::FontId::proportional(15.0),
                ui.visuals().strong_text_color(),
            );
        }
    }

    /// Takes the dialog's answer and draws the path field where no dialog could open.
    pub fn picker_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Picker {
        let Some(PlusEvent::Add(files, _)) = self.picker.path_ui(ui, ctx) else {
            return Picker::Idle;
        };
        let files = files
            .into_iter()
            .filter_map(|f| f.path.as_deref().map(Incoming::picked))
            .collect();
        self.add(files, ctx);
        Picker::Added
    }

    /// Ctrl+U (Cmd+U) in the input opens "Add files or photos" (`isAttachShortcut`).
    pub fn shortcut(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if self.allowed() && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::U)) {
            self.picker.pick_files(ctx);
        }
    }

    /// The "+" button and its menu, when the policy allows attachments.
    pub fn plus_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if !self.allowed() {
            return;
        }
        let resp = ui.add(
            Button::new(RichText::new("+").size(18.0))
                .frame(false)
                .min_size(vec2(28.0, 38.0)),
        );
        resp.widget_info(|| WidgetInfo::labeled(A11yRole::Button, true, PLUS_LABEL));
        let resp = tooltip(resp, &plus_button_tip(&PlusMenuConfig::ask_lucid()));
        if resp.clicked() {
            self.menu_open = !self.menu_open;
        }
        let mut pick = None;
        let mut open = self.menu_open;
        Popover::new("ask-lucid-plus").prefer(Side::Above).show(
            ui.ctx(),
            resp.rect,
            &mut open,
            |ui| {
                ui.ctx()
                    .accesskit_node_builder(ui.scope_id(), |n| n.set_label(MENU_LABEL));
                for (p, id) in [
                    (MenuPick::Files, PlusItemId::Files),
                    (MenuPick::Knowledge, PlusItemId::Knowledge),
                ] {
                    let (label, tip, _) = item_text(id);
                    let r = ui.add(Button::new(label).frame(false).min_size(vec2(180.0, 28.0)));
                    if tooltip(r, &tip).clicked() {
                        pick = Some(p);
                    }
                }
            },
        );
        self.menu_open = open && pick.is_none();
        match pick {
            Some(MenuPick::Files) => self.picker.pick_files(ctx),
            // The app opens its knowledge menu at the "+"; the Rust app opens the Knowledge area.
            Some(MenuPick::Knowledge) => ctx.open(AreaId::KnowledgeFlat),
            None => {}
        }
    }

    /// The image chips and the file tray above the input.
    pub fn tray_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.images.is_empty() && self.tray.is_empty() {
            return;
        }
        let mut drop_image = None;
        let mut drop_file = None;
        ui.horizontal_wrapped(|ui| {
            for a in &mut self.images {
                ui.horizontal(|ui| {
                    thumb(ui, a, 44.0);
                    if clicked_once(&icon_button(ui, "\u{d7}", REMOVE_IMAGE)) {
                        drop_image = Some(a.id.clone());
                    }
                });
            }
        });
        let days = self.policy.map_or(RETENTION_DAYS, |p| p.retention_days);
        ui.horizontal_wrapped(|ui| {
            for (key, c) in &self.tray {
                let mut hit = false;
                chip_ui(ui, c, days, Some(&mut hit));
                if hit {
                    drop_file = Some(*key);
                }
            }
        });
        if let Some(id) = drop_image {
            self.images.retain(|a| a.id != id);
        }
        if let Some(k) = drop_file {
            self.remove(k, ctx);
        }
    }

    /// Asks for a repaint while staging or asking (replies land from another thread).
    pub fn busy(&self) -> bool {
        self.asking.is_some() || self.staging.is_some() || self.is_reading()
    }

    /// Whether a file is being read off the UI thread.
    pub fn is_reading(&self) -> bool {
        self.reading.is_some() || !self.loading.is_empty()
    }
}

/// A chip out with the question whose files are `ids`.
fn is_held(c: &Chip, ids: &HashSet<String>) -> bool {
    c.state == ChipState::Sending && c.staged.as_ref().is_some_and(|a| ids.contains(&a.id))
}

/// The longest side of a thumbnail's texture: small enough for any graphics card (most stop at
/// 16,384 px per side), sharp at the chip's size on a high-DPI screen.
const THUMB_PX: usize = 256;

/// `img` scaled down (nearest pixel) so its longest side is at most `max`; a smaller one as is.
pub fn thumbnail(img: &ColorImage, max: usize) -> ColorImage {
    let [w, h] = img.resolution();
    let long = w.max(h);
    if long <= max {
        return img.clone();
    }
    let (tw, th) = ((w * max / long).max(1), (h * max / long).max(1));
    let pixels = (0..th)
        .flat_map(|y| (0..tw).map(move |x| (x * w / tw, y * h / th)))
        .map(|(x, y)| img.pixels()[y * w + x])
        .collect();
    ColorImage::new([tw, th], pixels)
}

/// A thumbnail: the pixels when known, else a tile with the image type.
fn thumb(ui: &mut Ui, a: &mut Attached, side: f32) {
    let tip = a.name.clone().unwrap_or_else(|| "pasted image".to_owned());
    let resp = if let Some(px) = &a.pixels {
        let tex = a.tex.get_or_insert_with(|| {
            ui.ctx().load_texture(
                format!("ask-lucid-{}", a.id),
                thumbnail(px, THUMB_PX),
                TextureOptions::LINEAR,
            )
        });
        let res = tex.resolution_vec2();
        let scale = side / res.x.max(res.y).max(1.0);
        ui.add(Image::new((tex.id(), res * scale)).sense(Sense::hover()))
    } else {
        // ponytail: dropped image files are not decoded (no image decoder in lucid-ui); the tile
        // names the type. Upgrade with egui_extras' image loaders.
        let label = a
            .mime_type
            .strip_prefix("image/")
            .unwrap_or("image")
            .to_uppercase();
        let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        let v = ui.visuals();
        ui.painter().rect_filled(rect, 6.0, v.faint_bg_color);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.0),
            v.strong_text_color(),
        );
        resp
    };
    resp.widget_info(|| WidgetInfo::labeled(A11yRole::Image, true, "attached image"));
    tooltip(resp, &tip);
}

/// One file chip; with `removed`, a remove button that sets it when pressed.
fn chip_ui(ui: &mut Ui, c: &Chip, retention_days: f64, mut removed: Option<&mut bool>) {
    let red = ui.visuals().error_fg_color;
    let resp = Frame::new()
        .stroke((
            1.0,
            if c.state == ChipState::Blocked {
                red
            } else {
                ui.visuals().widgets.noninteractive.bg_stroke.color
            },
        ))
        .corner_radius(8.0)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_max_width(220.0);
                let ext = if c.ext.is_empty() { "..." } else { &c.ext };
                ui.label(RichText::new(ext.to_uppercase()).small().strong());
                ui.scope(|ui| {
                    ui.set_max_width(120.0);
                    one_line_label(ui, &c.name);
                });
                let meta = RichText::new(c.meta()).small().weak();
                ui.label(if c.state == ChipState::Blocked {
                    meta.color(red)
                } else {
                    meta
                });
                if let Some(flag) = &mut removed
                    && c.state != ChipState::Sending
                {
                    let tip = if c.state == ChipState::Blocked {
                        "Dismiss".to_owned()
                    } else {
                        tip_value("Remove", Some("Takes the file off this message"))
                    };
                    let x = ui.add(
                        Button::new("\u{d7}")
                            .frame(false)
                            .min_size(vec2(20.0, 20.0)),
                    );
                    let name = format!("Remove {}", c.name);
                    x.widget_info(|| WidgetInfo::labeled(A11yRole::Button, true, &name));
                    **flag = clicked_once(&tooltip(x, &tip));
                }
            });
        })
        .response;
    let label = format!("{}, {}", c.name, c.meta());
    resp.widget_info(|| WidgetInfo::labeled(A11yRole::Group, true, &label));
    tooltip(resp, &c.tip(retention_days));
}

/// What went with a question, in its user bubble: thumbnails first, then the text (drawn by the
/// caller between the two), then the sent files.
pub fn sent_images_ui(ui: &mut Ui, sent: &mut Sent) {
    if sent.images.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for a in &mut sent.images {
            thumb(ui, a, 64.0);
        }
    });
}

/// The sent files under a user's message: chips with no remove.
pub fn sent_files_ui(ui: &mut Ui, sent: &Sent) {
    if sent.files.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for a in &sent.files {
            chip_ui(
                ui,
                &Chip::of_staged(a, ChipState::Sent),
                RETENTION_DAYS,
                None,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::areas::{NoEngine, Requests};

    /// Closing while a picture or folder is still read would lose it too.
    #[test]
    fn a_file_still_being_read_is_reported_as_unsent() {
        let mut attach = Attach::default();
        let (_keep, read) = mpsc::channel();
        attach.loading.push_back(("a.png".to_owned(), read));
        assert!(attach.unsent());
    }

    #[test]
    fn images_still_being_read_count_and_land_in_the_order_added() {
        let requests = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &NoEngine);
        let mut attach = Attach::default();
        let (first, first_read) = mpsc::channel();
        let (second, second_read) = mpsc::channel();
        attach.loading.push_back(("a.png".to_owned(), first_read));
        attach.loading.push_back(("b.png".to_owned(), second_read));
        assert_eq!((attach.image_count(), attach.pending()), (2, 2));
        assert!(attach.busy() && attach.is_reading());

        let url = "data:image/png;base64,QUJD".to_owned();
        second.send(Some(url.clone())).expect("awaited");
        attach.poll(&ctx);
        assert!(attach.images().is_empty(), "the first one is not read yet");
        first.send(Some(url)).expect("awaited");
        attach.poll(&ctx);
        let names: Vec<_> = attach
            .images()
            .iter()
            .filter_map(|a| a.name.as_deref())
            .collect();
        assert_eq!(names, ["a.png", "b.png"]);
        assert_eq!(attach.pending(), 0);
        assert!(!attach.is_reading());

        // One that cannot be read says so.
        let (lost, lost_read) = mpsc::channel();
        attach.loading.push_back(("c.png".to_owned(), lost_read));
        lost.send(None).expect("awaited");
        attach.poll(&ctx);
        assert_eq!(
            attach.take_notes(),
            ["\"c.png\" was not attached: it could not be read."]
        );
        assert_eq!(attach.image_count(), 2);
    }
}
