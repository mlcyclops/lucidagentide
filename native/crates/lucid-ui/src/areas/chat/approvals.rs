// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tool-permission cards (app.ts `createPermissionCard`, P-ACP.3): one button per option the engine
//! offered, answered through `POST /api/chat/permission`. Website, local-file and command asks dock
//! above the composer (`#egressDock`); the rest sit in the turn. An ask still open when the turn
//! ends is denied. The engine decides what each option means; the card only reads its kind.

use egui::{Align, Frame, Layout, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, tooltip};
use serde_json::Value as Json;

use super::events::PermOption;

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
        for c in self.cards.iter().filter(|c| c.turn == turn && !c.docked()) {
            Frame::group(ui.style()).show(ui, |ui| {
                ui.label(RichText::new("Approve tool call?").strong());
                let body = if c.detail.is_empty() {
                    c.tool.clone()
                } else {
                    format!("{} \u{b7} {}", c.tool, c.detail)
                };
                full_text(ui, (&c.id, "body"), RichText::new(body));
                match &c.result {
                    Some((label, ok)) => {
                        let color = if *ok {
                            ui.visuals().widgets.active.fg_stroke.color
                        } else {
                            ui.visuals().error_fg_color
                        };
                        ui.label(RichText::new(label.as_str()).color(color));
                    }
                    None => out = out.take().or_else(|| option_row(ui, c)),
                }
            });
        }
        out
    }

    /// Draws the dock above the composer. Copy and Radar act here; a pressed option comes back.
    pub fn dock_ui(&self, ui: &mut Ui, on_radar: &mut dyn FnMut(&str)) -> Option<(String, String)> {
        let mut out = None;
        for c in self.cards.iter().filter(|c| c.docked()) {
            Frame::group(ui.style()).show(ui, |ui| {
                // Stacked buttons keep the audit's touch gap.
                ui.spacing_mut().item_spacing.y = ui.spacing().item_spacing.y.max(6.0);
                let (head, target, copy_tip) = match &c.kind {
                    AskKind::Website { url } => {
                        ("The agent wants to visit a website", url.as_str(), "Copy URL")
                    }
                    AskKind::LocalFile { path } => (
                        "The agent wants to open a local file in your browser",
                        path.as_str(),
                        "Copy path",
                    ),
                    AskKind::Command { cmd, danger, .. } => (
                        if *danger {
                            "The agent wants to run a HIGH-RISK command"
                        } else {
                            "The agent wants to run a command"
                        },
                        cmd.as_str(),
                        "Copy command",
                    ),
                    AskKind::Tool => ("", "", ""),
                };
                one_line_label(ui, head);
                ui.horizontal(|ui| {
                    if tooltip(button(ui, "Copy"), copy_tip).clicked() {
                        ui.ctx().copy_text(target.to_owned());
                    }
                    full_text(ui, (&c.id, "target"), RichText::new(target).monospace());
                });
                match &c.kind {
                    AskKind::Website { url } => {
                        if button(ui, "Check it on Cloudflare Radar").clicked() {
                            ui.ctx().copy_text(url.clone());
                            on_radar(url);
                        }
                    }
                    AskKind::LocalFile { .. } => {
                        one_line_label(ui, "A local page can still load remote resources (images, scripts, trackers) once your browser opens it.");
                    }
                    AskKind::Command {
                        program, reason, ..
                    } if program.is_some() || reason.is_some() => {
                        let why = match program {
                            Some(p) => format!("{p} \u{b7} {}", reason.as_deref().unwrap_or_default()),
                            None => reason.clone().unwrap_or_default(),
                        };
                        full_text(ui, (&c.id, "why"), RichText::new(why));
                    }
                    _ => {}
                }
                if let Some(p) = option_row(ui, c) {
                    out = Some(p);
                }
            });
        }
        out
    }
}

/// What the user judges, wrapped in full (app.ts `.perm-detail`); very long text scrolls.
fn full_text(ui: &mut Ui, salt: (&String, &str), text: RichText) {
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .max_height(120.0)
        // Short text takes its own height, not the 64 px scroll minimum.
        .min_scrolled_height(0.0)
        .show(ui, |ui| ui.add(egui::Label::new(text).wrap()));
}

fn option_row(ui: &mut Ui, c: &PermCard) -> Option<(String, String)> {
    let mut out = None;
    let layout = if c.docked() {
        Layout::top_down(Align::Min)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.with_layout(layout, |ui| {
        for o in &c.options {
            // Ids follow the ask, not the position: when a card leaves, the next card's button
            // must not inherit its focus and take a second Enter.
            ui.push_id((&c.id, &o.option_id), |ui| {
                if button(ui, &o.name).clicked() {
                    out = Some((c.id.clone(), o.option_id.clone()));
                }
            });
        }
    });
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
