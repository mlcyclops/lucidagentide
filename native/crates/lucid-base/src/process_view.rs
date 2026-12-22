// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The unified "what is running right now" shape (port of `desktop/process_view.ts`).
//!
//! The TS keeps the browser source in a module-level `let`; here the caller owns a
//! [`ProcessRegistry`] instead of a process global.

/// What kind of work a process row is, TS `ProcessKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum ProcessKind {
    /// The main chat turn, TS `"master-turn"`.
    MasterTurn,
    /// A Fleet lane, TS `"lane"`.
    Lane,
    /// An import job, TS `"import"`.
    Import,
    /// A browser session, TS `"browser"`.
    Browser,
}

impl ProcessKind {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            ProcessKind::MasterTurn => "master-turn",
            ProcessKind::Lane => "lane",
            ProcessKind::Import => "import",
            ProcessKind::Browser => "browser",
        }
    }
}

/// One running process row, TS `ProcessView`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessView {
    /// Stable process id.
    pub id: String,
    /// What kind of work this is.
    pub kind: ProcessKind,
    /// Human label.
    pub label: String,
    /// Free-form status text.
    pub status: String,
    /// Start time in epoch ms, TS `startedAt` (None when absent).
    pub started_at: Option<f64>,
    /// Last activity in epoch ms, TS `lastActivityAt` (None when absent).
    pub last_activity_at: Option<f64>,
    /// Extra detail text.
    pub detail: String,
}

/// The injected browser session lister, TS `setBrowserProcessSource` argument.
pub type BrowserProcessSource = Box<
    dyn Fn() -> Result<Vec<ProcessView>, Box<dyn std::error::Error + Send + Sync>> + Send + Sync,
>;

/// Owns the browser process source the TS keeps in a module-level `let`.
#[derive(Default)]
pub struct ProcessRegistry {
    browser_source: Option<BrowserProcessSource>,
}

impl std::fmt::Debug for ProcessRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessRegistry")
            .field("has_browser_source", &self.browser_source.is_some())
            .finish()
    }
}

impl ProcessRegistry {
    /// An empty registry with no browser source.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces any earlier source (last write wins).
    pub fn set_browser_process_source(
        &mut self,
        f: impl Fn() -> Result<Vec<ProcessView>, Box<dyn std::error::Error + Send + Sync>>
        + Send
        + Sync
        + 'static,
    ) {
        self.browser_source = Some(Box::new(f));
    }

    /// Live browser sessions; empty with no source or a failing source (fail-quiet).
    pub fn browser_processes(&self) -> Vec<ProcessView> {
        match &self.browser_source {
            None => Vec::new(),
            Some(f) => f().unwrap_or_default(),
        }
    }
}
