//! Routing contract for utility completions (port of desktop/util_conn.ts).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionPath {
    Dedicated,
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

pub fn completion_path(util_conn_ready: bool) -> CompletionPath {
    if util_conn_ready {
        CompletionPath::Dedicated
    } else {
        CompletionPath::SharedFallback
    }
}

pub fn needs_chat_yield(path: CompletionPath) -> bool {
    path == CompletionPath::SharedFallback
}
