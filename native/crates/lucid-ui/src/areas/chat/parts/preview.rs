// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a turn has for the Preview panel (`onPreviewAvailable`, `flashPreviewTesting`): the files
//! the agent wrote or opened, and that it is looking at its preview. "Send to preview" on a tool
//! picture (`sendImageToPreview`): the engine saves the picture as a page, which the panel opens.
//! The other way, the panel's "Screenshot to chat" puts its picture in the thread, and a picked
//! element goes on the composer.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::workspace::PreviewImage;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde::Deserialize;

use super::{ChatArea, ChatPart};
use crate::areas::chat::composer::tray::{AddFrom, PickedFile};
use crate::areas::chat::events::{ChatEvent, ToolImage};
use crate::areas::chat::views::images::accept;
use crate::areas::preview::{Activity, Offer, PickedElement, Screenshot};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

/// A tool picture asked into the Preview panel, as its data URL.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SendToPreview(pub(crate) Arc<str>);

/// Without the picture.
impl fmt::Debug for SendToPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SendToPreview({} bytes)", self.0.len())
    }
}

/// `/api/preview/image`'s answer: no `data` for a picture the engine does not take.
#[derive(Deserialize)]
struct Answer {
    data: Option<PreviewImage>,
}

/// Where the engine's answer lands: the saved page's path, or `None`.
type Reply = Arc<Mutex<Option<Option<String>>>>;

#[derive(Debug, Default)]
pub(super) struct Part {
    /// The last picture sent. The answer for an earlier one lands where nobody reads it.
    sending: Option<Reply>,
}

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
        if let Some(SendToPreview(data_url)) = event.get() {
            let reply = Reply::default();
            let to = Arc::clone(&reply);
            let body = serde_json::json!({ "dataUrl": &**data_url }).to_string();
            ctx.engine().call(
                EngineCall::post("/api/preview/image", body),
                Box::new(move |r| {
                    let path = r
                        .ok()
                        .and_then(|b| serde_json::from_str::<Answer>(&b).ok())
                        .and_then(|a| a.data)
                        .map(|d| d.path);
                    *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
                }),
            );
            self.sending = Some(reply);
        }
    }

    /// A picture sent from the thread before this one opens nothing in the next.
    fn on_reset(&mut self, _chat: &mut ChatArea) {
        self.sending = None;
    }

    fn background(&mut self, _chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        let Some(path) = self
            .sending
            .as_ref()
            .and_then(|r| r.lock().unwrap_or_else(PoisonError::into_inner).take())
        else {
            return;
        };
        self.sending = None;
        let toast = if let Some(path) = path {
            ctx.raise(ShellEvent::of(Offer::Open { path }));
            ToastOpts::new(
                "Sent to preview",
                "Use the Markup tools to annotate, then Screenshot \u{2192} chat to iterate.",
            )
            .timeout(3600.0)
        } else {
            ToastOpts::new(
                "Couldn't open in preview",
                "The image may be too large or an unsupported format.",
            )
            .tone(ToastTone::Warn)
            .timeout(3200.0)
        };
        ctx.toast(toast);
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
