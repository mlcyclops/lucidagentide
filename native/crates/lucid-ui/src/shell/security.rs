// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Security panel of the inspector (`securityHtml`, app.ts): the protection note, the four
//! counters, the two review queues, the findings and the read-only audit tables, over
//! `GET /api/security` and `POST /api/security/ack`.
//!
//! Fail-closed (AGENTS.md invariant 3): a failed or malformed read shows an error and no
//! counters. The provenance tables are absent when the engine could not read its database
//! (`tools/web/data.ts`: missing, or held by the live gate); then nothing reads as zero.
//! An acknowledgement releases nothing.

use egui::{CollapsingHeader, ProgressBar, RichText, Ui};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, tooltip};
use serde_json::{Value, json};

use crate::areas::settings::fetch::{Call, Fetch, Load};
use crate::areas::settings::security::sec_review::{fresh_findings, split_reviewed};
use crate::areas::settings::security::{Tone, pill};
use crate::areas::{AreaCtx, EngineCall};

const ROUTE: &str = "/api/security";
const ACK: &str = "/api/security/ack";
/// The renderer's refresh beat (`adaptivePoll(4000, ...)`).
const POLL_SECS: f64 = 4.0;

const INTRO: &str = "Every tool call the agent makes (shell commands, file writes, and fetched or \
    imported text) is scanned for hidden-Unicode prompt injection before it runs. Anything \
    quarantined is blocked fail-closed, and content from suspicious sources cannot promote itself \
    into memory.";
const STORAGE: &str = "Where this is stored|Scans, findings, approvals and the export audit live \
    in a local DuckDB store on your machine. Nothing leaves the device. These panels are read-only \
    views over it.";
const UNAVAILABLE: &str = "Provenance data is unavailable: there is no database yet, or the gate \
    is writing to it. Counts marked ? are unknown, not zero.";

/// What an acknowledgement in flight was for, to word its toast.
#[derive(Debug, Clone, Copy)]
enum Acked {
    One,
    Many(usize),
    Findings,
}

/// The panel's state: the last reply and the action in flight.
#[derive(Debug)]
pub(super) struct SecurityPanel {
    read: Fetch,
    ack: Call,
    acked: Option<Acked>,
    next_poll: f64,
}

impl Default for SecurityPanel {
    fn default() -> Self {
        Self {
            read: Fetch::new(ROUTE),
            ack: Call::default(),
            acked: None,
            next_poll: 0.0,
        }
    }
}

/// The reply's `data`, or `None` when the reply is not a snapshot the panel can trust.
fn snapshot(v: &Value) -> Option<&Value> {
    if v.get("ok") != Some(&Value::Bool(true)) {
        return None;
    }
    let d = v.get("data")?;
    let arrays = [
        "quarantine",
        "approvals",
        "findings",
        "promotion",
        "exports",
        "runs",
    ];
    let well_formed = d.get("live")?.get("quarantined")?.is_array()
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

/// The non-empty `keys` of `row`, joined as one line.
fn line(row: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|k| text(row, k))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn number(row: &Value, key: &str) -> f64 {
    row.get(key)
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
        .unwrap_or(0.0)
}

impl SecurityPanel {
    /// Polls, lands replies and draws.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drive(ui, ctx);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Active protection").strong());
            tooltip(ui.weak("(i)"), STORAGE);
        });
        ui.label(RichText::new(INTRO).small().weak());
        ui.add_space(ui.spacing().item_spacing.y);
        match self.read.state() {
            Load::Ready(v) => {
                let v = v.clone();
                match snapshot(&v) {
                    Some(d) => self.body(ui, ctx, d),
                    None => failed(ui, "The engine sent a reply LUCID could not read."),
                }
            }
            Load::Failed(why) => failed(ui, why),
            // No spinner: it would repaint the whole window for as long as the engine takes.
            Load::Idle | Load::Loading => {
                one_line_label(ui, "Reading the current state");
            }
        }
    }

    fn drive(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        if let Some(result) = self.ack.poll() {
            let acked = self.acked.take();
            let ok = result.is_ok_and(|v| v.get("ok") == Some(&Value::Bool(true)));
            ctx.toast(ack_toast(acked.filter(|_| ok)));
            self.read.reload(ctx);
            self.next_poll = now + POLL_SECS;
        }
        // A read still in flight is never replaced, or a slow engine would answer nothing.
        if now >= self.next_poll && !self.read.pending() {
            if *self.read.state() != Load::Idle {
                self.read.reload(ctx);
            }
            self.next_poll = now + POLL_SECS;
        }
        self.read.poll(ctx);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(POLL_SECS));
    }

    fn send(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, acked: Acked, body: &Value) {
        self.acked = Some(acked);
        self.ack.send(ctx, EngineCall::post(ACK, body.to_string()));
        ui.ctx().request_repaint();
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, d: &Value) {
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
                    .find(|r| text(r, "outcome") == o)
                    .map_or(0.0, |r| number(r, "n"))
            })
        };
        let (promoted, blocked) = (outcome("promoted"), outcome("blocked"));
        let live = d["live"]["quarantined"].as_array().map_or(0, Vec::len);

        counters(
            ui,
            ctx.palette(),
            &Counts {
                held: quarantine.as_ref().map(|q| q.0.len() + live),
                live,
                waiting: approvals.as_ref().map(|a| a.0.len()),
                findings: findings.as_ref(),
                promoted,
            },
        );
        if quarantine.is_none() || approvals.is_none() || findings.is_none() {
            ui.label(RichText::new(UNAVAILABLE).color(Tone::Warn.color(ctx.palette(), ui)));
        }
        ui.add_space(ui.spacing().item_spacing.y);

        for (parts, id, title, sub, last, empty) in [
            (
                &quarantine,
                "sec.quarantine",
                "Quarantine review",
                "isolated \u{b7} fail-closed",
                "risk_score",
                "Nothing awaiting review",
            ),
            (
                &approvals,
                "sec.approvals",
                "Approval queue",
                "blocked \u{b7} awaiting a human",
                "verdict",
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
        if let (Some(promoted), Some(blocked)) = (promoted, blocked) {
            gate(ui, promoted, blocked);
        }
        audit_tables(ui, rows("exports"), rows("runs"));
    }

    fn findings(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, found: &Findings<'_>) {
        let (total, fresh) = (found.total, found.fresh());
        let all_new = found.all_new();
        let title = if fresh > 0.0 && !all_new {
            format!("Findings overview ({total} \u{b7} {fresh} new)")
        } else {
            format!("Findings overview ({total})")
        };
        section(ui, "sec.findings", &title, Fold::Closed, |ui| {
            ui.label(
                RichText::new("by type \u{b7} severity \u{b7} source")
                    .small()
                    .weak(),
            );
            if fresh > 0.0 {
                let which = if all_new {
                    "all".to_owned()
                } else {
                    fresh.to_string()
                };
                let b = ui.add_enabled_ui(!self.ack.busy(), |ui| {
                    button(ui, &format!("Mark {which} seen"))
                });
                if tooltip(
                    b.inner,
                    "Mark findings seen|Resets the chip to count only NEW findings from here on. \
                     The full history stays in this table and in the provenance DB.",
                )
                .clicked()
                {
                    self.send(ui, ctx, Acked::Findings, &json!({ "findings": true }));
                }
            }
            records(ui, found.rows, &["finding_type", "severity", "source", "n"]);
        });
    }

    fn queue(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, q: &Queue<'_>) {
        let title = format!("{} ({})", q.title, q.active.len());
        section(ui, q.id, &title, Fold::Open, |ui| {
            ui.label(RichText::new(q.sub).small().weak());
            if q.active.is_empty() {
                ui.label(RichText::new(q.empty).weak());
            }
            for row in q.active {
                let id = text(row, "artifact_id");
                card(ui, row, q.last);
                if !id.is_empty() {
                    let b = ui.add_enabled_ui(!self.ack.busy(), |ui| button(ui, "Reviewed"));
                    if tooltip(
                        b.inner,
                        "Mark reviewed|Removes this row from the active queue and the counters. \
                         Nothing is released: the artifact stays isolated and every audit record \
                         is kept.",
                    )
                    .clicked()
                    {
                        self.send(ui, ctx, Acked::One, &json!({ "ids": [id] }));
                    }
                }
                ui.add_space(ui.spacing().item_spacing.y);
            }
            if q.active.len() > 1 {
                let ids: Vec<String> = q
                    .active
                    .iter()
                    .map(|r| text(r, "artifact_id"))
                    .filter(|id| !id.is_empty())
                    .collect();
                let label = format!("Mark all {} reviewed", q.active.len());
                let b = ui.add_enabled_ui(!self.ack.busy(), |ui| button(ui, &label));
                if b.inner.clicked() && !ids.is_empty() {
                    let n = ids.len();
                    self.send(ui, ctx, Acked::Many(n), &json!({ "ids": ids }));
                }
            }
            if !q.reviewed.is_empty() {
                CollapsingHeader::new(format!("{} reviewed", q.reviewed.len()))
                    .id_salt((q.id, "reviewed"))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("still isolated \u{b7} audit kept")
                                .small()
                                .weak(),
                        );
                        for row in q.reviewed {
                            card(ui, row, q.last);
                        }
                    });
            }
        });
    }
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

/// The counters, two per row (framed pills do not wrap, and four do not fit the narrow
/// inspector), and the live-block note.
fn counters(ui: &mut Ui, p: &Palette, c: &Counts<'_>) {
    let alert = |n: Option<usize>, tone| match n {
        Some(0) => Tone::Muted,
        Some(_) => tone,
        None => Tone::Warn,
    };
    let shown = |n: Option<usize>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
    let count = |n: Option<f64>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
    ui.horizontal(|ui| {
        let live = c.live;
        let q = c.held.or((live > 0).then_some(live));
        let q_text = match (c.held, live) {
            (None, 1..) => format!("{live}+ quarantined"),
            _ => format!("{} quarantined", shown(c.held)),
        };
        pill(ui, p, alert(q, Tone::Bad), &q_text);
        pill(
            ui,
            p,
            alert(c.waiting, Tone::Warn),
            &format!("{} awaiting review", shown(c.waiting)),
        );
    });
    ui.horizontal(|ui| {
        let what = if c.findings.is_none_or(Findings::all_new) {
            "findings"
        } else {
            "new findings"
        };
        let fresh = count(c.findings.map(Findings::fresh));
        pill(ui, p, Tone::Muted, &format!("{fresh} {what}"));
        let facts = format!("{} promoted facts", count(c.promoted));
        pill(ui, p, Tone::Good, &facts);
    });
    if c.live > 0 {
        let s = if c.live == 1 { "" } else { "s" };
        let note = format!(
            "{} live block{s} this session stay blocked. Release and dismiss are not in this app \
             yet.",
            c.live
        );
        ui.label(RichText::new(note).color(Tone::Bad.color(p, ui)));
    }
}

fn gate(ui: &mut Ui, promoted: f64, blocked: f64) {
    section(
        ui,
        "sec.gate",
        "Memory-promotion gate",
        Fold::Closed,
        |ui| {
            ui.label(
                RichText::new("untrusted content cannot auto-save")
                    .small()
                    .weak(),
            );
            let all = promoted + blocked;
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "a ratio in 0..=1"
            )]
            let ratio = if all > 0.0 {
                (blocked / all) as f32
            } else {
                0.0
            };
            ui.add(ProgressBar::new(ratio));
            one_line_label(ui, &format!("{blocked} blocked / {promoted} ok"));
        },
    );
}

fn audit_tables(ui: &mut Ui, exports: Option<&[Value]>, runs: Option<&[Value]>) {
    if let Some(exports) = exports {
        section(ui, "sec.exports", "Export audit", Fold::Closed, |ui| {
            ui.label(RichText::new("what left, sanitized").small().weak());
            records(
                ui,
                exports,
                &["export_type", "sanitization_status", "reviewer"],
            );
        });
    }
    if let Some(runs) = runs {
        section(ui, "sec.runs", "Active runs", Fold::Closed, |ui| {
            ui.label(RichText::new("provenance lineage").small().weak());
            records(ui, runs, &["kind", "mode", "sandbox_profile", "status"]);
        });
    }
}

/// One review queue as drawn.
struct Queue<'a> {
    id: &'static str,
    title: &'static str,
    sub: &'static str,
    /// The fourth column: `risk_score` or `verdict`.
    last: &'static str,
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
    one_line_label(ui, "Security state is unknown.");
    ui.label(RichText::new(why).weak());
}

/// How a section starts before the user touches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    Open,
    Closed,
}

fn section(ui: &mut Ui, id: &str, title: &str, fold: Fold, body: impl FnOnce(&mut Ui)) {
    CollapsingHeader::new(title)
        .id_salt(id)
        .default_open(fold == Fold::Open)
        .show(ui, body);
}

/// One artifact row: its id, then source, trust label and the queue's own column.
fn card(ui: &mut Ui, row: &Value, last: &str) {
    ui.add(
        egui::Label::new(RichText::new(text(row, "artifact_id")).monospace())
            .truncate()
            .show_tooltip_when_elided(true),
    );
    one_line_label(ui, &line(row, &["source", "trust_label", last]));
}

/// Read-only rows, one line each.
fn records(ui: &mut Ui, rows: &[Value], keys: &[&str]) {
    if rows.is_empty() {
        ui.label(RichText::new("No records").weak());
    }
    for row in rows {
        one_line_label(ui, &line(row, keys));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::snapshot;

    #[test]
    fn only_a_well_formed_ok_reply_is_a_snapshot() {
        let live = json!({ "quarantined": [] });
        assert!(snapshot(&json!({ "ok": true, "data": { "live": live } })).is_some());
        for bad in [
            json!({ "ok": false, "data": { "live": live } }),
            json!({ "data": { "live": live } }),
            json!({ "ok": true }),
            json!({ "ok": true, "data": {} }),
            json!({ "ok": true, "data": { "live": live, "quarantine": "none" } }),
            json!(Map::new()),
        ] {
            assert!(snapshot(&bad).is_none(), "{bad}");
        }
    }
}
