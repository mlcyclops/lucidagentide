// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A link pressed in the thread (`openAppLink` and `openChatFile`, app.ts; ADR-0869). A link without a scheme names
//! a file: the engine says what it is (`POST /api/chat/file-link`) and only its answer is opened, never the link's
//! own text. A link to the engine's own address does nothing, and every other link goes the way of the OS browser.
//! Main's thread and the agents' cards each have a [`FileLinks`].

use std::sync::{Arc, OnceLock};

use egui::{Context, Id, Label, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{
    Button, ButtonKind, Dialog, Settling, dialog_actions, dialog_header, settling,
};
use lucid_ui_kit::type_scale::BODY;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde::Deserialize;
use serde_json::json;

use super::ChatArea;
use super::media_player::{Clip, Kind, Place, Player, off_ui};
use super::parts::ChatPart;
use crate::areas::ide::OpenStep;
use crate::areas::preview::{Desktop, Offer};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

/// The toast that asks before a file outside the workspace plays.
const ASK: &str = "chat-media-ask";

/// The engine's answer to a file link (`ChatLink`, `desktop/chat_link.ts`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
#[expect(clippy::struct_excessive_bools, reason = "the fields the engine sends")]
struct Target {
    error: Option<String>,
    path: String,
    media: Option<String>,
    /// For the system's viewer. Without it an old engine's answer about one reads as a file for the editor.
    document: bool,
    confirmed: bool,
    outside: bool,
    preview: bool,
}

#[derive(Deserialize)]
struct Answer {
    data: Target,
}

/// A pressed link.
#[derive(Debug, Clone)]
struct Link {
    href: String,
    /// The agent whose card it is in; `None` in Main's thread.
    lane: Option<String>,
    /// What had the keyboard.
    opener: Option<Id>,
}

/// A document the user is asked about.
#[derive(Debug)]
struct Document {
    link: Link,
    path: String,
    outside: bool,
}

/// A link the engine is asked about. The reply of an earlier one lands in a slot nobody reads.
#[derive(Debug)]
struct Lookup {
    link: Link,
    /// The document the user allowed: the engine checks it once more before it opens.
    allowed: Option<String>,
    reply: Arc<OnceLock<Option<String>>>,
}

#[derive(Debug, Default)]
pub(super) struct Part(FileLinks);

/// What the pressed links of a thread are waiting for.
#[derive(Debug, Default)]
pub(in crate::areas) struct FileLinks {
    asked: Option<Lookup>,
    /// A file outside the workspace, until "Play once" is pressed.
    outside: Option<(Clip, Option<Id>, ToastAction)>,
    /// A document, until "Open once" is pressed.
    document: Option<Document>,
    /// The document the engine let through, and then whether the system's viewer took it.
    viewer: Option<String>,
    handed: Option<Arc<OnceLock<bool>>>,
    player: Option<Player>,
    /// Who gets the keyboard back once the dialog is gone.
    refocus: Option<Id>,
    /// The question of a thread that is gone, still to be taken down.
    stale: bool,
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

/// Whether `href` is at the engine's own origin, which the old app leaves alone (`openAppLink`, app.ts).
fn on_engine(href: &str, ctx: &AreaCtx<'_>) -> bool {
    let origin = |address: &str| url::Url::parse(address).ok().map(|u| u.origin());
    let engine = ctx.engine().src_url("/").and_then(|a| origin(&a));
    engine.is_some() && origin(href) == engine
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

impl FileLinks {
    /// Gives the keyboard back once no dialog is over the thread: egui lets nothing under one keep the focus until
    /// the frame after it closed. No frames are asked for here. The close asked for two, and another dialog that is
    /// still up brings its own when it closes.
    fn give_back(&mut self, ui: &Ui) {
        if ui.memory(egui::Memory::top_modal_layer).is_none()
            && let Some(id) = self.refocus.take()
        {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }

    /// Asks the engine what `link` names, or whether the document the user allowed may open.
    fn ask(&mut self, link: Link, allowed: Option<String>, ctx: &AreaCtx<'_>) {
        let mut body = json!({ "href": link.href });
        if let Some(lane) = &link.lane {
            body["laneId"] = lane.as_str().into();
        }
        if let Some(path) = &allowed {
            body["confirmedPath"] = path.as_str().into();
        }
        let reply = Arc::new(OnceLock::new());
        self.asked = Some(Lookup {
            link,
            allowed,
            reply: Arc::clone(&reply),
        });
        ctx.engine().call(
            EngineCall::post("/api/chat/file-link", body.to_string()),
            Box::new(move |r| {
                // Set once, by this reply alone.
                let _ = reply.set(r.ok());
            }),
        );
    }

    /// A link was pressed, in the card of the agent `lane` or in Main's thread.
    pub(in crate::areas) fn press(
        &mut self,
        url: &str,
        lane: Option<&str>,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
    ) {
        let href = url.trim();
        // The page's own address: the old app's press on it does nothing.
        if href.is_empty() || href.starts_with(['#', '?']) {
            return;
        }
        if !names_a_file(href) {
            if on_engine(href, ctx) {
                return;
            }
            if let Err(e) = ctx.open_external(href) {
                ctx.toast(ToastOpts::new("Link not opened", format!("{e}.")));
            }
            return;
        }
        self.outside = None;
        ctx.dismiss_toast(ASK);
        let link = Link {
            href: href.to_owned(),
            lane: lane.map(str::to_owned),
            opener: ui.memory(egui::Memory::focused),
        };
        self.ask(link, None, ctx);
        ui.ctx().request_repaint();
    }

    /// The thread is gone: nothing it asked for opens any more.
    pub(in crate::areas) fn reset(&mut self) {
        *self = Self {
            stale: self.stale || self.outside.is_some(),
            ..Self::default()
        };
    }

    /// The agent whose link something waits for, or whose clip plays.
    pub(in crate::areas) fn lane(&self) -> Option<&str> {
        let asked = self.asked.as_ref().and_then(|a| a.link.lane.as_deref());
        let document = self.document.as_ref();
        let document = document.and_then(|d| d.link.lane.as_deref());
        let outside = self.outside.as_ref();
        let outside = outside.and_then(|(clip, ..)| clip.lane.as_deref());
        let playing = self.player.as_ref().and_then(Player::lane);
        asked.or(document).or(outside).or(playing)
    }

    /// Takes the answers that came, whether or not the thread is drawn.
    pub(in crate::areas) fn land(&mut self, ctx: &AreaCtx<'_>) {
        if std::mem::take(&mut self.stale) {
            ctx.dismiss_toast(ASK);
        }
        if let Some((clip, opener, _)) = self.outside.take_if(|(_, _, play)| play.take_press()) {
            self.player = Some(Player::new(clip, opener));
        }
        if let Some(asked) = self.asked.take_if(|a| a.reply.get().is_some()) {
            self.answered(asked, ctx);
        }
    }

    /// Draws the question or the player over the thread.
    pub(in crate::areas) fn show(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if let Some(path) = self.viewer.take() {
            let open = Desktop::of(ui.ctx()).map(|d| d.open_file);
            self.handed = Some(off_ui(ui.ctx(), move || {
                open.is_some_and(|open| open(&path))
            }));
        }
        if let Some(handed) = self.handed.take_if(|h| h.get().is_some())
            && handed.get() == Some(&false)
        {
            warn(
                ctx,
                Some("No application could open that document.".to_owned()),
            );
        }
        if let Some(document) = self.document.take() {
            match question(ui.ctx(), &document) {
                None => self.document = Some(document),
                Some(answer) => {
                    self.refocus = document.link.opener;
                    if answer == Choice::Open {
                        self.ask(document.link, Some(document.path), ctx);
                    }
                    ui.ctx().request_repaint();
                }
            }
        } else if let Some(player) = &mut self.player {
            if !player.show(ui.ctx(), ctx) {
                self.refocus = player.opener;
                self.player = None;
                ui.ctx().request_repaint();
            }
        } else {
            self.give_back(ui);
        }
    }

    fn answered(&mut self, asked: Lookup, ctx: &AreaCtx<'_>) {
        let body = asked.reply.get().and_then(Option::as_deref);
        let answer = body.and_then(|b| serde_json::from_str::<Answer>(b).ok());
        let Some(Answer { data: target }) = answer else {
            return warn(ctx, None);
        };
        if target.error.is_some() || target.path.is_empty() {
            return warn(ctx, target.error);
        }
        if let Some(allowed) = asked.allowed {
            if target.document && target.confirmed && target.path == allowed {
                self.viewer = Some(allowed);
            } else {
                warn(ctx, Some("The file or chat has changed.".to_owned()));
            }
            return;
        }
        if target.document {
            self.document = Some(Document {
                link: asked.link,
                path: target.path,
                outside: target.outside,
            });
        } else if let Some(media) = target.media {
            let opener = asked.link.opener;
            let clip = Clip {
                href: asked.link.href,
                lane: asked.link.lane,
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
                self.player = Some(Player::new(clip, opener));
                return;
            }
            let play = ToastAction::new("Play once");
            let mut t = ToastOpts::new("Play a file outside this workspace?", clip.path.clone())
                .key(ASK)
                .action(play.clone())
                .action(ToastAction::new("Cancel"));
            t.tone = ToastTone::Info;
            ctx.toast(t);
            self.outside = Some((clip, opener, play));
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
        self.0.press(url, None, ui, ctx);
    }

    fn on_reset(&mut self, _chat: &mut ChatArea) {
        self.0.reset();
    }

    fn background(&mut self, _chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        self.0.land(ctx);
    }

    fn thread_ui(&mut self, _chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.0.show(ui, ctx);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Open,
    Cancel,
}

/// `documentPrompt`, `desktop/renderer/chat_document.ts`: the whole path as the engine gave it, and the two answers.
/// `None` while the user reads.
fn question(egui: &Context, document: &Document) -> Option<Choice> {
    let id = Id::unique("chat-document");
    let title = if document.outside {
        "Open a document outside this workspace?"
    } else {
        "Open in the default app?"
    };
    let mut open = true;
    let held: Settling = settling(egui, id, &document.path);
    let pressed = Dialog::new(id, title)
        .width(560.0)
        .settling(held)
        .show(egui, &mut open, |ui| {
            dialog_header(
                ui,
                "report",
                title,
                "Only open files you trust. Your default app will open this file without giving the agent access.",
            );
            let ink = look(ui.ctx()).txt;
            let path = BODY
                .mono()
                .job(ui.ctx(), &document.path, ink, ui.available_width());
            ui.add(Label::new(path).wrap());
            let buttons = [
                Button::new("Cancel"),
                Button::new("Open once").kind(ButtonKind::Primary),
            ];
            dialog_actions(ui, buttons)
        })
        .flatten();
    match pressed {
        Some(1) => Some(Choice::Open),
        Some(_) => Some(Choice::Cancel),
        None => (!open).then_some(Choice::Cancel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Other {
        Up,
        Gone,
    }

    #[test]
    fn the_keyboard_returns_after_the_last_dialog_without_repainting_meanwhile() {
        let egui = egui::Context::default();
        let opener = Id::unique("opener");
        let mut part = FileLinks::default();
        let mut time = 0.0;
        let mut frame = |part: &mut FileLinks, other: Other| {
            // Long enough apart that a dialog's fade has ended.
            time += 1.0;
            let mut focused = None;
            let input = egui::RawInput {
                time: Some(time),
                ..egui::RawInput::default()
            };
            let mut out = egui.run_ui(input, |ui| {
                part.give_back(ui);
                focused = ui.memory(egui::Memory::focused);
                if other == Other::Up {
                    egui::Modal::new(Id::unique("other")).show(ui.ctx(), |ui| ui.label("other"));
                }
            });
            // No one paints them here.
            out.textures_delta.clear();
            let wait = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            (focused, wait)
        };
        frame(&mut part, Other::Up);
        part.refocus = Some(opener);
        let mut wait = std::time::Duration::ZERO;
        for _ in 0..8 {
            wait = frame(&mut part, Other::Up).1;
        }
        assert_eq!(wait, std::time::Duration::MAX, "no frames are asked for");
        assert_eq!(part.refocus, Some(opener), "it still waits");
        // The frame the other dialog closes on, and the one after.
        frame(&mut part, Other::Gone);
        let (focused, _) = frame(&mut part, Other::Gone);
        assert_eq!(focused, Some(opener));
        assert_eq!(part.refocus, None);
    }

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
