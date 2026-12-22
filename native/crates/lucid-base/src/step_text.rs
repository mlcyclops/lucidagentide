// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One turn's assistant text across its tool steps (port of `desktop/step_text.ts`).

/// Joins assistant text chunks across tool steps, TS `createStepTextJoiner`.
#[derive(Debug, Default, Clone)]
pub struct StepTextJoiner {
    saw_text: bool,
    tool_since_text: bool,
}

/// `/^[ \t]*\n/`
fn opens_on_new_line(chunk: &str) -> bool {
    chunk.trim_start_matches([' ', '\t']).starts_with('\n')
}

impl StepTextJoiner {
    /// A fresh joiner that has seen no text and no tool.
    pub fn new() -> Self {
        Self::default()
    }

    /// A tool call started. Text that follows it opens a new model message.
    pub fn tool(&mut self) {
        if self.saw_text {
            self.tool_since_text = true;
        }
    }

    /// The chunk as it enters the answer.
    pub fn text(&mut self, chunk: &str) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        let out = if self.tool_since_text && !opens_on_new_line(chunk) {
            format!("\n\n{chunk}")
        } else {
            chunk.to_string()
        };
        self.tool_since_text = false;
        self.saw_text = true;
        out
    }

    /// Forget all state, as at the start of a new turn.
    pub fn reset(&mut self) {
        self.saw_text = false;
        self.tool_since_text = false;
    }
}
