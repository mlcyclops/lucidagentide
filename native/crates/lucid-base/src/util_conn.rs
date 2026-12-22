// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Routing contract for utility completions (port of `desktop/util_conn.ts`).

/// Which connection a utility completion runs on, TS `CompletionPath`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum CompletionPath {
    /// The dedicated utility connection, TS `"dedicated"`.
    Dedicated,
    /// The shared chat connection, TS `"shared-fallback"`.
    SharedFallback,
}

impl CompletionPath {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            CompletionPath::Dedicated => "dedicated",
            CompletionPath::SharedFallback => "shared-fallback",
        }
    }
}

/// TS `completionPath`: dedicated when the utility connection is ready, else the shared fallback.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors the TS completionPath(utilConnReady: boolean)"
)]
pub fn completion_path(util_conn_ready: bool) -> CompletionPath {
    if util_conn_ready {
        CompletionPath::Dedicated
    } else {
        CompletionPath::SharedFallback
    }
}

/// TS `needsChatYield`: only the shared fallback must yield to a running chat turn.
pub fn needs_chat_yield(path: CompletionPath) -> bool {
    path == CompletionPath::SharedFallback
}
