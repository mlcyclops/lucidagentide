// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-ATTACH.1 (ADR-0598): the file tray of a prompt bar. Port of the tray model and chips of
//! `desktop/renderer/attach_ui.ts`. A file the user adds is handed to the engine
//! (`POST /api/attachments`), which copies, extracts and scans it fail-closed; only a file the
//! engine accepted becomes a ready chip whose id rides the next send. Anything refused stays as a
//! blocked chip the user can dismiss. Images are not staged: they go back to the bar's image strip.
//!
//! The pure text (tooltips, notes) is pinned by `native/fixtures/lucid-ui/chat/gen_kinds.ts`.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use egui::accesskit::Role;
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, Ui, WidgetInfo, vec2};
use lucid_ui_kit::widgets::tip_text::tip_value;
use lucid_ui_kit::widgets::{one_line_label, tooltip};
use serde_json::Value as Json;

use super::super::super::{Engine, EngineCall, EngineError};
use super::kinds::{
    AttachKind, AttachPolicy, StagedAttachment, attach_ext, attach_kind_of, attach_refusal, en_us,
    format_bytes, known_ext, limits,
};
use crate::areas::settings::form::clicked_once;

/// What a chip is doing (`ChipState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum ChipState {
    /// Being copied and scanned.
    Staging,
    /// Accepted; goes with the next send.
    Ready,
    /// Refused; the user dismisses it.
    Blocked,
    /// Going with a send not yet accepted.
    Sending,
    /// Under a sent message.
    Sent,
}

impl ChipState {
    /// The word a chip shows instead of its size (`STATE_WORD`).
    #[must_use]
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Staging => Some("Scanning"),
            Self::Blocked => Some("Blocked"),
            Self::Sending => Some("Sending"),
            Self::Ready | Self::Sent => None,
        }
    }
}

/// What a chip shows (`ChipView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipView {
    /// The file name.
    pub name: String,
    /// What the chip says instead of the name (a picked element's selector).
    pub display: Option<String>,
    /// Extension.
    pub ext: String,
    /// Kind.
    pub kind: AttachKind,
    /// Kind label.
    pub label: String,
    /// Size.
    pub bytes: u64,
    /// Where it came from.
    pub source_path: Option<String>,
    /// The managed copy.
    pub staged_path: Option<String>,
    /// Characters extracted, once staged.
    pub chars: Option<u64>,
    /// More text than the prompt carries.
    pub truncated: bool,
    /// Pages, when known.
    pub pages: Option<u64>,
    /// Invisible characters removed.
    pub hidden_removed: Option<u64>,
    /// State.
    pub state: ChipState,
    /// Why it was blocked.
    pub reason: Option<String>,
}

fn n64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", en_us(n), if n == 1 { one } else { many })
}

/// The chip's tooltip value (`chipTip`): the full name as the title, then one line each for
/// source, type, size, the managed copy, and its text or why it was blocked.
#[must_use]
pub fn chip_tip(v: &ChipView, retention_days: u32) -> String {
    let mut lines = Vec::new();
    if v.display.as_deref().is_some_and(|d| !d.is_empty()) {
        lines.push(format!("File: {}", v.name));
    }
    let src = v.source_path.as_deref().filter(|s| !s.is_empty());
    if src.is_some() || v.state != ChipState::Sent {
        lines.push(format!(
            "Source: {}",
            src.unwrap_or("Not available in the browser")
        ));
    }
    lines.push(if v.ext.is_empty() {
        format!("Type: {}", v.label)
    } else {
        format!("Type: .{} ({})", v.ext, v.label)
    });
    lines.push(format!("Size: {}", format_bytes(v.bytes)));
    if let Some(p) = v.staged_path.as_deref().filter(|p| !p.is_empty()) {
        lines.push(format!(
            "Copy: {p} (kept {})",
            plural(u64::from(retention_days), "day", "days")
        ));
    }
    match (v.state, v.chars) {
        (ChipState::Blocked, _) => lines.push(format!(
            "Blocked: {}",
            v.reason
                .as_deref()
                .filter(|r| !r.is_empty())
                .unwrap_or("It could not be attached.")
        )),
        (ChipState::Staging, _) => lines.push("Copying and scanning".to_owned()),
        (_, Some(chars)) => {
            if let Some(p) = v.pages.filter(|p| *p > 0) {
                lines.push(format!("Pages: {}", en_us(p)));
            }
            lines.push(format!(
                "Text: {}{}",
                plural(chars, "character", "characters"),
                if v.truncated {
                    " (the prompt carries the first part; the agent can read the rest from the copy)"
                } else {
                    ""
                }
            ));
            if let Some(h) = v.hidden_removed.filter(|h| *h > 0) {
                lines.push(format!(
                    "Cleaned: {} (zero-width or text-direction marks) removed before the scan",
                    plural(h, "invisible character", "invisible characters")
                ));
            }
        }
        _ => {}
    }
    let title = v
        .display
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&v.name);
    tip_value(title, Some(&lines.join("\n")))
}

/// What a file is from its name alone, before the engine has seen it (`viewOfName`).
#[must_use]
pub fn view_of_name(name: &str, bytes: u64, source_path: Option<&str>) -> ChipView {
    let info = attach_kind_of(name);
    ChipView {
        name: name.to_owned(),
        display: None,
        ext: attach_ext(name),
        kind: info.kind,
        label: info.label,
        bytes,
        source_path: source_path.filter(|s| !s.is_empty()).map(str::to_owned),
        staged_path: None,
        chars: None,
        truncated: false,
        pages: None,
        hidden_removed: None,
        state: ChipState::Staging,
        reason: None,
    }
}

/// A staged attachment as a chip view (`viewOfStaged`).
#[must_use]
pub fn view_of_staged(a: &StagedAttachment, state: ChipState) -> ChipView {
    ChipView {
        name: a.name.clone(),
        display: None,
        ext: a.ext.clone(),
        kind: a.kind,
        label: a.label.clone(),
        bytes: a.bytes,
        source_path: a.source_path.clone(),
        staged_path: Some(a.staged_path.clone()),
        chars: Some(a.chars),
        truncated: a.truncated,
        pages: a.pages,
        hidden_removed: a.hidden_removed,
        state,
        reason: None,
    }
}

/// Display data of a sent file on a lane turn: never a path (`SentFileMeta`, `viewOfSentMeta`).
#[must_use]
pub fn view_of_sent_meta(name: &str, ext: &str, kind: AttachKind, bytes: u64) -> ChipView {
    ChipView {
        ext: ext.to_owned(),
        kind,
        state: ChipState::Sent,
        ..view_of_name(name, bytes, None)
    }
}

/// The image types a bar's image path takes (`isRoutedImage`). Anything else, an SVG or a HEIC
/// included, is staged as a file so the engine decides.
#[must_use]
pub fn is_routed_image(name: &str, mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if !matches!(
        m.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    ) {
        return false;
    }
    let ext = attach_ext(name);
    ext.is_empty() || known_ext(&ext).is_some_and(|k| k.0 == AttachKind::Image)
}

/// The mime type the OS would give a file of this name, for the image routing (native has none).
#[must_use]
pub fn mime_of(name: &str) -> &'static str {
    match attach_ext(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        _ => "",
    }
}

/// A file inside a hidden folder or itself hidden (`isHiddenPath`).
#[must_use]
pub fn is_hidden_path(rel: &str) -> bool {
    rel.split(['\\', '/'])
        .any(|seg| seg.starts_with('.') && seg.len() > 1)
}

/// The note for files of a queued prompt whose copies are gone (`missingFilesNote`).
#[must_use]
pub fn missing_files_note(n: u64) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 attached file is no longer available; add it again.".to_owned()),
        _ => Some(format!(
            "{} attached files are no longer available; add them again.",
            en_us(n)
        )),
    }
}

/// The note for a drop that held folders (`folderDropNote`); `can_pick_folder` when the bar's
/// "+" menu has Add folder.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the TS `canPickFolder` flag"
)]
pub fn folder_drop_note(folders: u64, can_pick_folder: bool) -> String {
    if folders == 0 {
        return String::new();
    }
    let what = if folders == 1 {
        "A folder was".to_owned()
    } else {
        format!("{folders} folders were")
    };
    let how = if can_pick_folder {
        "use + then Add folder to add the files inside"
    } else {
        "drop the files themselves"
    };
    format!("{what} not added: {how}.")
}

/// Base64 (standard alphabet, padded) of `bytes`, as `FileReader`'s data URL carries.
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            let ch = if i <= c.len() {
                A.get(usize::try_from((n >> (18 - 6 * i)) & 63).unwrap_or(64))
                    .copied()
                    .unwrap_or(b'=')
            } else {
                b'='
            };
            out.push(char::from(ch));
        }
    }
    out
}

/// A file handed to a bar: a path picked or dropped.
#[derive(Debug, Clone)]
pub struct PickedFile {
    /// File name.
    pub name: String,
    /// Path on disk, when known (shown as the chip's source).
    pub path: Option<PathBuf>,
    /// Path inside an added folder, for the hidden-file rule.
    pub rel: Option<String>,
    /// Size.
    pub size: u64,
    /// The bytes of a file that is nowhere on disk, and the label of its chip.
    held: Option<(std::sync::Arc<[u8]>, Option<String>)>,
}

impl PickedFile {
    /// The file at `path`, sized from its metadata; `None` when it is not a readable file.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)?;
        Some(Self {
            name: path.file_name()?.to_string_lossy().into_owned(),
            path: Some(path.to_owned()),
            rel: None,
            size: meta.len(),
            held: None,
        })
    }

    /// A file known by name and size; the caller sets where it lies.
    #[must_use]
    pub fn named(name: String, size: u64) -> Self {
        Self {
            name,
            path: None,
            rel: None,
            size,
            held: None,
        }
    }

    /// A file the app made itself (a picked element), with `label` on its chip when given.
    #[must_use]
    pub(crate) fn held(name: String, bytes: std::sync::Arc<[u8]>, label: Option<String>) -> Self {
        Self {
            name,
            path: None,
            rel: None,
            size: n64(bytes.len()),
            held: Some((bytes, label)),
        }
    }

    /// The bytes of the file.
    ///
    /// # Errors
    /// The file could not be read.
    pub fn read(&self) -> std::io::Result<Vec<u8>> {
        if let Some((bytes, _)) = &self.held {
            return Ok(bytes.to_vec());
        }
        match &self.path {
            Some(p) => std::fs::read(p),
            None => Err(std::io::ErrorKind::NotFound.into()),
        }
    }

    /// At most `max + 1` bytes of the file, so a caller can tell it is over `max`.
    pub(super) fn read_max(&self, max: u64) -> std::io::Result<Vec<u8>> {
        use std::io::Read as _;
        if let Some((bytes, _)) = &self.held {
            let take = usize::try_from(max.saturating_add(1)).unwrap_or(usize::MAX);
            return Ok(bytes.iter().copied().take(take).collect());
        }
        let p = self.path.as_ref().ok_or(std::io::ErrorKind::NotFound)?;
        let mut out = Vec::new();
        std::fs::File::open(p)?
            .take(max.saturating_add(1))
            .read_to_end(&mut out)?;
        Ok(out)
    }

    fn source(&self) -> Option<String> {
        self.path.as_ref().map(|p| p.display().to_string())
    }
}

/// Every file under `dir` (recursively, at most `cap` entries walked), each with its path
/// inside the folder, as a folder picker hands them over. Symlinks inside the folder are skipped
/// (files and directories), so the walk never leaves `dir` and never loops; at most `cap`
/// directories are read too.
#[must_use]
pub fn folder_files(dir: &Path, cap: usize) -> Vec<PickedFile> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    let mut dirs = 0;
    while let Some(d) = stack.pop() {
        dirs += 1;
        if dirs > cap {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut entries: Vec<_> = rd
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.path(), e.file_type().ok()?)))
            .filter(|(_, t)| !t.is_symlink())
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (p, t) in entries.into_iter().rev() {
            if out.len() >= cap {
                return out;
            }
            if t.is_dir() {
                stack.push(p);
            } else if let Some(mut f) = PickedFile::from_path(&p) {
                let base = dir.parent().unwrap_or(dir);
                f.rel = p
                    .strip_prefix(base)
                    .ok()
                    .map(|r| r.to_string_lossy().into_owned());
                out.push(f);
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// Runs `work` over `items`, one after another on a thread of their own, so that the UI thread does
/// not wait for a disk. Each answer comes on its own channel, in the items' order.
pub(crate) fn off_thread<T: Send + 'static, R: Send + 'static>(
    items: Vec<T>,
    work: fn(T) -> R,
) -> Vec<mpsc::Receiver<R>> {
    let (jobs, answers): (Vec<_>, Vec<_>) = items
        .into_iter()
        .map(|item| {
            let (tx, rx) = mpsc::channel();
            ((item, tx), rx)
        })
        .unzip();
    if !jobs.is_empty() {
        std::thread::spawn(move || {
            for (item, tx) in jobs {
                // Nobody waits any more when the bar or the file was taken away.
                _ = tx.send(work(item));
            }
        });
    }
    answers
}

/// How files reach the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AddFrom {
    /// Files picked, dropped or pasted.
    Files,
    /// Every file of one folder (cut to the folder cap and the room left).
    Folder,
}

/// One chip on the bar (`TrayItem`).
#[derive(Debug, Clone)]
pub struct TrayItem {
    /// Unique key on this bar.
    pub key: String,
    /// What the chip shows.
    pub view: ChipView,
    /// The engine's record once staged.
    pub staged: Option<StagedAttachment>,
}

const OFF_REASON: &str = "File attachments are turned off by your organization's policy.";
const NO_ANSWER: &str = "LUCID's engine did not answer. Remove the file and add it again.";

/// Files over this are read and encoded off the UI thread.
const THREAD_OVER: u64 = 1 << 20;

/// The `/api/attachments` request body for `f`, or why its chip is blocked.
fn stage_body(f: &PickedFile, limit: u64) -> Result<String, String> {
    let data = f
        .read_max(limit)
        .map_err(|_| "The file could not be read.".to_owned())?;
    if n64(data.len()) > limit {
        // Grew past the limit after it was sized: never send more than the policy allows.
        return Err(format!(
            "It is larger than the {} limit per file.",
            format_bytes(limit)
        ));
    }
    let mut body = serde_json::json!({ "name": f.name, "dataBase64": base64(&data) });
    let mime = mime_of(&f.name);
    if !mime.is_empty() {
        body["mimeType"] = mime.into();
    }
    if let Some(src) = f.source() {
        body["sourcePath"] = src.into();
    }
    Ok(body.to_string())
}

#[derive(Debug)]
enum Reply {
    /// A large file's request body, read on its thread.
    Read(String, Result<String, String>),
    Policy(Option<Json>),
    Staged(String, Result<Json, EngineError>),
    Settle(Vec<String>, bool),
    Described(Vec<String>, Option<Json>),
}

type Inbox = Arc<Mutex<Vec<Reply>>>;

fn push(inbox: &Inbox, r: Reply) {
    inbox.lock().unwrap_or_else(PoisonError::into_inner).push(r);
}

/// The `data` of an engine envelope (`{ ok, data }`), as bridge.ts `post` keeps it.
fn data_of(body: &str) -> Option<Json> {
    let v: Json = serde_json::from_str(body).ok()?;
    v.get("data").filter(|d| !d.is_null()).cloned()
}

/// Settles held files from an engine reply on another thread (see [`Tray::settler`]).
#[derive(Debug, Clone)]
pub struct Settler(Inbox);

impl Settler {
    /// Accepted: the held files leave the bar. Not accepted: they are ready again.
    #[expect(clippy::fn_params_excessive_bools, reason = "the TS `accepted` flag")]
    pub fn settle(&self, ids: Vec<String>, accepted: bool) {
        if !ids.is_empty() {
            push(&self.0, Reply::Settle(ids, accepted));
        }
    }
}

/// The tray of one prompt bar: what is on it, what the limits allow, what goes with a send.
#[derive(Debug, Default)]
pub struct Tray {
    items: Vec<TrayItem>,
    seq: u64,
    policy: Option<AttachPolicy>,
    asking: bool,
    waiting: Vec<(Vec<PickedFile>, AddFrom)>,
    queue: VecDeque<(String, PickedFile)>,
    in_flight: Option<String>,
    dropped: HashSet<String>,
    image_count: usize,
    images: Vec<PickedFile>,
    notes: Vec<String>,
    restore_notes: Vec<String>,
    inbox: Inbox,
}

impl Tray {
    /// An empty tray.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The chips.
    #[must_use]
    pub fn items(&self) -> &[TrayItem] {
        &self.items
    }

    /// The policy, once the engine answered (`None` reads as off).
    #[must_use]
    pub fn policy(&self) -> Option<AttachPolicy> {
        self.policy
    }

    /// Images already on the bar: they count toward the per-message limit.
    pub fn set_image_count(&mut self, n: usize) {
        self.image_count = n;
    }

    /// Asks the engine for the policy unless known or asked (`GET /api/attachments/policy`).
    pub fn ensure_policy(&mut self, engine: &dyn Engine) {
        if self.policy.is_some() || self.asking {
            return;
        }
        self.asking = true;
        let inbox = Arc::clone(&self.inbox);
        engine.call(
            EngineCall::get("/api/attachments/policy"),
            Box::new(move |r| push(&inbox, Reply::Policy(r.ok().and_then(|b| data_of(&b))))),
        );
    }

    fn used(&self) -> usize {
        self.image_count + self.count()
    }

    fn next_key(&mut self) -> String {
        self.seq += 1;
        format!("f{}", self.seq)
    }

    fn blocked(&mut self, f: &PickedFile, reason: String) {
        let mut view = view_of_name(&f.name, f.size, f.source().as_deref());
        view.state = ChipState::Blocked;
        view.reason = Some(reason);
        let key = self.next_key();
        self.items.push(TrayItem {
            key,
            view,
            staged: None,
        });
    }

    /// Adds files: images go back to the bar ([`Self::take_images`]), the rest are staged one at
    /// a time in order. Waits for the policy when the engine has not answered yet.
    pub fn add(&mut self, files: Vec<PickedFile>, from: AddFrom, engine: &dyn Engine) {
        if files.is_empty() {
            return;
        }
        match self.policy {
            Some(p) if p.enabled || !self.asking => self.add_with(files, from, p),
            _ => {
                self.waiting.push((files, from));
                self.ensure_policy(engine);
            }
        }
        self.pump(engine);
    }

    fn add_with(&mut self, files: Vec<PickedFile>, from: AddFrom, pol: AttachPolicy) {
        let mut incoming = files;
        if from == AddFrom::Folder {
            let total = incoming.len();
            let usable: Vec<_> = incoming
                .into_iter()
                .filter(|f| {
                    !is_hidden_path(f.rel.as_deref().unwrap_or(&f.name))
                        && attach_refusal(&f.name).is_none()
                })
                .collect();
            let room = pol.files.saturating_sub(self.used());
            let cap = limits::FOLDER_FILES.min(room);
            let skipped = total - usable.len();
            if usable.len() > cap || skipped > 0 {
                let why = if usable.len() > cap {
                    if cap == room {
                        format!(
                            " The limit is {} files per message, images included.",
                            pol.files
                        )
                    } else {
                        format!(" The limit is {} files per folder.", limits::FOLDER_FILES)
                    }
                } else {
                    String::new()
                };
                let hid = if skipped > 0 {
                    format!(
                        " {} left out.",
                        plural(
                            n64(skipped),
                            "hidden file, program or archive was",
                            "hidden files, programs or archives were"
                        )
                    )
                } else {
                    String::new()
                };
                self.notes.push(format!(
                    "Added {} of {} from the folder.{why}{hid}",
                    plural(n64(cap.min(usable.len())), "file", "files"),
                    en_us(n64(total))
                ));
            }
            incoming = usable.into_iter().take(cap).collect();
        }
        let full = format!("Up to {} files per message, images included.", pol.files);
        for f in incoming {
            let mut f = f;
            if f.name.is_empty() {
                "Pasted file".clone_into(&mut f.name);
            }
            if is_routed_image(&f.name, mime_of(&f.name)) {
                if pol.enabled && self.used() + self.images.len() >= pol.files {
                    self.blocked(&f, full.clone());
                } else {
                    self.images.push(f);
                }
                continue;
            }
            if let Some(r) = attach_refusal(&f.name) {
                self.blocked(&f, r.to_owned());
            } else if !pol.enabled {
                self.blocked(&f, OFF_REASON.to_owned());
            } else if f.size > pol.bytes {
                let why = format!(
                    "It is larger than the {} limit per file.",
                    format_bytes(pol.bytes)
                );
                self.blocked(&f, why);
            } else if self.used() + self.images.len() >= pol.files {
                self.blocked(&f, full.clone());
            } else {
                let key = self.next_key();
                self.items.push(TrayItem {
                    key: key.clone(),
                    view: ChipView {
                        display: f.held.as_ref().and_then(|(_, label)| label.clone()),
                        ..view_of_name(&f.name, f.size, f.source().as_deref())
                    },
                    staged: None,
                });
                self.queue.push_back((key, f));
            }
        }
    }

    /// Starts staging the next file when none is in flight.
    fn pump(&mut self, engine: &dyn Engine) {
        while self.in_flight.is_none() {
            let Some((key, f)) = self.queue.pop_front() else {
                return;
            };
            if self.dropped.remove(&key) {
                continue;
            }
            let limit = self.policy.map_or(0, |p| p.bytes);
            self.in_flight = Some(key.clone());
            if f.size > THREAD_OVER {
                let inbox = Arc::clone(&self.inbox);
                std::thread::spawn(move || {
                    push(&inbox, Reply::Read(key, stage_body(&f, limit)));
                });
            } else {
                self.post(key, stage_body(&f, limit), engine);
            }
        }
    }

    /// Sends a read file to the engine, or blocks its chip.
    fn post(&mut self, key: String, body: Result<String, String>, engine: &dyn Engine) {
        let body = match body {
            Ok(b) => b,
            Err(why) => {
                self.in_flight = None;
                self.block_key(&key, &why);
                return;
            }
        };
        let inbox = Arc::clone(&self.inbox);
        engine.call(
            EngineCall::post("/api/attachments", body),
            Box::new(move |r| {
                let r = r.and_then(|b| {
                    data_of(&b).ok_or_else(|| EngineError::Failed("no data".to_owned()))
                });
                push(&inbox, Reply::Staged(key, r));
            }),
        );
    }

    fn block_key(&mut self, key: &str, reason: &str) {
        if let Some(i) = self.items.iter_mut().find(|i| i.key == key) {
            i.view.state = ChipState::Blocked;
            i.view.reason = Some(reason.to_owned());
        }
    }

    fn remove_copy(engine: &dyn Engine, id: &str) {
        let body = serde_json::json!({ "id": id }).to_string();
        engine.call(
            EngineCall::post("/api/attachments/remove", body),
            Box::new(|_| {}),
        );
    }

    /// Lands engine replies; returns whether anything changed. Call every frame.
    pub fn drain(&mut self, engine: &dyn Engine) -> bool {
        let mut changed = false;
        // An engine that answers at once (or fast) lands a whole queue in one frame.
        loop {
            let replies =
                std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
            if replies.is_empty() {
                return changed;
            }
            changed = true;
            self.land_all(replies, engine);
        }
    }

    fn land_all(&mut self, replies: Vec<Reply>, engine: &dyn Engine) {
        for r in replies {
            match r {
                Reply::Read(key, body) => {
                    if self.dropped.remove(&key) {
                        self.in_flight = None;
                    } else {
                        self.post(key, body, engine);
                    }
                }
                Reply::Policy(raw) => {
                    self.asking = false;
                    let p = AttachPolicy::effective(raw.as_ref());
                    // An unreachable engine reads as off now and is asked again later.
                    self.policy = raw.is_some().then_some(p);
                    for (files, from) in std::mem::take(&mut self.waiting) {
                        self.add_with(files, from, p);
                    }
                }
                Reply::Staged(key, r) => {
                    self.in_flight = None;
                    if self.dropped.remove(&key) {
                        if let Ok(d) = &r
                            && let Some(id) = d.pointer("/attachment/id").and_then(Json::as_str)
                        {
                            Self::remove_copy(engine, id);
                        }
                        continue;
                    }
                    self.land(&key, r);
                }
                Reply::Settle(ids, accepted) => self.settle(&ids, accepted),
                Reply::Described(ids, data) => self.adopt_described(&ids, data.as_ref()),
            }
        }
        self.pump(engine);
    }

    fn land(&mut self, key: &str, r: Result<Json, EngineError>) {
        let Some(item) = self.items.iter_mut().find(|i| i.key == key) else {
            return;
        };
        let Ok(d) = r else {
            item.view.state = ChipState::Blocked;
            item.view.reason = Some(NO_ANSWER.to_owned());
            return;
        };
        let staged = (d.get("ok").and_then(Json::as_bool) == Some(true))
            .then(|| d.get("attachment").and_then(StagedAttachment::from_json))
            .flatten();
        if let Some(a) = staged {
            let src = item.view.source_path.take();
            let display = item.view.display.take();
            item.view = view_of_staged(&a, ChipState::Ready);
            item.view.display = display;
            if item.view.source_path.is_none() {
                item.view.source_path = src;
            }
            item.staged = Some(a);
        } else {
            item.view.state = ChipState::Blocked;
            item.view.reason = Some(
                d.get("error")
                    .and_then(Json::as_str)
                    .filter(|e| !e.is_empty())
                    .unwrap_or("It could not be attached.")
                    .to_owned(),
            );
        }
    }

    /// The user's x: forget the item, and drop the engine's copy when it was staged.
    pub fn remove(&mut self, key: &str, engine: &dyn Engine) {
        let Some(at) = self.items.iter().position(|i| i.key == key) else {
            return;
        };
        if self
            .items
            .get(at)
            .is_some_and(|i| i.view.state == ChipState::Sending)
        {
            return;
        }
        let it = self.items.remove(at);
        match it.view.state {
            ChipState::Staging => {
                self.dropped.insert(it.key);
            }
            ChipState::Ready => {
                if let Some(a) = &it.staged {
                    Self::remove_copy(engine, &a.id);
                }
            }
            _ => {}
        }
    }

    /// Ids of the staged files that go with the next send.
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.ready().map(|a| a.id.clone()).collect()
    }

    fn ready(&self) -> impl Iterator<Item = &StagedAttachment> {
        self.items
            .iter()
            .filter(|i| i.view.state == ChipState::Ready)
            .filter_map(|i| i.staged.as_ref())
    }

    /// Files staging or ready: what counts toward the per-message limit.
    #[must_use]
    pub fn count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.view.state, ChipState::Staging | ChipState::Ready))
            .count()
    }

    /// Files still being copied and scanned.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.view.state == ChipState::Staging)
            .count()
    }

    /// Marks the ready files as sending and returns them; settle them with a [`Settler`].
    pub fn hold(&mut self) -> Vec<StagedAttachment> {
        let mut out = Vec::new();
        for i in &mut self.items {
            if let (ChipState::Ready, Some(a)) = (i.view.state, &i.staged) {
                i.view.state = ChipState::Sending;
                out.push(a.clone());
            }
        }
        out
    }

    /// A handle that settles held files from any thread.
    #[must_use]
    pub fn settler(&self) -> Settler {
        Settler(Arc::clone(&self.inbox))
    }

    /// Accepted: the held files leave the bar. Not accepted: they are ready again.
    #[expect(clippy::fn_params_excessive_bools, reason = "the TS `accepted` flag")]
    pub fn settle(&mut self, ids: &[String], accepted: bool) {
        let hit = |i: &TrayItem| {
            i.view.state == ChipState::Sending
                && i.staged.as_ref().is_some_and(|a| ids.contains(&a.id))
        };
        if accepted {
            self.items.retain(|i| !hit(i));
        } else {
            for i in self.items.iter_mut().filter(|i| hit(i)) {
                i.view.state = ChipState::Ready;
            }
        }
    }

    /// Moves the ready files off the bar (to a queued prompt or a parked target); blocked chips
    /// go with them.
    pub fn take(&mut self) -> Vec<StagedAttachment> {
        let out = self.ready().cloned().collect();
        self.items
            .retain(|i| matches!(i.view.state, ChipState::Staging | ChipState::Sending));
        out
    }

    /// Puts staged files back on the bar as ready.
    pub fn restore(&mut self, list: &[StagedAttachment]) {
        for a in list {
            if self
                .items
                .iter()
                .any(|i| i.staged.as_ref().is_some_and(|s| s.id == a.id))
            {
                continue;
            }
            let key = self.next_key();
            self.items.push(TrayItem {
                key,
                view: view_of_staged(a, ChipState::Ready),
                staged: Some(a.clone()),
            });
        }
    }

    /// Brings files the engine already staged back onto the bar (`adopt`). The policy and the
    /// per-message limit apply: a file past them lands blocked. Returns (adopted, refused).
    pub fn adopt(&mut self, list: &[StagedAttachment]) -> (usize, usize) {
        let pol = self.policy.unwrap_or(AttachPolicy::OFF);
        let (mut adopted, mut refused) = (0, 0);
        for a in list {
            if self
                .items
                .iter()
                .any(|i| i.staged.as_ref().is_some_and(|s| s.id == a.id))
            {
                continue;
            }
            let why = if !pol.enabled {
                Some(OFF_REASON.to_owned())
            } else if a.bytes > pol.bytes {
                Some(format!(
                    "It is larger than the {} limit per file.",
                    format_bytes(pol.bytes)
                ))
            } else if self.used() >= pol.files {
                Some(format!(
                    "Up to {} files per message, images included.",
                    pol.files
                ))
            } else {
                None
            };
            let key = self.next_key();
            let mut view = view_of_staged(a, ChipState::Ready);
            let staged = if let Some(why) = why {
                view.state = ChipState::Blocked;
                view.reason = Some(why);
                refused += 1;
                None
            } else {
                adopted += 1;
                Some(a.clone())
            };
            self.items.push(TrayItem { key, view, staged });
        }
        (adopted, refused)
    }

    /// Puts a queued prompt's staged files back without uploading them again
    /// (`adoptStagedIds`, `POST /api/attachments/describe`). The note lands in
    /// [`Self::take_restore_notes`].
    pub fn adopt_ids(&mut self, ids: Vec<String>, engine: &dyn Engine) {
        if ids.is_empty() {
            return;
        }
        let inbox = Arc::clone(&self.inbox);
        let body = serde_json::json!({ "ids": ids }).to_string();
        engine.call(
            EngineCall::post("/api/attachments/describe", body),
            Box::new(move |r| {
                push(
                    &inbox,
                    Reply::Described(ids, r.ok().and_then(|b| data_of(&b))),
                );
            }),
        );
    }

    fn adopt_described(&mut self, ids: &[String], data: Option<&Json>) {
        let ok = data.and_then(|d| d.get("ok")).and_then(Json::as_bool) == Some(true);
        let n = n64(ids.len());
        if !ok {
            let why = data
                .and_then(|d| d.get("error"))
                .and_then(Json::as_str)
                .filter(|e| !e.is_empty())
                .unwrap_or("LUCID's engine did not answer.");
            let files = plural(n, "attached file was", "attached files were");
            let it = if n == 1 { "it" } else { "them" };
            self.restore_notes
                .push(format!("{why} {files} not brought back; add {it} again."));
            return;
        }
        let found: Vec<_> = data
            .and_then(|d| d.get("attachments"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(StagedAttachment::from_json)
            .filter(|a| ids.contains(&a.id))
            .collect();
        let missing = n.saturating_sub(n64(found.len()));
        self.adopt(&found);
        if let Some(note) = missing_files_note(missing) {
            self.restore_notes.push(note);
        }
    }

    /// Forgets everything on the bar; copies stay until their retention ends.
    pub fn clear(&mut self) {
        for i in &self.items {
            if i.view.state == ChipState::Staging {
                self.dropped.insert(i.key.clone());
            }
        }
        self.items.clear();
    }

    /// Image files handed back to the bar's image path since the last call.
    pub fn take_images(&mut self) -> Vec<PickedFile> {
        std::mem::take(&mut self.images)
    }

    /// Notes for the user about a folder cut short, since the last call.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// Notes from [`Self::adopt_ids`] (files no longer available, or not brought back), for the
    /// caller that pulled the queued prompt back.
    pub fn take_restore_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.restore_notes)
    }

    /// Whether an engine reply is waiting to be drained.
    #[must_use]
    pub fn has_replies(&self) -> bool {
        !self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// Draws the chips; returns the key of a chip whose x was pressed.
    pub fn ui(&self, ui: &mut Ui) -> Option<String> {
        let days = self
            .policy
            .map_or(limits::RETENTION_DAYS, |p| p.retention_days);
        let mut removed = None;
        ui.horizontal_wrapped(|ui| {
            for i in &self.items {
                wrap_before(ui, &i.view);
                let removable = i.view.state != ChipState::Sending;
                if chip_ui(ui, &i.view, days, removable).is_some_and(|r| clicked_once(&r)) {
                    removed = Some(i.key.clone());
                }
            }
        });
        removed
    }
}

/// The hue of a kind's icon (`ICONS[kind].hue`, `OTHER_HUE`).
#[must_use]
pub fn kind_hue(kind: AttachKind) -> Color32 {
    match kind {
        AttachKind::Pdf => Color32::from_rgb(0xe5, 0x48, 0x4d),
        AttachKind::Word => Color32::from_rgb(0x2f, 0x6f, 0xed),
        AttachKind::Sheet => Color32::from_rgb(0x1f, 0x9d, 0x55),
        AttachKind::Slides => Color32::from_rgb(0xe8, 0x69, 0x2e),
        AttachKind::Markdown => Color32::from_rgb(0x5b, 0x6b, 0x82),
        AttachKind::Text => Color32::from_rgb(0x7c, 0x8b, 0xa1),
        AttachKind::Code => Color32::from_rgb(0x8b, 0x5c, 0xf6),
        AttachKind::Data => Color32::from_rgb(0x0e, 0xa5, 0xa0),
        AttachKind::Web => Color32::from_rgb(0xf5, 0x9e, 0x0b),
        AttachKind::Image => Color32::from_rgb(0xec, 0x48, 0x99),
        AttachKind::Other => Color32::from_rgb(0x6b, 0x72, 0x80),
    }
}

/// The glyph on a kind's icon band. The SVG glyphs become short tags; the catch-all shows up to
/// four characters of the extension, three dots when there is none (`otherGlyph`).
#[must_use]
pub fn kind_glyph(kind: AttachKind, ext: &str) -> String {
    match kind {
        AttachKind::Pdf => "PDF".to_owned(),
        AttachKind::Word => "W".to_owned(),
        AttachKind::Sheet => "XLS".to_owned(),
        AttachKind::Slides => "PPT".to_owned(),
        AttachKind::Markdown => "MD".to_owned(),
        AttachKind::Text => "TXT".to_owned(),
        AttachKind::Code => "</>".to_owned(),
        AttachKind::Data => "{}".to_owned(),
        AttachKind::Web => "<>".to_owned(),
        AttachKind::Image => "IMG".to_owned(),
        AttachKind::Other => {
            let s: String = ext
                .chars()
                .filter(|c| !c.is_whitespace())
                .take(4)
                .collect::<String>()
                .to_uppercase();
            if s.is_empty() {
                "\u{b7}\u{b7}\u{b7}".to_owned()
            } else {
                s
            }
        }
    }
}

/// The file-type icon: a page with a colored band carrying the kind's glyph (`fileIconSvg`).
pub fn file_icon(ui: &mut Ui, kind: AttachKind, ext: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::hover());
    let hue = kind_hue(kind);
    let p = ui.painter();
    p.rect(
        rect.shrink2(vec2(2.0, 0.0)),
        CornerRadius::same(2),
        Color32::WHITE,
        Stroke::new(1.0, hue),
        egui::StrokeKind::Inside,
    );
    let band = egui::Rect::from_min_size(rect.left_top() + vec2(0.0, 9.0), vec2(18.0, 9.0));
    p.rect_filled(band, CornerRadius::same(2), hue);
    p.text(
        band.center(),
        egui::Align2::CENTER_CENTER,
        kind_glyph(kind, ext),
        egui::FontId::proportional(6.5),
        Color32::WHITE,
    );
}

/// One compact chip (`attachChipEl`): icon, name (ellipsized), size or state, the full tooltip,
/// and a remove x when `removable`. Returns the x's response.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the TS `onRemove` presence"
)]
pub fn chip_ui(
    ui: &mut Ui,
    v: &ChipView,
    retention_days: u32,
    removable: bool,
) -> Option<egui::Response> {
    let shown = v
        .display
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&v.name);
    let meta = v
        .state
        .word()
        .map_or_else(|| format_bytes(v.bytes), str::to_owned);
    let visuals = ui.visuals().clone();
    let stroke_col = if v.state == ChipState::Blocked {
        visuals.error_fg_color
    } else {
        visuals.widgets.noninteractive.bg_stroke.color
    };
    let mut x = None;
    let inner = Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(Stroke::new(1.0, stroke_col))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                file_icon(ui, v.kind, &v.ext);
                ui.scope(|ui| {
                    ui.set_max_width(160.0);
                    one_line_label(ui, shown);
                });
                let col = if v.state == ChipState::Blocked {
                    visuals.error_fg_color
                } else {
                    visuals.weak_text_color()
                };
                ui.label(RichText::new(meta.as_str()).small().color(col));
                if removable {
                    let r = ui.add(
                        egui::Button::new("\u{d7}")
                            .frame(false)
                            .min_size(vec2(18.0, 18.0)),
                    );
                    let name = format!("Remove {}", v.name);
                    let enabled = r.enabled();
                    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &name));
                    let tip = if v.state == ChipState::Blocked {
                        "Dismiss".to_owned()
                    } else {
                        tip_value("Remove", Some("Takes the file off this message"))
                    };
                    x = Some(tooltip(r, &tip));
                }
            });
        });
    let rect = inner.response.rect;
    if v.state == ChipState::Staging {
        // The `.att-prog` strip: a sliding bar along the chip's bottom edge.
        let t = Duration::from_secs_f64(ui.input(|i| i.time).max(0.0));
        let w = rect.width() * 0.3;
        let phase = f32::from(u16::try_from(t.as_millis() % 1250).unwrap_or(0)) / 1250.0;
        let x0 = rect.left() + (rect.width() - w) * phase;
        ui.painter().line_segment(
            [
                egui::pos2(x0, rect.bottom() - 1.5),
                egui::pos2(x0 + w, rect.bottom() - 1.5),
            ],
            Stroke::new(2.0, visuals.selection.stroke.color),
        );
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    let label = format!("{shown}, {meta}");
    let resp = inner.response.interact(Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Group, true, &label));
    tooltip(resp, &chip_tip(v, retention_days));
    x
}

/// Starts a new row when the chip for `v` would not fit (a frame cannot be measured before it
/// is drawn, so `horizontal_wrapped` alone would let it overflow).
fn wrap_before(ui: &mut Ui, v: &ChipView) {
    let shown = v
        .display
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&v.name);
    let meta = v
        .state
        .word()
        .map_or_else(|| format_bytes(v.bytes), str::to_owned);
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let w = |t: &str, f: egui::FontId| {
        ui.painter()
            .layout_no_wrap(t.to_owned(), f, Color32::WHITE)
            .size()
            .x
    };
    let est = 12.0 + 18.0 + w(shown, body).min(160.0) + w(&meta, small) + 18.0 + 4.0 * 6.0 + 2.0;
    if ui.cursor().min.x > ui.max_rect().left() + 1.0 && est > ui.available_size_before_wrap().x {
        ui.end_row();
    }
}

/// The sent files under a user's message: chips with no remove (`sentFilesEl`).
pub fn sent_files_ui(ui: &mut Ui, list: &[StagedAttachment], retention_days: u32) {
    ui.horizontal_wrapped(|ui| {
        for a in list {
            let v = view_of_staged(a, ChipState::Sent);
            wrap_before(ui, &v);
            chip_ui(ui, &v, retention_days, false);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx() -> Json {
        serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/chat/kinds.json"
        ))
        .expect("kinds.json")
    }

    fn view(v: &Json) -> ChipView {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
        let n = |k: &str| v.get(k).and_then(Json::as_u64);
        let state = match s("state").as_deref() {
            Some("ready") => ChipState::Ready,
            Some("blocked") => ChipState::Blocked,
            Some("sending") => ChipState::Sending,
            Some("sent") => ChipState::Sent,
            _ => ChipState::Staging,
        };
        ChipView {
            name: s("name").unwrap_or_default(),
            display: s("display"),
            ext: s("ext").unwrap_or_default(),
            kind: AttachKind::parse(&s("kind").unwrap_or_default()),
            label: s("label").unwrap_or_default(),
            bytes: n("bytes").unwrap_or(0),
            source_path: s("sourcePath"),
            staged_path: s("stagedPath"),
            chars: n("chars"),
            truncated: v.get("truncated").and_then(Json::as_bool) == Some(true),
            pages: n("pages"),
            hidden_removed: n("hiddenRemoved"),
            state,
            reason: s("reason"),
        }
    }

    #[test]
    fn golden_tips_and_notes() {
        let fx = fx();
        for c in fx["tips"].as_array().expect("tips") {
            let days = u32::try_from(c["days"].as_u64().expect("days")).expect("days");
            assert_eq!(
                chip_tip(&view(&c["v"]), days),
                c["out"].as_str().expect("out")
            );
        }
        for c in fx["routed"].as_array().expect("routed") {
            let (n, m) = (
                c["name"].as_str().expect("n"),
                c["mime"].as_str().expect("m"),
            );
            assert_eq!(is_routed_image(n, m), c["out"] == true, "{n} {m}");
        }
        for c in fx["hidden"].as_array().expect("hidden") {
            let p = c["p"].as_str().expect("p");
            assert_eq!(is_hidden_path(p), c["out"] == true, "{p}");
        }
        for c in fx["missing"].as_array().expect("missing") {
            assert_eq!(
                missing_files_note(c["n"].as_u64().expect("n")).as_deref(),
                c["out"].as_str()
            );
        }
        for c in fx["folderDrop"].as_array().expect("folderDrop") {
            let got = folder_drop_note(c["n"].as_u64().expect("n"), c["f"] == true);
            assert_eq!(got, c["out"].as_str().expect("out"));
        }
    }

    #[test]
    fn base64_matches_std_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn sent_meta_tip_has_no_source() {
        let v = view_of_sent_meta("lane.ts", "ts", AttachKind::Code, 300);
        assert_eq!(
            chip_tip(&v, 7),
            "lane.ts|Type: .ts (TypeScript source)\nSize: 300 B"
        );
    }
}
