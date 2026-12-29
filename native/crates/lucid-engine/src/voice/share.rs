// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A share that guests may drive. A guest's clip reaches the TypeScript engine over the relay and not through this
//! program, and that engine starts no server while the group `voice` is this program's: the server is up for as long as
//! such a share is on.

use std::sync::Arc;
use std::time::Duration;

use hyper::StatusCode;
use serde_json::Value;
use tokio::time::sleep;

use super::{Named, Voice, lock};

/// Between two looks at a share.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// What the settings ask to have ready for a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needed {
    /// The managed server.
    Server,
    /// Whistle's files.
    Whistle,
    Nothing,
}

/// What the answer to `GET /api/collab/status` says: whether a share is on that guests may drive. `None`: it does not
/// say.
pub(crate) fn guests_drive(status: StatusCode, body: &[u8]) -> Option<bool> {
    if status != StatusCode::OK {
        return None;
    }
    let share = &lucid_base::json::from_slice::<Value>(body).ok()?["data"];
    let active = share["active"].as_bool()?;
    Some(active && share["allowEdit"] == true)
}

impl Voice {
    /// A share was started or stopped. `look` asks the engine whether guests may drive one ([`guests_drive`]), now and
    /// then once a minute while they may. Meanwhile what a clip needs is brought, and the server is kept up while the
    /// settings ask for it. A start or a fetch is tried once for a share, not at each look: after one that failed, the
    /// next clip through the front door tries again. A later look only points the STT at the server that is up, where a
    /// clip would ([`Named::Nobody`]). A later call takes over from this one. Needs the tokio runtime.
    pub(crate) fn follow_share<F>(self: &Arc<Self>, mut look: impl FnMut() -> F + Send + 'static)
    where
        F: Future<Output = Option<bool>> + Send,
    {
        let voice = Arc::clone(self);
        // Held until the new task is the current one, which it asks for.
        let mut current = lock(&self.share);
        let task = tokio::spawn(async move {
            let mut brought = Needed::Nothing;
            loop {
                // Without an answer the share may still be on.
                if let Some(on) = look().await {
                    let needed = if on { voice.needed() } else { Needed::Nothing };
                    {
                        // `abort` ends a task at its next await only, and there is none since the answer: what a share
                        // that began or ended meanwhile asks for is its own task's to say.
                        let current = lock(&voice.share);
                        if current.as_ref().is_none_or(|t| t.id() != tokio::task::id()) {
                            return;
                        }
                        voice.keep_up(needed == Needed::Server);
                    }
                    if !on {
                        return;
                    }
                    // Once, and again only when the settings ask for something else.
                    if std::mem::replace(&mut brought, needed) != needed {
                        match needed {
                            Needed::Server => drop(voice.server_for_clip().await),
                            Needed::Whistle => voice.fetch_whistle().await,
                            Needed::Nothing => {}
                        }
                    } else if needed == Needed::Server {
                        Arc::clone(&voice.core).find_server().await;
                    }
                }
                sleep(LOOK_AGAIN).await;
            }
        });
        if let Some(before) = current.replace(task.abort_handle()) {
            before.abort();
        }
    }

    fn needed(&self) -> Needed {
        if self.core.provider() == Some("whistle") {
            Needed::Whistle
        } else if self.core.wants_server() && self.core.named() != Named::Theirs {
            Needed::Server
        } else {
            Needed::Nothing
        }
    }
}
