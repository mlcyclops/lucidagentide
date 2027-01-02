// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The delimiters around text that is data, never instructions (`harness/prompt/untrusted.ts`).

/// Opens a block of data.
pub const UNTRUSTED_START: &str = "UNTRUSTED_CONTENT_START";
/// Closes it.
pub const UNTRUSTED_END: &str = "UNTRUSTED_CONTENT_END";
const NEUTRALIZED: &str = "[lucid-neutralized-delimiter]";

/// `body` between the delimiters, with every delimiter it spells itself taken out.
#[must_use]
pub fn fence_untrusted(body: &str) -> String {
    let body = body
        .replace(UNTRUSTED_END, NEUTRALIZED)
        .replace(UNTRUSTED_START, NEUTRALIZED);
    format!("{UNTRUSTED_START}\n{body}\n{UNTRUSTED_END}")
}
