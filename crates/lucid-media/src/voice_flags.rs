// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/voice_flags.ts: the one rule set for the read-aloud flags.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadAloudFlags {
    pub tts_auto_speak: bool,
    pub tts_conversation: bool,
    pub tts_digest: bool,
}

/// TS `Partial<ReadAloudFlags>`: None means the key is absent (or undefined).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadAloudPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_auto_speak: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_conversation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_digest: Option<bool>,
}

/// Effective flags from stored values: conversation only counts while auto-speak is on.
pub fn effective_read_aloud(stored: &ReadAloudPatch) -> ReadAloudFlags {
    let _ = stored;
    todo!()
}

/// Apply one change to the effective flags (auto-speak off wins; conversation on brings auto-speak).
pub fn apply_read_aloud_patch(cur: ReadAloudFlags, patch: &ReadAloudPatch) -> ReadAloudFlags {
    let _ = (cur, patch);
    todo!()
}

/// True when the object has any read-aloud key (TS `in` check: key presence, value ignored).
pub fn touches_read_aloud(patch: &serde_json::Map<String, serde_json::Value>) -> bool {
    let _ = patch;
    todo!()
}
