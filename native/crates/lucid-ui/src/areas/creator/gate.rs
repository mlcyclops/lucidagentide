// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Creator Studio and the Design editor exist only in the Creator build (ADR-0279,
//! `state.buildInfo?.creatorBuild` in `app.ts`). The shell asks here before it lists or opens them.

use std::sync::{Arc, OnceLock};

use serde_json::Value;

use crate::areas::{AreaId, Engine, EngineCall, EngineError};

/// The answer of the one `GET /api/build-info` a window makes for the rail. Unknown, refused and
/// unreadable all mean "not the Creator build".
#[derive(Debug, Default)]
pub struct BuildGate {
    asked: bool,
    creator: Arc<OnceLock<bool>>,
}

impl BuildGate {
    /// Asks once, on the first frame with a running engine.
    pub fn poll(&mut self, engine: &dyn Engine) {
        if self.asked || !engine.is_running() {
            return;
        }
        self.asked = true;
        let creator = Arc::clone(&self.creator);
        engine.call(
            EngineCall::get("/api/build-info"),
            Box::new(move |reply| {
                // Only this reply sets the cell: a failed `set` cannot happen.
                let _ = creator.set(is_creator_build(reply));
            }),
        );
    }

    /// Whether `id` may be listed and opened.
    pub fn shows(&self, id: AreaId) -> bool {
        !matches!(id, AreaId::Creator | AreaId::Design) || self.creator.get() == Some(&true)
    }
}

/// `bridge.ts` `buildInfo`: the answer counts only with `creatorBuild` and a `features` object.
fn is_creator_build(reply: Result<String, EngineError>) -> bool {
    let Some(j) = reply.ok().and_then(|b| lucid_base::json::parse(&b).ok()) else {
        return false;
    };
    j["ok"] == Value::Bool(true)
        && j["data"]["creatorBuild"] == Value::Bool(true)
        && j["data"]["features"].is_object()
}
