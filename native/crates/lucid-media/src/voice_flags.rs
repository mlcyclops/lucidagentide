// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/voice_flags.ts`: the one rule set for the read-aloud flags.

use serde::{Deserialize, Serialize};

/// The effective read-aloud flags (TS `ReadAloudFlags`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadAloudFlags {
    /// Speak each reply aloud automatically.
    pub tts_auto_speak: bool,
    /// Conversation mode; only counts while auto-speak is on.
    pub tts_conversation: bool,
    /// Read the digest aloud.
    pub tts_digest: bool,
}

/// TS `Partial<ReadAloudFlags>`: None means the key is absent (or undefined); `null` reads as `false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadAloudPatch {
    /// `ttsAutoSpeak`, when present.
    #[serde(
        default,
        deserialize_with = "null_is_false",
        skip_serializing_if = "Option::is_none"
    )]
    pub tts_auto_speak: Option<bool>,
    /// `ttsConversation`, when present.
    #[serde(
        default,
        deserialize_with = "null_is_false",
        skip_serializing_if = "Option::is_none"
    )]
    pub tts_conversation: Option<bool>,
    /// `ttsDigest`, when present.
    #[serde(
        default,
        deserialize_with = "null_is_false",
        skip_serializing_if = "Option::is_none"
    )]
    pub tts_digest: Option<bool>,
}

/// A present `null` is `Some(false)`: the TS applies `null === true`, which turns the flag off.
fn null_is_false<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(Some(Option::<bool>::deserialize(d)?.unwrap_or(false)))
}

/// Effective flags from stored values: conversation only counts while auto-speak is on.
pub fn effective_read_aloud(stored: &ReadAloudPatch) -> ReadAloudFlags {
    let auto = stored.tts_auto_speak == Some(true);
    ReadAloudFlags {
        tts_auto_speak: auto,
        tts_conversation: auto && stored.tts_conversation == Some(true),
        tts_digest: stored.tts_digest == Some(true),
    }
}

/// Apply one change to the effective flags (auto-speak off wins; conversation on brings auto-speak).
pub fn apply_read_aloud_patch(cur: ReadAloudFlags, patch: &ReadAloudPatch) -> ReadAloudFlags {
    let mut f = cur;
    if let Some(v) = patch.tts_auto_speak {
        f.tts_auto_speak = v;
    }
    if let Some(v) = patch.tts_conversation {
        f.tts_conversation = v;
    }
    if let Some(v) = patch.tts_digest {
        f.tts_digest = v;
    }
    if patch.tts_auto_speak == Some(false) {
        f.tts_conversation = false;
    } else if patch.tts_conversation == Some(true) {
        f.tts_auto_speak = true;
    }
    if !f.tts_auto_speak {
        f.tts_conversation = false;
    }
    f
}

/// True when the object has any read-aloud key (TS `in` check: key presence, value ignored).
pub fn touches_read_aloud(patch: &serde_json::Map<String, serde_json::Value>) -> bool {
    ["ttsAutoSpeak", "ttsConversation", "ttsDigest"]
        .iter()
        .any(|k| patch.contains_key(*k))
}
