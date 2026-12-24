// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The dialog the agent's `request_secret` tool opens (`desktop/renderer/secret_intake.ts`).
//! Steps: enter (masked field, show/hide, key file, "Use a text file instead") -> optional wait
//! (the text-file fallback) -> "Do you keep another secrets manager or vault?" -> done.
//!
//! The value goes from the masked field to `/api/secret/submit` and nowhere else: the buffer is
//! wiped when the request is sent and when the dialog closes. Requests come from the engine's
//! pending list only (fetched on the first frame, every [`POLL_SECS`] while a turn runs or the dialog is
//! open, and every [`REST_SECS`] else), one dialog at a time.

use std::fmt;
use std::sync::{Arc, Mutex};

use egui::{
    Color32, ComboBox, Context, Frame, Id, Key, Label, Margin, Modal, RichText, Role, Sense, Shape,
    TextEdit, Ui, WidgetInfo, epaint::QuadraticBezierShape, vec2,
};
use lucid_ui_kit::widgets::tip_text::tip_esc;
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, field_id, one_line_label, secret_field, text_field, tooltip,
};
use serde_json::{Map, Value, json};

use super::super::seen::Seen;
use super::super::{AreaCtx, Engine, EngineCall, EngineError};
use super::intake_view::{
    ANSWER_NOT_SAVED, AZURE_AUTHS, AZURE_CLOUDS, ENDED_DESC, ENDED_TITLE, ENTERPRISE_NOTE,
    FALLBACK_UNPREPARED, FILE_HOW, MANAGER_ANSWERS, MANAGER_QUESTION, POLL_SECS, REST_SECS,
    RequestView, StoredView, TITLE, UNREACHABLE, asks_text, editor_label, error_text, fallback_how,
    fallback_refused, help_line, pending_from, replace_text, stored_from, stored_text,
    unconfirmed_text, wait_text, where_text,
};
use crate::shell::signals::turn_runs;

const MAC: bool = cfg!(target_os = "macos");
/// What `editorLabel` reads from the user agent: only "windows" matters.
const UA: &str = if cfg!(windows) { "Windows" } else { "" };
const EYE_TIP: &str = "Show or hide what you pasted";
const DIALOG_W: f32 = 520.0;

/// A store call's answer: where it went, or the engine's (error, code).
type StoreResult = Result<StoredView, (String, String)>;

/// A reply landed by an engine callback, read on a later frame.
enum Landed {
    /// The pending list, with [`RequestDialog::closes`] when it was asked for.
    Pending(u64, Vec<RequestView>),
    Store {
        id: String,
        how: String,
        res: StoreResult,
    },
    Fallback {
        id: String,
        res: Result<String, String>,
    },
    ManagerInfo {
        id: String,
        enterprise: Option<bool>,
    },
    Manager {
        id: String,
        detail: Option<String>,
    },
}

type Inbox = Arc<Mutex<Vec<Landed>>>;

/// `getData`/`post`: the reply's `data`, or nothing.
fn data_of(r: Result<String, EngineError>) -> Option<Value> {
    let mut v: Value = lucid_base::json::from_slice(r.ok()?.as_bytes()).ok()?;
    v.get_mut("data").map(Value::take).filter(|d| !d.is_null())
}

fn str_at(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// `secretStore`'s reading of a store reply.
fn store_result(r: Result<String, EngineError>) -> StoreResult {
    let unreachable = || (UNREACHABLE.to_owned(), "unreachable".to_owned());
    let body = match r {
        Ok(b) => b,
        Err(EngineError::Failed(why)) => return Err((why, "refused".into())),
        Err(_) => return Err(unreachable()),
    };
    let j: Value = lucid_base::json::from_slice(body.as_bytes()).map_err(|_| unreachable())?;
    if j.get("ok") == Some(&Value::Bool(true))
        && let Some(s) = j.get("data").and_then(stored_from)
    {
        return Ok(s);
    }
    let error = str_at(&j, "error")
        .unwrap_or_else(|| "the engine answered with something this build cannot read".into());
    Err((
        error,
        str_at(&j, "code").unwrap_or_else(|| "refused".into()),
    ))
}

/// `secretFallback`'s reading: the text file's path, or why it was refused.
fn fallback_result(r: Result<String, EngineError>) -> Result<String, String> {
    let Ok(body) = r else {
        return Err(UNREACHABLE.into());
    };
    let j: Value =
        lucid_base::json::from_slice(body.as_bytes()).map_err(|_| UNREACHABLE.to_owned())?;
    match j.get("data").and_then(|d| str_at(d, "path")) {
        Some(p) if !p.is_empty() => Ok(p),
        _ => Err(str_at(&j, "error").unwrap_or_else(|| FALLBACK_UNPREPARED.into())),
    }
}

/// Overwrite a buffer that held a typed value, then leave it empty.
fn wipe(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Input,
    TextButton,
    Replace,
    KeyPath,
    Kind,
}

enum Step {
    Enter,
    Wait(String),
    Dest,
    Done(String),
}

/// The open dialog.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI flags, one per control"
)]
struct Open {
    view: RequestView,
    step: Step,
    value: String,
    show: bool,
    replace_ok: bool,
    err: Option<String>,
    /// The typed key file path, once "Choose a key file" was pressed.
    key_path: Option<String>,
    stored: String,
    /// The request is over (stored, canceled or gone): the poll no longer closes it.
    finished: bool,
    busy: bool,
    dest: usize,
    dest_name: String,
    vault_name: String,
    cloud: usize,
    auth: usize,
    enterprise_note: bool,
    focus: Option<Focus>,
    /// The value field's id, to drop its undo history on close.
    field_id: Option<Id>,
    /// Not drawn yet: a key press on this frame was meant for the previous screen.
    fresh: bool,
}

impl Drop for Open {
    fn drop(&mut self) {
        wipe(&mut self.value);
    }
}

impl Open {
    fn new(view: RequestView) -> Self {
        Self {
            view,
            step: Step::Enter,
            value: String::new(),
            show: false,
            replace_ok: false,
            err: None,
            key_path: None,
            stored: String::new(),
            finished: false,
            busy: false,
            dest: 0,
            dest_name: String::new(),
            vault_name: String::new(),
            cloud: 0,
            auth: 0,
            enterprise_note: false,
            focus: Some(Focus::Input),
            field_id: None,
            fresh: true,
        }
    }

    /// A replacement not yet confirmed: say so before anything is sent.
    fn unconfirmed(&mut self) -> bool {
        if !self.view.replaces || self.replace_ok {
            return false;
        }
        self.err = Some(unconfirmed_text(&self.view));
        self.focus = Some(Focus::Replace);
        true
    }
}

/// What the user asked for this frame.
#[derive(Clone, Copy)]
enum Act {
    Cancel,
    Close,
    Save,
    PickFile,
    ReadFile,
    TextFile,
    SaveAnswer,
}

/// The agent secret request dialog. The shell draws it every frame; it shows itself when the
/// engine lists a pending request.
pub struct RequestDialog {
    inbox: Inbox,
    open: Option<Open>,
    queue: Vec<RequestView>,
    /// Requests this window already showed and closed.
    done: Vec<String>,
    /// Time of the last pending check; `None` asks for one now.
    last_poll: Option<f64>,
    polling: bool,
    /// Dialogs closed so far: a poll sent before the last close is stale.
    closes: u64,
}

// Never prints the typed value or a path.
impl fmt::Debug for RequestDialog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let step = self.open.as_ref().map(|o| match o.step {
            Step::Enter => "enter",
            Step::Wait(_) => "wait",
            Step::Dest => "dest",
            Step::Done(_) => "done",
        });
        f.debug_struct("RequestDialog")
            .field("step", &step)
            .field("queued", &self.queue.len())
            .finish_non_exhaustive()
    }
}

impl Default for RequestDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestDialog {
    /// A closed dialog that checks the pending list on its first frame (a reload mid-request
    /// reopens it).
    pub fn new() -> Self {
        Self {
            inbox: Inbox::default(),
            open: None,
            queue: Vec::new(),
            done: Vec::new(),
            last_poll: None,
            polling: false,
            closes: 0,
        }
    }

    fn send(
        &self,
        ectx: &Context,
        engine: &dyn Engine,
        call: EngineCall,
        wrap: impl FnOnce(Result<String, EngineError>) -> Option<Landed> + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        let ectx = ectx.clone();
        engine.call(
            call,
            Box::new(move |r| {
                if let (Some(l), Ok(mut q)) = (wrap(r), inbox.lock()) {
                    q.push(l);
                }
                ectx.request_repaint();
            }),
        );
    }

    fn store(&self, ectx: &Context, actx: &AreaCtx<'_>, path: &str, body: &Value, how: String) {
        let id = self
            .open
            .as_ref()
            .map(|o| o.view.id.clone())
            .unwrap_or_default();
        let call = EngineCall::post(path, body.to_string());
        self.send(ectx, actx.engine(), call, move |r| {
            Some(Landed::Store {
                id,
                how,
                res: store_result(r),
            })
        });
    }

    fn close(&mut self, ectx: &Context) {
        if let Some(mut o) = self.open.take() {
            // The field's undo history holds what was typed: drop it with the dialog.
            if let Some(id) = o.field_id.take() {
                ectx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(id));
            }
            self.done.push(std::mem::take(&mut o.view.id));
        }
        // The next request opens only once the engine lists it again (`showNext`).
        self.closes += 1;
        self.queue.clear();
        self.last_poll = None;
        ectx.request_repaint();
    }

    /// Draws the dialog (when a request is open) and runs its engine calls.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let ectx = ui.ctx().clone();
        self.land(&ectx, ctx);
        let now = ui.input(|i| i.time);
        if !self.polling {
            // An agent asks while its turn runs; at rest this only finds what another window left open.
            let rest = self.open.is_none() && turn_runs(&ectx) == Some(false);
            let every = if rest { REST_SECS } else { POLL_SECS };
            if Seen::of(ui).due(ui, self.last_poll, every) {
                self.polling = true;
                self.last_poll = Some(now);
                let closes = self.closes;
                self.send(
                    &ectx,
                    ctx.engine(),
                    EngineCall::get("/api/secret/pending"),
                    move |r| {
                        Some(Landed::Pending(
                            closes,
                            data_of(r).map(|d| pending_from(&d)).unwrap_or_default(),
                        ))
                    },
                );
            }
        }
        if self.open.is_none()
            && let Some(v) = (!self.queue.is_empty()).then(|| self.queue.remove(0))
        {
            let id = v.id.clone();
            self.open = Some(Open::new(v));
            self.send(
                &ectx,
                ctx.engine(),
                EngineCall::get("/api/secret/manager"),
                move |r| {
                    let enterprise = data_of(r)
                        .filter(|d| d.get("enterprise").is_some())
                        .map(|d| d.get("enterprise") == Some(&Value::Bool(true)));
                    Some(Landed::ManagerInfo { id, enterprise })
                },
            );
        }
        let Some(act) = self.draw(&ectx, ctx) else {
            return;
        };
        self.act(act, &ectx, ctx);
    }

    fn land(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        let landed = match self.inbox.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        for l in landed {
            match l {
                Landed::Pending(closes, list) => {
                    self.polling = false;
                    if closes != self.closes {
                        self.last_poll = None;
                        continue;
                    }
                    if let Some(o) = &self.open
                        && !o.finished
                        && !list.iter().any(|p| p.id == o.view.id)
                    {
                        self.close(ectx);
                        actx.toast(ended(ENDED_DESC));
                    }
                    let open_id = self.open.as_ref().map(|o| o.view.id.clone());
                    self.queue = list
                        .into_iter()
                        .filter(|p| Some(&p.id) != open_id.as_ref() && !self.done.contains(&p.id))
                        .collect();
                }
                Landed::ManagerInfo { id, enterprise } => {
                    if let Some(o) = self.open.as_mut().filter(|o| o.view.id == id) {
                        o.enterprise_note = enterprise == Some(false);
                    }
                }
                Landed::Store { id, how, res } => {
                    let Some(o) = self.open.as_mut().filter(|o| o.view.id == id) else {
                        continue;
                    };
                    o.busy = false;
                    match res {
                        Ok(s) => {
                            o.finished = true;
                            wipe(&mut o.value);
                            o.stored = stored_text(&s, &how);
                            o.step = Step::Dest;
                            o.focus = Some(Focus::Kind);
                        }
                        Err((error, code)) if code == "not-found" => {
                            self.close(ectx);
                            actx.toast(ended(error));
                        }
                        Err((error, code)) => {
                            o.step = Step::Enter;
                            o.err = Some(error_text(&code, &error));
                            o.focus = Some(Focus::TextButton);
                        }
                    }
                }
                Landed::Fallback { id, res } => {
                    let Some(o) = self.open.as_mut().filter(|o| o.view.id == id) else {
                        continue;
                    };
                    match res {
                        Err(e) => {
                            o.busy = false;
                            o.err = Some(fallback_refused(&e));
                        }
                        Ok(path) => {
                            o.step = Step::Wait(path);
                            let body = json!({ "id": id });
                            self.store(
                                ectx,
                                actx,
                                "/api/secret/fallback/wait",
                                &body,
                                fallback_how(editor()),
                            );
                        }
                    }
                }
                Landed::Manager { id, detail } => {
                    if let Some(o) = self.open.as_mut().filter(|o| o.view.id == id) {
                        o.busy = false;
                        o.step = Step::Done(detail.unwrap_or_else(|| ANSWER_NOT_SAVED.into()));
                    }
                }
            }
        }
    }

    fn act(&mut self, act: Act, ectx: &Context, actx: &AreaCtx<'_>) {
        let Some(o) = self.open.as_mut() else {
            return;
        };
        let id = o.view.id.clone();
        let confirm = o.replace_ok;
        match act {
            Act::Close => self.close(ectx),
            Act::Cancel => {
                if !o.finished {
                    let call =
                        EngineCall::post("/api/secret/cancel", json!({ "id": id }).to_string());
                    self.send(ectx, actx.engine(), call, |_| None);
                }
                self.close(ectx);
            }
            Act::Save => {
                if o.busy || o.unconfirmed() {
                    return;
                }
                let body = json!({ "id": id, "value": o.value, "confirmReplace": confirm });
                wipe(&mut o.value);
                o.busy = true;
                self.store(ectx, actx, "/api/secret/submit", &body, String::new());
            }
            Act::PickFile => {
                o.err = None;
                if o.unconfirmed() {
                    return;
                }
                o.key_path.get_or_insert_with(String::new);
                o.focus = Some(Focus::KeyPath);
            }
            Act::ReadFile => {
                if o.busy || o.unconfirmed() {
                    return;
                }
                let path = o.key_path.take().unwrap_or_default();
                let body = json!({ "id": id, "path": path.trim(), "confirmReplace": confirm });
                o.busy = true;
                self.store(
                    ectx,
                    actx,
                    "/api/secret/submit-file",
                    &body,
                    FILE_HOW.into(),
                );
            }
            Act::TextFile => {
                o.err = None;
                if o.busy || o.unconfirmed() {
                    return;
                }
                o.busy = true;
                let body = json!({ "id": id, "confirmReplace": confirm }).to_string();
                self.send(
                    ectx,
                    actx.engine(),
                    EngineCall::post("/api/secret/fallback", body),
                    move |r| {
                        Some(Landed::Fallback {
                            id,
                            res: fallback_result(r),
                        })
                    },
                );
            }
            Act::SaveAnswer => {
                if o.busy {
                    return;
                }
                let answer = MANAGER_ANSWERS.get(o.dest).map_or("none", |a| a.0);
                let config = if answer == "azure-kv" {
                    json!({
                        "vaultName": o.vault_name.trim(),
                        "cloud": AZURE_CLOUDS.get(o.cloud).map_or("public", |c| c.0),
                        "auth": AZURE_AUTHS.get(o.auth).map_or("azure-cli", |c| c.0),
                    })
                } else {
                    Value::Object(Map::new())
                };
                let mut body = json!({ "answer": answer, "config": config });
                let name = o.dest_name.trim();
                if !name.is_empty() {
                    body["name"] = json!(name);
                }
                o.busy = true;
                let call = EngineCall::post("/api/secret/manager", body.to_string());
                self.send(ectx, actx.engine(), call, move |r| {
                    let detail = data_of(r).and_then(|d| str_at(&d, "detail"));
                    Some(Landed::Manager { id, detail })
                });
            }
        }
    }

    fn draw(&mut self, ectx: &Context, actx: &AreaCtx<'_>) -> Option<Act> {
        let o = self.open.as_mut()?;
        let pass = ectx.cumulative_pass_nr();
        ectx.data_mut(|d| d.insert_temp(open_mark(), pass));
        let fresh = std::mem::take(&mut o.fresh);
        // Esc closes an open select first, not the dialog.
        // Consumed: the cards under the dialog read the same key later in the frame.
        let esc = !egui::Popup::is_any_open(ectx)
            && ectx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        let mut act = esc.then_some(Act::Cancel);
        let muted = color(actx, "txt-3", ectx.global_style().visuals.weak_text_color());
        let red = color(actx, "red-txt", ectx.global_style().visuals.error_fg_color);
        let green = color(actx, "green-txt", ectx.global_style().visuals.text_color());
        let width = DIALOG_W.min(ectx.content_rect().width() - 48.0).max(200.0);
        Modal::new(Id::unique("lucid-secret-intake").with(&o.view.id)).show(ectx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new(TITLE).heading());
            ui.label(asks_text(&o.view));
            Frame::new()
                .fill(color(actx, "bg-3", ui.visuals().faint_bg_color))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(o.view.purpose.as_str());
                });
            ui.label(
                RichText::new(where_text(
                    o.view.env_name.as_deref(),
                    o.view.workspace.as_deref(),
                ))
                .color(muted),
            );
            if o.view.replaces && matches!(o.step, Step::Enter) {
                let text = replace_text(o.view.replaces_label.as_deref(), &o.view.reference);
                let r = ui.checkbox(&mut o.replace_ok, text);
                if r.changed() {
                    o.err = None;
                }
                if o.focus == Some(Focus::Replace) {
                    r.request_focus();
                    o.focus = None;
                }
            }
            match &o.step {
                Step::Enter => enter_step(ui, o, muted, red, &mut act),
                Step::Wait(path) => {
                    ui.label(spell_cmd(wait_text(editor(), MAC)));
                    let r =
                        ui.add(Label::new(RichText::new(path).monospace().color(muted)).truncate());
                    tooltip(r, &tip_esc(path));
                    if button(ui, "Cancel").clicked() {
                        act = Some(Act::Cancel);
                    }
                }
                Step::Dest => dest_step(ui, o, muted, &mut act),
                Step::Done(detail) => {
                    ui.label(RichText::new(detail).color(green));
                    if button(ui, "Close").clicked() {
                        act = Some(Act::Close);
                    }
                }
            }
        });
        // A key pressed before this dialog was ever on screen answers nothing.
        act.filter(|_| !fresh)
    }
}

fn open_mark() -> Id {
    Id::unique("lucid-secret-intake-open")
}

/// Whether the dialog covers the window: drawn in this pass, or in the last one, for what is drawn
/// before it.
pub(crate) fn request_open(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<u64>(open_mark()))
        .is_some_and(|p| p + 1 >= ctx.cumulative_pass_nr())
}

fn enter_step(ui: &mut Ui, o: &mut Open, muted: Color32, red: Color32, act: &mut Option<Act>) {
    let multiline = o.view.multiline();
    let field = ui
        .horizontal(|ui| {
            let w = ui.available_width() - 40.0;
            let r = ui
                .push_id(&o.view.id, |ui| {
                    if multiline {
                        // Four rows that scroll, so a long key never pushes the buttons out.
                        let rows = 4.0 * ui.text_style_height(&egui::TextStyle::Body) + 8.0;
                        let r = egui::ScrollArea::vertical()
                            .max_height(rows)
                            .show(ui, |ui| {
                                let id = field_id(ui, "Secret value");
                                ui.add(
                                    TextEdit::multiline(&mut o.value)
                                        .id(id)
                                        .password(!o.show)
                                        .desired_rows(4)
                                        .desired_width(w),
                                )
                            })
                            .inner;
                        ui.ctx()
                            .accesskit_node_builder(r.id, |n| n.set_label("Secret value"));
                        r
                    } else {
                        ui.spacing_mut().text_edit_width = w;
                        if o.show {
                            text_field(ui, &mut o.value, "Secret value")
                        } else {
                            secret_field(ui, &mut o.value, "Secret value")
                        }
                    }
                })
                .inner;
            o.field_id = Some(r.id);
            // No undo history, shown or multiline: Ctrl+Z must not bring back a sent value.
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), r.id) {
                state.clear_undoer();
                TextEdit::store_state(ui.ctx(), r.id, state);
            }
            if eye_button(ui, o.show).clicked() {
                o.show = !o.show;
            }
            r
        })
        .inner;
    if field.changed() {
        o.err = None;
    }
    if o.focus == Some(Focus::Input) {
        field.request_focus();
        o.focus = None;
    }
    if !multiline
        && (field.has_focus() || field.lost_focus())
        && ui.input(|i| i.key_pressed(Key::Enter))
    {
        *act = Some(Act::Save);
    }
    ui.label(RichText::new(spell_cmd(help_line(MAC, multiline))).color(muted));
    if let Some(path) = o.key_path.as_mut() {
        ui.horizontal(|ui| {
            ui.spacing_mut().text_edit_width = (ui.available_width() - 130.0).max(80.0);
            let r = text_field(ui, path, "Key file path");
            if o.focus == Some(Focus::KeyPath) {
                r.request_focus();
                o.focus = None;
            }
            if ui
                .add_enabled_ui(!o.busy, |ui| button(ui, "Read key file"))
                .inner
                .clicked()
            {
                *act = Some(Act::ReadFile);
            }
        });
    }
    if let Some(e) = &o.err {
        ui.label(RichText::new(e).color(red));
    }
    ui.horizontal_wrapped(|ui| {
        if button(ui, "Cancel").clicked() {
            *act = Some(Act::Cancel);
        }
        if button(ui, "Choose a key file").clicked() {
            *act = Some(Act::PickFile);
        }
        let text = button(ui, "Use a text file instead");
        if o.focus == Some(Focus::TextButton) {
            text.request_focus();
            o.focus = None;
        }
        if text.clicked() {
            *act = Some(Act::TextFile);
        }
        if ui
            .add_enabled_ui(!o.busy, |ui| button(ui, "Save to vault"))
            .inner
            .clicked()
        {
            *act = Some(Act::Save);
        }
    });
}

fn dest_step(ui: &mut Ui, o: &mut Open, muted: Color32, act: &mut Option<Act>) {
    ui.label(o.stored.as_str());
    ui.label(MANAGER_QUESTION);
    let r = combo(ui, "Secrets manager", &mut o.dest, &MANAGER_ANSWERS);
    if o.focus == Some(Focus::Kind) {
        r.request_focus();
        o.focus = None;
    }
    if o.dest != 0 {
        labeled(ui, "Name", |ui| text_field(ui, &mut o.dest_name, "Name"));
    }
    if MANAGER_ANSWERS
        .get(o.dest)
        .is_some_and(|a| a.0 == "azure-kv")
    {
        labeled(ui, "Key Vault name", |ui| {
            text_field(ui, &mut o.vault_name, "Key Vault name")
        });
        combo(ui, "Cloud", &mut o.cloud, &AZURE_CLOUDS);
        combo(ui, "Sign-in", &mut o.auth, &AZURE_AUTHS);
    }
    if o.enterprise_note {
        ui.label(RichText::new(ENTERPRISE_NOTE).color(muted));
    }
    ui.horizontal(|ui| {
        if button(ui, "Skip").clicked() {
            *act = Some(Act::Close);
        }
        if ui
            .add_enabled_ui(!o.busy, |ui| button(ui, "Save answer"))
            .inner
            .clicked()
        {
            *act = Some(Act::SaveAnswer);
        }
    });
}

/// The show/hide toggle: a painted eye (the kit has no eye glyph in its fonts), struck through
/// while the value is shown, named [`EYE_TIP`] for screen readers.
#[expect(clippy::fn_params_excessive_bools, reason = "the toggle's state")]
fn eye_button(ui: &mut Ui, shown: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, shown, EYE_TIP));
    let stroke = ui.style().interact(&resp).fg_stroke;
    let p = ui.painter_at(rect);
    let c = rect.center();
    let lid = |dy: f32| {
        Shape::QuadraticBezier(QuadraticBezierShape::from_points_stroke(
            [c + vec2(-8.0, 0.0), c + vec2(0.0, dy), c + vec2(8.0, 0.0)],
            false,
            Color32::TRANSPARENT,
            stroke,
        ))
    };
    p.add(lid(-9.0));
    p.add(lid(9.0));
    p.circle_stroke(c, 2.2, stroke);
    if shown {
        p.line_segment([c + vec2(-7.0, 7.0), c + vec2(7.0, -7.0)], stroke);
    }
    tooltip(resp, EYE_TIP)
}

/// A select over `(value, label)` choices; its label names it.
fn combo(ui: &mut Ui, label: &str, at: &mut usize, choices: &[(&str, &str)]) -> egui::Response {
    let shown = choices.get(*at).map_or("", |c| c.1);
    ComboBox::from_label(label)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (i, c) in choices.iter().enumerate() {
                ui.selectable_value(at, i, c.1);
            }
        })
        .response
}

/// A field with its one-line label on the left (the original's label rows).
fn labeled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> egui::Response) {
    ui.horizontal(|ui| {
        ui.allocate_ui(vec2(120.0, 28.0), |ui| {
            ui.set_min_width(120.0);
            one_line_label(ui, label);
        });
        ui.spacing_mut().text_edit_width = ui.available_width();
        add(ui);
    });
}

/// The kit's fonts have no glyph for the Command sign, so the dialog spells it out.
fn spell_cmd(text: String) -> String {
    if text.contains('\u{2318}') {
        text.replace('\u{2318}', "Cmd+")
    } else {
        text
    }
}

fn editor() -> &'static str {
    editor_label(UA, MAC)
}

fn ended(desc: impl Into<String>) -> ToastOpts {
    ToastOpts::new(ENDED_TITLE, desc)
        .tone(ToastTone::Info)
        .timeout(6000.0)
}

fn color(actx: &AreaCtx<'_>, token: &str, fallback: Color32) -> Color32 {
    actx.palette().color(token).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_sign_is_spelled_out() {
        assert_eq!(
            spell_cmd(help_line(true, false)),
            "Copy the key (Cmd+C), click the box, then paste it (Cmd+V)."
        );
    }

    #[test]
    fn half_an_emoji_in_last4_still_reads_as_stored() {
        let cut = r#"{"ok":true,"data":{"stored":true,"ref":"key:x","kind":"apikey","label":"X","envName":null,"last4":"\ude00xyz"}}"#;
        assert!(store_result(Ok(cut.into())).is_ok());
    }

    #[test]
    fn store_reading() {
        let ok = r#"{"ok":true,"data":{"stored":true,"ref":"key:x","kind":"apikey","label":"X","envName":null,"last4":null}}"#;
        assert!(store_result(Ok(ok.into())).is_ok());
        let refused = r#"{"ok":false,"error":"nothing was captured","code":"empty"}"#;
        assert_eq!(
            store_result(Ok(refused.into())),
            Err(("nothing was captured".into(), "empty".into()))
        );
        assert_eq!(
            store_result(Err(EngineError::NotStarted)),
            Err((UNREACHABLE.into(), "unreachable".into()))
        );
        assert_eq!(
            fallback_result(Ok(
                r#"{"ok":false,"error":"no text editor","code":"fallback"}"#.into()
            )),
            Err("no text editor".into())
        );
    }
}
