// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tool-permission cards (app.ts `createPermissionCard`, P-ACP.3): one button per option the engine
//! offered, answered through `POST /api/chat/permission`. Website, local-file and command asks dock
//! above the composer (`#egressDock`); the rest sit in the turn. An ask still open when the turn
//! ends is denied. The engine decides what each option means; the card only reads its kind.

use std::sync::{Arc, Mutex, PoisonError};

use egui::scroll_area::ScrollBarVisibility;
use egui::{Align, Color32, Id, Layout, Role, Ui, vec2};
use lucid_ui_kit::look::{Look, Part as LookPart, look};
use lucid_ui_kit::paint::{mix, paint_icon};
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::parts::{Settling, keyed, settling};
use lucid_ui_kit::type_scale::{self, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::Value as Json;

use super::events::PermOption;
use super::views::common::{PartSize, glyph, named, padded, part_button, text_width};
use crate::areas::plain_sight::{self, Part};
use crate::areas::{AreaCtx, EngineCall, EngineError};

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
    /// Whose rule would have let the call through, when one would.
    pub note: Option<String>,
    /// Options, as offered.
    pub options: Vec<PermOption>,
    /// What it asks about.
    pub kind: AskKind,
    /// The result line once answered: label and allowed.
    pub result: Option<(String, bool)>,
    /// The answer on its way to the engine.
    waiting: Option<Verdict>,
    /// The last answer did not reach the engine.
    failed: bool,
    /// The turn ended while an answer was on its way.
    ended: bool,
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
    /// The toast of a docked card that left without an answer of the user.
    pub toast: Option<ToastOpts>,
}

/// What the engine said to an [`Answer`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Receipt {
    /// It took it.
    Taken,
    /// The agent no longer waits for it.
    Late,
    /// It refused it or never got it, and why.
    Failed(String),
}

/// Reads the reply of `POST /api/chat/permission`.
fn receipt(reply: Result<String, EngineError>) -> Receipt {
    let body = match reply {
        Ok(body) => body,
        Err(EngineError::Failed(why)) => return Receipt::Failed(why),
        Err(e) => return Receipt::Failed(e.to_string()),
    };
    let v: Json = serde_json::from_str(&body).unwrap_or_default();
    match (v["ok"].as_bool(), v["data"]["resolved"].as_bool()) {
        (Some(true), Some(true)) => Receipt::Taken,
        (Some(true), Some(false)) => Receipt::Late,
        _ => Receipt::Failed(
            v["error"]
                .as_str()
                .unwrap_or("the engine did not confirm it")
                .to_owned(),
        ),
    }
}

impl Answer {
    /// The request body.
    #[must_use]
    pub fn body(&self) -> String {
        serde_json::json!({ "id": self.id, "optionId": self.option_id }).to_string()
    }
}

/// How an ask was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Allowed,
    /// This and every later ask of its kind (`danger`).
    AllowedAll,
    Denied,
    /// The engine did not say what the option does: its own words.
    Named(String),
    /// Still open when the turn ended.
    TurnEnded,
}

/// Whether an option lets the agent go on, by the kind the engine sent: `reject`, `reject_once` and
/// `reject_always` refuse, every other kind allows. `None` without a kind: nothing is guessed.
///
/// It names the answer and picks the button's look; the engine acts on the option id it gets back.
#[must_use]
pub fn is_allow_opt(kind: Option<&str>) -> Option<bool> {
    let kind = kind.filter(|k| !k.is_empty())?;
    Some(!kind.to_lowercase().starts_with("reject"))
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
    receipts: Receipts,
}

/// What the engine said to the answers, by card id.
type Receipts = Arc<Mutex<Vec<(String, Receipt)>>>;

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
            note: s("note").filter(|n| !n.is_empty()),
            result: None,
            waiting: None,
            failed: false,
            ended: false,
        });
    }

    /// app.ts `pick`: answers `id` with `oid` (`None` denies). `None` when the ask is unknown, already
    /// answered, or `oid` is not one of its options. The card stays until the engine
    /// said whether it took the answer.
    pub fn pick(&mut self, id: &str, oid: Option<&str>) -> Option<Answer> {
        let card = self
            .cards
            .iter_mut()
            .find(|c| c.id == id && c.result.is_none() && c.waiting.is_none())?;
        let verdict = match oid {
            None => Verdict::Denied,
            Some(oid) => {
                let opt = card.options.iter().find(|o| o.option_id == oid)?;
                match (is_allow_opt(opt.kind.as_deref()), opt.kind.as_deref()) {
                    (Some(true), Some("danger")) => Verdict::AllowedAll,
                    (Some(true), _) => Verdict::Allowed,
                    (Some(false), _) => Verdict::Denied,
                    (None, _) => Verdict::Named(opt.name.clone()),
                }
            }
        };
        card.waiting = Some(verdict);
        card.failed = false;
        Some(Answer {
            id: id.to_owned(),
            option_id: oid.map(str::to_owned),
            toast: None,
        })
    }

    /// Sends an answer the user picked (`POST /api/chat/permission`).
    pub(super) fn send(&self, ctx: &AreaCtx<'_>, a: Answer) {
        let receipts = Arc::clone(&self.receipts);
        ctx.engine().call(
            EngineCall::post("/api/chat/permission", a.body()),
            Box::new(move |r| {
                let mut receipts = receipts.lock().unwrap_or_else(PoisonError::into_inner);
                receipts.push((a.id, receipt(r)));
            }),
        );
    }

    /// Lands what the engine said to the answers; returns the toasts.
    pub(super) fn land(&mut self) -> Vec<ToastOpts> {
        let got =
            std::mem::take(&mut *self.receipts.lock().unwrap_or_else(PoisonError::into_inner));
        got.into_iter()
            .filter_map(|(id, r)| self.on_receipt(&id, r))
            .collect()
    }

    fn on_receipt(&mut self, id: &str, receipt: Receipt) -> Option<ToastOpts> {
        let i = self.cards.iter().position(|c| c.id == id)?;
        let card = &mut self.cards[i];
        let verdict = card.waiting.take()?;
        match receipt {
            Receipt::Taken => self.choose(id, None, &verdict)?.toast,
            Receipt::Failed(_) if card.ended => {
                self.choose(id, None, &Verdict::TurnEnded)?;
                None
            }
            Receipt::Failed(why) => {
                card.failed = true;
                let desc = format!("{why}. The agent still waits: answer again.");
                Some(ToastOpts::new("Your answer was not taken", desc).tone(ToastTone::Warn))
            }
            Receipt::Late => {
                self.answered.insert(id.to_owned());
                if self.cards[i].docked() {
                    self.cards.remove(i);
                } else {
                    self.cards[i].result = Some(("No longer needed".to_owned(), false));
                }
                let desc = "The agent no longer waited for it, so it changed nothing.";
                Some(ToastOpts::new("Your answer came too late", desc).tone(ToastTone::Warn))
            }
        }
    }

    /// app.ts `choose`: records the result; a docked card leaves with a toast.
    fn choose(&mut self, id: &str, oid: Option<&str>, verdict: &Verdict) -> Option<Answer> {
        let ok = matches!(verdict, Verdict::Allowed | Verdict::AllowedAll);
        let label = match verdict {
            Verdict::Allowed | Verdict::AllowedAll => "Allowed",
            Verdict::Denied => "Denied",
            Verdict::Named(name) => name,
            Verdict::TurnEnded => "Denied (turn ended)",
        };
        let i = self
            .cards
            .iter()
            .position(|c| c.id == id && c.result.is_none())?;
        self.answered.insert(id.to_owned());
        let toast = if self.cards[i].docked() {
            let card = self.cards.remove(i);
            let all = *verdict == Verdict::AllowedAll;
            let desc = match (&card.kind, ok) {
                _ if matches!(verdict, Verdict::Named(_)) => "The agent has your answer.",
                (AskKind::Command { .. }, true) if all => "Every command now runs without asking.",
                (_, true) if all => "Every site can now be visited without asking.",
                (AskKind::Command { .. }, true) => "The agent can run the command.",
                (AskKind::Command { .. }, false) => "The agent won't run that command.",
                (AskKind::LocalFile { .. }, true) => "The agent can open the file.",
                (AskKind::LocalFile { .. }, false) => "The agent won't open that file.",
                (_, true) => "The agent can reach the site.",
                (_, false) => "The agent won't reach that site.",
            };
            let title = match verdict {
                Verdict::Named(name) => name,
                _ if ok => "Allowed",
                _ => "Blocked",
            };
            let t = ToastOpts::new(title, desc).timeout(2200.0);
            Some(if ok && !all {
                t
            } else {
                t.tone(ToastTone::Warn)
            })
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

    /// app.ts `finalize` at turn end: every open ask of `turn` reads "Denied (turn ended)". One whose answer
    /// is on its way waits for what the engine says to it.
    pub fn finalize(&mut self, turn: usize) -> Vec<Answer> {
        for c in self.cards.iter_mut().filter(|c| c.turn == turn) {
            c.ended = true;
        }
        let open: Vec<String> = self
            .cards
            .iter()
            .filter(|c| c.turn == turn && c.result.is_none() && c.waiting.is_none())
            .map(|c| c.id.clone())
            .collect();
        open.iter()
            .filter_map(|id| self.choose(id, None, &Verdict::TurnEnded))
            .collect()
    }

    /// The engine says that `id` was answered (`permission-resolved`). An ask that was not answered here was
    /// answered in another window on the same turn: its card goes and a replay does not bring it back. Returns
    /// whether a card went. One answered here stays as it reads.
    pub fn resolved(&mut self, id: &str) -> bool {
        let open = |c: &PermCard| c.id == id && c.result.is_none() && c.waiting.is_none();
        let before = self.cards.len();
        self.cards.retain(|c| !open(c));
        self.answered.insert(id.to_owned());
        let went = self.cards.len() < before;
        if went {
            self.explained.remove(id);
            self.wanted.retain(|w| w != id);
        }
        went
    }

    /// Removes `turn`'s unanswered cards, without answering them: a reconnect replays the asks
    /// that still wait.
    pub fn drop_open(&mut self, turn: usize) {
        self.cards
            .retain(|c| c.turn != turn || c.result.is_some() || c.waiting.is_some());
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
        let mine = || self.cards.iter().filter(|c| c.turn == turn && !c.docked());
        let open: Vec<&str> = mine()
            .filter(|c| c.result.is_none())
            .map(|c| c.id.as_str())
            .collect();
        for c in mine() {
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
                    note_ui(ui, c);
                    if let Some((label, ok)) = &c.result {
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
                    } else {
                        let rule = settling(ui.ctx(), Id::unique(("lucid-ask", &c.id)), &open);
                        out = out.take().or_else(|| option_row(ui, c, rule));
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
    /// It is at most `room` high: more asks than that scroll, and a card gives its long texts only what
    /// its answers leave, so that the first card's Block needs no scrolling.
    pub fn dock_ui(
        &mut self,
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
        &mut self,
        ui: &mut Ui,
        room: f32,
        on_radar: &mut dyn FnMut(&str),
    ) -> Option<(String, String)> {
        let mut out = None;
        let mut pressed = None;
        let l = look(ui.ctx());
        let docked = || self.cards.iter().filter(|c| c.docked());
        // Every card below one that leaves moves up, not only the next.
        let ids: Vec<&str> = docked().take(DRAWN).map(|c| c.id.as_str()).collect();
        for c in docked().take(DRAWN) {
            let danger = matches!(c.kind, AskKind::Command { danger: true, .. });
            let edge = if danger {
                l.red
            } else {
                mix(l.amber, 0.55, l.line)
            };
            let want = dock_width(ui, l, c);
            let top = ui.cursor().top();
            let explained = self.explained.get(&c.id);
            let has_why = matches!(&c.kind, AskKind::Command { program, reason, .. } if program.is_some() || reason.is_some());
            let has_tldr = matches!(explained, Some(Explained::Said { hidden: false, .. }));
            // What the card needs besides its long texts, measured once for each make of the card.
            let make = make_of(c, explained, want.min(ui.available_width()));
            let rest_id = Id::unique(("lucid-ask-rest", &c.id));
            let measured = ui.data(|d| d.get_temp::<(Id, f32)>(rest_id));
            let rest = measured.map(|(_, r)| r);
            let texts = 1.0 + f32::from(u8::from(has_why)) + f32::from(u8::from(has_tldr));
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
                        let tldr = matches!(c.kind, AskKind::Command { .. })
                            .then(|| matches!(explained, Some(Explained::Asking)));
                        let (h, asked) = target_ui(ui, c, (target, text_h), copy_tip, tldr);
                        text_drawn += h;
                        if asked {
                            pressed = Some(c.id.clone());
                        }
                        if let Some(e) = explained {
                            ui.add_space(6.0);
                            text_drawn += explained_ui(ui, &c.id, e, text_h);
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
                                let why = why_text(program.as_deref(), reason.as_deref());
                                text_drawn +=
                                    full_text(ui, (&c.id, "why"), WHY, &why, (l.txt_3, text_h));
                                ui.add_space(8.0);
                            }
                            _ => {}
                        }
                        note_ui(ui, c);
                        let rule = settling(ui.ctx(), Id::unique(("lucid-ask", &c.id)), &ids);
                        out = option_row(ui, c, rule).or(out.take());
                        ui.add_space(11.0);
                    });
                });
            });
            if measured.is_none_or(|(m, _)| m != make) {
                let rest = ui.min_rect().bottom() - top - text_drawn;
                ui.data_mut(|d| d.insert_temp(rest_id, (make, rest)));
                ui.ctx().request_repaint();
            }
        }
        let more = docked().count().saturating_sub(DRAWN);
        if more > 0 {
            ui.add_space(6.0);
            WHY.label(ui, &format!("{more} more questions wait."), l.txt_2);
        }
        if let Some(id) = pressed {
            self.tldr(&id);
            ui.ctx().request_repaint();
        }
        out
    }
}

/// What decides how high a card is besides its long texts. Their own height is not in it, so what they are given
/// never asks for another measure.
fn make_of(c: &PermCard, explained: Option<&Explained>, width: f32) -> Id {
    let hidden = matches!(explained, Some(Explained::Said { hidden: true, .. }));
    let said = (explained.map(std::mem::discriminant), hidden);
    Id::unique((
        width.round().to_bits(),
        (c.failed, c.waiting.is_some()),
        said,
    ))
}

/// Whose rule would have let the call through, above the answers.
fn note_ui(ui: &mut Ui, c: &PermCard) {
    if let Some(note) = &c.note {
        let ink = look(ui.ctx()).txt_3;
        full_text(ui, (&c.id, "note"), WHY, note, (ink, TEXT_MAX));
        ui.add_space(8.0);
    }
}

/// Why a command is asked about: its program and the reason.
fn why_text(program: Option<&str>, reason: Option<&str>) -> String {
    let reason = reason.unwrap_or_default();
    match program {
        Some(p) => format!("{p} \u{b7} {reason}"),
        None => reason.to_owned(),
    }
}

/// Cards the dock draws at once; the rest move up as these are answered.
const DRAWN: usize = 12;
/// The dock never gets smaller than this, however low the window.
const DOCK_MIN: f32 = 96.0;
/// A long command, address or reason scrolls from here on.
const TEXT_MAX: f32 = 120.0;

/// Room for the TLDR button.
const TLDR_W: f32 = 52.0;

/// `.perm-exec-why`, `.perm-eg-head` and `.perm-url`: a card's text is mono throughout.
const WHY: TypeStyle = type_scale::LABEL.line(1.45).mono();
const HEAD: TypeStyle = type_scale::ROW.weight(600.0).mono();
const TARGET: TypeStyle = type_scale::SMALL.line(1.45).spacing(0.07).mono();

/// `part`, with the card's mono in its label.
fn mono(part: &LookPart) -> LookPart {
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

/// `.perm-tldr-out`: the explanation under the command, or why there is none. Returns the height the
/// explanation took.
fn explained_ui(ui: &mut Ui, id: &str, e: &Explained, max_h: f32) -> f32 {
    let l = look(ui.ctx());
    match e {
        Explained::Asking => {
            WHY.label(ui, "Explaining\u{2026}", l.txt_3);
        }
        Explained::Said { hidden: true, .. } => {}
        Explained::Said { text, model, .. } => {
            let h = full_text(ui, (&id.to_owned(), "tldr"), WHY, text, (l.txt, max_h));
            if let Some(model) = model {
                WHY.label(ui, &format!("explained by {model}"), l.txt_4);
            }
            return h;
        }
        Explained::Failed(why) => {
            ui.horizontal(|ui| {
                glyph(ui, "info", 12.0, l.amber);
                ui.add_space(7.0);
                ui.vertical(|ui| WHY.label(ui, why, l.txt_2));
            });
        }
    }
    0.0
}

/// `.perm-egress-target`: the address or the command in full, with Copy at its right and, beside a
/// command's Copy, TLDR (`tldr` says whether one is being fetched). Returns the height its text took and
/// whether TLDR was pressed.
fn target_ui(
    ui: &mut Ui,
    c: &PermCard,
    (target, max_h): (&str, f32),
    copy_tip: &str,
    tldr: Option<bool>,
) -> (f32, bool) {
    const ICON: f32 = 12.0;
    let l = look(ui.ctx());
    let copy = &l.ask_copy;
    let m = copy.margin();
    let size = vec2(ICON, ICON) + m.sum();
    let mut text_h = 0.0;
    let mut pressed = false;
    let mut tools = |ui: &mut Ui| {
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
    };
    let tools_w = if tldr.is_some() {
        size.x + 6.0 + TLDR_W
    } else {
        size.x
    };
    boxed(ui, &l.ask_target, None, |ui| {
        let all = ui.available_width();
        ui.set_min_width(all);
        let beside = all - tools_w - l.ask_target.gap;
        // In a narrow column the buttons stand below: the text keeps the width.
        if beside < BESIDE_MIN {
            ui.vertical(|ui| {
                text_h = full_text(ui, (&c.id, "target"), TARGET, target, (l.txt_2, max_h));
                ui.add_space(6.0);
                ui.horizontal(&mut tools);
            });
            return;
        }
        ui.horizontal_top(|ui| {
            // The scroll area is given room to be measured in: a zero height would hide the command.
            let text = vec2(beside, max_h);
            ui.allocate_ui_with_layout(text, Layout::top_down(Align::Min), |ui| {
                ui.set_min_width(text.x);
                let color = (l.txt_2, max_h);
                text_h = full_text(ui, (&c.id, "target"), TARGET, target, color);
            });
            ui.add_space(l.ask_target.gap);
            ui.horizontal_top(&mut tools);
        });
        // The row is as high as the higher of the two.
        text_h = text_h
            .max(size.y)
            .max(tldr.map_or(0.0, |_| l.button.height()));
    });
    (text_h, pressed)
}

/// Less room than this beside the buttons, and a command gets the whole width.
const BESIDE_MIN: f32 = 140.0;
/// Room for the scroll bar beside a text that is cut.
const BAR: f32 = 10.0;

/// What the user judges, wrapped in full (app.ts `.perm-detail`), with what draws nothing named
/// ([`plain_sight`]). Text over `max_h` scrolls: its bar is always in view, and a line under it says how much
/// more there is. Returns the height it all took.
fn full_text(
    ui: &mut Ui,
    salt: (&String, &str),
    style: TypeStyle,
    text: &str,
    (color, max_h): (Color32, f32),
) -> f32 {
    let l = look(ui.ctx());
    let mut job = egui::text::LayoutJob::default();
    for (part, words) in plain_sight::parts(text) {
        let ink = match part {
            Part::Text => color,
            Part::Note => l.amber,
        };
        job.append(&words, 0.0, style.format(ui.ctx(), ink));
    }
    job.wrap.max_width = ui.available_width();
    let mut galley = ui.painter().layout_job(job.clone());
    let cut = galley.size().y > max_h + 0.5;
    if cut {
        job.wrap.max_width = (ui.available_width() - BAR).max(0.0);
        galley = ui.painter().layout_job(job);
    }
    let max_h = if cut {
        (max_h - MORE.line_px()).max(style.line_px())
    } else {
        max_h
    };
    let out = ui
        .scope(|ui| {
            let mut area = egui::ScrollArea::vertical()
                .id_salt(salt)
                .max_height(max_h)
                // Its own height, however little room is left: short text takes no 64 px, and text never
                // collapses to nothing.
                .min_scrolled_height(galley.size().y.min(max_h));
            if cut {
                let bar = &mut ui.spacing_mut().scroll;
                bar.floating_allocated_width = BAR;
                bar.dormant_background_opacity = 0.4;
                bar.dormant_handle_opacity = 0.8;
                area = area.scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible);
            }
            area.show(ui, |ui| ui.add(egui::Label::new(galley)))
        })
        .inner;
    // `inner_rect` is the room it was given; short text takes less.
    let height = out.inner_rect.height().min(out.content_size.y);
    if cut {
        let below = out.content_size.y - out.state.clamped_offset().y - height;
        let said = match (below / style.line_px()).round() {
            n if n < 1.0 => "End of the text".to_owned(),
            1.0 => "1 more line below".to_owned(),
            n => format!("{n:.0} more lines below"),
        };
        let line = MORE.label(ui, &said, l.amber);
        return line.rect.bottom() - out.inner_rect.top();
    }
    height
}

/// How much more there is under a text that is cut.
const MORE: TypeStyle = type_scale::LABEL.weight(600.0).mono();

/// A card's answers, under their `rule`. They take no press either while an answer is on its way.
fn option_row(ui: &mut Ui, c: &PermCard, rule: Settling) -> Option<(String, String)> {
    let l = look(ui.ctx());
    if c.failed {
        WHY.label(ui, "Your answer was not taken. Answer again.", l.red_txt);
        ui.add_space(6.0);
    }
    let out = rule.answers(ui, |ui| {
        ui.add_enabled_ui(c.waiting.is_none(), |ui| options_ui(ui, c))
            .inner
    });
    if c.waiting.is_some() {
        ui.add_space(6.0);
        WHY.label(ui, "Sending your answer\u{2026}", l.txt_2);
    }
    out
}

fn options_ui(ui: &mut Ui, c: &PermCard) -> Option<(String, String)> {
    let mut out = None;
    let l = look(ui.ctx());
    let mut options = |ui: &mut Ui, size: PartSize| {
        for o in &c.options {
            let allow = is_allow_opt(o.kind.as_deref()) == Some(true);
            // `eg-allow` for once, `eg-danger` for good, `eg-block` for no.
            let part = match (size, allow) {
                _ if o.kind.as_deref() == Some("danger") => &l.ask_always,
                (PartSize::Fit, true) => &l.button_primary,
                (PartSize::Fit, false) => &l.button_refuse,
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

    /// Answers and lets the engine take it; returns the body sent and the toast.
    fn answer(a: &mut Approvals, id: &str, oid: &str) -> (String, Option<ToastOpts>) {
        let body = a.pick(id, Some(oid)).expect("an option").body();
        (body, a.on_receipt(id, Receipt::Taken))
    }

    #[test]
    fn inline_pick_and_finalize() {
        let mut a = Approvals::default();
        let options = || {
            vec![
                opt("grant:allow", "Grant until revoked", "allow"),
                opt("grant:deny", "Deny", "reject"),
            ]
        };
        a.add(r#"{"id":"p1","tool":"sandbox_grant_dir"}"#, 1, options());
        a.add(r#"{"id":"p1","tool":"sandbox_grant_dir"}"#, 1, Vec::new());
        a.add(r#"{"id":"p2","tool":"sandbox_grant_dir"}"#, 1, Vec::new());
        assert_eq!(a.cards().len(), 2, "replay ignored");
        let (body, _) = answer(&mut a, "p1", "grant:deny");
        assert_eq!(body, r#"{"id":"p1","optionId":"grant:deny"}"#);
        assert_eq!(a.cards()[0].result, Some(("Denied".into(), false)));
        assert!(a.pick("p1", Some("grant:allow")).is_none(), "answered once");
        let fin = a.finalize(1);
        assert_eq!(fin.len(), 1);
        assert_eq!(fin[0].body(), r#"{"id":"p2","optionId":null}"#);
        assert_eq!(
            a.cards()[1].result,
            Some(("Denied (turn ended)".into(), false))
        );
    }

    #[test]
    fn an_answer_on_its_way_survives_a_rejoin() {
        let mut a = Approvals::default();
        let ev = r#"{"id":"e","tool":"fetch","egress":true,"url":"https://x.dev"}"#;
        let options = || vec![opt("egress:deny", "Block", "reject")];
        a.add(ev, 1, options());
        assert!(a.pick("e", Some("egress:deny")).is_some());
        a.drop_open(1);
        a.add(ev, 1, options());
        assert_eq!(a.cards().len(), 1);
        let t = a.on_receipt("e", Receipt::Taken).expect("toast");
        assert_eq!((t.title.as_str(), t.tone), ("Blocked", ToastTone::Warn));
        a.add(ev, 1, options());
        assert!(!a.has_dock(), "answered id not reopened");
        a.add(r#"{"id":"","tool":"fetch","egress":true}"#, 1, options());
        assert!(!a.has_dock(), "empty id skipped");
    }

    #[test]
    fn an_ask_answered_in_another_window_leaves_and_one_answered_here_stays() {
        let mut a = Approvals::default();
        let options = || vec![opt("exec:allow-once", "Allow once", "allow_once")];
        let ask =
            |id: &str| format!(r#"{{"id":"{id}","tool":"bash","exec":true,"detail":"sudo true"}}"#);
        a.add(&ask("there"), 1, options());
        a.add(&ask("here"), 1, options());
        assert!(a.pick("here", Some("exec:allow-once")).is_some());
        assert!(a.resolved("there"), "its card goes");
        assert!(!a.resolved("here"), "the answer given here keeps its card");
        let ids: Vec<_> = a.cards().iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["here"]);
        assert!(a.pick("there", None).is_none(), "nothing left to press");
        a.add(&ask("there"), 1, options());
        assert_eq!(a.cards().len(), 1, "a replay does not bring it back");
        assert!(
            a.finalize(1).is_empty(),
            "nothing is denied at the end of the turn"
        );
        assert!(!a.resolved("unknown"), "an ask this window never saw");
    }

    #[test]
    fn the_kind_of_an_option_decides() {
        for (kind, allows) in [
            (Some("allow"), Some(true)),
            (Some("allow_once"), Some(true)),
            (Some("danger"), Some(true)),
            (Some("reject"), Some(false)),
            (Some("reject_always"), Some(false)),
            (Some(""), None),
            (None, None),
        ] {
            assert_eq!(is_allow_opt(kind), allows, "{kind:?}");
        }
    }

    #[test]
    fn an_answer_without_a_kind_is_named_by_its_own_words() {
        let mut a = Approvals::default();
        for (n, id) in ["do-not-allow", "disallow", "allow"]
            .into_iter()
            .enumerate()
        {
            let docked =
                format!(r#"{{"id":"d{n}","tool":"fetch","egress":true,"url":"https://x.dev"}}"#);
            a.add(&docked, 1, vec![opt(id, "Not this one", "")]);
            let (_, toast) = answer(&mut a, &format!("d{n}"), id);
            assert_eq!(toast.expect("toast").title, "Not this one", "{id}");
            a.add(
                &format!(r#"{{"id":"i{n}","tool":"edit"}}"#),
                1,
                vec![opt(id, "Not this one", "")],
            );
            answer(&mut a, &format!("i{n}"), id);
            assert_eq!(
                a.cards().last().and_then(|c| c.result.clone()),
                Some(("Not this one".into(), false))
            );
        }
    }

    #[test]
    fn only_a_clear_yes_is_a_receipt() {
        let of = |b: &str| receipt(Ok(b.to_owned()));
        assert_eq!(
            of(r#"{"ok":true,"data":{"resolved":true}}"#),
            Receipt::Taken
        );
        assert_eq!(
            of(r#"{"ok":true,"data":{"resolved":false}}"#),
            Receipt::Late
        );
        for body in ["", "{}", r#"{"ok":true}"#, r#"{"data":{"resolved":true}}"#] {
            assert!(matches!(of(body), Receipt::Failed(_)), "{body}");
        }
        assert_eq!(
            of(r#"{"ok":false,"error":"no"}"#),
            Receipt::Failed("no".into())
        );
    }
}
