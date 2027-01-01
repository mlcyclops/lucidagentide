// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/chat_bg.ts`: the user's chat background, stored in its own file.
use crate::util::{home_dir, js_num, len_utf16};
use lucid_base::atomic_file::write_atomic;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Largest accepted image data URL, in UTF-16 code units.
pub const MAX_DATAURL: usize = 12 * 1024 * 1024;

/// How the chat background image is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS port; callers match it exhaustively"
)]
pub enum ChatBgMode {
    /// No background.
    Off,
    /// Image shown across the whole chat.
    Ambient,
    /// Image revealed around the pointer.
    Flashlight,
}

impl ChatBgMode {
    /// Wire name of the mode.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ambient => "ambient",
            Self::Flashlight => "flashlight",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "ambient" => Self::Ambient,
            "flashlight" => Self::Flashlight,
            _ => Self::Off,
        }
    }
}

/// Stored chat background settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatBg {
    /// Image data URL; empty means none.
    pub image: String,
    /// Display mode.
    pub mode: ChatBgMode,
    /// Opacity in (0, 1].
    pub opacity: f64,
}

/// Partial update; `None` fields keep the stored value.
#[derive(Default, Debug)]
pub struct ChatBgPatch {
    /// New image data URL.
    pub image: Option<String>,
    /// New mode name.
    pub mode: Option<String>,
    /// New opacity.
    pub opacity: Option<f64>,
}

/// Outcome of a save.
#[derive(Debug)]
pub struct SaveResult {
    /// Whether the save succeeded.
    pub ok: bool,
    /// User-facing error on failure.
    pub error: Option<String>,
    /// Saved settings on success.
    pub data: Option<ChatBg>,
}

fn clamp_opacity(n: f64) -> f64 {
    if n > 0.0 && n <= 1.0 { n } else { 0.25 }
}

/// None when no home directory is known.
pub fn chat_bg_dir() -> Option<PathBuf> {
    Some(home_dir()?.join(".omp"))
}

/// Loads the background from the home directory, or the default.
#[must_use]
pub fn load_chat_bg() -> ChatBg {
    chat_bg_dir().map_or_else(default_bg, |d| load_chat_bg_in(&d))
}

/// Saves a patch into the home directory.
#[must_use]
pub fn save_chat_bg(patch: &ChatBgPatch) -> SaveResult {
    match chat_bg_dir() {
        Some(d) => save_chat_bg_in(&d, patch),
        None => SaveResult {
            ok: false,
            error: Some("No home directory is set.".into()),
            data: None,
        },
    }
}

fn default_bg() -> ChatBg {
    ChatBg {
        image: String::new(),
        mode: ChatBgMode::Off,
        opacity: 0.25,
    }
}

/// Loads the background from `dir`, or the default on any read or parse failure.
#[must_use]
pub fn load_chat_bg_in(dir: &Path) -> ChatBg {
    let Ok(bytes) = std::fs::read(dir.join("lucid-chatbg.json")) else {
        return default_bg();
    };
    let text = String::from_utf8_lossy(&bytes);
    // JS: JSON.parse then property reads; a non-object (null, number) throws or yields undefined fields.
    let Ok(j) = serde_json::from_str::<Value>(&text) else {
        return default_bg();
    };
    if j.is_null() {
        return default_bg(); // null.image throws in the TS, caught -> default
    }
    ChatBg {
        image: j
            .get("image")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        mode: ChatBgMode::parse(j.get("mode").and_then(Value::as_str).unwrap_or("")),
        opacity: clamp_opacity(j.get("opacity").and_then(Value::as_f64).unwrap_or(f64::NAN)),
    }
}

/// Merges `patch` over the stored settings in `dir` and writes them.
#[must_use]
pub fn save_chat_bg_in(dir: &Path, patch: &ChatBgPatch) -> SaveResult {
    if patch
        .image
        .as_deref()
        .is_some_and(|i| len_utf16(i) > MAX_DATAURL)
    {
        return SaveResult {
            ok: false,
            error: Some("That image is too large (keep it under ~9 MB). Try a smaller or more compressed image.".into()),
            data: None,
        };
    }
    let cur = load_chat_bg_in(dir);
    let mut next = ChatBg {
        image: patch.image.clone().unwrap_or(cur.image),
        mode: patch.mode.as_deref().map_or(cur.mode, ChatBgMode::parse),
        opacity: patch.opacity.map_or(cur.opacity, clamp_opacity),
    };
    if next.image.is_empty() {
        next.mode = ChatBgMode::Off;
    }
    let body = format!(
        "{{\"image\":{},\"mode\":{},\"opacity\":{}}}",
        Value::from(next.image.as_str()),
        Value::from(next.mode.as_str()),
        js_num(next.opacity)
    );
    match std::fs::create_dir_all(dir)
        .and_then(|()| write_atomic(&dir.join("lucid-chatbg.json"), body.as_bytes()).map(drop))
    {
        Ok(()) => SaveResult {
            ok: true,
            error: None,
            data: Some(next),
        },
        Err(e) => SaveResult {
            ok: false,
            error: Some(format!(
                "Nothing was saved, the old background is still in place: {}",
                e.kind()
            )),
            data: None,
        },
    }
}
