// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lanes of this program, as the TypeScript engine shows and counts them (`/internal/fleet/state`): their rows and
//! sessions when they change, and what happens in them. Its attention list, its share's guests and its rules for one
//! shared checkout then see them as they saw its own.

use std::sync::Arc;

use lucid_features::lanes::manager::LaneManager;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::engine::EngineState;
use crate::internal::InternalCalls;
use crate::log::log;

/// Events in one call at most.
const BATCH: usize = 512;

/// What there is to tell: an event of a lane, or nothing but "look again".
pub(super) type Signal = Option<(String, Value)>;

/// The rows the TypeScript engine reads.
pub(super) fn state(lanes: &LaneManager) -> Value {
    let sessions: Vec<Value> = (lanes.sessions_view().into_iter())
        .map(|s| {
            json!({ "id": s.id, "name": s.name, "cwd": s.cwd, "task": s.task, "running": s.running })
        })
        .collect();
    json!({ "lanes": lanes.lane_views(), "sessions": sessions })
}

/// Tells the TypeScript engine of `lanes` until the returned sender and the lane's observer are gone.
pub(super) fn start(
    lanes: &LaneManager,
    calls: &InternalCalls,
    runtime: &Handle,
) -> (UnboundedSender<Signal>, u64) {
    let (to, from) = unbounded_channel();
    let events = to.clone();
    let observer = lanes.observe(Arc::new(move |lane, event| {
        // Nobody reads once the lanes are let go.
        let _ = events.send(Some((lane.to_owned(), event.to_json())));
    }));
    let _ = to.send(None);
    runtime.spawn(run(lanes.clone(), calls.clone(), from));
    (to, observer)
}

async fn run(lanes: LaneManager, calls: InternalCalls, mut signals: UnboundedReceiver<Signal>) {
    let mut starts = calls.engine_starts();
    // What the TypeScript engine has; none: it has nothing, or it is not known.
    let mut told: Option<Value> = None;
    let mut heard = true;
    loop {
        let mut events = Vec::new();
        tokio::select! {
            signal = signals.recv() => {
                let Some(mut signal) = signal else { return };
                loop {
                    events.extend(signal);
                    let Ok(next) = signals.try_recv() else { break };
                    signal = next;
                    if events.len() >= BATCH {
                        events.extend(signal);
                        break;
                    }
                }
            }
            changed = starts.changed() => {
                if changed.is_err() {
                    return;
                }
                if !matches!(*starts.borrow_and_update(), EngineState::Up(_)) {
                    continue;
                }
                told = None;
            }
        }
        let manager = lanes.clone();
        let Ok(mut rows) = tokio::task::spawn_blocking(move || state(&manager)).await else {
            continue;
        };
        if events.is_empty() && told.as_ref() == Some(&rows) {
            continue;
        }
        let kept = rows.clone();
        rows["events"] = json!(events);
        match calls.fleet_state(&rows).await {
            Ok(()) => {
                told = Some(kept);
                heard = true;
            }
            Err(why) => {
                // Said once until it hears again.
                if heard {
                    log(format_args!(
                        "fleet: the engine does not hear of the lanes: {why}"
                    ));
                }
                heard = false;
                told = None;
            }
        }
    }
}
