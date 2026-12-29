// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-INTERJECT.2: a prompt sent while a turn streams asks which way it goes: held for the next
//! turn (with its images and files, P-QUEUE-IMG.1) or pushed into this one. Port of
//! `openQueueChooser` in app.ts. A refusal keeps the chooser open, so the text is never lost.

use std::sync::Arc;

use egui::Ui;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::super::ChatArea;
use super::super::queue::{AddOpts, QueueEntry, QueueMode, QueuedItem, add_queued};
use super::super::views::queue::{ChooserAct, chooser_ui};
use crate::areas::AreaCtx;

fn warn(ctx: &AreaCtx<'_>, title: &str, desc: impl Into<String>) {
    ctx.toast(ToastOpts::new(title, desc.into()).tone(ToastTone::Warn));
}

impl ChatArea {
    /// Takes the composer's text into the chooser. Its images and files stay on the bar until
    /// the user picks Queue.
    pub(in super::super) fn open_chooser(&mut self, ctx: &AreaCtx<'_>) {
        if !self.composer.has_draft() {
            return;
        }
        if self.chooser.is_some() {
            warn(
                ctx,
                "One prompt is already waiting",
                "Queue, push or cancel it first.",
            );
            return;
        }
        self.chooser = Some(self.composer.text().trim().to_owned());
        self.composer.set_text("");
    }

    /// Puts the waiting text back, ahead of anything typed since.
    pub(in super::super) fn cancel_chooser(&mut self) {
        let Some(text) = self.chooser.take() else {
            return;
        };
        self.composer.put_back_text(text);
        self.focus_composer = true;
    }

    pub(in super::super) fn chooser_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, now: f64) {
        if std::mem::take(&mut self.focus_composer) {
            let id = self.composer.field_id();
            ui.memory_mut(|m| m.request_focus(id));
            // The caret goes to the end, as assigning a textarea's value puts it.
            let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let end = CCursor::new(egui::text::CharIndex(self.composer.text().chars().count()));
            state.cursor.set_char_range(Some(CCursorRange::one(end)));
            state.store(ui.ctx(), id);
        }
        let Some(text) = &self.chooser else { return };
        let Some(act) = chooser_ui(ui, text) else {
            return;
        };
        let running = self.transcript.is_running();
        if act == ChooserAct::Cancel {
            self.cancel_chooser();
            return;
        }
        // Only staging for later stays possible while Send is paused.
        if (!running || act == ChooserAct::Push) && self.sending_paused(ctx) {
            return;
        }
        if act == ChooserAct::Push && running && self.composer.draft_atts() > 0 {
            warn(
                ctx,
                "Push mid-turn is text only",
                "A push cannot carry images or files. Queue it for the next turn to send them together, or remove them to push the text.",
            );
            return;
        }
        if self.composer.tray_mut().pending() > 0 {
            warn(
                ctx,
                "Files are still being scanned",
                "Choose again in a moment: a file goes with a prompt only after LUCID has copied and scanned it.",
            );
            return;
        }
        let Some(text) = self.chooser.take() else {
            return;
        };
        // The buttons go with the chooser: the focus returns to the field.
        self.focus_composer = true;
        // The turn may have ended while the chooser sat open: then it is a plain send.
        if !running {
            self.restage_before = None;
            self.send(text, ctx, now);
        } else if act == ChooserAct::Push {
            self.restage_before = None;
            self.steer(text, self.staged.len(), ctx);
        } else {
            self.stage(text, ctx);
        }
    }

    /// Whether Send is paused (the session is changing or its status is being checked); says so.
    pub(in super::super) fn sending_paused(&self, ctx: &AreaCtx<'_>) -> bool {
        let paused = self.composer.is_paused();
        if paused {
            warn(
                ctx,
                "Not sent yet",
                "Sending is paused until session status is confirmed. Your prompt is kept; try again in a moment.",
            );
        }
        paused
    }

    /// Stages `text` with the bar's images and files as a "next turn" item; returns the item, or
    /// `None` when the queue refused it.
    pub(in super::super) fn stage(
        &mut self,
        text: String,
        ctx: &AreaCtx<'_>,
    ) -> Option<QueueEntry> {
        let atts = self.composer.images().to_vec();
        let files = self.composer.tray_mut().take();
        let opts = AddOpts {
            atts,
            files: files.clone(),
            before: self.restage_before.clone(),
            cap: None,
        };
        match add_queued(&self.staged, &text, QueueMode::Hold, opts) {
            Ok(q) => {
                let added = q
                    .iter()
                    .find(|n| !self.staged.iter().any(|o| Arc::ptr_eq(o, n)))
                    .cloned();
                self.staged = q;
                self.restage_before = None;
                drop(self.composer.take_images());
                added
            }
            Err(e) => {
                self.composer.tray_mut().restore(&files);
                self.chooser = Some(text);
                self.focus_composer = false;
                warn(ctx, "Not staged", format!("{e}."));
                None
            }
        }
    }

    /// Sends a staged item with its own images and files.
    pub(in super::super) fn send_item(&mut self, q: &QueuedItem, ctx: &AreaCtx<'_>, now: f64) {
        self.composer.put_back_images(q.atts.clone());
        self.composer.tray_mut().restore(&q.files);
        self.send(q.text.clone(), ctx, now);
    }
}
