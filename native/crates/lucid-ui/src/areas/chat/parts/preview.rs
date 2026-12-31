// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a turn has for the Preview panel (`onPreviewAvailable`, `flashPreviewTesting`): the files
//! the agent wrote or opened, and that it is looking at its preview. The other way, the panel's
//! "Screenshot to chat" puts its picture in the thread, and a picked element goes on the composer.

use super::{ChatArea, ChatPart};
use crate::areas::chat::composer::tray::{AddFrom, PickedFile};
use crate::areas::chat::events::{ChatEvent, ToolImage};
use crate::areas::chat::views::images::accept;
use crate::areas::preview::{Activity, Offer, PickedElement, Screenshot};
use crate::areas::{AreaCtx, ShellEvent};

#[derive(Debug)]
pub(super) struct Part;

impl ChatPart for Part {
    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if let Some(picked) = event.get::<PickedElement>() {
            // The tray stages and scans them, fail closed, as any attachment.
            let mut files = vec![PickedFile::held(
                picked.file_name.clone(),
                std::sync::Arc::clone(&picked.document),
                Some(picked.selector.clone()),
            )];
            if let Some((name, png)) = &picked.shot {
                files.push(PickedFile::held(
                    name.clone(),
                    std::sync::Arc::clone(png),
                    None,
                ));
            }
            chat.composer.add_files(files, AddFrom::Files, ctx);
        }
        if let Some(Screenshot(data_url)) = event.get() {
            let images = accept(&[ToolImage {
                data_url: data_url.clone(),
                mime_type: "image/png".to_owned(),
            }]);
            if !images.is_empty() {
                let title = "Preview screenshot".to_owned();
                chat.transcript.push_images(title, images);
            }
        }
    }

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
