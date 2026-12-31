// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The callout under the model chip when a sign-in that used to work is gone (`app.ts`
//! `refreshRelogin`, `renderReloginNotice`, P-AUTH.RELOGIN1): Log in per lost provider and "Not
//! now", which hides it for this launch. It takes no focus. While any sign-in is lost the chip's
//! dot warns, dismissed or not.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::accesskit::{Live, Role};
use egui::{
    Align, Color32, CornerRadius, Frame, Id, Key, Label, Layout, Margin, Modifiers, Order, Rect,
    Response, RichText, Shape, Stroke, Ui, pos2, vec2,
};
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{Button, ButtonKind, IconButton, IconButtonKind};

use super::auth::{AuthStatus, ProviderAuth};
use super::picker::{LoginPress, cached_config, clean_model_name, login_press, reply_data};
use super::relogin::{
    LOGIN_TIP, ReloginCopy, human_model_id, provider_short_name, relogin_copy, relogin_targets,
};
use crate::areas::{AreaCtx, EngineCall, LoginDot};

/// Seconds between two reads that were not forced.
const READ_EVERY_S: f64 = 15.0;
const WIDTH: f32 = 340.0;

/// Whether the window came to the front this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Window {
    Returned,
    Unchanged,
}

/// What is drawn: the words and one button per lost sign-in.
#[derive(Debug)]
struct Shown {
    copy: ReloginCopy,
    logins: Vec<(String, LoginPress)>,
}

/// The newest answered read, with its number.
type Inbox = Arc<Mutex<Option<(u64, AuthStatus)>>>;

#[derive(Debug, Default)]
pub(super) struct ReloginNotice {
    auth: Option<AuthStatus>,
    /// OAuth ids not to be prompted for again this launch.
    dismissed: HashSet<String>,
    shown: Option<Shown>,
    /// Egui time of the last read.
    read_at: Option<f64>,
    /// Number of the last read; only its answer applies.
    reads: u64,
    inbox: Inbox,
    /// The window was in the background last frame.
    away: bool,
    /// A button of the notice had the keyboard last frame (egui drops it as Escape arrives).
    focused: bool,
    dot: LoginDot,
}

impl ReloginNotice {
    /// Reads `/api/auth` again, unless it was read in the last 15 seconds.
    pub(super) fn refresh(&mut self, ctx: &AreaCtx<'_>) {
        if self.read_at.is_none_or(|t| ctx.time() - t >= READ_EVERY_S) {
            self.read(ctx);
        }
    }

    /// Reads `/api/auth` now: a sign-in or a key changed.
    pub(super) fn read(&mut self, ctx: &AreaCtx<'_>) {
        self.read_at = Some(ctx.time());
        self.reads += 1;
        let (n, inbox) = (self.reads, Arc::clone(&self.inbox));
        ctx.engine().call(
            EngineCall::get("/api/auth"),
            Box::new(move |res| {
                if let Ok(d) = reply_data(res) {
                    let auth = AuthStatus::from_json(&d);
                    let mut inbox = inbox.lock().unwrap_or_else(PoisonError::into_inner);
                    if inbox.as_ref().is_none_or(|(had, _)| *had < n) {
                        *inbox = Some((n, auth));
                    }
                }
            }),
        );
    }

    /// Takes an arrived answer.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) {
        let landed = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some((_, auth)) = landed.filter(|(n, _)| *n == self.reads) {
            self.auth = Some(auth);
            self.compose(ctx);
        }
    }

    fn compose(&mut self, ctx: &AreaCtx<'_>) {
        let targets = relogin_targets(self.auth.as_ref(), &self.dismissed);
        if targets.is_empty() {
            self.shown = None;
            return;
        }
        // The lost provider's models are not in the picker, so a catalog name is usually missing.
        let config = cached_config(ctx);
        let restore_name = |p: &ProviderAuth| {
            let value = p.restore_model.as_deref().filter(|v| !v.is_empty())?;
            let listed = config
                .as_ref()
                .and_then(|c| c.options.iter().find(|o| o.value == value));
            Some(listed.map_or_else(
                || human_model_id(value),
                |o| clean_model_name(&o.name).to_owned(),
            ))
        };
        let upgraded = self.auth.as_ref().and_then(|a| a.upgraded_from.as_deref());
        let copy = relogin_copy(&targets, upgraded, restore_name);
        let logins = targets
            .iter()
            .map(|p| {
                let label = if targets.len() > 1 {
                    format!("Log in to {}", provider_short_name(&p.name))
                } else {
                    "Log in".to_owned()
                };
                (label, login_press(p))
            })
            .collect();
        self.shown = Some(Shown { copy, logins });
    }

    /// A sign-in of `oauth_id` is under way, from here or the picker: no prompt for it again. The
    /// dot stays until it lands.
    pub(super) fn under_way(&mut self, ctx: &AreaCtx<'_>, oauth_id: &str) {
        self.dismissed.insert(oauth_id.to_owned());
        self.compose(ctx);
    }

    /// Every frame: reads at boot and when the window comes back, keeps the chip's dot.
    pub(super) fn tick(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Window {
        let focused = ui.input(|i| i.focused);
        let back = if focused && self.away {
            Window::Returned
        } else {
            Window::Unchanged
        };
        self.away = !focused;
        if back == Window::Returned {
            self.refresh(ctx);
        }
        // Until a first answer: the engine may not be up at boot.
        if self.auth.is_none() {
            self.refresh(ctx);
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(READ_EVERY_S));
        }
        self.land(ctx);
        let lost = !relogin_targets(self.auth.as_ref(), &HashSet::new()).is_empty();
        let dot = if lost { LoginDot::Lost } else { LoginDot::Fine };
        ctx.set_login_dot(dot);
        if dot != self.dot {
            self.dot = dot;
            // The title bar is drawn already.
            ui.ctx().request_repaint();
        }
        back
    }

    /// The notice is not drawn this frame.
    pub(super) fn hidden(&mut self) {
        self.focused = false;
    }

    fn later(&mut self) {
        let waved: Vec<String> = relogin_targets(self.auth.as_ref(), &self.dismissed)
            .iter()
            .map(|p| p.oauth_id.clone())
            .collect();
        self.dismissed.extend(waved);
        self.shown = None;
        self.focused = false;
    }

    /// Draws the notice under the model chip; returns a Log in press.
    #[expect(clippy::too_many_lines, reason = "one card top to bottom")]
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        window: Rect,
        ctx: &AreaCtx<'_>,
    ) -> Option<LoginPress> {
        let (chip, chip_id) = ctx.model_chip()?;
        if self.focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.later();
            // Focus returns to the control the notice belongs to.
            ui.memory_mut(|m| m.request_focus(chip_id));
            ui.ctx().request_repaint();
        }
        let shown = self.shown.as_ref()?;
        let pal = ctx.palette();
        let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
        let width = WIDTH.min(window.width() - 16.0);
        let left = chip.left().min(window.right() - width - 8.0).max(8.0);
        let edge = col("line-strong").lerp_to_gamma(col("amber"), 0.5);
        let id = Id::unique("lucid-relogin");
        let (mut press, mut later, mut focused) = (None, false, false);
        let mut note = |r: &Response| focused |= r.has_focus();
        let area = egui::Area::new(id)
            .order(Order::Middle)
            .fixed_pos(pos2(left, chip.bottom() + 10.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(col("bg-1"))
                    .stroke(Stroke::new(1.0, edge))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 12))
                    .shadow(ui.visuals().popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(width - 30.0);
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        let row = vec2(ui.available_width(), 22.0);
                        ui.allocate_ui_with_layout(
                            row,
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                let x = ui.add(
                                    IconButton::new("close", "Not now").kind(IconButtonKind::Toast),
                                );
                                note(&x);
                                later |= x.clicked();
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    let (at, _) = ui.allocate_exact_size(
                                        vec2(15.0, 15.0),
                                        egui::Sense::hover(),
                                    );
                                    paint_icon(ui.painter(), at, "alertBadge", col("amber"));
                                    let title = RichText::new(&shown.copy.title)
                                        .size(13.0)
                                        .strong()
                                        .color(col("txt"));
                                    ui.add(Label::new(title).truncate());
                                });
                            },
                        );
                        let body = RichText::new(&shown.copy.body)
                            .size(12.0)
                            .color(col("txt-2"));
                        ui.add(Label::new(body).wrap());
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for (label, login) in &shown.logins {
                                let r = ui.add(
                                    Button::new(label)
                                        .kind(ButtonKind::Ok)
                                        .icon("user")
                                        .tip(LOGIN_TIP),
                                );
                                note(&r);
                                // The second press of a double click must not reach the button
                                // that moved under it.
                                if r.clicked() && !r.double_clicked() {
                                    press = Some(login.clone());
                                }
                            }
                            let r = ui.add(Button::new("Not now"));
                            note(&r);
                            later |= r.clicked();
                        });
                    });
            });
        let rect = area.response.rect;
        // The arrow to the chip.
        let x = rect.left() + (chip.center().x - rect.left() - 5.0).max(14.0);
        let (top, tip) = (rect.top(), rect.top() - 6.0);
        let painter = ui.ctx().layer_painter(area.response.layer_id);
        let apex = pos2(x + 5.0, tip);
        let [from, to] = [pos2(x - 1.0, top), pos2(x + 11.0, top)];
        // Filled a little into the card, so its border does not run across the arrow's foot.
        let fill = vec![from, apex, to, to + vec2(0.0, 1.5), from + vec2(0.0, 1.5)];
        painter.add(Shape::convex_polygon(fill, col("bg-1"), Stroke::NONE));
        painter.add(Shape::line(vec![from, apex, to], Stroke::new(1.0, edge)));
        // A labelled live region, not a dialog.
        ui.ctx().accesskit_node_builder(id, |n| {
            n.set_role(Role::Region);
            n.set_bounds(egui::accesskit::Rect {
                x0: rect.min.x.into(),
                y0: rect.min.y.into(),
                x1: rect.max.x.into(),
                y1: rect.max.y.into(),
            });
            n.set_label(shown.copy.title.as_str());
            n.set_live(Live::Polite);
        });
        self.focused = focused;
        if later {
            self.later();
            ui.memory_mut(|m| m.request_focus(chip_id));
            ui.ctx().request_repaint();
        }
        if press.is_some() {
            ui.ctx().request_repaint();
        }
        press
    }
}
