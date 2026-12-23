// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a turn has for the Preview panel (`onPreviewAvailable`, `flashPreviewTesting`): the files
//! the agent wrote or opened, and that it is looking at its preview.

use super::{ChatArea, ChatPart};
use crate::areas::chat::events::ChatEvent;
use crate::areas::preview::{Activity, Offer};
use crate::areas::{AreaCtx, ShellEvent};

#[derive(Debug)]
pub(super) struct Part;

impl ChatPart for Part {
    fn on_turn_event(
        &mut self,
        _chat: &mut ChatArea,
        event: &ChatEvent,
        ctx: &AreaCtx<'_>,
        _now: f64,
    ) {
        match event {
            ChatEvent::PreviewAvailable { path } => ctx.raise(ShellEvent::of(Offer::Agent {
                path: path.clone(),
                requested: false,
            })),
            ChatEvent::PreviewActivity { label } => {
                ctx.raise(ShellEvent::of(Activity(label.clone())));
            }
            _ => {}
        }
    }
}
