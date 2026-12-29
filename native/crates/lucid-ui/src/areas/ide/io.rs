// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Editor asks the engine (`/api/editor/file`, `/api/editor/save`, `/api/design`) and
//! what it keeps across launches: the unsaved document.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::creator::{EditorReadResult, EditorSaveResult};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::areas::{AreaCtx, EngineCall};

/// The message when a request got no readable answer: never read as success or as empty.
pub(super) const NO_ANSWER: &str = "The engine did not answer. Try again in a moment.";

/// `localStorage`-like key of the unsaved document.
pub(super) const DRAFT_KEY: &str = "lucid.ide-draft";

/// The unsaved document as kept in the preferences. Holds code: no `Debug`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Draft {
    pub(super) title: String,
    pub(super) lang: String,
    pub(super) base: String,
    pub(super) text: String,
    pub(super) crlf: bool,
    pub(super) path: Option<String>,
    pub(super) sha: Option<String>,
}

/// One answered request, or `None` when the engine gave none that reads.
pub(super) enum Reply {
    /// `editor_read` for a tool step, with the fallback to show when it fails.
    Opened(u64, Option<EditorReadResult>),
    /// Reload from disk, for the document of generation `.0`.
    Reloaded(u64, Option<EditorReadResult>),
    /// The save of request `.0`.
    Saved(u64, Option<EditorSaveResult>),
    /// The workspace design doc.
    Design(Option<Design>),
}

/// `GET /api/design`.
#[derive(Deserialize)]
pub(super) struct Design {
    #[serde(default)]
    pub(super) exists: bool,
    #[serde(default)]
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) content: Option<String>,
}

/// Replies carry file text: only the kind is shown.
impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Opened(..) => "Opened",
            Self::Reloaded(..) => "Reloaded",
            Self::Saved(..) => "Saved",
            Self::Design(_) => "Design",
        })
    }
}

pub(super) type Inbox = Arc<Mutex<Vec<Reply>>>;

pub(super) fn drain(inbox: &Inbox) -> Vec<Reply> {
    std::mem::take(&mut *inbox.lock().unwrap_or_else(PoisonError::into_inner))
}

/// `data` of an `{ok, data}` reply. A lone surrogate in a text does not fail the reply.
fn data<T: DeserializeOwned>(reply: &str) -> Option<T> {
    let mut v = lucid_base::json::parse(reply).ok()?;
    serde_json::from_value(v.get_mut("data")?.take()).ok()
}

/// Sends `call` and drops `wrap(data)` into the inbox when it answers.
pub(super) fn send<T: DeserializeOwned + 'static>(
    ctx: &AreaCtx<'_>,
    inbox: &Inbox,
    call: EngineCall,
    wrap: impl FnOnce(Option<T>) -> Reply + Send + 'static,
) {
    let inbox = Arc::clone(inbox);
    ctx.engine().call(
        call,
        Box::new(move |r| {
            let got = r.ok().and_then(|body| data::<T>(&body));
            inbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(wrap(got));
        }),
    );
}
