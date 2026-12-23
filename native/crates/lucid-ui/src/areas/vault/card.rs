// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Credential vault card (`desktop/renderer/vault_settings.ts`): the collapsible section, the
//! list with Rotate and Remove, and the Back up now and Restore sub-cards. Texts come from
//! [`super::view`]; every engine call goes through [`AreaCtx::engine`] and lands on a later frame.
//!
//! Values: a rotate value and the passphrases are typed into masked fields, sent once, and the
//! buffers are wiped. Nothing here receives a value back: the list is metadata, the backup reply
//! is ciphertext, the restore reply is counts.

use std::fmt;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{
    Align, Color32, Context, CornerRadius, Frame, Key, Label, Layout, Margin, Rect, RichText, Role,
    ScrollArea, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::widgets::tip_text::tip_esc;
use lucid_ui_kit::widgets::{
    Popover, ToastOpts, ToastTone, button, one_line_label, secret_field, tooltip,
};

use super::super::{
    Area, AreaCtx, AreaId, DialogTicket, Engine, EngineCall, EngineError, FileDialog,
    FileDialogResult, FileFilter,
};
use super::dest_card::DestCard;
use super::env_card::EnvCard;
use super::intake::RequestDialog;
use super::view::{
    EMPTY, UNREADABLE_LIST, VaultList, VaultMeta, backup_desc, dates_line, kind_label, last4_badge,
    list_from, load_error, passphrase_strength, remove_desc, restore_summary, rotate_error_desc,
    rotated_desc, section_sub, source_label, status_note, strength_line, where_used,
};
use serde_json::{Value, json};

/// Larger than any real backup; the engine enforces its own cap too.
const MAX_BACKUP_BYTES: u64 = 16 * 1024 * 1024;
/// The `vaultApi` text for a call that never reached the engine.
const UNREACHABLE: &str = "the engine could not be reached";
/// A reply that is not a `{ok,data}` / `{ok:false,error}` envelope (the original names the HTTP
/// status here, which an [`Engine`] reply does not carry).
const UNREADABLE_REPLY: &str = "the engine answered with something this build cannot read";
const ROTATE_TIP: &str = "Rotate|Replace the stored value in place. The reference stays the same, so everything using it keeps working.";
const REMOVE_TIP: &str = "Remove|Delete this secret from the vault. Anything that uses it stops working until it is entered again.";
const LAST4_TIP: &str = "Last 4|Only the last four characters are ever shown.";
const HEADER_H: f32 = 34.0;
/// Space between two Settings cards of the area.
const SECTION_GAP: f32 = 12.0;
/// The header's sub line before the list arrives (`app.ts` `setSkel`): no count yet.
const LOADING_SUB: &str = "names only \u{b7} encrypted backup";

/// A route's outcome: the envelope's `data`, or the engine's refusal words.
type ApiResult = Result<Value, String>;

/// A reply landed by an engine callback, read on a later frame.
enum Landed {
    List { force: Refresh, res: ApiResult },
    Rotate { reference: String, res: ApiResult },
    Remove { reference: String, res: ApiResult },
    Backup(ApiResult),
    Restore(ApiResult),
}

/// Whether a list refresh may replace a form the user is typing in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
    /// A background refresh: skipped while the user is busy.
    Background,
    /// The card's own refresh after a change.
    Force,
}

type Inbox = Arc<Mutex<Vec<Landed>>>;

/// The `vaultApi` reading of an engine reply.
fn api_result(r: Result<String, EngineError>) -> ApiResult {
    match r {
        Err(EngineError::NotStarted) => Err(UNREACHABLE.into()),
        Err(EngineError::Failed(why)) => Err(why),
        Ok(body) => {
            let mut v: Value = lucid_base::json::from_slice(body.as_bytes())
                .map_err(|_| UNREADABLE_REPLY.to_owned())?;
            match (v.get("ok"), v.get("data")) {
                (Some(Value::Bool(true)), Some(_)) => Ok(v["data"].take()),
                _ => Err(str_at(&v, "error").unwrap_or(UNREADABLE_REPLY).to_owned()),
            }
        }
    }
}

fn str_at<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// A finite number member, as `typeof x === "number"` on parsed JSON.
fn num_at(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite())
}

/// Overwrite a buffer that held a typed value, then leave it empty.
fn wipe(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

/// What the list shows.
enum Load {
    Loading,
    List(VaultList),
    Error(String),
}

/// The open rotate popover.
struct Rotate {
    reference: String,
    value: String,
    open: bool,
    anchor: Rect,
    focus: bool,
    busy: bool,
}

/// The vault area: the Credential vault card.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI flags, one per control"
)]
pub struct VaultArea {
    open: bool,
    started: bool,
    load: Load,
    inbox: Inbox,
    rotate: Option<Rotate>,
    confirm_remove: Option<String>,
    bk_pass: String,
    bk_pass2: String,
    /// The save dialog under way, and the entry count its backup holds.
    bk_save: Option<(DialogTicket, f64)>,
    bk_busy: bool,
    /// The "Choose file" dialog under way.
    rs_pick: Option<DialogTicket>,
    rs_path: Option<PathBuf>,
    rs_pass: String,
    rs_result: String,
    rs_pending: Option<String>,
    rs_busy: bool,
    env: EnvCard,
    dest: DestCard,
    requests: RequestDialog,
    /// The egui context of the last frame drawn, for replies that land while hidden.
    ectx: Option<Context>,
    /// The pass the area last drew in; a gap means it was opened again.
    drawn_pass: Option<u64>,
}

// Field contents never print: a typed value or passphrase must not reach a log.
impl fmt::Debug for VaultArea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = match &self.load {
            Load::List(l) => Some(l.entries.len()),
            _ => None,
        };
        f.debug_struct("VaultArea")
            .field("open", &self.open)
            .field("entries", &entries)
            .field("rotating", &self.rotate.is_some())
            .field("confirming_remove", &self.confirm_remove.is_some())
            .field("backup_busy", &self.bk_busy)
            .field("restore_busy", &self.rs_busy)
            .field("env", &self.env)
            .field("dest", &self.dest)
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}

impl Default for VaultArea {
    fn default() -> Self {
        Self::new()
    }
}

impl VaultArea {
    /// A collapsed card that loads the list on its first frame.
    pub fn new() -> Self {
        Self {
            open: false,
            started: false,
            load: Load::Loading,
            inbox: Inbox::default(),
            rotate: None,
            confirm_remove: None,
            bk_pass: String::new(),
            bk_pass2: String::new(),
            bk_save: None,
            bk_busy: false,
            rs_pick: None,
            rs_path: None,
            rs_pass: String::new(),
            rs_result: String::new(),
            rs_pending: None,
            rs_busy: false,
            env: EnvCard::new(),
            dest: DestCard::new(),
            requests: RequestDialog::new(),
            ectx: None,
            drawn_pass: None,
        }
    }

    /// Offers once per workspace to move its `.env` into the vault (the Import from .env card's
    /// one-time offer); call it when a workspace opens.
    pub fn offer_env_import(&mut self, ectx: &egui::Context, ctx: &AreaCtx<'_>, workspace: &str) {
        self.env.offer(ectx, ctx, workspace);
    }

    /// Open or collapse the card (the Settings overlay keeps the user's choice).
    #[expect(clippy::fn_params_excessive_bools, reason = "a plain setter")]
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// A load that failed (the engine was not up yet) is tried again when the card is opened.
    pub(crate) fn retry_failed_load(&mut self, ectx: &Context, engine: &dyn Engine) {
        if matches!(self.load, Load::Error(_)) {
            self.load = Load::Loading;
            self.load_list(ectx, engine, Refresh::Force);
        }
    }

    /// Re-read the list in the background. A background refresh never wipes a passphrase or a
    /// chosen file the user is in the middle of; the card's own refreshes after a change force it.
    pub fn refresh(&self, ectx: &Context, engine: &dyn Engine) {
        self.load_list(ectx, engine, Refresh::Background);
    }

    fn load_list(&self, ectx: &Context, engine: &dyn Engine, force: Refresh) {
        self.send(
            ectx,
            engine,
            EngineCall::get("/api/vault/list"),
            move |res| Landed::List { force, res },
        );
    }

    fn send(
        &self,
        ectx: &Context,
        engine: &dyn Engine,
        call: EngineCall,
        wrap: impl FnOnce(ApiResult) -> Landed + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        let ectx = ectx.clone();
        engine.call(
            call,
            Box::new(move |r| {
                if let Ok(mut q) = inbox.lock() {
                    q.push(wrap(api_result(r)));
                }
                ectx.request_repaint();
            }),
        );
    }

    /// `hydrateVaultSettings`'s busy test.
    fn busy(&self) -> bool {
        self.rs_path.is_some()
            || !self.bk_pass.is_empty()
            || !self.bk_pass2.is_empty()
            || !self.rs_pass.is_empty()
    }

    fn land(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        let landed = match self.inbox.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        for l in landed {
            match l {
                Landed::List { force, res } => self.land_list(force, res),
                Landed::Rotate { reference, res } => self.land_rotate(ectx, actx, &reference, res),
                Landed::Remove { reference, res } => match res {
                    Err(e) => actx.toast(danger("Not removed", e, 5200.0)),
                    Ok(d) => {
                        let deleted = d.get("deleted") == Some(&Value::Bool(true));
                        let (tone, title) = if deleted {
                            (ToastTone::Ok, "Secret removed")
                        } else {
                            (ToastTone::Info, "Already gone")
                        };
                        actx.toast(ToastOpts::new(title, reference).tone(tone).timeout(3200.0));
                        self.load_list(ectx, actx.engine(), Refresh::Force);
                    }
                },
                Landed::Backup(res) => self.land_backup(actx, res),
                Landed::Restore(res) => {
                    self.rs_busy = false;
                    match res {
                        Err(e) => {
                            self.rs_result = "Nothing was restored.".into();
                            actx.toast(danger("Nothing restored", e, 6000.0));
                        }
                        Ok(d) => {
                            let n = |k: &str| num_at(&d, k).unwrap_or(0.0);
                            let summary = restore_summary(n("added"), n("updated"), n("skipped"));
                            actx.toast(
                                ToastOpts::new("Vault restored", summary.clone())
                                    .tone(ToastTone::Ok)
                                    .timeout(6000.0),
                            );
                            self.rs_pending = Some(summary);
                            self.load_list(ectx, actx.engine(), Refresh::Force);
                        }
                    }
                }
            }
        }
    }

    fn land_list(&mut self, force: Refresh, res: ApiResult) {
        if self.busy() && force == Refresh::Background {
            return;
        }
        self.load = match res {
            Err(e) => Load::Error(load_error(&e)),
            Ok(d) => list_from(&d).map_or_else(|| Load::Error(UNREADABLE_LIST.into()), Load::List),
        };
        // The section is drawn fresh: its fields start empty, as the original's re-render.
        wipe(&mut self.bk_pass);
        wipe(&mut self.bk_pass2);
        wipe(&mut self.rs_pass);
        self.rs_path = None;
        self.rs_result = self.rs_pending.take().unwrap_or_default();
        if let (Some(r), Load::List(l)) = (&self.confirm_remove, &self.load)
            && !l.entries.iter().any(|e| &e.reference == r)
        {
            self.confirm_remove = None;
        }
    }

    fn land_rotate(&mut self, ectx: &Context, actx: &AreaCtx<'_>, reference: &str, res: ApiResult) {
        let current = self.rotate.as_mut().filter(|r| r.reference == reference);
        match res {
            Err(e) => {
                if let Some(r) = current {
                    r.busy = false;
                    r.focus = true;
                }
                actx.toast(danger("Rotation failed", rotate_error_desc(&e), 5200.0));
            }
            Ok(d) => {
                if current.is_some() {
                    self.close_rotate();
                }
                let last4 = str_at(&d, "last4").unwrap_or("");
                actx.toast(
                    ToastOpts::new("Secret rotated", rotated_desc(last4))
                        .tone(ToastTone::Ok)
                        .timeout(3600.0),
                );
                self.load_list(ectx, actx.engine(), Refresh::Force);
            }
        }
    }

    fn land_backup(&mut self, actx: &AreaCtx<'_>, res: ApiResult) {
        let d = match res {
            Err(e) => {
                self.bk_busy = false;
                return actx.toast(danger("Backup not made", e, 5200.0));
            }
            Ok(d) => d,
        };
        let file = str_at(&d, "file").unwrap_or("");
        if file.is_empty() {
            self.bk_busy = false;
            return actx.toast(danger(
                "Backup not made",
                "The engine answered without a backup file.",
                5200.0,
            ));
        }
        let count = num_at(&d, "count").unwrap_or(0.0);
        // The button stays busy until the save dialog ends (`saveBackup`).
        let ticket = actx.file_dialog(FileDialog::SaveText {
            title: "Save the encrypted vault backup".into(),
            default_name: str_at(&d, "filename")
                .unwrap_or("lucid-vault.lucidvault")
                .to_owned(),
            filters: vec![FileFilter::new("LUCID vault backup", ["lucidvault"])],
            text: file.to_owned(),
        });
        self.bk_save = Some((ticket, count));
    }

    fn land_dialogs(&mut self, actx: &AreaCtx<'_>) {
        if let Some((ticket, count)) = self.bk_save
            && let Some(r) = actx.dialog_result(ticket)
        {
            self.bk_save = None;
            self.bk_busy = false;
            match r {
                // Cleared only once the file is written: after a failure the user presses again.
                FileDialogResult::Picked(p) => {
                    wipe(&mut self.bk_pass);
                    wipe(&mut self.bk_pass2);
                    actx.toast(
                        ToastOpts::new(
                            "Vault backed up",
                            backup_desc(count, &p.display().to_string()),
                        )
                        .tone(ToastTone::Ok)
                        .timeout(5200.0),
                    );
                }
                FileDialogResult::Cancelled => actx.toast(
                    ToastOpts::new("Backup not saved", "The save dialog was canceled.")
                        .tone(ToastTone::Info)
                        .timeout(3200.0),
                ),
                FileDialogResult::Failed(e) => {
                    actx.toast(danger("Backup not saved", e, 5200.0));
                }
            }
        }
        if let Some(ticket) = self.rs_pick
            && let Some(r) = actx.dialog_result(ticket)
        {
            self.rs_pick = None;
            match r {
                FileDialogResult::Picked(p) => self.rs_path = Some(p),
                FileDialogResult::Cancelled => {}
                FileDialogResult::Failed(e) => {
                    actx.toast(danger("No file chosen", e, 5200.0));
                }
            }
        }
    }

    fn close_rotate(&mut self) {
        if let Some(mut r) = self.rotate.take() {
            wipe(&mut r.value);
        }
    }

    fn submit_rotate(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        let Some(rot) = self.rotate.as_mut() else {
            return;
        };
        if rot.busy {
            return;
        }
        if rot.value.is_empty() {
            actx.toast(
                ToastOpts::new("Paste a value", "Enter the new secret to rotate.").timeout(3000.0),
            );
            return;
        }
        let body = json!({ "ref": rot.reference, "value": rot.value }).to_string();
        wipe(&mut rot.value);
        rot.busy = true;
        let reference = rot.reference.clone();
        let call = EngineCall::post("/api/vault/rotate", body);
        self.send(ectx, actx.engine(), call, move |res| Landed::Rotate {
            reference,
            res,
        });
    }

    fn backup(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        if self.bk_pass != self.bk_pass2 {
            return actx.toast(warn(
                "Passphrases differ",
                "Type the same passphrase in both boxes.",
                3600.0,
            ));
        }
        if passphrase_strength(&self.bk_pass).0 == 0 {
            return actx.toast(warn(
                "Passphrase too short",
                "Use at least 10 characters; a few unrelated words work well.",
                4200.0,
            ));
        }
        self.bk_busy = true;
        let body = json!({ "passphrase": self.bk_pass }).to_string();
        self.send(
            ectx,
            actx.engine(),
            EngineCall::post("/api/vault/backup", body),
            Landed::Backup,
        );
    }

    fn restore(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        let Some(path) = self.rs_path.as_deref() else {
            return actx.toast(warn(
                "Choose a backup file",
                "Pick the .lucidvault file to restore.",
                3200.0,
            ));
        };
        if self.rs_pass.is_empty() {
            return actx.toast(warn(
                "Enter the passphrase",
                "Type the passphrase the backup was made with.",
                3200.0,
            ));
        }
        let text = match read_backup(path) {
            Ok(Some(t)) => t,
            Ok(None) => {
                return actx.toast(danger(
                    "Not a vault backup",
                    "That file is far larger than any LUCID vault backup.",
                    4200.0,
                ));
            }
            Err(e) => {
                wipe(&mut self.rs_pass);
                self.rs_result = "Nothing was restored.".into();
                return actx.toast(danger("Nothing restored", e.to_string(), 6000.0));
            }
        };
        let body = json!({ "passphrase": self.rs_pass, "file": text }).to_string();
        wipe(&mut self.rs_pass);
        self.rs_busy = true;
        self.send(
            ectx,
            actx.engine(),
            EngineCall::post("/api/vault/restore", body),
            Landed::Restore,
        );
    }

    fn header(&mut self, ui: &mut Ui, actx: &AreaCtx<'_>) {
        let sub = match &self.load {
            Load::List(l) => section_sub(l.entries.len()),
            Load::Error(_) => section_sub(0),
            Load::Loading => LOADING_SUB.into(),
        };
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::click());
        let open = self.open;
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, "Credential vault"));
        if resp.clicked() {
            self.open = !self.open;
            if self.open {
                self.retry_failed_load(ui.ctx(), actx.engine());
            }
        }
        let txt = color(actx, "txt", ui.visuals().text_color());
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
        let p = ui.painter_at(rect);
        let title = p.layout_no_wrap(
            "Credential vault".into(),
            egui::FontId::proportional(14.0),
            txt,
        );
        let title_w = title.size().x;
        let y = rect.center().y;
        p.galley(
            pos2(rect.left() + 4.0, y - title.size().y / 2.0),
            title,
            txt,
        );
        let mut job =
            egui::text::LayoutJob::simple_singleline(sub, egui::FontId::proportional(12.0), muted);
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((rect.width() - title_w - 48.0).max(0.0));
        let sub = ui.fonts_mut(|f| f.layout_job(job));
        p.galley(
            pos2(rect.left() + title_w + 14.0, y - sub.size().y / 2.0),
            sub,
            muted,
        );
        // The chevron: right when collapsed, down when open.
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

    fn body(&mut self, ui: &mut Ui, ectx: &Context, actx: &AreaCtx<'_>) {
        let red = color(actx, "red-txt", ui.visuals().error_fg_color);
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
        let list = match &self.load {
            Load::Loading => {
                one_line_label(ui, "Loading the vault");
                return;
            }
            Load::Error(e) => {
                ui.label(RichText::new(e).color(red));
                return;
            }
            Load::List(l) => l,
        };
        let note = status_note(&list.status);
        if list.status.state == "ok" {
            ui.label(RichText::new(note).color(muted));
        } else {
            ui.label(RichText::new(note).color(red));
        }
        ui.add_space(6.0);
        let mut rotate_hit: Option<(String, Rect)> = None;
        let mut remove_hit: Option<String> = None;
        let mut anchor: Option<Rect> = None;
        let mut confirm: Option<bool> = None;
        if list.entries.is_empty() {
            ui.label(RichText::new(EMPTY).color(muted));
        }
        for m in &list.entries {
            let out = row(ui, actx, m, self.confirm_remove.as_deref());
            if out.rotate {
                rotate_hit = Some((m.reference.clone(), out.rotate_rect));
            }
            if self
                .rotate
                .as_ref()
                .is_some_and(|r| r.reference == m.reference)
            {
                anchor = Some(out.rotate_rect);
            }
            if out.remove {
                remove_hit = Some(m.reference.clone());
            }
            if out.confirm.is_some() {
                confirm = out.confirm;
            }
            ui.add_space(6.0);
        }
        if let (Some(a), Some(r)) = (anchor, self.rotate.as_mut()) {
            r.anchor = a;
        }
        if let Some((reference, rect)) = rotate_hit {
            self.close_rotate();
            self.rotate = Some(Rotate {
                reference,
                value: String::new(),
                open: true,
                anchor: rect,
                focus: true,
                busy: false,
            });
        }
        if let Some(r) = remove_hit {
            self.confirm_remove = Some(r);
        }
        match confirm {
            Some(true) => {
                if let Some(reference) = self.confirm_remove.take() {
                    let body = json!({ "ref": reference }).to_string();
                    self.send(
                        ectx,
                        actx.engine(),
                        EngineCall::post("/api/vault/delete", body),
                        move |res| Landed::Remove { reference, res },
                    );
                }
            }
            Some(false) => self.confirm_remove = None,
            None => {}
        }
        self.backup_card(ui, ectx, actx);
        ui.add_space(6.0);
        self.restore_card(ui, ectx, actx);
    }

    fn backup_card(&mut self, ui: &mut Ui, ectx: &Context, actx: &AreaCtx<'_>) {
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
        let mut go = false;
        tools_frame(actx, ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new("Back up now").strong());
            labeled(ui, "Backup passphrase (10+ characters)", |ui| {
                secret_field(ui, &mut self.bk_pass, "Backup passphrase");
            });
            labeled(ui, "Type the passphrase again", |ui| {
                secret_field(ui, &mut self.bk_pass2, "Confirm backup passphrase");
            });
            let (score, line) = strength_line(&self.bk_pass, &self.bk_pass2);
            if !line.is_empty() {
                let tone = match score {
                    0 | 1 => color(actx, "red-txt", ui.visuals().error_fg_color),
                    2 => color(actx, "amber-txt", ui.visuals().warn_fg_color),
                    _ => color(actx, "green-txt", ui.visuals().text_color()),
                };
                ui.add(Label::new(RichText::new(line).color(tone)).truncate());
            }
            ui.add_enabled_ui(!self.bk_busy, |ui| go = button(ui, "Back up now").clicked());
            ui.label(RichText::new("Makes an encrypted .lucidvault file (AES-256-GCM, key from your passphrase by PBKDF2-HMAC-SHA256, 600,000 rounds). Keep the passphrase somewhere safe: without it the file cannot be opened, and LUCID cannot recover it.").color(muted));
        });
        if go {
            self.backup(ectx, actx);
        }
    }

    fn restore_card(&mut self, ui: &mut Ui, ectx: &Context, actx: &AreaCtx<'_>) {
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
        let mut go = false;
        tools_frame(actx, ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new("Restore").strong());
            let idle = self.rs_pick.is_none();
            if ui.add_enabled_ui(idle, |ui| button(ui, "Choose file")).inner.clicked() {
                self.rs_pick = Some(actx.file_dialog(FileDialog::PickFile {
                    title: "Choose a backup file".into(),
                    filters: vec![FileFilter::new("LUCID vault backup", ["lucidvault", "json"])],
                }));
            }
            let name = self
                .rs_path
                .as_deref()
                .and_then(Path::file_name)
                .map_or_else(|| "No file chosen".into(), |n| n.to_string_lossy());
            one_line_label(ui, &name);
            labeled(ui, "The backup's passphrase", |ui| {
                secret_field(ui, &mut self.rs_pass, "Restore passphrase");
            });
            ui.add_enabled_ui(!self.rs_busy, |ui| go = button(ui, "Restore").clicked());
            if !self.rs_result.is_empty() {
                one_line_label(ui, &self.rs_result);
            }
            ui.label(RichText::new("Newer wins: an entry missing here is added, one the backup holds a newer copy of is updated, anything else is kept as is. A wrong passphrase or an altered file restores nothing.").color(muted));
        });
        if go {
            self.restore(ectx, actx);
        }
    }

    fn rotate_popover(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        let muted = color(actx, "txt-3", ectx.global_style().visuals.weak_text_color());
        let Some(rot) = self.rotate.as_mut() else {
            return;
        };
        let mut submit = false;
        let Rotate {
            reference,
            value,
            open,
            anchor,
            focus,
            busy,
        } = rot;
        Popover::new("vault-rotate").show(ectx, *anchor, open, |ui| {
            ui.set_max_width(320.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new("Rotate secret").strong());
            let r = ui.add(Label::new(reference.as_str()).truncate());
            tooltip(r, &tip_esc(reference));
            let field = secret_field(ui, value, "Paste the new value");
            // The key press that opened the popover is still "pressed" on this first frame.
            let first = std::mem::take(focus);
            if first {
                field.request_focus();
            }
            let rotate = ui.add_enabled_ui(!*busy, |ui| button(ui, "Rotate")).inner;
            submit |= rotate.clicked();
            // Enter anywhere in the card (its field or its button) submits.
            if !first
                && (field.has_focus() || field.lost_focus() || rotate.has_focus())
                && ui.input(|i| i.key_pressed(Key::Enter))
            {
                submit = true;
            }
            ui.label(RichText::new("Replaced in place under the same reference. If the vault cannot store it, the old value stays (fail-closed).").color(muted));
        });
        if !rot.open {
            self.close_rotate();
        } else if submit {
            self.submit_rotate(ectx, actx);
        }
    }
}

impl VaultArea {
    /// Lands replies and dialog results, and loads the list on the first frame.
    fn pump(&mut self, ectx: &Context, ctx: &AreaCtx<'_>) {
        if self.ectx.is_none() {
            self.ectx = Some(ectx.clone());
        }
        self.land(ectx, ctx);
        self.land_dialogs(ctx);
        if !self.started {
            self.started = true;
            self.load_list(ectx, ctx.engine(), Refresh::Background);
        }
    }

    /// The card's body without its own header or scroll area, for a host that draws both (the
    /// Settings "Credential vault" card).
    pub(crate) fn card_body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let ectx = ui.ctx().clone();
        self.pump(&ectx, ctx);
        self.body(ui, &ectx, ctx);
        self.rotate_popover(&ectx, ctx);
    }

    /// The header's sub line once the list has arrived.
    pub(crate) fn header_sub(&self) -> Option<String> {
        match &self.load {
            Load::List(l) => Some(section_sub(l.entries.len())),
            Load::Error(_) => Some(section_sub(0)),
            Load::Loading => None,
        }
    }

    /// A call or a file dialog is under way, so the card must outlive a Settings reopen.
    pub(crate) fn is_busy(&self) -> bool {
        self.bk_save.is_some() || self.rs_pick.is_some() || super::in_flight(&self.inbox)
    }
}

impl Area for VaultArea {
    fn id(&self) -> AreaId {
        AreaId::Vault
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(ectx) = self.ectx.clone() {
            self.land(&ectx, ctx);
            self.land_dialogs(ctx);
        }
        self.dest.background(ctx);
        self.env.background(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let ectx = ui.ctx().clone();
        // Settings draws its own vault card, so a secret may have changed while this was hidden.
        let pass = ectx.cumulative_pass_nr();
        if self.drawn_pass.is_some_and(|last| pass > last + 1) {
            self.retry_failed_load(&ectx, ctx.engine());
            self.refresh(&ectx, ctx.engine());
        }
        self.drawn_pass = Some(pass);
        self.pump(&ectx, ctx);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.header(ui, ctx);
            if self.open {
                self.body(ui, &ectx, ctx);
            }
            ui.add_space(SECTION_GAP);
            self.env.ui(ui, ctx);
            ui.add_space(SECTION_GAP);
            self.dest.ui(ui, ctx);
        });
        self.rotate_popover(&ectx, ctx);
        self.requests.ui(ui, ctx);
    }
}

/// What a row's buttons asked for this frame.
struct RowOut {
    rotate: bool,
    rotate_rect: Rect,
    remove: bool,
    /// `Some(true)` confirmed removal, `Some(false)` canceled it.
    confirm: Option<bool>,
}

fn row(ui: &mut Ui, actx: &AreaCtx<'_>, m: &VaultMeta, confirming: Option<&str>) -> RowOut {
    let line = color(
        actx,
        "line",
        ui.visuals().widgets.noninteractive.bg_stroke.color,
    );
    let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
    Frame::new()
        .stroke(Stroke::new(1.0, line))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let label = if m.label.is_empty() {
                &m.reference
            } else {
                &m.label
            };
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    badge(ui, actx, source_label(&m.source), "txt-2");
                    if let Some(l4) = &m.last4 {
                        let r = badge(ui, actx, &last4_badge(l4), "txt-2");
                        tooltip(r, LAST4_TIP);
                    }
                    badge(ui, actx, kind_label(&m.kind), "green-txt");
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let r = ui.add(Label::new(RichText::new(label).strong()).truncate());
                        tooltip(r, &tip_esc(label));
                    });
                });
            });
            let r =
                ui.add(Label::new(RichText::new(&m.reference).monospace().color(muted)).truncate());
            tooltip(r, &tip_esc(&m.reference));
            one_line_label(ui, &where_used(m));
            one_line_label(ui, &dates_line(m));
            let mut out = RowOut {
                rotate: false,
                rotate_rect: Rect::NOTHING,
                remove: false,
                confirm: None,
            };
            ui.horizontal(|ui| {
                let r = tooltip(button(ui, "Rotate"), ROTATE_TIP);
                out.rotate = r.clicked();
                out.rotate_rect = r.rect;
                out.remove = tooltip(button(ui, "Remove"), REMOVE_TIP).clicked();
            });
            if confirming == Some(m.reference.as_str()) {
                out.confirm = confirm_row(ui, actx, &m.reference);
            }
            out
        })
        .inner
}

/// The inline remove confirmation (the original is a toast with Cancel and Remove actions; the
/// kit's toasts have no actions).
fn confirm_row(ui: &mut Ui, actx: &AreaCtx<'_>, reference: &str) -> Option<bool> {
    let amber = color(actx, "amber", ui.visuals().warn_fg_color);
    let red = color(actx, "red-txt", ui.visuals().error_fg_color);
    Frame::new()
        .stroke(Stroke::new(1.0, amber))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Remove this secret?").strong());
            ui.label(remove_desc(reference));
            ui.horizontal(|ui| {
                if button(ui, "Cancel").clicked() {
                    return Some(false);
                }
                let r = ui.add(
                    egui::Button::new(RichText::new("Remove").color(red)).min_size(vec2(0.0, 28.0)),
                );
                r.clicked().then_some(true)
            })
            .inner
        })
        .inner
}

fn badge(ui: &mut Ui, actx: &AreaCtx<'_>, text: &str, token: &str) -> egui::Response {
    let fg = color(actx, token, ui.visuals().text_color());
    let bg = color(actx, "bg-3", ui.visuals().faint_bg_color);
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).small().color(fg)).selectable(false))
        })
        .inner
}

/// Width of the label column beside a form field (the original's placeholders).
const FIELD_LABEL_W: f32 = 240.0;

/// A field with its one-line label in a fixed column on the left.
fn labeled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui(vec2(FIELD_LABEL_W, 28.0), |ui| {
            ui.set_min_width(FIELD_LABEL_W);
            one_line_label(ui, label);
        });
        add(ui);
    });
}

fn tools_frame(actx: &AreaCtx<'_>, ui: &Ui) -> Frame {
    let line = color(
        actx,
        "line",
        ui.visuals().widgets.noninteractive.bg_stroke.color,
    );
    Frame::new()
        .stroke(Stroke::new(1.0, line))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
}

fn color(actx: &AreaCtx<'_>, token: &str, fallback: Color32) -> Color32 {
    actx.palette().color(token).unwrap_or(fallback)
}

fn danger(title: &str, desc: impl Into<String>, ms: f64) -> ToastOpts {
    ToastOpts::new(title, desc)
        .tone(ToastTone::Danger)
        .timeout(ms)
}

fn warn(title: &str, desc: &str, ms: f64) -> ToastOpts {
    ToastOpts::new(title, desc)
        .tone(ToastTone::Warn)
        .timeout(ms)
}

/// Read a backup to restore: a regular file of at most [`MAX_BACKUP_BYTES`]; `Ok(None)` when it
/// is larger. A FIFO or device is refused before it is opened, so a read never blocks on one.
fn read_backup(path: &Path) -> std::io::Result<Option<String>> {
    let not_file = || std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file");
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_file());
    }
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_file());
    }
    if meta.len() > MAX_BACKUP_BYTES {
        return Ok(None);
    }
    let mut text = String::new();
    file.take(MAX_BACKUP_BYTES + 1).read_to_string(&mut text)?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_BACKUP_BYTES {
        return Ok(None);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_reading() {
        assert_eq!(
            api_result(Err(EngineError::NotStarted)),
            Err(UNREACHABLE.into())
        );
        assert_eq!(
            api_result(Ok(r#"{"ok":false,"error":"not-found"}"#.into())),
            Err("not-found".into())
        );
        assert_eq!(
            api_result(Ok(r#"{"ok":true,"data":{"deleted":true}}"#.into()))
                .map(|d| d.get("deleted").cloned()),
            Ok(Some(Value::Bool(true)))
        );
        assert_eq!(
            api_result(Ok("<html>".into())),
            Err(UNREADABLE_REPLY.into())
        );
    }
}
