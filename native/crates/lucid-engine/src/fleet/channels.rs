// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The channel keys of the lanes, at the TypeScript engine: it takes the calls the lanes make.

use std::sync::Arc;

use lucid_features::lanes::channel::{ChannelMirror, LaneChannels};
use tokio::runtime::Handle;

use crate::engine::EngineState;
use crate::internal::{InternalCalls, LaneKey};
use crate::log::log;

struct Mirror {
    calls: InternalCalls,
    runtime: Handle,
}

impl ChannelMirror for Mirror {
    fn register(&self, lane: &str, key: &str) -> Result<(), String> {
        let taken = LaneKey {
            lane_id: lane,
            key,
            drop: false,
        };
        self.runtime
            .block_on(self.calls.lane_channel(&taken))
            .map_err(|e| format!("the engine did not take its channel key: {e}"))
    }

    fn forget(&self, lane: &str, key: &str) {
        let (calls, lane, key) = (self.calls.clone(), lane.to_owned(), key.to_owned());
        self.runtime
            .spawn(async move { drop_key(&calls, &lane, &key).await });
    }
}

async fn drop_key(calls: &InternalCalls, lane: &str, key: &str) {
    let dropped = LaneKey {
        lane_id: lane,
        key,
        drop: true,
    };
    if let Err(why) = calls.lane_channel(&dropped).await {
        log(format_args!(
            "fleet: {lane}: its channel key was not taken back: {why}"
        ));
    }
}

/// From here on every key of `channels` is the TypeScript engine's too, also one that starts again.
pub(super) fn mirror(channels: &Arc<LaneChannels>, calls: &InternalCalls, runtime: &Handle) {
    channels.mirror(Arc::new(Mirror {
        calls: calls.clone(),
        runtime: runtime.clone(),
    }));
    let (channels, calls) = (Arc::downgrade(channels), calls.clone());
    let mut starts = calls.engine_starts();
    runtime.spawn(async move {
        while starts.changed().await.is_ok() {
            if !matches!(*starts.borrow_and_update(), EngineState::Up(_)) {
                continue;
            }
            let Some(channels) = channels.upgrade() else {
                return;
            };
            for (lane, key) in channels.all() {
                let taken = LaneKey {
                    lane_id: &lane,
                    key: &key,
                    drop: false,
                };
                if let Err(why) = calls.lane_channel(&taken).await {
                    log(format_args!("fleet: {lane}: its calls are refused: {why}"));
                } else if !channels.knows(&lane, &key) {
                    // Taken back while it was on its way.
                    drop_key(&calls, &lane, &key).await;
                }
            }
        }
    });
}
