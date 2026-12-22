// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/preamble.ts. Empty string means absent (JS falsy).

#[derive(Default, Clone)]
pub struct PreambleState {
    pub persona: Option<String>,
    pub skill: Option<String>,
    pub profile: String,
    pub design_invariants: Option<String>,
    pub spoken_reply: Option<String>,
    pub creator_mode: Option<String>,
    pub memory_recall: Option<String>,
    pub memory_recall_delivered: bool,
}

pub struct PreambleResult {
    pub preamble: String,
    pub memory_recall_delivered: bool,
}

fn push(out: &mut String, s: &str) {
    if !s.is_empty() {
        out.push_str(s);
        out.push_str("\n\n");
    }
}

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
