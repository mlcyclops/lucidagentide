// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure rules behind the "Edit image" card (`desktop/renderer/ask_image_card.ts`): which model
//! Confirm uses (or why it cannot run), the remembered choice, the image a card names, and how a
//! long path may break on a narrow card. No drawing, no requests.
//!
//! The remembered choice is a string the caller keeps (the TS keeps it in localStorage under
//! [`IMAGE_MODEL_KEY`]); [`read_saved_image_model`] only checks its shape.

use std::sync::Arc;

use serde_json::Value as Json;

/// The storage key of the remembered model choice.
pub const IMAGE_MODEL_KEY: &str = "lucid.asklucid.imageModel.v1";
/// Shown when no image model is connected.
pub const NO_IMAGE_MODEL_LINE: &str = "No image model is connected. Add an OpenAI, Google Gemini or xAI API key in Settings, Providers.";
/// Shown when the engine's list of image models could not be read.
pub const IMAGE_MODELS_UNREAD_LINE: &str =
    "LUCID could not check which image models are connected. Try again in a moment.";

/// One model the engine can edit with (`GET /api/image/models`, best first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageModelOption {
    /// Model id.
    pub id: String,
    /// Display name.
    pub label: String,
    /// Provider id.
    pub provider: String,
    /// Why it is offered.
    pub why: String,
    /// The engine's pick.
    pub recommended: bool,
}

/// The engine's answer: the usable models, or why none may be used (CUI lockdown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageModelsView {
    /// Usable models, best first.
    pub options: Vec<ImageModelOption>,
    /// Why none may be used, when set.
    pub blocked: Option<String>,
}

impl ImageModelsView {
    /// Reads the route's `data`; `None` when `options` is not an array (`!Array.isArray`).
    pub fn from_json(v: &Json) -> Option<Self> {
        let s = |o: &Json, k: &str| {
            o.get(k)
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let options = v
            .get("options")?
            .as_array()?
            .iter()
            .map(|o| ImageModelOption {
                id: s(o, "id"),
                label: s(o, "label"),
                provider: s(o, "provider"),
                why: s(o, "why"),
                recommended: o.get("recommended").and_then(Json::as_bool) == Some(true),
            })
            .collect();
        let blocked = v
            .get("blocked")
            .and_then(Json::as_str)
            .filter(|b| !b.is_empty())
            .map(str::to_owned);
        Some(Self { options, blocked })
    }
}

/// What the card offers (`ImageCardState`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageCardState {
    /// Confirm cannot run. `settings`: the fix is a key in Settings, Providers.
    None {
        /// Why, in the user's words.
        line: String,
        /// Show the Settings, Providers button.
        settings: bool,
    },
    /// Confirm runs with `option`; `others` could be picked instead.
    Choice {
        /// The model Confirm uses.
        option: ImageModelOption,
        /// How many other models could be picked.
        others: usize,
    },
    /// Several models and nothing remembered: the card asks, the recommendation first.
    Ask {
        /// The models, best first.
        options: Vec<ImageModelOption>,
    },
}

/// What the card offers (`imageCardState`). A remembered choice wins while still usable; one
/// usable model needs no question; several and nothing remembered means the card asks. A failed
/// read or a lockdown is [`ImageCardState::None`].
pub fn image_card_state(view: Option<&ImageModelsView>, saved: Option<&str>) -> ImageCardState {
    let Some(view) = view else {
        return ImageCardState::None {
            line: IMAGE_MODELS_UNREAD_LINE.to_owned(),
            settings: false,
        };
    };
    if let Some(b) = &view.blocked {
        return ImageCardState::None {
            line: b.clone(),
            settings: false,
        };
    }
    let options = &view.options;
    if options.is_empty() {
        return ImageCardState::None {
            line: NO_IMAGE_MODEL_LINE.to_owned(),
            settings: true,
        };
    }
    let kept = saved
        .filter(|s| !s.is_empty())
        .and_then(|s| options.iter().find(|o| o.id == s));
    if let Some(k) = kept {
        return ImageCardState::Choice {
            option: k.clone(),
            others: options.len() - 1,
        };
    }
    if options.len() == 1 {
        return ImageCardState::Choice {
            option: options[0].clone(),
            others: 0,
        };
    }
    ImageCardState::Ask {
        options: options.clone(),
    }
}

/// The remembered model id when it has the allowed shape (`^[A-Za-z0-9._:-]{1,80}$`), else `None`.
pub fn read_saved_image_model(stored: Option<&str>) -> Option<&str> {
    stored.filter(|v| {
        (1..=80).contains(&v.len())
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    })
}

/// An image data URL split into its type and base64 (`parseImageDataUrl`,
/// `desktop/renderer/image_data_url.ts`): PNG, JPEG (`jpg` read as `jpeg`), WebP or GIF, any case,
/// surrounding whitespace ignored.
pub fn parse_image_data_url(url: &str) -> Option<(String, &str)> {
    let url = url.trim();
    let (mime, rest) = strip_ci(url, "data:")?.split_once(';')?;
    let b64 = strip_ci(rest, "base64,")?;
    let mime = mime.to_ascii_lowercase();
    let mime = match mime.as_str() {
        "image/png" | "image/jpeg" | "image/webp" | "image/gif" => mime,
        "image/jpg" => "image/jpeg".to_owned(),
        _ => return None,
    };
    let ok = !b64.is_empty()
        && b64
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b));
    ok.then_some((mime, b64))
}

/// `s` without `prefix`, matched ignoring ASCII case.
fn strip_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

/// The image a card names, as the engine takes it (`ActionImage`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionImage {
    /// Base64 without the `data:` prefix, and the type the URL declared.
    Ok {
        /// Base64.
        data: String,
        /// MIME type.
        mime_type: String,
    },
    /// What the card shows instead.
    Err(String),
}

/// The image a card names, `n` 1-based among the data URLs of its question (`imageForAction`).
pub fn image_for_action(urls: Option<&[Arc<str>]>, n: f64) -> ActionImage {
    #[expect(
        clippy::float_cmp,
        reason = "JS `Number.isInteger(n)`, then `urls[n - 1]`"
    )]
    let url = urls
        .into_iter()
        .flatten()
        .zip(1u32..)
        .find(|(_, i)| f64::from(*i) == n)
        .map(|(u, _)| u)
        .filter(|u| !u.is_empty());
    let Some(url) = url else {
        return ActionImage::Err("The image this card names is no longer in the conversation. Attach it again and ask once more.".to_owned());
    };
    match parse_image_data_url(url) {
        Some((mime_type, b64)) => ActionImage::Ok {
            data: b64.to_owned(),
            mime_type,
        },
        None => ActionImage::Err("That image could not be read.".to_owned()),
    }
}

/// A path cut after each run of separators, so a narrow card breaks it only between folders
/// (`pathBreakParts`). Joining the parts gives the path back.
pub fn path_break_parts(path: &str) -> Vec<&str> {
    let sep = |c: char| c == '/' || c == '\\';
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_sep = false;
    for (i, c) in path.char_indices() {
        if sep(c) {
            in_sep = true;
        } else if in_sep {
            out.push(&path[start..i]);
            start = i;
            in_sep = false;
        }
    }
    if start < path.len() {
        out.push(&path[start..]);
    }
    out
}

/// The file name at the end of a path (`pathFileName`); the path itself when it ends in a
/// separator.
pub fn path_file_name(path: &str) -> &str {
    match path.rsplit(['/', '\\']).next() {
        Some(n) if !n.is_empty() => n,
        _ => path,
    }
}
