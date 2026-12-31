// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the card actions: the header's Ask and the first items of More (`fleet_grid.ts` header and
//! `moreMenuItems`), the tags and buttons of a card's head (`buildCard`, `paintFrame`), its Check in card,
//! approval, recovery and progress bands, the composer, and the full auto-mode risk modal
//! (`autoRiskModal`). Sizes are those of `.fleet-*` in `desktop/renderer/styles.css`.

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{
    Color32, FontId, Id, Key, Rect, ScrollArea, Sense, Shape, TextEdit, Ui, Vec2, pos2, vec2,
};
use lucid_ui_kit::look::{Look, Part, look};
use lucid_ui_kit::paint::alpha;
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog, settling};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, TITLE, TypeStyle};
use lucid_ui_kit::widgets::clipboard_menu;
use lucid_ui_kit::widgets::tooltip;

use super::super::dock::menu_row;
use super::super::lane::{self, Lanes};
use super::super::model::lane_view_model::{LaneActivity, lane_stages};
use super::super::skin::{IconBtn, at, band, line, line_in, mini, mini_width, select, text_width};
use super::super::spawn::ModelOption;
use super::super::wire::Lane;
use super::{Act, Actions, Ask, RiskModal, StopCall, rules};
use crate::areas::AreaId;
use crate::areas::plain_sight::plain;
use crate::areas::settings::form::clicked_once;

/// Presses on an X this near to each other, with less than this rest (s) between them, close one agent.
const X_SPOT: f32 = 8.0;
const X_REST: f64 = 3.0;
/// How long (s) a card "Next that needs you" brought up stays outlined.
const FLASH: f64 = 1.6;
/// `.fleet-approve-txt`, `.fleet-recover-txt`, `.fleet-ck-line`.
const BAND_TEXT: TypeStyle = CAPTION;

const ASK: (&str, f32) = ("spark", 12.0);
/// The header's Ask Lucid button; the dock draws the others around it.
pub(crate) fn ask_button(ui: &mut Ui, a: &mut Actions) {
    let r = mini(ui, "Ask", ASK, ButtonKind::Default, "Ask");
    if tooltip(r, "Ask Lucid (Ctrl+Shift+L)").clicked() {
        a.push(Act::Open(AreaId::AskLucid));
    }
}

/// How wide [`ask_button`] is.
pub(crate) fn ask_width(ui: &Ui) -> f32 {
    mini_width(ui, "Ask", ASK, ButtonKind::Default)
}

/// The More menu's Orbit view and Visualize items; the dock's menu adds the layouts and boards.
pub(crate) fn more_items(ui: &mut Ui, a: &mut Actions) -> bool {
    let mut picked = false;
    if tooltip(menu_row(ui, "share", "Orbit view", false), "Orbit view|Back to the map of the hub and its agents. Same agents, same colors: the grid and the orbit are two faces of one fleet.").clicked() {
        a.push(Act::Open(AreaId::Orbit));
        picked = true;
    }
    if tooltip(menu_row(ui, "visualize", "Visualize", false), "Visualize|Main, these agents and their subagents in 2D or 3D, with estimated tokens flowing between them. Hover for the rate, click a node for its actions.").clicked() {
        a.push(Act::Open(AreaId::Viz));
        picked = true;
    }
    picked
}

/// A control of a card's head that acts on the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    /// The model select.
    Model,
    /// The bolt: full auto-mode.
    Auto,
    /// The Check in card.
    Checkin,
    /// Only the head shows.
    Collapse,
    /// Stop, then dismiss.
    Stop,
}

/// A mono tag of a card's head.
pub(crate) struct HeadTag {
    /// Its look.
    pub(crate) part: &'static Part,
    /// Its words.
    pub(crate) text: String,
    /// `Title|Description`.
    pub(crate) tip: String,
}

/// The usage, health and quiet tags of a card, in that order; `None` where there is nothing to say.
pub(crate) fn head_tags(l: &'static Look, lane: &Lane, now_ms: f64) -> [Option<HeadTag>; 3] {
    let x = &lane.acts;
    let usage = x
        .usage
        .and_then(|(u, s, cost)| rules::usage_chip(u, s, cost))
        .map(|u| HeadTag {
            part: match u.tone {
                "amber" => &l.lane_usage_warn,
                "red" => &l.lane_usage_danger,
                _ => &l.lane_usage,
            },
            tip: format!("{}|{}", u.title, u.desc),
            text: u.text,
        });
    let health = x.health.as_ref().map(|(act, why)| {
        let (text, tip) = rules::health_chip(act, why);
        HeadTag {
            part: if act == "probe" {
                &l.lane_probe
            } else {
                &l.lane_recovered
            },
            text: text.to_owned(),
            tip,
        }
    });
    let quiet = rules::quiet_chip(&lane.status, now_ms, x.last_activity_at, x.open_calls).map(
        |(text, tip)| HeadTag {
            part: &l.lane_quiet,
            text,
            tip,
        },
    );
    [usage, health, quiet]
}

/// `.fleet-model { max-width }`.
const MODEL_MAX: f32 = 168.0;

fn model_words<'a>(lane: &'a Lane, models: &'a [ModelOption]) -> &'a str {
    let id = lane.acts.model.as_str();
    if id.is_empty() {
        return "model";
    }
    models
        .iter()
        .find(|m| m.value == id)
        .map_or(id, |m| &m.label)
}

/// The model select is as wide as its words, its 4 px padding and Chromium's arrow.
pub(crate) fn model_width(ui: &Ui, lane: &Lane, models: &[ModelOption]) -> f32 {
    let style = look(ui.ctx()).lane_model.text;
    (text_width(ui, style, model_words(lane, models)) + 32.0)
        .ceil()
        .min(MODEL_MAX)
}

fn model_select(ui: &mut Ui, a: &mut Actions, lane: &Lane, models: &[ModelOption]) {
    let part = &look(ui.ctx()).lane_model;
    let x = &lane.acts;
    let words = model_words(lane, models);
    let mut pick = x.model.as_str();
    let size = (ui.available_width(), part.size.y);
    let combo = select(ui, ("fleet-model", &lane.id), part, size, words, |ui| {
        for (value, label) in rules::model_options(&x.model, models) {
            ui.selectable_value(&mut pick, value, label);
        }
    });
    let cid = combo.response.id;
    ui.ctx()
        .accesskit_node_builder(cid, |n| n.set_label("Agent model"));
    combo.response.on_hover_text(if x.model.is_empty() {
        "No model reported"
    } else {
        words
    });
    if pick != x.model {
        a.push(Act::Model(lane.id.clone(), pick.to_owned()));
    }
}

/// Draws one control of a card's head.
pub(crate) fn tool(ui: &mut Ui, a: &mut Actions, lane: &Lane, tool: Tool, models: &[ModelOption]) {
    let l = look(ui.ctx());
    let btn = |ui: &mut Ui, icon: &str, tip: &str, ink: Option<Color32>| {
        let name = lucid_ui_kit::widgets::tip_text::tip_name(tip);
        IconBtn {
            part: &l.lane_button,
            icon: (icon, 12.0),
            name: &name,
            tip,
            ink,
        }
        .show(ui)
    };
    match tool {
        Tool::Model => model_select(ui, a, lane, models),
        Tool::Auto => {
            let on = lane.acts.auto;
            let tip = if on {
                "Full auto-mode is ON|Every ask is approved automatically. Click to turn it off."
            } else {
                "Full auto-mode|Approve every ask automatically"
            };
            let auto = btn(ui, "bolt", tip, on.then_some(l.amber));
            if a.return_focus.as_deref() == Some(lane.id.as_str()) && a.modal.is_none() {
                auto.request_focus();
                a.return_focus = None;
            }
            if auto.clicked() {
                a.push(if on {
                    Act::AutoOff(lane.id.clone())
                } else {
                    Act::AutoAsk(lane.id.clone())
                });
            }
        }
        Tool::Checkin => {
            let tip = "Check in|Status, turns, last activity, queue depth";
            if btn(ui, "eye", tip, None).clicked() {
                let run = a.run_of(&lane.id);
                // `toggleLaneCheckin` builds a fresh card, its ask button ready again.
                run.view.checkin = !run.view.checkin;
                run.ask = Ask::Ready;
            }
        }
        Tool::Collapse => {
            let run = a.run_of(&lane.id);
            let (icon, tip) = if run.view.collapsed {
                ("plus", "Expand the agent card")
            } else {
                ("minus", "Collapse (keeps the header)")
            };
            if btn(ui, icon, tip, None).clicked() {
                run.view.collapsed = !run.view.collapsed;
            }
        }
        Tool::Stop => {
            let gone = lane.status == "stopped";
            let tip = if gone {
                "Dismiss|Remove this card from the grid. The agent's session history stays on disk and stays reviewable in the Timeline."
            } else {
                "Stop the agent. The card stays so you can read it, and Respawn revives it in place. Click again once stopped to dismiss it."
            };
            // One press stops, the next dismisses, and then the next card stands here.
            let rule = settling(ui.ctx(), Id::unique(("fleet-x", &lane.id)), ());
            ui.visuals_mut().disabled_alpha = 1.0;
            let x = rule.answers(ui, |ui| btn(ui, "close", tip, gone.then_some(l.red)));
            if clicked_once(&x) && a.closes(ui, &lane.id) {
                a.push(Act::Stop(lane.id.clone()));
            }
        }
    }
}

impl Actions {
    /// Whether only the head of this card shows.
    pub(crate) fn collapsed(&self, id: &str) -> bool {
        self.runs.get(id).is_some_and(|r| r.view.collapsed)
    }

    /// Whether a press on the X of the card `id` counts. Presses that go on at one place close one agent: when
    /// its card leaves, the X of the next card comes up under the pointer.
    fn closes(&mut self, ui: &Ui, id: &str) -> bool {
        let at = ui.input(|i| {
            i.pointer
                .interact_pos()
                .filter(|_| i.pointer.any_released())
        });
        let Some(at) = at else { return true };
        let same = self.closing.as_ref().is_none_or(|c| c.0 == id);
        if same {
            self.closing = Some((id.to_owned(), at, ui.input(|i| i.time)));
        }
        same
    }

    /// Forgets the last pressed X once the pointer left its place or rested.
    pub(super) fn end_closing(&mut self, egui: &egui::Context) {
        let (at, now, pressed) =
            egui.input(|i| (i.pointer.latest_pos(), i.time, i.pointer.any_pressed()));
        self.closing.take_if(|(_, spot, since)| {
            if at.is_none_or(|at| (at - *spot).length() > X_SPOT) || now - *since > X_REST {
                return true;
            }
            if pressed {
                *since = now;
            }
            false
        });
    }

    /// Whether "Next that needs you" just brought this card up.
    pub(crate) fn flashes(&self, id: &str, ui_time: f64) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|(k, at)| k == id && ui_time - at < FLASH)
    }
}

/// A button at the end of a band: its words, icon, look, accessible name and tip.
struct BandButton<'a> {
    label: &'a str,
    icon: (&'a str, f32),
    kind: ButtonKind,
    name: &'a str,
    tip: &'a str,
}

/// What a card asks or says on one line, cut with an ellipsis, with its buttons at the right
/// (`.fleet-approve`, `.fleet-recover`). With `whole`, words that are cut are a button that opens all of
/// them below. Returns the button pressed.
fn asking(
    ui: &mut Ui,
    part: &Part,
    edge: Color32,
    (text, tip): (&str, &str),
    buttons: &[BandButton<'_>],
    whole: Option<&mut bool>,
) -> Option<usize> {
    const GAP: f32 = 6.0;
    band(ui, part, edge, |ui| {
        let widths: Vec<f32> = buttons
            .iter()
            .map(|b| mini_width(ui, b.label, b.icon, b.kind))
            .collect();
        let height = look(ui.ctx()).button.height();
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let used: f32 = widths.iter().map(|w| w + GAP).sum();
        let mut x = row.right() - used + GAP;
        let words = row.with_max_x((x - part.gap).max(row.left()));
        let ink = look(ui.ctx()).txt;
        let cut = text.contains('\n') || text_width(ui, BAND_TEXT, text) > words.width();
        let whole = whole.filter(|_| cut);
        let mut read = None;
        if let Some(open) = whole {
            let r = cut_words(ui, words, text, tip, *open);
            if r.clicked() {
                *open = !*open;
            }
            read = open.then(|| r.clicked());
        } else {
            line_in(ui, words, BAND_TEXT, text, ink).on_hover_text(tip);
        }
        let mut pressed = None;
        for (i, (b, w)) in buttons.iter().zip(widths).enumerate() {
            let spot = Rect::from_min_size(pos2(x, row.top()), vec2(w, height));
            x += w + GAP;
            let r = ui.scope_builder(egui::UiBuilder::new().max_rect(spot), |ui| {
                mini(ui, b.label, b.icon, b.kind, b.name)
            });
            if clicked_once(&tooltip(r.inner, b.tip)) {
                pressed = Some(i);
            }
        }
        if let Some(opened) = read {
            ui.add_space(6.0);
            let field = reader(ui, tip);
            if opened {
                field.request_focus();
                // From the start; egui would begin after the last word.
                let mut state = TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
                let start = CCursorRange::one(CCursor::default());
                state.cursor.set_char_range(Some(start));
                state.store(ui.ctx(), field.id);
            }
        }
        pressed
    })
}

/// Words cut at the end of `rect`, as a button that shows or hides all of them.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether they are shown, read once"
)]
fn cut_words(ui: &mut Ui, rect: Rect, text: &str, tip: &str, open: bool) -> egui::Response {
    let l = look(ui.ctx());
    let g = BAND_TEXT.one_line(ui.ctx(), text, l.txt, rect.width());
    let at = pos2(rect.left(), rect.center().y - g.size().y / 2.0);
    let r = ui.interact(rect, ui.scope_id().with("cut-words"), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, text));
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_expanded(open);
        n.set_description("Shows the whole request");
    });
    if r.has_focus() {
        let ring = egui::Stroke::new(1.0, l.accent_2);
        let kind = egui::StrokeKind::Outside;
        ui.painter().rect_stroke(rect, 3.0, ring, kind);
    }
    ui.painter().galley(at, g, l.txt);
    r.on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// How much of a whole request shows at once; the rest scrolls with the caret.
const READER_MAX: f32 = 96.0;

/// All of a request, to read with the pointer or the arrow keys. It cannot be changed.
fn reader(ui: &mut Ui, text: &str) -> egui::Response {
    let l = look(ui.ctx());
    ScrollArea::vertical()
        .id_salt("whole-request")
        .max_height(READER_MAX)
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            let mut shown = text;
            let field = ui.add(
                TextEdit::multiline(&mut shown)
                    .id_salt("whole-request-text")
                    .frame(egui::Frame::NONE)
                    .font(FontId::monospace(BAND_TEXT.size))
                    .text_color(l.txt)
                    .desired_rows(1)
                    .desired_width(f32::INFINITY),
            );
            ui.ctx()
                .accesskit_node_builder(field.id, |n| n.set_label("The whole request"));
            field
        })
        .inner
}

/// The Check in card, on top of the transcript (`toggleLaneCheckin`).
pub(crate) fn checkin_card(ui: &mut Ui, a: &mut Actions, lane: &Lane, now_ms: f64) {
    if a.run_of(&lane.id).view.checkin {
        ui.push_id("checkin", |ui| checkin(ui, a, lane, now_ms));
    }
}

/// The card's bands under the transcript: approval, recovery, progress, the staged strip and the
/// composer. `row` is the card's top and the height its compose bar sits below it, so cards in a row
/// line up; returns the natural height above the compose bar.
pub(crate) fn card_body(
    ui: &mut Ui,
    a: &mut Actions,
    lane: &Lane,
    (start, target): (f32, f32),
    lanes: &mut Lanes,
) -> f32 {
    let id = lane.id.clone();
    // Each band's buttons carry the band and, for an approval, the request in their ids, so a
    // band that replaces another never inherits its focus; a changed band also drops the focus.
    let ask = lane.approval.as_ref();
    let run = a.run_of(&id);
    if run.request.as_ref() != ask {
        run.request = ask.cloned();
        run.ask_whole = false;
    }
    let streaming = run.streaming;
    let bars = format!(
        "{}|{streaming}|{:?}|{}",
        lane.status, ask, lane.acts.liveness
    );
    let run = a.run_of(&id);
    if run.bars != bars {
        if !run.bars.is_empty() {
            drop_focus_inside(ui, Id::unique(("fleet-input", &id)));
        }
        run.bars = bars;
    }
    if lane.status == "needs-approval" {
        ui.push_id(("approval", ask), |ui| approval(ui, a, lane));
    }
    if let Some((msg, retry)) = rules::recovery(rules::Recover {
        status: &lane.status,
        streaming,
        can_retry: lane.acts.can_retry,
    }) {
        ui.push_id(("recover", &lane.status), |ui| {
            recover(ui, a, lane, msg, retry);
        });
    }
    let live = lane.acts.liveness.as_str();
    ui.push_id(("live", live), |ui| progress(ui, a, lanes, lane));
    lane::queue_strip(ui, lanes, lane);
    let top = ui.cursor().top() - start;
    ui.add_space((target - top).max(0.0));
    // One scope for the strip and the composer: their ids stay put whichever bands show above.
    ui.push_id("compose", |ui| {
        lane::attach_strip(ui, lanes, lane);
        compose(ui, a, lanes, lane);
    });
    top
}

/// Drops the keyboard focus when it sits on a widget inside this card body, so a bar that
/// replaced another never takes an Enter meant for the old one.
fn drop_focus_inside(ui: &Ui, keep: egui::Id) {
    let ctx = ui.ctx();
    let Some(f) = ctx.memory(egui::Memory::focused).filter(|f| *f != keep) else {
        return;
    };
    let inside = ctx
        .read_response(f)
        .is_some_and(|r| ui.max_rect().intersects(r.rect));
    if inside {
        ctx.memory_mut(|m| m.surrender_focus(f));
    }
}

/// `.lane-progress`: the pill, Stop command on a stuck call, Restart this agent, and what a write waits
/// for (`paintProgress`).
fn progress(ui: &mut Ui, a: &mut Actions, lanes: &Lanes, lane: &Lane) {
    let id = &lane.id;
    let live = lane.acts.liveness.as_str();
    let urgent = live == "dead" || live == "stuck";
    let state = a.run_of(id).stop_call;
    let stop = (live == "stuck" && lane.acts.can_stop_call && state != StopCall::Stopped)
        .then_some(state == StopCall::Stopping);
    let mut acts = Vec::new();
    lane::progress_strip(ui, lanes, lane, urgent, |ui| {
        if let Some(stopping) = stop {
            let label = if stopping {
                "Stopping..."
            } else {
                "Stop command"
            };
            let r = ui.add_enabled(!stopping, Button::new(label));
            if tooltip(r, "Ends only the processes this tool call started. The agent is told why and continues.").clicked() {
                acts.push(Act::StopCall(id.clone()));
            }
            ui.add_space(6.0);
        }
        if ui.add(Button::new("Restart this agent")).clicked() {
            acts.push(Act::Respawn(id.clone()));
        }
    });
    for act in acts {
        a.push(act);
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn recover(ui: &mut Ui, a: &mut Actions, lane: &Lane, msg: &str, retry: bool) {
    let l = look(ui.ctx());
    let (part, edge) = if lane.status == "error" {
        (&l.lane_recover_error, alpha(l.red, 0.4))
    } else {
        (&l.lane_recover, l.line)
    };
    let mut buttons = Vec::with_capacity(2);
    if retry {
        buttons.push(BandButton {
            label: "Retry",
            icon: ("refresh", 11.0),
            kind: ButtonKind::Ok,
            name: "Retry",
            tip: "",
        });
    }
    buttons.push(BandButton {
        label: "Respawn",
        icon: ("bolt", 11.0),
        kind: ButtonKind::Default,
        name: "Respawn",
        tip: "",
    });
    let last = buttons.len() - 1;
    match asking(ui, part, edge, (msg, msg), &buttons, None) {
        Some(i) if i == last => a.push(Act::Respawn(lane.id.clone())),
        Some(_) => a.push(Act::Retry(lane.id.clone())),
        None => {}
    }
}

fn checkin(ui: &mut Ui, a: &mut Actions, lane: &Lane, now_ms: f64) {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "whole seconds, clamped"
    )]
    let secs = ((now_ms - lane.acts.last_activity_at) / 1000.0)
        .round()
        .max(0.0) as i64;
    let l = look(ui.ctx());
    let part = &l.lane_checkin;
    // `margin: 6px 8px 0`.
    let outer = egui::Margin {
        left: 8,
        right: 8,
        top: 6,
        bottom: 0,
    };
    egui::Frame::new().outer_margin(outer).show(ui, |ui| {
        lucid_ui_kit::parts::surface(ui, part, &part.rest, |ui| {
            ui.set_width(ui.available_width());
            for t in [
                format!("Status: {}", lane.status),
                format!("Turns: {}", lane.turns),
                format!("Last activity: {secs}s ago"),
                format!("Queue depth: {}", lane.acts.queued.len()),
            ] {
                ui.add_space(1.0);
                line(ui, BAND_TEXT, &t, l.txt_2, &t);
                ui.add_space(1.0);
            }
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let run = a.run_of(&lane.id);
                let (label, on) = match &run.ask {
                    Ask::Ready => ("Ask for status", true),
                    Ask::Sending => ("Sending...", false),
                    Ask::Sent(t) => (*t, false),
                };
                let ask = ui
                    .scope(|ui| {
                        ui.set_max_width(ui.available_width() - 76.0);
                        ui.add_enabled(on, Button::new(label).icon("send").icon_size(11.0))
                    })
                    .inner;
                if ask.clicked() {
                    a.push(Act::StatusAsk(lane.id.clone()));
                }
                if mini(ui, "Close", ("close", 11.0), ButtonKind::Default, "Close").clicked() {
                    let run = a.run_of(&lane.id);
                    run.view.checkin = false;
                    run.ask = Ask::Ready;
                }
            });
        });
    });
}

fn approval(ui: &mut Ui, a: &mut Actions, lane: &Lane) {
    let l = look(ui.ctx());
    let summary = plain(
        lane.approval
            .as_ref()
            .map_or("The agent asks to run a gated action.", |x| {
                x.summary.as_str()
            }),
    );
    let tip = match &lane.approval {
        Some(x) if !x.kind.is_empty() => format!("{summary} ({})", x.kind),
        _ => summary.clone(),
    };
    let button = |label, icon, kind, name, tip| BandButton {
        label,
        icon: (icon, 11.0),
        kind,
        name,
        tip,
    };
    let run = a.run_of(&lane.id);
    // A press meant for the request before this one answers nothing.
    let rule = settling(ui.ctx(), Id::unique(("fleet-ask", &lane.id)), &run.request);
    ui.visuals_mut().disabled_alpha = 1.0;
    let pressed = rule.answers(ui, |ui| {
        asking(
            ui,
            &l.lane_ask,
            alpha(l.red, 0.4),
            (&summary, &tip),
            &[
                button("Allow", "check", ButtonKind::Ok, "Allow", ""),
                button(
                    "Session",
                    "check",
                    ButtonKind::Ok,
                    "Session",
                    "Approve this ask and every same-kind ask for the rest of this agent's session",
                ),
                button("Deny", "close", ButtonKind::Danger, "\u{d7} Deny", ""),
            ],
            Some(&mut run.ask_whole),
        )
    });
    if let Some(button) = pressed {
        // The request whose words are painted above, whatever a later status says.
        let ask = lane.approval.as_ref().map_or("", |x| x.id.as_str());
        a.push(Act::Answer(
            lane.id.clone(),
            ask.to_owned(),
            button != 2,
            button == 1,
        ));
    }
}

const CANCEL: (&str, f32) = ("close", 11.0);
/// `.fleet-send`.
const SEND_W: f32 = 28.0;
/// `.fleet-input { max-height: 64px }` less its padding and border.
const INPUT_MAX: f32 = 52.0;
/// The words of the box in one line: `line-height: 1.4` of 11.5 px.
const INPUT_LINE: f32 = 16.1;

/// The lane composer: Enter sends (or stages on a busy lane), Shift+Enter is a newline. Its draft
/// and images are the lane card's (`lane::Lanes::composer`), where an Update loads a staged prompt.
fn compose(ui: &mut Ui, a: &mut Actions, lanes: &mut Lanes, lane: &Lane) {
    let l = look(ui.ctx());
    let stopped = lane.status == "stopped";
    let id = lane.id.clone();
    band(ui, &l.lane_compose, l.line_soft, |ui| {
        let run = a.run_of(&id);
        let staging = lane_stages(LaneActivity {
            streaming: run.streaming,
            status: &lane.status,
        });
        let busy = run.streaming || lane.status == "working";
        // Cancel comes up where Send stood: its second press must not cancel what the first one sent.
        let rule = settling(ui.ctx(), Id::unique(("fleet-cancel", &id)), busy);
        let in_flight = run.staging;
        let gap = l.lane_compose.gap;
        let cancel_w = if busy {
            mini_width(ui, "Cancel", CANCEL, ButtonKind::Danger) + gap
        } else {
            0.0
        };
        let field_id = Id::unique(("fleet-input", &id));
        let focused = ui.memory(|m| m.has_focus(field_id));
        let mut send = false;
        if focused && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift) {
            ui.input_mut(|i| i.consume_key(i.modifiers, Key::Enter));
            send = true;
        }
        let hint = if busy {
            "Stage the next prompt\u{2026}"
        } else {
            "Prompt this agent\u{2026}"
        };
        let all = ui.available_rect_before_wrap();
        let input_w = (all.width() - SEND_W - gap - cancel_w).max(40.0);
        let (draft, _, focus) = lanes.composer(&id);
        let area = Rect::from_min_size(all.min, vec2(input_w, all.height().max(INPUT_MAX + 12.0)));
        let input = ui
            .scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                input(ui, field_id, draft, hint, !stopped)
            })
            .inner;
        if std::mem::take(focus) {
            ui.memory_mut(|m| m.request_focus(field_id));
        }
        let bottom = input.bottom();
        let tip = if in_flight {
            "Staging\u{2026}|Waiting for the engine to confirm"
        } else if staging {
            "Stage for later|Runs in order when this agent goes idle"
        } else {
            "Send to this agent"
        };
        let spot = Rect::from_min_size(
            pos2(input.right() + gap, bottom - SEND_W),
            Vec2::splat(SEND_W),
        );
        at(ui, spot, "send", |ui| {
            if stopped || in_flight {
                ui.disable();
            }
            let b = IconBtn {
                part: &l.lane_send,
                icon: ("send", 13.0),
                // The TS keeps `aria-label="Send to this agent"`; only the tip changes.
                name: "Send to this agent",
                tip,
                ink: staging.then_some(l.amber),
            };
            send |= b.show(ui).clicked();
        });
        if busy {
            let h = l.button.height();
            let spot = Rect::from_min_size(
                pos2(spot.right() + gap, bottom - h),
                vec2(cancel_w - gap, h),
            );
            at(ui, spot, "cancel", |ui| {
                let kind = ButtonKind::Danger;
                let cancel =
                    rule.answers(ui, |ui| mini(ui, "Cancel", CANCEL, kind, "\u{d7} Cancel"));
                if cancel.clicked() {
                    a.push(Act::Cancel(id.clone()));
                }
            });
        }
        if send && !stopped {
            a.push(Act::Send(id.clone()));
        }
    });
}

/// `.fleet-input`: grows with its lines up to its cap, then scrolls. Returns its box.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "reads as egui's own `add_enabled`"
)]
fn input(ui: &mut Ui, id: Id, draft: &mut String, hint: &str, enabled: bool) -> Rect {
    let l = look(ui.ctx());
    let part = &l.lane_input;
    let slot = ui.painter().add(Shape::Noop);
    let width = ui.available_width();
    let m = part.margin();
    let style = part.text;
    let out = egui::Frame::new().inner_margin(m).show(ui, |ui| {
        ui.set_width(width - m.sum().x);
        ui.spacing_mut().interact_size.y = 0.0;
        ScrollArea::vertical()
            .id_salt(id)
            .max_height(INPUT_MAX)
            .min_scrolled_height(INPUT_LINE)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let hint = style.job(ui.ctx(), hint, PLACEHOLDER, f32::INFINITY);
                let format = style.format(ui.ctx(), l.txt);
                let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                    let mut job = egui::text::LayoutJob::simple_format(
                        text.as_str().to_owned(),
                        format.clone(),
                    );
                    job.wrap.max_width = wrap;
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let mut r = ui.add_enabled(
                    enabled,
                    TextEdit::multiline(draft)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .font(FontId::proportional(style.size))
                        .layouter(&mut layouter)
                        .desired_rows(1)
                        .desired_width(f32::INFINITY)
                        .min_size(vec2(0.0, INPUT_LINE))
                        .hint_text(hint),
                );
                clipboard_menu(&mut r, draft);
                r
            })
            .inner
    });
    let field = out.inner;
    ui.ctx()
        .accesskit_node_builder(field.id, |n| n.set_label("Prompt this agent"));
    let rect = out.response.rect;
    let face = if field.has_focus() {
        &part.focus
    } else {
        &part.rest
    };
    lucid_ui_kit::parts::set_face(ui, slot, rect, face);
    rect
}

/// Chromium's own placeholder gray, which `.fleet-input` leaves as it is.
const PLACEHOLDER: Color32 = Color32::from_gray(0x75);

/// `.modal-desc`.
const RISK_TEXT: TypeStyle = NOTE.line(1.55);
const RISK_ALL: TypeStyle = lucid_ui_kit::type_scale::SMALL;

/// A paragraph of the dialog: centered lines, at most 380 px wide.
fn centered(ui: &mut Ui, text: &str) {
    let l = look(ui.ctx());
    let full = ui.available_width();
    let mut job = RISK_TEXT.job(ui.ctx(), text, l.txt_3, full.min(380.0));
    job.halign = egui::Align::Center;
    let g = ui.painter().layout_job(job);
    let (rect, r) = ui.allocate_exact_size(vec2(full, g.size().y), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().galley(rect.center_top(), g, l.txt_3);
}

/// What the risk modal says, over its box and buttons.
fn risk_words(ui: &mut Ui, title: &str, agent: Option<&str>) {
    let l = look(ui.ctx());
    let part = &l.dialog_icon;
    let full = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(full, 46.0 + 12.0), Sense::hover());
    let icon_box =
        Rect::from_center_size(pos2(row.center().x, row.top() + 23.0), Vec2::splat(46.0));
    part.rest.paint(ui.painter(), icon_box);
    let glyph = Rect::from_center_size(icon_box.center(), Vec2::splat(24.0));
    lucid_ui_kit::paint::paint_icon(ui.painter(), glyph, "bolt", part.rest.text);
    // The dialog is named by it already.
    let title_g = TITLE.wrapped(ui.ctx(), title, l.txt, full);
    let (row, _) = ui.allocate_exact_size(vec2(full, title_g.size().y + 7.0), Sense::hover());
    let at = pos2(row.center().x - title_g.size().x / 2.0, row.top());
    ui.painter().galley(at, title_g, l.txt);
    if let Some(agent) = agent {
        centered(ui, &format!("Agent: {agent}"));
        ui.add_space(9.0);
    }
    for t in [
        "Every approval this agent asks for - commands, file edits, network access - will be granted automatically, without asking you.",
        "LUCID's security gate still scans every tool call and quarantines suspicious content. Auto-mode removes the human approval step only.",
        "Whoever you give an edit link to a shared session can use it too, your phone included.",
        "By enabling it you accept the risk of the commands the agent chooses to run.",
    ] {
        centered(ui, t);
        ui.add_space(15.0);
    }
}

/// The risk modal's own state: its box, and how the engine answered an accept.
#[derive(Debug, Default)]
pub(crate) struct RiskBox {
    /// "Apply to all agents, including new ones".
    pub(crate) all: bool,
    focused: bool,
    /// Accepted, and the engine has not answered yet.
    pub(crate) asking: bool,
    /// Why the engine did not turn it on.
    pub(crate) refused: Option<String>,
    /// The height of the box, the buttons and what is said there, from the last frame.
    foot: f32,
}

/// What the user pressed in the risk modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RiskPress {
    None,
    Cancel,
    Accept,
}

/// The risk modal (`autoRiskModal`), for one agent or (without one) the main chat; Esc and Cancel answer
/// `Cancel`, and focus starts on Cancel. A press outside answers nothing.
pub(crate) fn risk_dialog(
    ctx: &egui::Context,
    about: &str,
    agent: Option<&str>,
    risk: &mut RiskBox,
) -> RiskPress {
    let mut press = RiskPress::None;
    let mut open = true;
    let title = "Enable full auto-mode?";
    let id = Id::unique("fleet-auto-risk");
    let rule = settling(ctx, id, about);
    let wait = rule.held();
    Dialog::new(id, title)
        .settling(rule)
        .show(ctx, &mut open, |ui| {
            let l = look(ui.ctx());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // The words scroll on their own, so that the buttons below stay in view in a low window.
            let room = ctx.content_rect().height() * 0.86 - l.dialog.margin().sum().y - risk.foot;
            ScrollArea::vertical()
                .id_salt("risk-words")
                .max_height(room.max(40.0))
                .min_scrolled_height(room.max(40.0))
                .auto_shrink([false, true])
                .show(ui, |ui| risk_words(ui, title, agent));
            let full = ui.available_width();
            let foot = ui.cursor().top();
            let all = "Apply to all agents, including new ones";
            let words = (RISK_ALL, l.txt_2);
            let w = text_width(ui, RISK_ALL, all) + 19.0;
            ui.horizontal(|ui| {
                ui.add_space((full - w) / 2.0);
                super::super::skin::check(ui, &mut risk.all, all, all, words);
            });
            if let Some(why) = &risk.refused {
                ui.add_space(8.0);
                let r = RISK_TEXT.label(ui, why, l.red_txt);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, why));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let cancel = Button::new("Cancel").in_dialog();
                let go = Button::new("Accept risk and enable")
                    .icon("bolt")
                    .kind(ButtonKind::Danger)
                    .in_dialog();
                let used = cancel.measure(ui) + go.measure(ui) + 9.0;
                ui.add_space(((full - used) / 2.0).max(0.0));
                let cancel = ui.add(cancel);
                if !risk.focused && !wait {
                    cancel.request_focus();
                    risk.focused = true;
                }
                if cancel.clicked() {
                    press = RiskPress::Cancel;
                }
                ui.add_space(9.0);
                if ui.add_enabled(!risk.asking, go).clicked() {
                    press = RiskPress::Accept;
                    risk.asking = true;
                    risk.refused = None;
                }
            });
            // Room for the focus ring, which the dialog's scroll area would cut.
            ui.add_space(3.0);
            let foot = ui.cursor().top() - foot;
            if (foot - risk.foot).abs() > 0.5 {
                risk.foot = foot;
                ui.ctx().request_discard("the dialog's foot");
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) && !wait {
                press = RiskPress::Cancel;
            }
        });
    press
}

/// The risk modal of one agent's card. It closes when its agent is gone from `lanes`, and stays open with
/// the reason when the engine refuses.
pub(crate) fn risk_modal(ctx: &egui::Context, a: &mut Actions, lanes: Option<&[Lane]>) {
    let Some(risk) = a.modal.as_mut() else { return };
    let Some(lane) = lanes.and_then(|l| l.iter().find(|l| l.id == risk.lane)) else {
        a.modal = None::<RiskModal>;
        a.return_focus = None;
        return;
    };
    match risk_dialog(ctx, &lane.id, Some(&lane.name), &mut risk.boxed) {
        RiskPress::None => {}
        RiskPress::Cancel => a.modal = None::<RiskModal>,
        RiskPress::Accept => {
            let act = Act::AutoAccept(risk.lane.clone(), risk.boxed.all);
            a.push(act);
        }
    }
}
