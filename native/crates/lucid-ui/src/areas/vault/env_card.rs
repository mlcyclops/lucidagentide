// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Settings "Import from .env" card (`desktop/renderer/vault_env_panel.ts`) and the one-time
//! offer when a workspace with a `.env` opens. Texts come from [`super::env_view`]; every engine
//! call goes through [`AreaCtx::engine`] and lands on a later frame.
//!
//! Values: none. The engine reads and writes the file itself and answers with names, slots and
//! last-4 only; the card sends names and flags.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, Mutex};

use egui::{
    Align, Checkbox, CollapsingHeader, Color32, ComboBox, Context, CornerRadius, Frame, Label,
    Layout, Margin, RichText, Role, Sense, Shape, Stroke, TextWrapMode, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::widgets::tip_text::tip_esc;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, tooltip};
use serde_json::{Value, json};

use super::super::{AreaCtx, EngineCall, EngineError};
use super::env_view::{
    BLANK_NOW, DEFAULT_MINUTES, EnvScan, EnvScanRow, IMPORT, INTRO, MINUTES, ROTATE_BADGE, SCAN,
    SUB, TITLE, Tone, WRITE_NOW, blank_label, committed_note, confirm_label, gitignore_label,
    ignored_note, import_from, import_summary, last4_badge, no_entries, not_found, offer_desc,
    preselected, problems_note, refused_desc, scan_error, scan_from, slot_badge, state_badge,
    tracked_note, write_note, write_summary, written_desc,
};

/// The panel's text for a call that never reached the engine.
const UNREACHABLE: &str = "the engine did not answer";
/// A reply that is not a `{ok,data}` / `{ok:false,error}` envelope, or not the route's shape.
const UNREADABLE_REPLY: &str = "the engine answered with something this build cannot read";
const OFFER_TITLE: &str = "This workspace has a .env file";
const HEADER_H: f32 = 34.0;

type ApiResult = Result<Value, String>;

/// A card button; each is disabled while its own action runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Scan,
    Import,
    Write,
    Blank,
}

/// A reply landed by an engine callback, read on a later frame.
enum Landed {
    Done(Action, ApiResult),
    Offer(ApiResult),
}

type Inbox = Arc<Mutex<Vec<Landed>>>;

/// The panel's `call` reading of an engine reply.
fn api_result(r: Result<String, EngineError>) -> ApiResult {
    match r {
        Err(EngineError::NotStarted) => Err(UNREACHABLE.into()),
        Err(EngineError::Failed(why)) => Err(why),
        Ok(body) => {
            let mut v: Value = lucid_base::json::from_slice(body.as_bytes())
                .map_err(|_| UNREADABLE_REPLY.to_owned())?;
            match v.get("ok") {
                Some(Value::Bool(true)) => Ok(v["data"].take()),
                _ => Err(v
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or(UNREADABLE_REPLY)
                    .to_owned()),
            }
        }
    }
}

/// What the scan area shows.
enum Out {
    Idle,
    Scan {
        scan: EnvScan,
        ticked: Vec<bool>,
        confirmed: Vec<bool>,
    },
    Error(String),
}

/// The Settings "Import from .env" card.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI flags, one per control"
)]
pub struct EnvCard {
    open: bool,
    out: Out,
    blank: bool,
    gitignore: bool,
    minutes: u32,
    busy: HashSet<Action>,
    inbox: Inbox,
    asked: HashSet<String>,
    offer: Option<usize>,
    ectx: Option<Context>,
    rescan: bool,
    /// Counts the scans shown, to give each its own widget ids.
    scans: u64,
}

// No field holds a value; names are left out too.
impl fmt::Debug for EnvCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows = match &self.out {
            Out::Scan { scan, .. } => Some(scan.rows.len()),
            _ => None,
        };
        f.debug_struct("EnvCard")
            .field("open", &self.open)
            .field("rows", &rows)
            .field("busy", &self.busy.len())
            .field("offer", &self.offer)
            .finish_non_exhaustive()
    }
}

impl Default for EnvCard {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvCard {
    /// A collapsed card with nothing scanned yet.
    pub fn new() -> Self {
        Self {
            open: false,
            out: Out::Idle,
            blank: false,
            gitignore: false,
            minutes: DEFAULT_MINUTES,
            busy: HashSet::new(),
            inbox: Inbox::default(),
            asked: HashSet::new(),
            offer: None,
            ectx: None,
            rescan: false,
            scans: 0,
        }
    }

    /// Once per workspace this run: scan its `.env` and, when something in it would be ticked,
    /// raise the offer toast and show Review / Not now on the card. The engine always scans the
    /// current workspace; `workspace` only keys the once-only memory. `ectx` repaints when the reply lands, even
    /// before the card has drawn a frame.
    pub fn offer(&mut self, ectx: &Context, ctx: &AreaCtx<'_>, workspace: &str) {
        self.ectx = Some(ectx.clone());
        if workspace.is_empty() || !self.asked.insert(workspace.to_owned()) {
            return;
        }
        self.send(ctx, "/api/vault/env/scan", &json!({}), Landed::Offer);
    }

    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: &Value,
        wrap: impl FnOnce(ApiResult) -> Landed + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        let ectx = self.ectx.clone();
        ctx.engine().call(
            EngineCall::post(path, body.to_string()),
            Box::new(move |r| {
                if let Ok(mut q) = inbox.lock() {
                    q.push(wrap(api_result(r)));
                }
                if let Some(c) = ectx {
                    c.request_repaint();
                }
            }),
        );
    }

    fn run(&mut self, ctx: &AreaCtx<'_>, a: Action, path: &str, body: &Value) {
        if self.busy.insert(a) {
            self.send(ctx, path, body, move |res| Landed::Done(a, res));
        }
    }

    fn scan(&mut self, ctx: &AreaCtx<'_>) {
        self.run(ctx, Action::Scan, "/api/vault/env/scan", &json!({}));
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let landed = match self.inbox.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        for l in landed {
            match l {
                Landed::Offer(res) => self.land_offer(ctx, res),
                Landed::Done(a, res) => {
                    self.busy.remove(&a);
                    match a {
                        Action::Scan => {
                            self.land_scan(res);
                            if std::mem::take(&mut self.rescan) {
                                self.scan(ctx);
                            }
                        }
                        Action::Import => self.land_import(ctx, res),
                        Action::Write => land_write(ctx, res),
                        Action::Blank => land_blank(ctx, res),
                    }
                }
            }
        }
    }

    fn land_offer(&mut self, ctx: &AreaCtx<'_>, res: ApiResult) {
        let Some(scan) = res.ok().as_ref().and_then(scan_from) else {
            return;
        };
        let n = scan.rows.iter().filter(|r| preselected(r)).count();
        if !scan.exists || n == 0 {
            return;
        }
        ctx.toast(
            ToastOpts::new(OFFER_TITLE, offer_desc(n))
                .tone(ToastTone::Info)
                .timeout(15000.0),
        );
        self.offer = Some(n);
    }

    fn land_scan(&mut self, res: ApiResult) {
        self.scans += 1;
        self.out = match res.and_then(|d| scan_from(&d).ok_or_else(|| UNREADABLE_REPLY.into())) {
            Err(e) => Out::Error(scan_error(&e)),
            Ok(scan) => {
                let ticked = scan.rows.iter().map(preselected).collect();
                let confirmed = vec![false; scan.rows.len()];
                // The original re-renders the follow-ups unchecked on every scan.
                self.blank = false;
                self.gitignore = false;
                Out::Scan {
                    scan,
                    ticked,
                    confirmed,
                }
            }
        };
    }

    fn land_import(&mut self, ctx: &AreaCtx<'_>, res: ApiResult) {
        let r = match res.and_then(|d| import_from(&d).ok_or_else(|| UNREADABLE_REPLY.into())) {
            Err(e) => {
                return ctx.toast(toast(
                    "Import refused",
                    refused_desc(&e),
                    ToastTone::Danger,
                    8000.0,
                ));
            }
            Ok(r) => r,
        };
        let s = import_summary(&r);
        let tone = if s.tone == Tone::Ok {
            ToastTone::Ok
        } else {
            ToastTone::Warn
        };
        ctx.toast(toast(s.title, s.desc, tone, 8000.0));
        if r.committed == Some(true) && !r.imported.is_empty() {
            ctx.toast(toast("Rotate these secrets", "This .env file was committed to git at some point. Removing it does not clean the history, so anyone with the repository can still read the old values. Issue new keys at each provider.", ToastTone::Danger, 15000.0));
        }
        // The original always rescans after an import; a scan in flight would drop it, so it
        // runs once that one lands.
        if self.busy.contains(&Action::Scan) {
            self.rescan = true;
        } else {
            self.scan(ctx);
        }
    }

    fn import(&mut self, ctx: &AreaCtx<'_>) {
        let Out::Scan {
            scan,
            ticked,
            confirmed,
        } = &self.out
        else {
            return;
        };
        let pick = |on: &[bool]| -> Vec<String> {
            scan.rows
                .iter()
                .zip(on)
                .filter(|(r, on)| **on && r.blocked.is_none())
                .map(|(r, _)| r.name.clone())
                .collect()
        };
        let confirm_replace = pick(confirmed);
        let mut names = pick(ticked);
        for n in &confirm_replace {
            if !names.contains(n) {
                names.push(n.clone());
            }
        }
        if names.is_empty() {
            return ctx.toast(toast(
                "Nothing selected",
                "Tick the names to move into the vault.",
                ToastTone::Warn,
                3500.0,
            ));
        }
        let body = json!({ "names": names, "confirmReplace": confirm_replace, "blank": self.blank, "gitignore": self.gitignore });
        self.run(ctx, Action::Import, "/api/vault/env/import", &body);
    }

    fn header(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::click());
        let open = self.open;
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, TITLE));
        if resp.clicked() {
            self.open = !self.open;
        }
        let txt = color(ctx, "txt", ui.visuals().text_color());
        let muted = color(ctx, "txt-3", ui.visuals().weak_text_color());
        let p = ui.painter_at(rect);
        let title = p.layout_no_wrap(TITLE.into(), egui::FontId::proportional(14.0), txt);
        let title_w = title.size().x;
        let y = rect.center().y;
        p.galley(
            pos2(rect.left() + 4.0, y - title.size().y / 2.0),
            title,
            txt,
        );
        let mut job = egui::text::LayoutJob::simple_singleline(
            SUB.into(),
            egui::FontId::proportional(12.0),
            muted,
        );
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((rect.width() - title_w - 48.0).max(0.0));
        let sub = ui.fonts_mut(|f| f.layout_job(job));
        p.galley(
            pos2(rect.left() + title_w + 14.0, y - sub.size().y / 2.0),
            sub,
            muted,
        );
        let c = pos2(rect.right() - 14.0, y);
        let pts = if self.open {
            vec![
                c + vec2(-5.0, -3.0),
                c + vec2(5.0, -3.0),
                c + vec2(0.0, 4.0),
            ]
        } else {
            vec![
                c + vec2(-3.0, -5.0),
                c + vec2(4.0, 0.0),
                c + vec2(-3.0, 5.0),
            ]
        };
        p.add(Shape::convex_polygon(pts, muted, Stroke::NONE));
    }

    /// The offer's Review / Not now (the original puts them on the toast; the kit's toasts have
    /// no actions).
    fn offer_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(n) = self.offer else {
            return;
        };
        let mut pick = None;
        frame(ctx, ui, "line").show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(OFFER_TITLE).strong());
            ui.label(offer_desc(n));
            ui.horizontal(|ui| {
                if button(ui, "Review").clicked() {
                    pick = Some(true);
                }
                if button(ui, "Not now").clicked() {
                    pick = Some(false);
                }
            });
        });
        match pick {
            Some(true) => {
                self.offer = None;
                self.open = true;
                self.scan(ctx);
            }
            Some(false) => self.offer = None,
            None => {}
        }
        ui.add_space(6.0);
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let muted = color(ctx, "txt-3", ui.visuals().weak_text_color());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(INTRO[0]).color(muted));
            ui.label(RichText::new(INTRO[1]).strong().color(muted));
            ui.label(RichText::new(INTRO[2]).color(muted));
        });
        ui.add_space(6.0);
        let scan_busy = self.busy.contains(&Action::Scan);
        if ui
            .add_enabled_ui(!scan_busy, |ui| button(ui, SCAN))
            .inner
            .clicked()
        {
            self.scan(ctx);
        }
        ui.add_space(6.0);
        match &self.out {
            Out::Idle => {}
            Out::Error(e) => {
                ui.label(RichText::new(e).color(muted));
            }
            Out::Scan { .. } => self.scan_ui(ui, ctx),
        }
    }

    fn scan_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let muted = color(ctx, "txt-3", ui.visuals().weak_text_color());
        // While a scan runs, the one on screen is about to be replaced.
        let import_busy = self.busy.contains(&Action::Import) || self.busy.contains(&Action::Scan);
        let scans = self.scans;
        let Out::Scan {
            scan,
            ticked,
            confirmed,
        } = &mut self.out
        else {
            return;
        };
        let file = scan.file.clone();
        if !scan.exists {
            ui.label(RichText::new(not_found(&file)).color(muted));
            return;
        }
        if let Some(p) = problems_note(scan) {
            ui.label(RichText::new(p).color(muted));
        }
        if scan.rows.is_empty() {
            ui.label(RichText::new(no_entries(&file)).color(muted));
            return;
        }
        if let Some(c) = committed_note(scan) {
            ui.horizontal_wrapped(|ui| {
                badge(ui, ctx, ROTATE_BADGE, Tone::Danger);
                ui.label(c);
            });
        }
        if let Some(t) = tracked_note(scan) {
            ui.label(RichText::new(t).color(muted));
        }
        ui.add_space(4.0);
        for ((r, tick), conf) in scan
            .rows
            .iter()
            .zip(ticked.iter_mut())
            .zip(confirmed.iter_mut())
        {
            // Ids per scan: a press on the old list cannot release on the new one.
            ui.push_id(scans, |ui| {
                ui.push_id(&r.name, |ui| scan_row(ui, ctx, r, tick, conf));
            });
            ui.add_space(4.0);
        }
        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        let l = blank_label(&file);
        let r = ui.checkbox(&mut self.blank, l.as_str());
        tooltip(r, &tip_esc(&l));
        if scan.ignored {
            one_line_label(ui, &ignored_note(&file));
        } else {
            let l = gitignore_label(&file);
            let r = ui.checkbox(&mut self.gitignore, l.as_str());
            tooltip(r, &tip_esc(&l));
        }
        let mut go_import = false;
        ui.push_id(scans, |ui| {
            ui.add_enabled_ui(!import_busy, |ui| go_import = button(ui, IMPORT).clicked());
        });
        ui.add_space(4.0);
        let (go_write, go_blank) = write_block(ui, ctx, &file, &mut self.minutes, &self.busy);
        if go_import {
            self.import(ctx);
        }
        if go_write {
            let body = json!({ "minutes": self.minutes });
            self.run(ctx, Action::Write, "/api/vault/env/materialize", &body);
        }
        if go_blank {
            self.run(
                ctx,
                Action::Blank,
                "/api/vault/env/unmaterialize",
                &json!({}),
            );
        }
    }

    /// The card's body without its own header, for a host that draws one (the Settings
    /// "Import from .env" card).
    pub(crate) fn card_body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.ectx = Some(ui.ctx().clone());
        self.land(ctx);
        self.offer_row(ui, ctx);
        self.body(ui, ctx);
    }

    /// Lands replies while the card is not drawn.
    pub(crate) fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    /// A call is under way, so the card must outlive a Settings reopen.
    pub(crate) fn is_busy(&self) -> bool {
        super::in_flight(&self.inbox)
    }

    /// Draw the card and land replies (an offer's scan included).
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.ectx = Some(ui.ctx().clone());
        self.land(ctx);
        self.header(ui, ctx);
        self.offer_row(ui, ctx);
        if self.open {
            self.body(ui, ctx);
        }
    }
}

fn scan_row(ui: &mut Ui, ctx: &AreaCtx<'_>, r: &EnvScanRow, tick: &mut bool, conf: &mut bool) {
    frame(ctx, ui, "line").show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (state, tone) = state_badge(r);
                badge(ui, ctx, &state, tone);
                if let Some(l4) = last4_badge(r) {
                    badge(ui, ctx, &l4, Tone::None);
                }
                badge(ui, ctx, &slot_badge(r), Tone::None);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let cb = Checkbox::new(tick, RichText::new(&r.name).strong());
                    let resp = ui.add_enabled(r.blocked.is_none(), cb);
                    tooltip(resp, &tip_esc(&r.name));
                });
            });
        });
        if let Some(l) = confirm_label(r) {
            let resp = ui.checkbox(conf, l.as_str());
            tooltip(resp, &tip_esc(&l));
        }
    });
}

/// The collapsed temporary-write block; returns whether Write now and Blank now were clicked.
fn write_block(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    file: &str,
    minutes: &mut u32,
    busy: &HashSet<Action>,
) -> (bool, bool) {
    let muted = color(ctx, "txt-3", ui.visuals().weak_text_color());
    let mut go_write = false;
    let mut go_blank = false;
    CollapsingHeader::new(write_summary(file))
        .id_salt("vault-env-write")
        .default_open(false)
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
            ui.label(RichText::new(write_note(file)).color(muted));
            ui.horizontal(|ui| {
                let shown = MINUTES
                    .iter()
                    .find(|(m, _)| m == minutes)
                    .map_or("", |(_, l)| l);
                ComboBox::from_id_salt("vault-env-minutes")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (m, l) in MINUTES {
                            ui.selectable_value(minutes, m, l);
                        }
                    })
                    .response
                    .widget_info(|| {
                        let mut i = WidgetInfo::labeled(Role::ComboBox, true, "Duration");
                        i.current_text_value = Some(shown.into());
                        i
                    });
                ui.add_enabled_ui(!busy.contains(&Action::Write), |ui| {
                    go_write = button(ui, WRITE_NOW).clicked();
                });
                ui.add_enabled_ui(!busy.contains(&Action::Blank), |ui| {
                    go_blank = button(ui, BLANK_NOW).clicked();
                });
            });
        });
    (go_write, go_blank)
}

fn land_write(ctx: &AreaCtx<'_>, res: ApiResult) {
    match res {
        Err(e) => ctx.toast(toast("Not written", e, ToastTone::Danger, 8000.0)),
        Ok(d) => {
            let names = d.get("names").and_then(Value::as_array).map_or(0, Vec::len);
            let path = d.get("path").and_then(Value::as_str).unwrap_or("");
            let until = d.get("until").and_then(Value::as_f64).unwrap_or(f64::NAN);
            ctx.toast(toast(
                "Secrets written to the file",
                written_desc(names, path, until),
                ToastTone::Warn,
                8000.0,
            ));
        }
    }
}

fn land_blank(ctx: &AreaCtx<'_>, res: ApiResult) {
    match res {
        Err(e) => ctx.toast(toast("Not blanked", e, ToastTone::Danger, 8000.0)),
        Ok(d) => {
            let t = if d.get("blanked") == Some(&Value::Bool(true)) {
                toast(
                    "File blanked",
                    "The workspace secrets in the file are NAME= placeholders again.",
                    ToastTone::Ok,
                    5000.0,
                )
            } else {
                toast(
                    "Nothing to blank",
                    "The file holds no workspace secret values.",
                    ToastTone::Ok,
                    5000.0,
                )
            };
            ctx.toast(t);
        }
    }
}

fn toast(title: &str, desc: impl Into<String>, tone: ToastTone, ms: f64) -> ToastOpts {
    ToastOpts::new(title, desc).tone(tone).timeout(ms)
}

fn badge(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str, tone: Tone) {
    let token = match tone {
        Tone::Ok => "green-txt",
        Tone::None => "txt-2",
        Tone::Warn => "amber-txt",
        Tone::Danger => "red-txt",
    };
    let fg = color(ctx, token, ui.visuals().text_color());
    let bg = color(ctx, "bg-3", ui.visuals().faint_bg_color);
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).small().color(fg)).selectable(false))
        });
}

fn frame(ctx: &AreaCtx<'_>, ui: &Ui, token: &str) -> Frame {
    let line = color(
        ctx,
        token,
        ui.visuals().widgets.noninteractive.bg_stroke.color,
    );
    Frame::new()
        .stroke(Stroke::new(1.0, line))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
}

fn color(ctx: &AreaCtx<'_>, token: &str, fallback: Color32) -> Color32 {
    ctx.palette().color(token).unwrap_or(fallback)
}
