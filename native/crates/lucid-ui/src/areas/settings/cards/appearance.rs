// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `appearance` card, "Chat background" (`secAppearance`, P-APPEAR.1). Reads
//! `GET /api/chat-bg` and saves through `POST /api/chat-bg` (`desktop/dev.ts` route,
//! `desktop/chat_bg.ts` shape `{ image, mode, opacity }`). The engine owns the stored value: the card
//! shows each reply as it lands (the engine turns the mode off when there is no image).

use egui::{Role, Sense, Ui, Vec2, WidgetInfo, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, one_line_label};
use serde_json::{Value, json};

use super::super::form::note;
use super::chat_scroll::select_row;
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, ready, s};
use crate::areas::{AreaCtx, EngineCall};

const PATH: &str = "/api/chat-bg";
/// `.bg-thumb` size.
const THUMB: Vec2 = vec2(96.0, 60.0);
const MODES: &[(&str, &str)] = &[
    ("off", "Off"),
    ("ambient", "Ambient - faint 25% wash"),
    ("flashlight", "Flashlight - reveal on hover"),
];

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Appearance {
        load: Fetch::new(PATH),
        save: Call::default(),
        cur: None,
        saved: None,
    })
}

#[derive(Debug)]
struct Appearance {
    load: Fetch,
    save: Call,
    /// What the card shows: the engine's `data`, with a mode change shown at once.
    cur: Option<Value>,
    /// The latest `data` the engine sent (the GET, then each save's reply); a refused save goes
    /// back to it.
    saved: Option<Value>,
}

impl Appearance {
    fn post(&mut self, ctx: &AreaCtx<'_>, patch: &Value) {
        self.save
            .send(ctx, EngineCall::post(PATH, patch.to_string()));
    }

    /// `updateChatBg`: a refused or failed save shows the original's warning toast.
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let Some(r) = self.save.poll() else { return };
        match r {
            Ok(v) if v.get("ok").and_then(Value::as_bool) == Some(true) => {
                self.cur = v.get("data").cloned();
                self.saved.clone_from(&self.cur);
            }
            _ => {
                self.cur.clone_from(&self.saved);
                ctx.toast(
                    ToastOpts::new(
                        "Couldn't update background",
                        "The image may be too large - try one under ~9 MB.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(3600.0),
                );
            }
        }
    }
}

/// `.bg-thumb`.
fn thumb(ui: &mut Ui, text: &str) {
    // ponytail: the stored data URL is not decoded into a texture yet (no image loader in
    // lucid-ui); a set image shows as "image set" until one lands.
    let part = &look(ui.ctx()).thumb;
    let (rect, resp) = ui.allocate_exact_size(THUMB, Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    part.rest.paint(ui.painter(), rect);
    let g = part
        .text
        .one_line(ui.ctx(), text, part.rest.text, rect.width() - 8.0);
    let at = rect.center() - g.size() / 2.0;
    ui.painter().galley(at, g, part.rest.text);
}

impl Card for Appearance {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        if self.cur.is_none() {
            let load = self.load.poll(ctx);
            let Some(v) = ready(ui, load) else { return };
            self.cur = Some(v.get("data").cloned().unwrap_or(Value::Null));
            self.saved.clone_from(&self.cur);
        }
        let cur = self.cur.clone().unwrap_or(Value::Null);
        let has_image = !s(&cur, "image").is_empty();
        let busy = self.save.busy();
        // The file picker belongs to the shell (Electron's hidden <input type=file>); until it has
        // one the button says so instead of pretending.
        let choose = Button::new(if has_image {
            "Replace image…"
        } else {
            "Choose image…"
        })
        .icon("folder");
        let remove = has_image.then(|| Button::new("Remove").kind(ButtonKind::Danger));
        let shown = if has_image { "image set" } else { "no image" };
        let remove_w = remove.as_ref().map_or(0.0, |r| 6.0 + r.measure(ui));
        // Where the buttons do not fit beside the picture they go under it.
        let beside = THUMB.x + 12.0 + choose.measure(ui) + remove_w <= ui.available_width();
        let buttons = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_enabled(false, choose)
                .on_disabled_hover_text("Choosing a file is not ported to the Rust app yet.");
            if let Some(remove) = remove
                && ui.add_enabled(!busy, remove).clicked()
            {
                self.post(ctx, &json!({ "image": "", "mode": "off" }));
            }
        };
        if beside {
            let row = vec2(ui.available_width(), THUMB.y);
            let center = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(row, center, |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                thumb(ui, shown);
                ui.horizontal_centered(buttons);
            });
        } else {
            thumb(ui, shown);
            ui.horizontal_wrapped(buttons);
        }
        let mut mode = MODES
            .iter()
            .find(|(v, _)| *v == s(&cur, "mode"))
            .map_or("off", |(v, _)| *v);
        // One save at a time: `Call::send` replaces an action in flight, so the select waits for
        // a Remove (or an earlier mode change) to land before it can send again.
        let changed = ui
            .add_enabled_ui(!self.save.busy(), |ui| {
                select_row(ui, "Display", &mut mode, MODES)
            })
            .inner;
        if changed {
            self.post(ctx, &json!({ "mode": mode }));
            if let Some(c) = self.cur.as_mut().and_then(Value::as_object_mut) {
                c.insert("mode".to_owned(), json!(mode));
            }
        }
        note(
            ui,
            "**Ambient** shows your image faintly (25%) behind the whole chat. **Flashlight** keeps the \
             background black and reveals the image only under your cursor - like a flashlight \
             sweeping a dark room.",
        );
        if busy {
            one_line_label(ui, "Saving…");
        }
    }
}
