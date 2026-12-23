// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tool-permission cards (app.ts `createPermissionCard`, P-ACP.3): one button per option the engine
//! offered, answered through `POST /api/chat/permission`. Website, local-file and command asks dock
//! above the composer (`#egressDock`); the rest sit in the turn. An ask still open when the turn
//! ends is denied. The engine decides what each option means; the card only reads its kind.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align, Color32, Layout, Role, Ui, vec2};
use lucid_ui_kit::look::{Look, Part, look};
use lucid_ui_kit::paint::{mix, paint_icon};
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::type_scale::{self, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::Value as Json;

use super::events::PermOption;
use super::views::common::{PartSize, glyph, named, padded, part_button, text_width};
use crate::areas::{AreaCtx, EngineCall};

/// Where Radar's check opens (app.ts `perm-radar`).
pub const RADAR_URL: &str = "https://radar.cloudflare.com/scan";

/// What an ask is about.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AskKind {
    /// An ordinary tool call, inline in the turn.
    Tool,
    /// A website visit (`egress`), docked.
    Website {
        /// The URL.
        url: String,
    },
    /// A local file opened in the browser (`egress` + `localFile`), docked.
    LocalFile {
        /// The path.
        path: String,
    },
    /// A shell command (`exec`), docked.
    Command {
        /// The command.
        cmd: String,
        /// High-risk per the engine.
        danger: bool,
        /// Program key.
        program: Option<String>,
        /// Why it is risky.
        reason: Option<String>,
    },
}

/// One permission ask.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PermCard {
    /// Engine id.
    pub id: String,
    /// The turn (transcript entry) it belongs to.
    pub turn: usize,
    /// Tool.
    pub tool: String,
    /// Detail.
    pub detail: String,
    /// Options, as offered.
    pub options: Vec<PermOption>,
    /// What it asks about.
    pub kind: AskKind,
    /// The result line once answered: label and allowed.
    pub result: Option<(String, bool)>,
}

impl PermCard {
    /// Docked above the composer.
    #[must_use]
    pub fn docked(&self) -> bool {
        !matches!(self.kind, AskKind::Tool)
    }
}

/// An answer to send: `POST /api/chat/permission {id, optionId}` (`optionId` null denies).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Answer {
    /// Ask id.
    pub id: String,
    /// Chosen option; `None` denies.
    pub option_id: Option<String>,
    /// The toast a docked card confirms with.
    pub toast: Option<ToastOpts>,
}

impl Answer {
    /// The request body.
    #[must_use]
    pub fn body(&self) -> String {
        serde_json::json!({ "id": self.id, "optionId": self.option_id }).to_string()
    }
}

/// How an ask was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Allowed,
    Denied,
    /// Still open when the turn ended.
    TurnEnded,
}

/// app.ts `isAllowOpt`: `/allow|approve|grant|accept|yes/i` over `kind optionId`.
///
/// PORTING: the Allowed / Denied label and toast are this TS heuristic only; the engine acts on
/// the option id it gets back. app.ts docked cards test `kind === "reject"` instead, which labels
/// `reject_always` as allowed; the port uses this one test for docked and inline cards alike.
#[must_use]
pub fn is_allow_opt(kind: Option<&str>, option_id: &str) -> bool {
    let s = format!("{} {option_id}", kind.unwrap_or_default()).to_lowercase();
    ["allow", "approve", "grant", "accept", "yes"]
        .iter()
        .any(|w| s.contains(w))
}

/// Every permission ask this conversation saw.
#[derive(Debug, Default)]
pub struct Approvals {
    cards: Vec<PermCard>,
    /// Ids already answered, so a replayed event does not reopen a docked card that left.
    answered: std::collections::HashSet<String>,
    /// The TLDR of each command card that asked for one.
    explained: std::collections::HashMap<String, Explained>,
    /// Card ids whose TLDR was pressed and not yet sent.
    wanted: Vec<String>,
    replies: Replies,
}

/// `/api/explain` replies, by card id.
type Replies = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// A command card's TLDR (app.ts `.perm-tldr-out`).
#[derive(Debug)]
enum Explained {
    Asking,
    Said {
        text: String,
        model: Option<String>,
        hidden: bool,
    },
    Failed(String),
}

/// What an `/api/explain` reply says. Only a clear yes with words reads as an explanation.
fn explanation(body: Option<&str>) -> Explained {
    let v: Json = body
        .and_then(|b| serde_json::from_str(b).ok())
        .unwrap_or_default();
    let d = &v["data"];
    let said = d["text"].as_str().filter(|t| !t.is_empty());
    match said {
        Some(text) if d["ok"].as_bool() == Some(true) => Explained::Said {
            text: text.to_owned(),
            model: d["model"]
                .as_str()
                .filter(|m| !m.is_empty())
                .map(str::to_owned),
            hidden: false,
        },
        _ => Explained::Failed(
            d["error"]
                .as_str()
                .or_else(|| v["error"].as_str())
                .unwrap_or("Could not explain - the model was unreachable.")
                .to_owned(),
        ),
    }
}

impl Approvals {
    /// The cards, oldest first.
    #[must_use]
    pub fn cards(&self) -> &[PermCard] {
        &self.cards
    }

    /// Adds the ask in a `permission` event line for `turn`. A replay of a known or answered id,
    /// or an ask with no id, adds nothing.
    pub fn add(&mut self, raw: &str, turn: usize, options: Vec<PermOption>) {
        let v: Json = serde_json::from_str(raw).unwrap_or_default();
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
        let b = |k: &str| v.get(k).and_then(Json::as_bool) == Some(true);
        let id = s("id").unwrap_or_default();
        if id.is_empty() || self.answered.contains(&id) || self.cards.iter().any(|c| c.id == id) {
            return;
        }
        let detail = s("detail").unwrap_or_default();
        let kind = if b("egress") {
            let target = s("url").or_else(|| s("detail")).unwrap_or_default();
            if b("localFile") {
                AskKind::LocalFile { path: target }
            } else {
                AskKind::Website { url: target }
            }
        } else if b("exec") {
            AskKind::Command {
                cmd: detail.clone(),
                danger: b("danger"),
                program: s("program").filter(|p| !p.is_empty()),
                reason: s("reason").filter(|r| !r.is_empty()),
            }
        } else {
            AskKind::Tool
        };
        self.cards.push(PermCard {
            id,
            turn,
            tool: s("tool").unwrap_or_default(),
            detail,
            options,
            kind,
            result: None,
        });
    }

    /// app.ts `pick`: answers `id` with `oid` (`None` denies). `None` when the ask is unknown,
    /// already answered, or `oid` is not one of its options.
    pub fn pick(&mut self, id: &str, oid: Option<&str>) -> Option<Answer> {
        let card = self
            .cards
            .iter()
            .find(|c| c.id == id && c.result.is_none())?;
        let ok = match oid {
            None => false,
            Some(oid) => {
                let opt = card.options.iter().find(|o| o.option_id == oid)?;
                is_allow_opt(opt.kind.as_deref(), &opt.option_id)
            }
        };
        self.choose(
            id,
            oid,
            if ok {
                Verdict::Allowed
            } else {
                Verdict::Denied
            },
        )
    }

    /// app.ts `choose`: records the result; a docked card leaves with a toast.
    fn choose(&mut self, id: &str, oid: Option<&str>, verdict: Verdict) -> Option<Answer> {
        let ok = verdict == Verdict::Allowed;
        let label = match verdict {
            Verdict::Allowed => "Allowed",
            Verdict::Denied => "Denied",
            Verdict::TurnEnded => "Denied (turn ended)",
        };
        let i = self
            .cards
            .iter()
            .position(|c| c.id == id && c.result.is_none())?;
        self.answered.insert(id.to_owned());
        let toast = if self.cards[i].docked() {
            let card = self.cards.remove(i);
            let desc = match (&card.kind, ok) {
                (AskKind::Command { .. }, true) => "The agent can run the command.",
                (AskKind::Command { .. }, false) => "The agent won't run that command.",
                (AskKind::LocalFile { .. }, true) => "The agent can open the file.",
                (AskKind::LocalFile { .. }, false) => "The agent won't open that file.",
                (_, true) => "The agent can reach the site.",
                (_, false) => "The agent won't reach that site.",
            };
            let t = ToastOpts::new(if ok { "Allowed" } else { "Blocked" }, desc).timeout(2200.0);
            Some(if ok { t } else { t.tone(ToastTone::Warn) })
        } else {
            self.cards[i].result = Some((label.to_owned(), ok));
            None
        };
        Some(Answer {
            id: id.to_owned(),
            option_id: oid.map(str::to_owned),
            toast,
        })
    }

    /// app.ts `finalize` at turn end: every open ask of `turn` reads "Denied (turn ended)".
    pub fn finalize(&mut self, turn: usize) -> Vec<Answer> {
        let open: Vec<String> = self
            .cards
            .iter()
            .filter(|c| c.turn == turn && c.result.is_none())
            .map(|c| c.id.clone())
            .collect();
        open.iter()
            .filter_map(|id| self.choose(id, None, Verdict::TurnEnded))
            .collect()
    }

    /// Removes `turn`'s unanswered cards, without answering them: a reconnect replays the asks
    /// that still wait.
    pub fn drop_open(&mut self, turn: usize) {
        self.cards.retain(|c| c.turn != turn || c.result.is_some());
    }

    /// Any docked card is open.
    #[must_use]
    pub fn has_dock(&self) -> bool {
        self.cards.iter().any(PermCard::docked)
    }

    /// Draws `turn`'s inline cards; returns a pressed option as `(id, optionId)`.
    pub fn inline_ui(&self, ui: &mut Ui, turn: usize) -> Option<(String, String)> {
        let mut out = None;
        let l = look(ui.ctx());
        for c in self.cards.iter().filter(|c| c.turn == turn && !c.docked()) {
            ui.add_space(8.0);
            let want = ask_width(ui, l, c);
            boxed(ui, &l.ask, Some(l.accent), |ui| {
                ui.set_max_width(want.min(ui.available_width()));
                padded(ui, vec2(12.0, 0.0), |ui| {
                    ui.add_space(9.0);
                    ui.horizontal(|ui| {
                        glyph(ui, "shield", 14.0, l.accent_2);
                        ui.add_space(8.0);
                        l.ask
                            .text
                            .weight(600.0)
                            .line_label(ui, "Approve tool call?", l.accent_2);
                    });
                    ui.add_space(4.0);
                    let body = if c.detail.is_empty() {
                        c.tool.clone()
                    } else {
                        format!("{} \u{b7} {}", c.tool, c.detail)
                    };
                    full_text(ui, (&c.id, "body"), l.ask.text, &body, l.txt_2);
                    ui.add_space(9.0);
                    match &c.result {
                        Some((label, ok)) => {
                            let (icon, ink) = if *ok {
                                ("check", l.green)
                            } else {
                                ("close", l.txt_3)
                            };
                            ui.horizontal(|ui| {
                                glyph(ui, icon, 13.0, ink);
                                ui.add_space(7.0);
                                l.ask.text.weight(600.0).line_label(ui, label, ink);
                            });
                        }
                        None => out = out.take().or_else(|| option_row(ui, c)),
                    }
                    ui.add_space(11.0);
                });
            });
        }
        out
    }

    /// Sends the TLDRs asked for and lands the replies. A failed one can be asked again.
    pub(super) fn explain(&mut self, ctx: &AreaCtx<'_>) {
        for (id, body) in
            std::mem::take(&mut *self.replies.lock().unwrap_or_else(PoisonError::into_inner))
        {
            if self.explained.contains_key(&id) {
                self.explained.insert(id, explanation(body.as_deref()));
            }
        }
        for id in std::mem::take(&mut self.wanted) {
            let Some(AskKind::Command { cmd, .. }) =
                self.cards.iter().find(|c| c.id == id).map(|c| &c.kind)
            else {
                continue;
            };
            let body = serde_json::json!({ "command": cmd }).to_string();
            let replies = Arc::clone(&self.replies);
            self.explained.insert(id.clone(), Explained::Asking);
            ctx.engine().call(
                EngineCall::post("/api/explain", body),
                Box::new(move |r| {
                    replies
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((id, r.ok()));
                }),
            );
        }
    }

    /// TLDR pressed on `id`: asks once, then shows and hides what was said.
    fn tldr(&mut self, id: &str) {
        match self.explained.get_mut(id) {
            Some(Explained::Said { hidden, .. }) => *hidden = !*hidden,
            Some(Explained::Asking) => {}
            Some(Explained::Failed(_)) | None => self.wanted.push(id.to_owned()),
        }
    }

    /// Draws the dock above the composer. Copy and Radar act here; a pressed option comes back.
    pub fn dock_ui(
        &mut self,
        ui: &mut Ui,
        on_radar: &mut dyn FnMut(&str),
    ) -> Option<(String, String)> {
        let mut out = None;
        let mut pressed = None;
        let l = look(ui.ctx());
        for c in self.cards.iter().filter(|c| c.docked()) {
            let danger = matches!(c.kind, AskKind::Command { danger: true, .. });
            let edge = if danger {
                l.red
            } else {
                mix(l.amber, 0.55, l.line)
            };
            let want = dock_width(ui, l, c);
            boxed(ui, &l.ask_dock, Some(edge), |ui| {
                ui.set_max_width(want.min(ui.available_width()));
                let (icon, tint, head, target, copy_tip) = dock_head(l, &c.kind);
                padded(ui, vec2(12.0, 0.0), |ui| {
                    ui.add_space(9.0);
                    ui.horizontal(|ui| {
                        glyph(ui, icon, 13.0, tint);
                        ui.add_space(7.0);
                        let ink = if danger { l.red } else { l.txt_2 };
                        HEAD.line_label(ui, head, ink);
                    });
                    ui.add_space(5.0);
                    let command = matches!(c.kind, AskKind::Command { .. });
                    let asking = matches!(self.explained.get(&c.id), Some(Explained::Asking));
                    if target_ui(ui, c, target, copy_tip, command.then_some(asking)) {
                        pressed = Some(c.id.clone());
                    }
                    if let Some(e) = self.explained.get(&c.id) {
                        ui.add_space(6.0);
                        explained_ui(ui, &c.id, e);
                    }
                    ui.add_space(7.0);
                    match &c.kind {
                        AskKind::Website { url } => {
                            let label = "Check it on Cloudflare Radar";
                            let icon = Some(("search", 12.0));
                            if part_button(ui, &mono(&l.ask_radar), icon, label, PartSize::Fit)
                                .clicked()
                            {
                                ui.ctx().copy_text(url.clone());
                                on_radar(url);
                            }
                            ui.add_space(9.0);
                        }
                        AskKind::LocalFile { .. } => {
                            WHY.label(ui, "A local page can still load remote resources (images, scripts, trackers) once your browser opens it.", l.txt_3);
                            ui.add_space(8.0);
                        }
                        AskKind::Command {
                            program, reason, ..
                        } if program.is_some() || reason.is_some() => {
                            let why = match program {
                                Some(p) => {
                                    format!("{p} \u{b7} {}", reason.as_deref().unwrap_or_default())
                                }
                                None => reason.clone().unwrap_or_default(),
                            };
                            full_text(ui, (&c.id, "why"), WHY, &why, l.txt_3);
                            ui.add_space(8.0);
                        }
                        _ => {}
                    }
                    if let Some(p) = option_row(ui, c) {
                        out = Some(p);
                    }
                    ui.add_space(11.0);
                });
            });
        }
        if let Some(id) = pressed {
            self.tldr(&id);
            ui.ctx().request_repaint();
        }
        out
    }
}

/// `.perm-exec-why`, `.perm-eg-head` and `.perm-url`: a card's text is mono throughout.
/// Room for the TLDR button.
const TLDR_W: f32 = 52.0;
const WHY: TypeStyle = type_scale::LABEL.line(1.45).mono();
const HEAD: TypeStyle = type_scale::ROW.weight(600.0).mono();
const TARGET: TypeStyle = type_scale::SMALL.line(1.45).spacing(0.07).mono();

/// `part`, with the card's mono in its label.
fn mono(part: &Part) -> Part {
    let mut part = part.clone();
    part.text = part.text.mono();
    part
}

/// What a docked card needs to show each line of it uncut (`width: fit-content`), inside its border.
fn dock_width(ui: &Ui, l: &Look, c: &PermCard) -> f32 {
    let (_, _, head, target, _) = dock_head(l, &c.kind);
    let copy = 12.0 + l.ask_copy.margin().sum().x + l.ask_target.gap;
    let why = match &c.kind {
        AskKind::Command {
            program, reason, ..
        } => {
            let p = program
                .as_deref()
                .map_or(0.0, |p| text_width(ui, WHY, p) + 24.0);
            p + reason.as_deref().map_or(0.0, |r| text_width(ui, WHY, r))
        }
        _ => 0.0,
    };
    let options = c
        .options
        .iter()
        .map(|o| text_width(ui, l.ask_allow.text.mono(), &o.name) + l.ask_allow.margin().sum().x);
    options
        .chain([
            text_width(ui, HEAD, head) + 20.0,
            text_width(ui, TARGET, target)
                + copy
                + if matches!(c.kind, AskKind::Command { .. }) {
                    6.0 + TLDR_W
                } else {
                    0.0
                }
                + l.ask_target.margin().sum().x,
            why,
        ])
        .fold(260.0, f32::max)
        + 25.0
}

/// The same for a card inside the answer.
fn ask_width(ui: &Ui, l: &Look, c: &PermCard) -> f32 {
    let body = text_width(ui, l.ask.text, &format!("{} \u{b7} {}", c.tool, c.detail));
    let part = &l.button_primary;
    let options: f32 = c
        .options
        .iter()
        .map(|o| text_width(ui, part.text.mono(), &o.name) + part.margin().sum().x + 7.0)
        .sum();
    body.max(options).max(200.0) + 25.0
}

/// A docked card's glyph and its color, head line, what it asks about and the Copy tip.
fn dock_head<'a>(
    l: &Look,
    kind: &'a AskKind,
) -> (&'static str, Color32, &'static str, &'a str, &'static str) {
    match kind {
        AskKind::Website { url } => (
            "git",
            l.amber,
            "The agent wants to visit a website",
            url,
            "Copy URL",
        ),
        AskKind::LocalFile { path } => (
            "logs",
            l.amber,
            "The agent wants to open a local file in your browser",
            path,
            "Copy path",
        ),
        AskKind::Command {
            cmd, danger: true, ..
        } => (
            "shield",
            l.red,
            "The agent wants to run a HIGH-RISK command",
            cmd,
            "Copy command",
        ),
        AskKind::Command { cmd, .. } => (
            "bolt",
            l.cyan,
            "The agent wants to run a command",
            cmd,
            "Copy command",
        ),
        AskKind::Tool => ("shield", l.accent_2, "", "", ""),
    }
}

/// `.perm-tldr-out`: the explanation under the command, or why there is none.
fn explained_ui(ui: &mut Ui, id: &str, e: &Explained) {
    let l = look(ui.ctx());
    match e {
        Explained::Asking => {
            WHY.label(ui, "Explaining\u{2026}", l.txt_3);
        }
        Explained::Said { hidden: true, .. } => {}
        Explained::Said { text, model, .. } => {
            full_text(ui, (&id.to_owned(), "tldr"), WHY, text, l.txt);
            if let Some(model) = model {
                WHY.label(ui, &format!("explained by {model}"), l.txt_4);
            }
        }
        Explained::Failed(why) => {
            ui.horizontal(|ui| {
                glyph(ui, "info", 12.0, l.amber);
                ui.add_space(7.0);
                ui.vertical(|ui| WHY.label(ui, why, l.txt_2));
            });
        }
    }
}

/// `.perm-egress-target`: the address or the command in full, with Copy at its right and, under a
/// command's Copy, TLDR (`tldr` says whether one is being fetched). True when TLDR was pressed.
fn target_ui(ui: &mut Ui, c: &PermCard, target: &str, copy_tip: &str, tldr: Option<bool>) -> bool {
    const ICON: f32 = 12.0;
    let l = look(ui.ctx());
    let copy = &l.ask_copy;
    let m = copy.margin();
    let size = vec2(ICON, ICON) + m.sum();
    let mut pressed = false;
    let tools_w = if tldr.is_some() {
        size.x + 6.0 + TLDR_W
    } else {
        size.x
    };
    boxed(ui, &l.ask_target, None, |ui| {
        let all = ui.available_width();
        ui.set_min_width(all);
        ui.horizontal_top(|ui| {
            // The scroll area is given room to be measured in: a zero height would hide the command.
            let text = vec2(all - tools_w - l.ask_target.gap, 120.0);
            ui.allocate_ui_with_layout(text, Layout::top_down(Align::Min), |ui| {
                ui.set_min_width(text.x);
                full_text(ui, (&c.id, "target"), TARGET, target, l.txt_2);
            });
            ui.add_space(l.ask_target.gap);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
                named(&r, Role::Button, "Copy");
                let face = if r.has_focus() {
                    &copy.focus
                } else if r.hovered() {
                    &copy.hover
                } else {
                    &copy.rest
                };
                face.paint(ui.painter(), rect);
                let at = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(ICON));
                paint_icon(ui.painter(), at, "copy", face.text);
                let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
                if tooltip(r, copy_tip).clicked() {
                    ui.ctx().copy_text(target.to_owned());
                }
                if let Some(asking) = tldr {
                    ui.add_enabled_ui(!asking, |ui| {
                        let tip = "Explain this command in plain terms (uses a cheap model)";
                        let r = part_button(ui, &mono(&l.button), None, "TLDR", PartSize::Fit);
                        pressed = tooltip(r, tip).clicked();
                    });
                }
            });
        });
    });
    pressed
}

/// What the user judges, wrapped in full (app.ts `.perm-detail`); very long text scrolls.
fn full_text(ui: &mut Ui, salt: (&String, &str), style: TypeStyle, text: &str, color: Color32) {
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .max_height(120.0)
        // Short text takes its own height, not the 64 px scroll minimum.
        .min_scrolled_height(0.0)
        .show(ui, |ui| style.label(ui, text, color));
}

fn option_row(ui: &mut Ui, c: &PermCard) -> Option<(String, String)> {
    let mut out = None;
    let l = look(ui.ctx());
    let mut options = |ui: &mut Ui, size: PartSize| {
        for o in &c.options {
            let allow = is_allow_opt(o.kind.as_deref(), &o.option_id);
            // `eg-allow` for once, `eg-danger` for good, `eg-block` for no.
            let part = match (size, allow) {
                (PartSize::Fit, true) => &l.button_primary,
                (PartSize::Fit, false) => &l.button_refuse,
                (PartSize::Full, _) if o.kind.as_deref() == Some("danger") => &l.ask_always,
                (PartSize::Full, false) => &l.ask_block,
                (PartSize::Full, true) => &l.ask_allow,
            };
            // Ids follow the ask, not the position: when a card leaves, the next card's button
            // must not inherit its focus and take a second Enter.
            ui.push_id((&c.id, &o.option_id), |ui| {
                if part_button(ui, &mono(part), None, &o.name, size).clicked() {
                    out = Some((c.id.clone(), o.option_id.clone()));
                }
            });
        }
    };
    if c.docked() {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            options(ui, PartSize::Full);
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
            options(ui, PartSize::Fit);
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(id: &str, name: &str, kind: &str) -> PermOption {
        let raw = format!(
            r#"{{"type":"permission","id":"x","tool":"t","detail":"","options":[{{"optionId":"{id}","name":"{name}","kind":"{kind}"}}]}}"#
        );
        match super::super::events::ChatEvent::parse(&raw) {
            Ok(super::super::events::ChatEvent::Permission { mut options, .. }) => {
                options.remove(0)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn inline_pick_and_finalize() {
        let mut a = Approvals::default();
        a.add(
            r#"{"id":"p1","tool":"edit"}"#,
            1,
            vec![
                opt("y", "Allow", "allow_once"),
                opt("n", "Deny", "reject_once"),
            ],
        );
        a.add(r#"{"id":"p1","tool":"edit"}"#, 1, Vec::new());
        a.add(r#"{"id":"p2","tool":"bash"}"#, 1, Vec::new());
        assert_eq!(a.cards().len(), 2, "replay ignored");
        let ans = a.pick("p1", Some("n")).expect("answer");
        assert_eq!(ans.body(), r#"{"id":"p1","optionId":"n"}"#);
        assert_eq!(a.cards()[0].result, Some(("Denied".into(), false)));
        assert!(a.pick("p1", Some("y")).is_none(), "answered once");
        let fin = a.finalize(1);
        assert_eq!(fin.len(), 1);
        assert_eq!(fin[0].body(), r#"{"id":"p2","optionId":null}"#);
        assert_eq!(
            a.cards()[1].result,
            Some(("Denied (turn ended)".into(), false))
        );
    }

    #[test]
    fn docked_answers_toast_and_leave() {
        let mut a = Approvals::default();
        a.add(
            r#"{"id":"e","tool":"fetch","egress":true,"url":"https://x.dev"}"#,
            1,
            vec![
                opt("ok", "Allow this site", "allow"),
                opt("no", "Block", "reject"),
            ],
        );
        a.add(
            r#"{"id":"c","tool":"bash","exec":true,"detail":"rm -rf x","danger":true}"#,
            1,
            vec![opt("ok", "Run once", "allow")],
        );
        assert!(a.has_dock());
        let t = a
            .pick("e", Some("no"))
            .and_then(|x| x.toast)
            .expect("toast");
        assert_eq!(
            (t.title.as_str(), t.desc.as_str()),
            ("Blocked", "The agent won't reach that site.")
        );
        assert_eq!(t.tone, ToastTone::Warn);
        let t = a
            .pick("c", Some("ok"))
            .and_then(|x| x.toast)
            .expect("toast");
        assert_eq!(
            (t.title.as_str(), t.desc.as_str()),
            ("Allowed", "The agent can run the command.")
        );
        assert!(!a.has_dock(), "dock removed when empty");
    }

    #[test]
    fn reject_always_is_denied_and_replays_stay_closed() {
        let mut a = Approvals::default();
        let ev = r#"{"id":"e","tool":"fetch","egress":true,"url":"https://x.dev"}"#;
        let opts = || vec![opt("never", "Never", "reject_always")];
        a.add(r#"{"id":"","tool":"fetch","egress":true}"#, 1, opts());
        assert!(!a.has_dock(), "empty id skipped");
        a.add(ev, 1, opts());
        let t = a
            .pick("e", Some("never"))
            .and_then(|x| x.toast)
            .expect("toast");
        assert_eq!(t.title, "Blocked");
        a.add(ev, 1, opts());
        assert!(!a.has_dock(), "answered id not reopened");
    }
}
