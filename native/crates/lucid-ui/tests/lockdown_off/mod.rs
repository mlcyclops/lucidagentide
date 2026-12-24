// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two lockdown reads every window makes, answered with lockdown off: a window that does not know
//! says so in a strip, and the pictures here are not about that strip.

/// The reply for `path` when it is one of those reads.
pub(crate) fn answer(path: &str) -> Option<&'static str> {
    match path {
        "/api/asksage" => Some(r#"{"ok":true,"data":{"configured":false,"only":false}}"#),
        "/api/managed" => Some(r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#),
        _ => None,
    }
}
