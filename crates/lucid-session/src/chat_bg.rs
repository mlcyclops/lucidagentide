// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/chat_bg.ts: the user's chat background, stored in its own file.
use crate::util::len_utf16;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const MAX_DATAURL: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChatBgMode {
    Off,
    Ambient,
    Flashlight,
}

impl ChatBgMode {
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

#[derive(Clone, Debug, PartialEq)]
pub struct ChatBg {
    pub image: String,
    pub mode: ChatBgMode,
    pub opacity: f64,
}

#[derive(Default)]
pub struct ChatBgPatch {
    pub image: Option<String>,
    pub mode: Option<String>,
    pub opacity: Option<f64>,
}

pub struct SaveResult {
    pub ok: bool,
    pub error: Option<String>,
    pub data: Option<ChatBg>,
}

fn clamp_opacity(n: f64) -> f64 {
    if n > 0.0 && n <= 1.0 { n } else { 0.25 }
}

pub fn chat_bg_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .unwrap_or_default();
    PathBuf::from(home).join(".omp")
}

pub fn load_chat_bg() -> ChatBg {
    load_chat_bg_in(&chat_bg_dir())
}

pub fn save_chat_bg(patch: &ChatBgPatch) -> SaveResult {
    save_chat_bg_in(&chat_bg_dir(), patch)
}

fn default_bg() -> ChatBg {
    ChatBg {
        image: String::new(),
        mode: ChatBgMode::Off,
        opacity: 0.25,
    }
}

pub fn load_chat_bg_in(dir: &Path) -> ChatBg {
    let Ok(text) = std::fs::read_to_string(dir.join("lucid-chatbg.json")) else {
        return default_bg();
    };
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
    let body = json!({"image": next.image, "mode": next.mode.as_str(), "opacity": next.opacity})
        .to_string();
    match std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(dir.join("lucid-chatbg.json"), body))
    {
        Ok(()) => SaveResult {
            ok: true,
            error: None,
            data: Some(next),
        },
        Err(e) => SaveResult {
            ok: false,
            error: Some(e.to_string()),
            data: None,
        },
    }
}
