// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The settings reads behind the fleet's model choices, answered with lockdown off.

/// The reply for `path` when it is one of those reads.
pub(crate) fn settings(path: &str) -> Option<&'static str> {
    match path {
        "/api/asksage" => Some(r#"{"ok":true,"data":{"configured":true,"only":false}}"#),
        "/api/managed" => Some(r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#),
        "/api/local-providers" => Some(r#"{"ok":true,"data":{"providers":[]}}"#),
        // No model yet: a card offers the models already running.
        "/api/config" => Some(r#"{"ok":true,"data":[]}"#),
        "/api/auth" => Some(r#"{"ok":true,"data":{"gateway":[],"majors":[],"others":[]}}"#),
        _ => None,
    }
}
