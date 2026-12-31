// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A link pressed in the thread (`openAppLink` and `openChatFile`, app.ts; ADR-0869). A link without a scheme names
//! a file: the engine says what it is (`POST /api/chat/file-link`) and only its answer is opened, never the link's
//! own text. Every other link goes the way of the OS browser.

use std::sync::{Arc, OnceLock};

use egui::{Id, Ui};
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde::Deserialize;
use serde_json::json;

use super::ChatArea;
use super::media_player::{Clip, Kind, Place, Player};
use super::parts::ChatPart;
use crate::areas::ide::OpenStep;
use crate::areas::preview::Offer;
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

/// The toast that asks before a file outside the workspace plays.
const ASK: &str = "chat-media-ask";

/// The engine's answer to a file link (`ChatLink`, `desktop/chat_link.ts`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Target {
    error: Option<String>,
    path: String,
    media: Option<String>,
    outside: bool,
    preview: bool,
}

#[derive(Deserialize)]
struct Answer {
    data: Target,
}

/// A link the engine is asked about. The reply of an earlier one lands in a slot nobody reads.
#[derive(Debug)]
struct Lookup {
    href: String,
    opener: Option<Id>,
    reply: Arc<OnceLock<Option<String>>>,
}

#[derive(Debug, Default)]
pub(super) struct Part {
    asked: Option<Lookup>,
    /// A file outside the workspace, until "Play once" is pressed.
    outside: Option<(Clip, Option<Id>, ToastAction)>,
    player: Option<Player>,
    /// Who gets the keyboard back once the dialog is gone.
    refocus: Option<Id>,
}

/// `!/^(?:[#?]|[a-z][a-z\d+.-]*:)/i`: a link that is neither the page's own nor has a scheme.
fn names_a_file(href: &str) -> bool {
    let scheme = href.split_once(':').is_some_and(|(s, _)| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    !scheme && !href.is_empty() && !href.starts_with(['#', '?'])
}

fn warn(ctx: &AreaCtx<'_>, why: Option<String>) {
    let why = why.filter(|w| !w.is_empty());
    let mut t = ToastOpts::new(
        "Couldn't open the file",
        why.unwrap_or_else(|| "The workspace is unavailable.".to_owned()),
    )
    .timeout(4000.0);
    t.tone = ToastTone::Warn;
    ctx.toast(t);
}

impl Part {
    fn answered(&mut self, asked: Lookup, ctx: &AreaCtx<'_>) {
        let body = asked.reply.get().and_then(Option::as_deref);
        let answer = body.and_then(|b| serde_json::from_str::<Answer>(b).ok());
        let Some(Answer { data: target }) = answer else {
            return warn(ctx, None);
        };
        if target.error.is_some() || target.path.is_empty() {
            return warn(ctx, target.error);
        }
        if let Some(media) = target.media {
            let clip = Clip {
                href: asked.href,
                path: target.path,
                kind: if media.starts_with("video/") {
                    Kind::Video
                } else {
                    Kind::Sound
                },
                place: if target.outside {
                    Place::Outside
                } else {
                    Place::Workspace
                },
            };
            if !target.outside {
                self.player = Some(Player::new(clip, asked.opener));
                return;
            }
            let play = ToastAction::new("Play once");
            let mut t = ToastOpts::new("Play a file outside this workspace?", clip.path.clone())
                .key(ASK)
                .action(play.clone())
                .action(ToastAction::new("Cancel"));
            t.tone = ToastTone::Info;
            ctx.toast(t);
            self.outside = Some((clip, asked.opener, play));
        } else if target.preview {
            ctx.raise(ShellEvent::of(Offer::Open { path: target.path }));
        } else {
            ctx.raise(ShellEvent::of(OpenStep {
                path: Some(target.path),
                content: None,
                patch: None,
            }));
        }
    }
}

impl ChatPart for Part {
    fn on_link(&mut self, url: &str, ui: &Ui, ctx: &AreaCtx<'_>) {
        let href = url.trim();
        // The page's own address: the old app's press on it does nothing.
        if href.is_empty() || href.starts_with(['#', '?']) {
            return;
        }
        if !names_a_file(href) {
            if let Err(e) = ctx.open_external(href) {
                ctx.toast(ToastOpts::new("Link not opened", format!("{e}.")));
            }
            return;
        }
        self.outside = None;
        ctx.dismiss_toast(ASK);
        let reply = Arc::new(OnceLock::new());
        self.asked = Some(Lookup {
            href: href.to_owned(),
            opener: ui.memory(egui::Memory::focused),
            reply: Arc::clone(&reply),
        });
        ctx.engine().call(
            EngineCall::post("/api/chat/file-link", json!({ "href": href }).to_string()),
            Box::new(move |r| {
                // Set once, by this reply alone.
                let _ = reply.set(r.ok());
            }),
        );
        ui.ctx().request_repaint();
    }

    fn on_reset(&mut self, _chat: &mut ChatArea) {
        *self = Self::default();
    }

    fn background(&mut self, _chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        if let Some((clip, opener, _)) = self.outside.take_if(|(_, _, play)| play.take_press()) {
            self.player = Some(Player::new(clip, opener));
        }
        if let Some(asked) = self.asked.take_if(|a| a.reply.get().is_some()) {
            self.answered(asked, ctx);
        }
    }

    fn thread_ui(&mut self, _chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(player) = &mut self.player {
            if !player.show(ui.ctx(), ctx) {
                self.refocus = player.opener;
                self.player = None;
                ui.ctx().request_repaint();
            }
        } else if let Some(id) = self.refocus {
            // egui lets nothing under a dialog keep the focus until the frame after it closed.
            if ui.memory(egui::Memory::top_modal_layer).is_none() {
                self.refocus = None;
                ui.memory_mut(|m| m.request_focus(id));
            } else {
                ui.ctx().request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_link_without_a_scheme_names_a_file() {
        for href in [
            "docs/a.md",
            "./a.mp4",
            "../x",
            "/abs/a",
            "//host/share",
            "C%3A/a.mp4",
            "file%3A///a.mp4",
            "my file: notes.md",
            "1:2",
        ] {
            assert!(names_a_file(href), "{href}");
        }
        for href in [
            "",
            "#top",
            "?q=1",
            "https://example.com/a.mp4",
            "mailto:a@b.co",
            "javascript:alert(1)",
            "vnd.x-y+z:1",
        ] {
            assert!(!names_a_file(href), "{href}");
        }
    }
}
