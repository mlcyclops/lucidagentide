// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The reads every window makes, answered as a quiet window gets them (lockdown off, a mode that is not
//! full auto): a window that does not know says so, and the pictures here are not about that.

/// The reply for `path` when it is one of those reads.
pub(crate) fn answer(path: &str) -> Option<&'static str> {
    match path {
        "/api/asksage" => Some(r#"{"ok":true,"data":{"configured":false,"only":false}}"#),
        // Plan: the badge says nothing and nothing further is asked.
        "/api/modes" => Some(r#"{"ok":true,"data":{"ui":"plan"}}"#),
        "/api/managed" => Some(r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#),
        _ => None,
    }
}
