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

use super::{Voice, lock};

/// Between two looks at a share.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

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
    /// then once a minute while they may: meanwhile the server is kept up and ready for their clips. A later call takes
    /// over from this one. Needs the tokio runtime.
    pub(crate) fn follow_share<F>(self: &Arc<Self>, mut look: impl FnMut() -> F + Send + 'static)
    where
        F: Future<Output = Option<bool>> + Send,
    {
        let voice = Arc::clone(self);
        let task = tokio::spawn(async move {
            loop {
                match look().await {
                    Some(true) => {
                        voice.keep_up(true);
                        drop(voice.server_for_clip().await);
                    }
                    Some(false) => return voice.keep_up(false),
                    // The share may still be on.
                    None => {}
                }
                sleep(LOOK_AGAIN).await;
            }
        });
        if let Some(before) = lock(&self.share).replace(task.abort_handle()) {
            before.abort();
        }
    }
}
