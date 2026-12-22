// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/preamble.ts`. Empty string means absent (JS falsy).

/// Inputs for the per-turn preamble.
#[derive(Default, Clone, Debug)]
pub struct PreambleState {
    /// Persona text.
    pub persona: Option<String>,
    /// Active skill text.
    pub skill: Option<String>,
    /// User profile text.
    pub profile: String,
    /// Design invariants text.
    pub design_invariants: Option<String>,
    /// Spoken-reply instructions.
    pub spoken_reply: Option<String>,
    /// Creator mode instructions.
    pub creator_mode: Option<String>,
    /// Memory recall text, sent once.
    pub memory_recall: Option<String>,
    /// Whether memory recall was already sent.
    pub memory_recall_delivered: bool,
}

/// Built preamble and updated delivery flag.
#[derive(Debug)]
pub struct PreambleResult {
    /// Preamble text.
    pub preamble: String,
    /// Whether memory recall has now been sent.
    pub memory_recall_delivered: bool,
}

fn push(out: &mut String, s: &str) {
    if !s.is_empty() {
        out.push_str(s);
        out.push_str("\n\n");
    }
}

/// Joins the non-empty parts into the user-turn preamble.
#[must_use]
pub fn build_user_turn_preamble(s: &PreambleState) -> PreambleResult {
    let mut p = String::new();
    push(&mut p, s.persona.as_deref().unwrap_or(""));
    push(&mut p, s.skill.as_deref().unwrap_or(""));
    push(&mut p, &s.profile);
    push(&mut p, s.design_invariants.as_deref().unwrap_or(""));
    push(&mut p, s.creator_mode.as_deref().unwrap_or(""));
    push(&mut p, s.spoken_reply.as_deref().unwrap_or(""));
    let mut delivered = s.memory_recall_delivered;
    let mr = s.memory_recall.as_deref().unwrap_or("");
    if !mr.is_empty() && !delivered {
        push(&mut p, mr);
        delivered = true;
    }
    PreambleResult {
        preamble: p,
        memory_recall_delivered: delivered,
    }
}
