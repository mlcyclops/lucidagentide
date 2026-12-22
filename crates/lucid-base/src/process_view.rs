//! The unified "what is running right now" shape (port of desktop/process_view.ts).
//!
//! The TS keeps the browser source in a module-level `let`; here the caller owns a
//! [`ProcessRegistry`] instead of a process global.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessKind {
    MasterTurn,
    Lane,
    Import,
    Browser,
}

impl ProcessKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ProcessKind::MasterTurn => "master-turn",
            ProcessKind::Lane => "lane",
            ProcessKind::Import => "import",
            ProcessKind::Browser => "browser",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessView {
    pub id: String,
    pub kind: ProcessKind,
    pub label: String,
    pub status: String,
    pub started_at: Option<f64>,
    pub last_activity_at: Option<f64>,
    pub detail: String,
}

pub type BrowserProcessSource = Box<
    dyn Fn() -> Result<Vec<ProcessView>, Box<dyn std::error::Error + Send + Sync>> + Send + Sync,
>;

#[derive(Default)]
pub struct ProcessRegistry {
    browser_source: Option<BrowserProcessSource>,
}

impl ProcessRegistry {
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
