// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Security panel of the inspector (`securityHtml`, app.ts): the protection note, the four
//! counters, the runtime sandbox, this session's live blocks, the two review queues, the findings
//! and the read-only audit tables, over `GET /api/security` and the `POST /api/security/*`
//! actions. It draws the snapshot the frame already reads for the rail badge ([`super::frame`]),
//! so it never polls on its own.
//!
//! Fail-closed (AGENTS.md invariant 3): a failed or malformed read shows an error and no
//! counters, and an action counts only when the engine confirms it. The provenance tables are
//! absent when the engine could not read its database (`tools/web/data.ts`: missing, or held by
//! the live gate); then nothing reads as zero. Dismissing and reviewing release nothing.

use std::collections::BTreeMap;

use crate::areas::settings::form::clicked_once;
use egui::{
    Align, Color32, CornerRadius, Frame, Id, Label, Layout, Margin, Response, RichText, Sense,
    Stroke, StrokeKind, Ui, vec2,
};
use lucid_ui_kit::paint::{alpha, mix};
use lucid_ui_kit::parts::{
    Button, ButtonKind, IconButton, IconButtonKind, Tone, empty_state, keyed, pill, section_sub,
    settling, stat_chip,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::{load_color, pct};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::paint::color;
use crate::areas::chat::parts::retry_released::{BlockReleased, ReleaseAsked};
use crate::areas::repo_git::sessions::rel_time;
use crate::areas::settings::fetch::{Call, Fetch, Load};
use crate::areas::settings::security::sandbox_panel::SandboxPanel;
use crate::areas::settings::security::sec_review::{fresh_findings, split_reviewed};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

const ACK: &str = "/api/security/ack";
const APPROVE: &str = "/api/security/approve";
const DISMISS: &str = "/api/security/dismiss";
const DISMISS_ALL: &str = "/api/security/dismiss-all";
/// How long "Dismiss all" stays armed: the old panel redrew, and disarmed, every 4 s.
const ARMED_SECS: f64 = 4.0;
/// A card at least this wide holds a block's detail beside its two buttons.
const META_BESIDE: f32 = 330.0;

const INTRO: &str = "Every tool call the agent makes - shell commands, file writes, and any \
    fetched or imported text - is scanned for hidden-Unicode prompt injection (zero-width \
    characters, look-alike homoglyphs, bidi tricks) before it runs. Anything quarantined is \
    blocked fail-closed, and content from suspicious sources can't quietly promote itself into \
    memory.";
const STORAGE: &str = "Where this is stored|Scans, findings, approvals, and the export audit live \
    in a local embedded DuckDB column store on your machine - fast analytics, and nothing leaves \
    the device. The panels here are read-only views over it. Press to open duckdb.org.";
const UNAVAILABLE: &str = "Provenance data is unavailable: there is no database yet, or the gate \
    is writing to it. Counts marked ? are unknown, not zero.";

/// What an acknowledgement in flight was for, to word its toast.
#[derive(Debug, Clone, Copy)]
enum Acked {
    One,
    Many(usize),
    Findings,
}

/// A live-block action in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Approve(String),
    Dismiss(String),
    DismissAll,
}

/// The panel's state: the actions in flight and what the user folded.
#[derive(Debug, Default)]
pub(super) struct SecurityPanel {
    ack: Call,
    acked: Option<Acked>,
    act: Call,
    acting: Option<Act>,
    sandbox: SandboxPanel,
    /// An action was answered and the snapshot on screen is still the one from before it.
    settling: bool,
    /// The blocks "Dismiss all" was armed for, and when.
    armed: Option<(Vec<String>, f64)>,
    /// Sections the user opened or closed.
    folds: BTreeMap<&'static str, bool>,
}

/// The reply's `data`, or `None` when the reply is not a snapshot the panel can trust.
fn snapshot(v: &Value) -> Option<&Value> {
    if v.get("ok") != Some(&Value::Bool(true)) {
        return None;
    }
    let d = v.get("data")?;
    let live = d.get("live")?;
    let arrays = [
        "quarantine",
        "approvals",
        "findings",
        "promotion",
        "exports",
        "runs",
    ];
    let well_formed = ["quarantined", "approved", "dismissed"]
        .iter()
        .all(|k| live.get(k).is_some_and(Value::is_array))
        && arrays.iter().all(|k| d.get(k).is_none_or(Value::is_array));
    well_formed.then_some(d)
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn number(row: &Value, key: &str) -> f64 {
    row.get(key)
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
        .unwrap_or(0.0)
}

/// The tone of a `.pill` class (trust label, verdict or severity).
fn tone(class: &str) -> Tone {
    match class.to_ascii_lowercase().as_str() {
        "quarantined" | "high" => Tone::Red,
        "suspicious" | "medium" => Tone::Amber,
        "trusted" => Tone::Green,
        "untrusted" => Tone::Blue,
        _ => Tone::Neutral,
    }
}

/// `relTime` of an ISO timestamp.
fn age(at: &str) -> String {
    let ms = |t: jiff::Timestamp| t.as_duration().as_secs_f64() * 1000.0;
    rel_time(
        ms(jiff::Timestamp::now()),
        at.parse::<jiff::Timestamp>().ok().map(ms),
    )
}

/// One line, cut with an ellipsis (the whole text on hover).
pub(super) fn cut(ui: &mut Ui, t: RichText) {
    cut_label(ui, t);
}

fn cut_label(ui: &mut Ui, t: RichText) -> Response {
    ui.add(Label::new(t).truncate().show_tooltip_when_elided(true))
}

/// What a live-block button of this frame asked for.
struct Pressed {
    act: Act,
}

impl SecurityPanel {
    /// Lands replies and draws `read`, the frame's snapshot.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, read: &mut Fetch) {
        let mut reload = self.land(ctx);
        if reload {
            self.settling = true;
            read.reload(ctx);
        }
        read.poll(ctx);
        if !read.pending() {
            self.settling = false;
        }
        intro(ui, ctx);
        reload = false;
        match read.state() {
            Load::Ready(v) => match snapshot(v) {
                Some(d) => reload = self.body(ui, ctx, d),
                None => failed(ui, "The engine sent a reply LUCID could not read."),
            },
            Load::Failed(why) => failed(ui, why),
            // No spinner: it would repaint the whole window for as long as the engine takes.
            Load::Idle | Load::Loading => cut(ui, RichText::new("Reading the current state")),
        }
        if reload {
            self.settling = true;
            read.reload(ctx);
        }
    }

    /// Turns the answers to the actions into toasts; true when the snapshot is now old.
    fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let mut old = false;
        if let Some(result) = self.ack.poll() {
            let acked = self.acked.take();
            let ok = result.is_ok_and(|v| v["ok"] == true);
            ctx.toast(ack_toast(acked.filter(|_| ok)));
            old = true;
        }
        if let Some(result) = self.act.poll()
            && let Some(act) = self.acting.take()
        {
            let data = result
                .ok()
                .filter(|v| v["ok"] == true)
                .and_then(|mut v| v.get_mut("data").map(Value::take));
            act_answer(ctx, &act, data.as_ref());
            old = true;
        }
        old
    }

    fn busy(&self) -> bool {
        self.ack.busy() || self.act.busy() || self.settling
    }

    /// A button of the panel; off while an action is on its way.
    fn button(&self, ui: &mut Ui, button: Button<'_>) -> bool {
        ui.add_enabled(!self.busy(), button).clicked()
    }

    fn send(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, acked: Acked, body: &Value) {
        self.armed = None;
        self.acked = Some(acked);
        self.ack.send(ctx, EngineCall::post(ACK, body.to_string()));
        ui.ctx().request_repaint();
    }

    fn start(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, act: Act) {
        self.armed = None;
        let call = match &act {
            Act::Approve(id) => EngineCall::post(APPROVE, json!({ "id": id }).to_string()),
            Act::Dismiss(id) => EngineCall::post(DISMISS, json!({ "id": id }).to_string()),
            Act::DismissAll => EngineCall::post(DISMISS_ALL, "{}"),
        };
        if matches!(act, Act::Approve(_)) {
            ctx.raise(ShellEvent::of(ReleaseAsked));
        }
        self.acting = Some(act);
        self.act.send(ctx, call);
        ui.ctx().request_repaint();
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    /// An accordion (`.acc`), remembering what the user did with it.
    fn section(
        &mut self,
        ui: &mut Ui,
        id: &'static str,
        (title, sub, count): (&str, &str, &str),
        default_open: bool,
        body: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let mut open = self.folds.get(id).copied().unwrap_or(default_open);
        let was = open;
        ui.push_id(id, |ui| {
            section_sub(ui, title, sub, count, &mut open, |ui| {
                // The kit's section body has no gaps of its own.
                ui.spacing_mut().item_spacing.y = 6.0;
                body(self, ui);
            });
        });
        if open != was {
            self.folds.insert(id, open);
        }
        ui.add_space(4.0);
    }

    /// Everything the snapshot holds; true when a sandbox action was answered.
    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, d: &Value) -> bool {
        let p = ctx.palette();
        let rows = |k: &str| d.get(k).and_then(Value::as_array).map(Vec::as_slice);
        let acks = d.get("acks");
        let seen_ids = acks
            .and_then(|a| a.get("artifacts"))
            .and_then(Value::as_object);
        let split = |k: &str| rows(k).map(|r| split_reviewed(r, seen_ids, "artifact_id"));
        let quarantine = split("quarantine");
        let approvals = split("approvals");
        let findings = rows("findings").map(|f| Findings {
            rows: f,
            total: f.iter().map(|r| number(r, "n")).sum(),
            seen: acks
                .and_then(|a| a.get("findingsSeen"))
                .and_then(Value::as_f64),
        });
        let promotion = rows("promotion");
        let outcome = |o: &str| {
            promotion.map(|r| {
                r.iter()
                    .find(|r| str_of(r, "outcome") == o)
                    .map_or(0.0, |r| number(r, "n"))
            })
        };
        let (promoted, blocked) = (outcome("promoted"), outcome("blocked"));
        let live = |k: &str| d["live"][k].as_array().map_or(&[][..], Vec::as_slice);
        let held = live("quarantined").len();

        counters(
            ui,
            p,
            &Counts {
                held: quarantine.as_ref().map(|q| q.0.len() + held),
                live: held,
                waiting: approvals.as_ref().map(|a| a.0.len()),
                findings: findings.as_ref(),
                promoted,
            },
        );
        if quarantine.is_none() || approvals.is_none() || findings.is_none() {
            ui.add(Label::new(RichText::new(UNAVAILABLE).color(color(p, "amber"))).wrap());
        }
        ui.add_space(4.0);
        let reload = if let Some(status) = d.get("sandbox").filter(|s| s.is_object()) {
            let reload = self.sandbox.show(ui, ctx, Some(status), self.settling);
            ui.add_space(4.0);
            reload
        } else {
            cut(ui, RichText::new("Sandbox state is unknown."));
            false
        };
        self.live_blocks(
            ui,
            ctx,
            [live("quarantined"), live("approved"), live("dismissed")],
        );

        for (parts, id, title, sub, last, empty) in [
            (
                &quarantine,
                "sec.quarantine",
                "Quarantine review",
                "isolated \u{b7} fail-closed",
                ("risk_score", "risk"),
                "Nothing awaiting review",
            ),
            (
                &approvals,
                "sec.approvals",
                "Approval queue",
                "blocked \u{b7} awaiting a human",
                ("verdict", "verdict"),
                "No approvals waiting",
            ),
        ] {
            if let Some((active, reviewed)) = parts {
                self.queue(
                    ui,
                    ctx,
                    &Queue {
                        id,
                        title,
                        sub,
                        last,
                        empty,
                        active,
                        reviewed,
                    },
                );
            }
        }
        if let Some(findings) = &findings {
            self.findings(ui, ctx, findings);
        }
        self.audit(ui, p, (promoted, blocked), rows("exports"), rows("runs"));
        reload
    }

    /// The memory-promotion gate and the two read-only audit tables.
    fn audit(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        (promoted, blocked): (Option<f64>, Option<f64>),
        exports: Option<&[Value]>,
        runs: Option<&[Value]>,
    ) {
        if let (Some(promoted), Some(blocked)) = (promoted, blocked) {
            self.section(
                ui,
                "sec.gate",
                (
                    "Memory-promotion gate",
                    "untrusted content can't auto-save",
                    "",
                ),
                false,
                |_, ui| gauge(ui, p, blocked, promoted),
            );
        }
        if let Some(exports) = exports {
            self.section(
                ui,
                "sec.exports",
                ("Export audit", "what left, sanitized", ""),
                false,
                |_, ui| {
                    let cols = [
                        Col::new("export_type", "type", Width::Flex),
                        Col::new("sanitization_status", "sanitized", Width::Flex),
                        Col::new("reviewer", "by", Width::Flex),
                    ];
                    table(ui, p, &cols, &exports.iter().collect::<Vec<_>>(), "no rows");
                },
            );
        }
        if let Some(runs) = runs {
            self.section(
                ui,
                "sec.runs",
                ("Active runs", "provenance lineage", ""),
                false,
                |_, ui| {
                    let cols = [
                        Col::new("kind", "kind", Width::Flex),
                        Col::new("mode", "mode", Width::Flex),
                        Col::new("sandbox_profile", "sandbox", Width::Flex),
                        Col::new("status", "status", Width::Flex),
                    ];
                    table(ui, p, &cols, &runs.iter().collect::<Vec<_>>(), "no rows");
                },
            );
        }
    }

    /// What the gate stopped in this session (ADR-0019 C).
    fn live_blocks(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, lists: [&[Value]; 3]) {
        let [active, approved, dismissed] = lists;
        if active.is_empty() && approved.is_empty() && dismissed.is_empty() {
            return;
        }
        let p = ctx.palette();
        let count = active.len().to_string();
        let mut pressed: Option<Pressed> = None;
        self.section(
            ui,
            "sec.live",
            ("Live blocks", "this session \u{b7} gate-enforced", &count),
            true,
            |panel, ui| {
                if active.len() > 1 {
                    ui.add_space(4.0);
                    panel.dismiss_all(ui, active, &mut pressed);
                }
                if active.is_empty() {
                    empty_state(
                        ui,
                        "No active blocks - everything released, dismissed, or clean.",
                    );
                }
                for b in active {
                    keyed(ui, ("live-block", str_of(b, "id")), |ui| {
                        panel.block(ui, p, b, true, &mut pressed);
                    });
                }
                if !approved.is_empty() {
                    let n = approved.len();
                    cut(
                        ui,
                        RichText::new(format!("{n} released this session \u{b7} audited"))
                            .size(11.0)
                            .color(color(p, "green")),
                    );
                }
                if !dismissed.is_empty() {
                    let head = format!(
                        "{} dismissed \u{b7} still blocked \u{b7} audited",
                        dismissed.len()
                    );
                    egui::CollapsingHeader::new(RichText::new(head).size(11.0))
                        .id_salt("dismissed")
                        .show(ui, |ui| {
                            for b in dismissed {
                                keyed(ui, ("live-block", str_of(b, "id")), |ui| {
                                    panel.block(ui, p, b, false, &mut pressed);
                                });
                            }
                        });
                }
            },
        );
        if let Some(Pressed { act }) = pressed {
            self.start(ui, ctx, act);
        }
    }

    /// The bulk acknowledge: the first press arms it, the second sends it.
    fn dismiss_all(&mut self, ui: &mut Ui, active: &[Value], pressed: &mut Option<Pressed>) {
        let ids: Vec<String> = active.iter().map(|b| text(b, "id")).collect();
        let now = ui.input(|i| i.time);
        let armed = self
            .armed
            .as_ref()
            .is_some_and(|(a, at)| *a == ids && now - at < ARMED_SECS);
        let n = active.len();
        let label = if armed {
            format!("Confirm: dismiss {n}?")
        } else {
            format!("Dismiss all {n}")
        };
        let tip = format!(
            "Dismiss all {n}|Acknowledges every active block at once and moves them to the \
             Dismissed section. Nothing is released: all {n} calls STAY blocked and every audit \
             record is kept. Click once to arm it, again to confirm."
        );
        if self.button(ui, Button::new(&label).icon("close").tip(&tip)) {
            if armed {
                *pressed = Some(Pressed {
                    act: Act::DismissAll,
                });
            } else {
                self.armed = Some((ids, now));
                ui.ctx().request_repaint();
            }
        } else if armed {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(ARMED_SECS));
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    /// One `.liveblk` card. A dismissed one is muted and keeps only "Approve & retry".
    fn block(
        &self,
        ui: &mut Ui,
        p: &Palette,
        b: &Value,
        active: bool,
        pressed: &mut Option<Pressed>,
    ) {
        let (red, line) = (color(p, "red"), color(p, "line"));
        let (edge, fill) = if active {
            (mix(red, 0.28, line), alpha(red, 0.07))
        } else {
            (line, alpha(color(p, "bg-2"), 0.7))
        };
        let id = text(b, "id");
        Frame::new()
            .stroke(Stroke::new(1.0, edge))
            .fill(fill)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(11, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.horizontal(|ui| {
                    let severity = str_of(b, "severity");
                    let t = if active { Tone::Red } else { Tone::Neutral };
                    pill(ui, severity, t);
                    ui.label(RichText::new(str_of(b, "tool")).size(12.5).strong());
                    cut(ui, RichText::new(str_of(b, "reason")).size(12.5));
                });
                // Beside the buttons while it fits, else on its own line: never cut to nothing.
                let findings = str_of(b, "findings");
                let findings = if findings.is_empty() {
                    "no detail"
                } else {
                    findings
                };
                let meta = RichText::new(format!("{findings} \u{b7} {}", age(str_of(b, "at"))))
                    .monospace()
                    .size(10.5)
                    .color(color(p, "txt-4"));
                let own_line = ui.available_width() < META_BESIDE;
                if own_line {
                    cut(ui, meta.clone());
                }
                // A new block comes first and moves the others: a press meant for another one answers nothing.
                let rule = settling(ui.ctx(), Id::unique(("live-block", &id)), ());
                rule.answers(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if active {
                                let dismiss = Button::new("Dismiss").icon("close").tip(
                                    "Dismiss|Acknowledge this block and move it to the Dismissed \
                                     section. The call STAYS blocked - this only clears it from the \
                                     active queue. The audit record is kept.",
                                );
                                if clicked_once(&ui.add_enabled(!self.busy(), dismiss))
                                    && !id.is_empty()
                                {
                                    *pressed = Some(Pressed {
                                        act: Act::Dismiss(id.clone()),
                                    });
                                }
                            }
                            let approve = Button::new("Approve & retry")
                                .kind(ButtonKind::Ok)
                                .icon("check")
                                .tip(
                                    "Approve & retry|Release this one blocked call (audited) and \
                                     re-send your last message so the agent can try again. Use only \
                                     if you're sure it was a false positive.",
                                );
                            if self.button(ui, approve) && !id.is_empty() {
                                *pressed = Some(Pressed {
                                    act: Act::Approve(id.clone()),
                                });
                            }
                            if !own_line {
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    cut(ui, meta);
                                });
                            }
                        });
                    });
                });
            });
    }

    fn findings(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, found: &Findings<'_>) {
        let (total, fresh) = (found.total, found.fresh());
        let all_new = found.all_new();
        let count = if fresh > 0.0 && !all_new {
            format!("{total} \u{b7} {fresh} new")
        } else {
            total.to_string()
        };
        let p = ctx.palette();
        self.section(
            ui,
            "sec.findings",
            (
                "Findings overview",
                "by type \u{b7} severity \u{b7} source",
                &count,
            ),
            false,
            |panel, ui| {
                if fresh > 0.0 {
                    let which = if all_new {
                        "all".to_owned()
                    } else {
                        fresh.to_string()
                    };
                    let label = format!("Mark {which} seen");
                    let b = Button::new(&label).icon("eye").tip(
                        "Mark findings seen|Resets the chip to count only NEW findings from here \
                         on. The full history stays in this table and in the provenance DB.",
                    );
                    if panel.button(ui, b) {
                        panel.send(ui, ctx, Acked::Findings, &json!({ "findings": true }));
                    }
                }
                let cols = [
                    Col::new("finding_type", "type", Width::Flex),
                    Col::pill("severity", "sev", 76.0),
                    Col::new("source", "source", Width::Flex),
                    Col::new("n", "n", Width::Fixed(30.0)),
                ];
                table(
                    ui,
                    p,
                    &cols,
                    &found.rows.iter().collect::<Vec<_>>(),
                    "no rows",
                );
            },
        );
    }

    fn queue(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, q: &Queue<'_>) {
        let count = q.active.len().to_string();
        let p = ctx.palette();
        self.section(ui, q.id, (q.title, q.sub, &count), true, |panel, ui| {
            let cols = [
                Col::new("artifact_id", "artifact", Width::Flex),
                Col::new("source", "source", Width::Flex),
                Col::pill("trust_label", "trust", 94.0),
                if q.last.0 == "verdict" {
                    Col::pill(q.last.0, q.last.1, 86.0)
                } else {
                    Col::new(q.last.0, q.last.1, Width::Fixed(28.0))
                },
            ];
            if q.active.is_empty() {
                empty_state(ui, q.empty);
            } else {
                header(ui, p, &cols, ACTION_W);
                for row in q.active {
                    let id = text(row, "artifact_id");
                    record(ui, p, &cols, row, ACTION_W, |ui| {
                        if id.is_empty() {
                            return;
                        }
                        let b = Button::new("Reviewed").icon("check").tip(
                            "Mark reviewed|Removes this row from the active queue and the \
                             counters. Nothing is released - the artifact stays isolated in the \
                             provenance DB and every audit record is kept.",
                        );
                        if panel.button(ui, b) {
                            panel.send(ui, ctx, Acked::One, &json!({ "ids": [id] }));
                        }
                    });
                }
            }
            if q.active.len() > 1 {
                let ids: Vec<String> = q
                    .active
                    .iter()
                    .map(|r| text(r, "artifact_id"))
                    .filter(|id| !id.is_empty())
                    .collect();
                let label = format!("Mark all {} reviewed", q.active.len());
                if panel.button(ui, Button::new(&label).icon("check")) && !ids.is_empty() {
                    let n = ids.len();
                    panel.send(ui, ctx, Acked::Many(n), &json!({ "ids": ids }));
                }
            }
            if !q.reviewed.is_empty() {
                let head = format!(
                    "{} reviewed \u{b7} still isolated \u{b7} audit kept",
                    q.reviewed.len()
                );
                egui::CollapsingHeader::new(RichText::new(head).size(11.0))
                    .id_salt((q.id, "reviewed"))
                    .show(ui, |ui| table(ui, p, &cols, q.reviewed, ""));
            }
        });
    }
}

/// The toast for the engine's answer to a live-block action; `data` is `None` when the engine
/// did not confirm anything.
fn act_answer(ctx: &AreaCtx<'_>, act: &Act, data: Option<&Value>) {
    let done = |id: &str, status: &str| {
        data.filter(|d| str_of(d, "id") == id && str_of(d, "status") == status)
    };
    let toast = match act {
        Act::Approve(id) => {
            if let Some(block) = done(id, "approved") {
                // The conversation re-sends and words the toast.
                ctx.raise(ShellEvent::of(BlockReleased {
                    tool: text(block, "tool"),
                }));
                return;
            }
            data.filter(|d| d.is_null())
                .map(|_| ToastOpts::new("Already handled", "That block was already released."))
        }
        Act::Dismiss(id) => match done(id, "dismissed") {
            Some(block) => {
                let mut t = ToastOpts::new(
                    "Dismissed \u{b7} still blocked",
                    "Moved to the Dismissed section. The call stays blocked; the audit record is kept.",
                )
                .timeout(4000.0);
                t.meta = Some(format!("tool={} \u{b7} dismissed", text(block, "tool")));
                Some(t)
            }
            None => data.filter(|d| d.is_null()).map(|_| {
                ToastOpts::new(
                    "Already handled",
                    "That block was already released or dismissed.",
                )
            }),
        },
        Act::DismissAll => data.and_then(|d| d["dismissed"].as_u64()).map(|n| {
            if n == 0 {
                return ToastOpts::new(
                    "Already handled",
                    "Those blocks were already released or dismissed.",
                )
                .timeout(3000.0);
            }
            let mut t = ToastOpts::new(
                format!("{n} dismissed \u{b7} still blocked"),
                "Moved to the Dismissed section. Every one of those calls stays blocked; all audit records are kept.",
            )
            .timeout(4000.0);
            t.meta = Some(format!("{n} acknowledged \u{b7} nothing released"));
            t
        }),
    };
    ctx.toast(toast.unwrap_or_else(|| {
        let title = if matches!(act, Act::Approve(_)) {
            "Could not release the block"
        } else {
            "Could not dismiss"
        };
        ToastOpts::new(
            title,
            "The engine did not confirm it. The call stays blocked.",
        )
        .tone(ToastTone::Danger)
    }));
}

/// `.sec-intro`.
fn intro(ui: &mut Ui, ctx: &AreaCtx<'_>) {
    let p = ctx.palette();
    Frame::new()
        .stroke(Stroke::new(1.0, color(p, "line")))
        .fill(alpha(color(p, "accent"), 0.06))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(13, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (at, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                lucid_ui_kit::paint::paint_icon(ui.painter(), at, "shield", color(p, "accent-2"));
                ui.label(RichText::new("Active protection").size(13.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let info = IconButton::new("info", STORAGE)
                        .kind(IconButtonKind::Ghost)
                        .glyph_size(13.0);
                    if ui.add(info).clicked() {
                        // A fixed https address: it cannot be refused.
                        let _ = ctx.open_external("https://duckdb.org");
                    }
                });
            });
            ui.add(Label::new(RichText::new(INTRO).size(12.0).color(color(p, "txt-2"))).wrap());
        });
    ui.add_space(4.0);
}

/// The findings table and the "seen" watermark.
struct Findings<'a> {
    rows: &'a [Value],
    total: f64,
    seen: Option<f64>,
}

impl Findings<'_> {
    fn fresh(&self) -> f64 {
        fresh_findings(self.total, self.seen)
    }

    /// No watermark hides any of them (whole numbers, so a half is a safe margin).
    fn all_new(&self) -> bool {
        self.total - self.fresh() < 0.5
    }
}

/// What the four counters say; `None` is unknown, never zero.
struct Counts<'a> {
    /// Unreviewed quarantine rows plus live blocks.
    held: Option<usize>,
    live: usize,
    waiting: Option<usize>,
    findings: Option<&'a Findings<'a>>,
    promoted: Option<f64>,
}

/// `.chips`: two by two; a count that needs a look gets a lit border (`.chip.alert`).
fn counters(ui: &mut Ui, p: &Palette, c: &Counts<'_>) {
    let shown = |n: Option<usize>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
    let count = |n: Option<f64>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
    let width = ((ui.available_width() - 9.0) / 2.0).floor();
    let alert = |ui: &Ui, rect: egui::Rect, token: &str| {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(11),
            Stroke::new(1.0, color(p, token)),
            StrokeKind::Inside,
        );
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(9.0, 9.0);
        ui.horizontal(|ui| {
            let held = match (c.held, c.live) {
                (None, live @ 1..) => format!("{live}+"),
                (held, _) => shown(held),
            };
            let r = stat_chip(ui, &held, "quarantined", Tone::Red, width).rect;
            if c.held.unwrap_or(c.live) > 0 {
                alert(ui, r, "red");
            }
            let waiting = shown(c.waiting);
            let r = stat_chip(ui, &waiting, "awaiting review", Tone::Amber, width).rect;
            if c.waiting.is_some_and(|n| n > 0) {
                alert(ui, r, "amber");
            }
        });
        ui.horizontal(|ui| {
            let what = if c.findings.is_none_or(Findings::all_new) {
                "findings"
            } else {
                "new findings"
            };
            let fresh = count(c.findings.map(Findings::fresh));
            stat_chip(ui, &fresh, what, Tone::Cyan, width);
            stat_chip(ui, &count(c.promoted), "promoted facts", Tone::Green, width);
        });
    });
}

/// `.gauge-row` of the memory-promotion gate: the share of promotions that were blocked.
fn gauge(ui: &mut Ui, p: &Palette, blocked: f64, promoted: f64) {
    let all = blocked + promoted;
    let share = if all > 0.0 { blocked / all } else { 0.0 };
    let percent = pct(share);
    let ink = color(p, load_color(share));
    ui.horizontal(|ui| {
        ui.label(RichText::new("blocked").size(11.5).color(color(p, "txt-3")));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{blocked} blocked / {promoted} ok"))
                    .monospace()
                    .size(11.5),
            );
            ui.label(
                RichText::new(format!("{percent}%"))
                    .monospace()
                    .size(11.5)
                    .strong()
                    .color(ink),
            );
            bar(ui, p, percent, ink);
        });
    });
}

/// `.gbar`: the room left, filled to `percent`.
pub(super) fn bar(ui: &mut Ui, p: &Palette, percent: u8, ink: Color32) {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter().rect_filled(bar, 7, color(p, "bg-sunk"));
    if percent > 0 {
        let w = bar.width() * f32::from(percent) / 100.0;
        let fill = egui::Rect::from_min_size(bar.min, vec2(w, bar.height()));
        ui.painter().rect_filled(fill, 7, ink);
    }
}

/// How wide a column of [`table`] is.
#[derive(Debug, Clone, Copy)]
pub(super) enum Width {
    Fixed(f32),
    /// An equal share of what is left.
    Flex,
    /// This many shares of what is left.
    Share(f32),
}

/// How the cells of a column are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cell {
    Text,
    /// In the mono font.
    Mono,
    Pill,
    /// A figure at the right edge, in this token's color.
    Figure(&'static str),
    /// `+added -removed` at the right edge, green and red.
    Diff,
}

/// A column of [`table`] (`Col`, dom.ts).
#[derive(Debug, Clone, Copy)]
pub(super) struct Col {
    key: &'static str,
    label: &'static str,
    width: Width,
    cell: Cell,
    /// The key of the row's tip for this cell.
    tip: Option<&'static str>,
}

impl Col {
    pub(super) fn new(key: &'static str, label: &'static str, width: Width) -> Self {
        Self {
            key,
            label,
            width,
            cell: Cell::Text,
            tip: None,
        }
    }

    pub(super) fn pill(key: &'static str, label: &'static str, width: f32) -> Self {
        Self::new(key, label, Width::Fixed(width)).cell(Cell::Pill)
    }

    pub(super) fn cell(self, cell: Cell) -> Self {
        Self { cell, ..self }
    }

    pub(super) fn tip(self, key: &'static str) -> Self {
        Self {
            tip: Some(key),
            ..self
        }
    }

    fn layout(&self) -> Layout {
        match self.cell {
            Cell::Figure(_) | Cell::Diff => Layout::right_to_left(Align::Center),
            Cell::Text | Cell::Mono | Cell::Pill => Layout::left_to_right(Align::Center),
        }
    }
}

const CELL_GAP: f32 = 7.0;
/// The column of the row's button.
const ACTION_W: f32 = 98.0;
/// With less than this for a text cell, the button goes under its row.
const MIN_SHARE: f32 = 56.0;

/// The width of a text cell, and of the button column (0 when it does not fit beside them).
fn widths(all: f32, cols: &[Col], action: f32) -> (f32, f32) {
    let (fixed, flex) = cols.iter().fold((0.0, 0.0), |(w, n), c| match c.width {
        Width::Fixed(x) => (w + x, n),
        Width::Flex => (w, n + 1.0),
        Width::Share(x) => (w, n + x),
    });
    let gaps = CELL_GAP * f32::from(u8::try_from(cols.len()).unwrap_or(u8::MAX));
    let share = |action: f32| (all - fixed - action - gaps) / f32::max(flex, 1.0);
    let action = if share(action) < MIN_SHARE {
        0.0
    } else {
        action
    };
    (share(action).max(24.0), action)
}

/// One line of cells, `action` points wide at the end (0 for none).
fn cells(ui: &mut Ui, cols: &[Col], action: f32, mut cell: impl FnMut(&mut Ui, Option<&Col>)) {
    let (share, action) = widths(ui.available_width(), cols, action);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = CELL_GAP;
        for c in cols {
            let w = match c.width {
                Width::Fixed(x) => x,
                Width::Flex => share,
                Width::Share(x) => share * x,
            };
            ui.allocate_ui_with_layout(vec2(w, 18.0), c.layout(), |ui| {
                ui.set_width(w);
                cell(ui, Some(c));
            });
        }
        if action > 0.0 {
            cell(ui, None);
        }
    });
}

fn header(ui: &mut Ui, p: &Palette, cols: &[Col], action: f32) {
    cells(ui, cols, action, |ui, c| {
        if let Some(c) = c {
            let t = RichText::new(c.label.to_uppercase())
                .size(10.5)
                .strong()
                .color(color(p, "txt-3"));
            cut(ui, t);
        }
    });
    rule(ui, color(p, "line-strong"));
}

pub(super) fn rule(ui: &mut Ui, ink: Color32) {
    let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(at, 0, ink);
}

/// One row; `act` draws its button, at the end or, in a narrow panel, under it.
fn record(
    ui: &mut Ui,
    p: &Palette,
    cols: &[Col],
    row: &Value,
    action: f32,
    mut act: impl FnMut(&mut Ui),
) {
    let below = action > 0.0 && widths(ui.available_width(), cols, action).1 <= 0.0;
    cells(ui, cols, action, |ui, c| {
        let Some(c) = c else {
            act(ui);
            return;
        };
        let v = text(row, c.key);
        let line = |ui: &mut Ui, v: &str, token: &str| {
            cut_label(ui, RichText::new(v).size(11.5).color(color(p, token)))
        };
        let shown = match c.cell {
            Cell::Pill => {
                if !v.is_empty() {
                    pill(ui, &v, tone(&v));
                }
                return;
            }
            Cell::Text => line(ui, &v, "txt-2"),
            Cell::Mono => cut_label(
                ui,
                RichText::new(v)
                    .monospace()
                    .size(11.5)
                    .color(color(p, "txt-2")),
            ),
            Cell::Figure(token) => line(ui, &v, token),
            Cell::Diff => {
                let (added, removed) = v.split_once(' ').unwrap_or((&v, ""));
                line(ui, removed, "red");
                line(ui, added, "green")
            }
        };
        if let Some(key) = c.tip {
            tooltip(shown, &text(row, key));
        }
    });
    if below {
        act(ui);
    }
    ui.add_space(2.0);
    rule(ui, color(p, "line-soft"));
    ui.add_space(2.0);
}

/// Read-only rows under their header.
pub(super) fn table(ui: &mut Ui, p: &Palette, cols: &[Col], rows: &[&Value], empty: &str) {
    if rows.is_empty() {
        empty_state(ui, empty);
        return;
    }
    header(ui, p, cols, 0.0);
    for row in rows {
        record(ui, p, cols, row, 0.0, |_| {});
    }
}

/// One review queue as drawn.
struct Queue<'a> {
    id: &'static str,
    title: &'static str,
    sub: &'static str,
    /// The fourth column: its key and heading.
    last: (&'static str, &'static str),
    empty: &'static str,
    active: &'a [&'a Value],
    reviewed: &'a [&'a Value],
}

/// The toast for a confirmed acknowledgement, or (`None`) for one the engine did not confirm.
fn ack_toast(confirmed: Option<Acked>) -> ToastOpts {
    match confirmed {
        Some(Acked::Findings) => ToastOpts::new(
            "Findings marked seen",
            "The chip now counts only new findings. History stays in the table.",
        ),
        Some(Acked::Many(n)) => ToastOpts::new(
            format!("{n} marked reviewed"),
            "Cleared from the active queue. Everything stays isolated and audited.",
        ),
        None => ToastOpts::new(
            "Could not mark reviewed",
            "The engine did not confirm it. Nothing changed.",
        )
        .tone(ToastTone::Danger),
        Some(Acked::One) => ToastOpts::new(
            "Marked reviewed",
            "Removed from the active queue. The artifact stays isolated; audit records are kept.",
        ),
    }
}

fn failed(ui: &mut Ui, why: &str) {
    cut(ui, RichText::new("Security state is unknown."));
    ui.add(Label::new(RichText::new(why).weak()).wrap());
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::snapshot;

    #[test]
    fn only_a_well_formed_ok_reply_is_a_snapshot() {
        let live = json!({ "quarantined": [], "approved": [], "dismissed": [] });
        assert!(snapshot(&json!({ "ok": true, "data": { "live": live } })).is_some());
        for bad in [
            json!({ "ok": false, "data": { "live": live } }),
            json!({ "data": { "live": live } }),
            json!({ "ok": true }),
            json!({ "ok": true, "data": {} }),
            json!({ "ok": true, "data": { "live": { "quarantined": [] } } }),
            json!({ "ok": true, "data": { "live": live, "quarantine": "none" } }),
            json!(Map::new()),
        ] {
            assert!(snapshot(&bad).is_none(), "{bad}");
        }
    }
}
