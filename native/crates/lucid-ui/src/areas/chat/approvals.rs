// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tool-permission cards (app.ts `createPermissionCard`, P-ACP.3): one button per option the engine
//! offered, answered through `POST /api/chat/permission`. Website, local-file and command asks dock
//! above the composer (`#egressDock`); the rest sit in the turn. An ask still open when the turn
//! ends is denied. The engine decides what each option means; the card only reads its kind.

use egui::{Align, Color32, Id, Layout, Role, Ui, vec2};
use lucid_ui_kit::look::{Look, Part, look};
use lucid_ui_kit::paint::{mix, paint_icon};
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::type_scale::{self, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::Value as Json;

use super::events::PermOption;
use super::views::common::{PartSize, glyph, named, padded, part_button, text_width};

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
                    full_text(ui, (&c.id, "body"), l.ask.text, &body, (l.txt_2, TEXT_MAX));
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

    /// Draws the dock above the composer. Copy and Radar act here; a pressed option comes back.
    /// It is at most `room` high: more asks than that scroll, and a card gives its long texts only what
    /// its answers leave, so that the first card's Block needs no scrolling.
    pub fn dock_ui(
        &self,
        ui: &mut Ui,
        room: f32,
        on_radar: &mut dyn FnMut(&str),
    ) -> Option<(String, String)> {
        let room = room.max(DOCK_MIN);
        egui::ScrollArea::vertical()
            .id_salt("lucid-approvals")
            .auto_shrink([false, true])
            .max_height(room)
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                self.cards_ui(ui, room, on_radar)
            })
            .inner
    }

    fn cards_ui(
        &self,
        ui: &mut Ui,
        room: f32,
        on_radar: &mut dyn FnMut(&str),
    ) -> Option<(String, String)> {
        let mut out = None;
        let l = look(ui.ctx());
        for c in self.cards.iter().filter(|c| c.docked()) {
            let danger = matches!(c.kind, AskKind::Command { danger: true, .. });
            let edge = if danger {
                l.red
            } else {
                mix(l.amber, 0.55, l.line)
            };
            let want = dock_width(ui, l, c);
            let top = ui.cursor().top();
            // What the card needs besides its long texts, from the last frame.
            let rest_id = Id::unique(("lucid-ask-rest", &c.id));
            let rest = ui.data(|d| d.get_temp::<f32>(rest_id));
            let texts = match &c.kind {
                AskKind::Command {
                    program, reason, ..
                } if program.is_some() || reason.is_some() => 2.0,
                _ => 1.0,
            };
            let text_h = rest.map_or(TEXT_MAX, |r| {
                ((room - r) / texts).clamp(WHY.line_px(), TEXT_MAX)
            });
            let mut text_drawn = 0.0;
            // Ids follow the ask, not the position: when a card leaves, the next card's button must not inherit
            // its focus and take a second Enter.
            keyed(ui, ("ask", &c.id), |ui| {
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
                        text_drawn += target_ui(ui, c, target, copy_tip, text_h);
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
                                        format!(
                                            "{p} \u{b7} {}",
                                            reason.as_deref().unwrap_or_default()
                                        )
                                    }
                                    None => reason.clone().unwrap_or_default(),
                                };
                                text_drawn +=
                                    full_text(ui, (&c.id, "why"), WHY, &why, (l.txt_3, text_h));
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
            });
            let now = ui.min_rect().bottom() - top - text_drawn;
            if rest.is_none_or(|r| (r - now).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(rest_id, now));
                ui.ctx().request_repaint();
            }
        }
        out
    }
}

/// The dock never gets smaller than this, however low the window.
const DOCK_MIN: f32 = 96.0;
/// A long command, address or reason scrolls from here on.
const TEXT_MAX: f32 = 120.0;

/// `.perm-exec-why`, `.perm-eg-head` and `.perm-url`: a card's text is mono throughout.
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
            text_width(ui, TARGET, target) + copy + l.ask_target.margin().sum().x,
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

/// `.perm-egress-target`: the address or the command in full, with Copy at its right.
/// Returns the height its text took.
fn target_ui(ui: &mut Ui, c: &PermCard, target: &str, copy_tip: &str, max_h: f32) -> f32 {
    const ICON: f32 = 12.0;
    let l = look(ui.ctx());
    let copy = &l.ask_copy;
    let m = copy.margin();
    let size = vec2(ICON, ICON) + m.sum();
    let mut text_h = 0.0;
    boxed(ui, &l.ask_target, None, |ui| {
        let all = ui.available_width();
        ui.set_min_width(all);
        ui.horizontal_top(|ui| {
            // The scroll area is given room to be measured in: a zero height would hide the command.
            let text = vec2(all - size.x - l.ask_target.gap, max_h);
            ui.allocate_ui_with_layout(text, Layout::top_down(Align::Min), |ui| {
                ui.set_min_width(text.x);
                let color = (l.txt_2, max_h);
                text_h = full_text(ui, (&c.id, "target"), TARGET, target, color);
            });
            ui.add_space(l.ask_target.gap);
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
        });
    });
    text_h
}

/// What the user judges, wrapped in full (app.ts `.perm-detail`); text over `max_h` scrolls. Returns the
/// height it took.
fn full_text(
    ui: &mut Ui,
    salt: (&String, &str),
    style: TypeStyle,
    text: &str,
    (color, max_h): (Color32, f32),
) -> f32 {
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .max_height(max_h)
        // Short text takes its own height, not the 64 px scroll minimum.
        .min_scrolled_height(0.0)
        .show(ui, |ui| style.label(ui, text, color))
        .inner_rect
        .height()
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
            keyed(ui, (&c.id, &o.option_id), |ui| {
                let r = part_button(ui, &mono(part), None, &o.name, size);
                if r.gained_focus() {
                    r.scroll_to_me(None);
                }
                if r.clicked() {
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
