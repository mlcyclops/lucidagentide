// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Settings card "Vault destinations (Enterprise)" (`desktop/renderer/vault_dest_card.ts`,
//! wired as `vault_dest_ui.ts` does): add-on status, the stored destinations with Test, Contents,
//! Push, Pull, Edit, remove and auto-backup, and the add / edit form. Texts come from
//! [`super::dest_view`]; every engine call lands on a later frame.
//!
//! No secret value passes through here: the client secret is a vault reference picked from
//! `/api/vault/list`, and every reply is names, counts and value-free details.

use std::fmt;
use std::sync::{Arc, Mutex};

use egui::{Color32, Context, Key, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, check, note_rich, note_with, skeleton};
use lucid_ui_kit::parts::{
    Button, ButtonKind, IconButton, IconButtonKind, NoteTone, TextInput, Tone,
};
use lucid_ui_kit::type_scale::LABEL;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::settings::form::{
    ROW_GAP, fold_form, icon_btn, name_lines, name_lines_height, note_lead, pick, saved_row,
    split_row,
};
use super::super::{AreaCtx, Engine, EngineCall, EngineError};
use super::dest_view::{
    AUTHS, AUTO_LABEL, CLOUDS, DestForm, DestRow, DestinationsData, EMPTY, FORM_ADD_TITLE,
    FORM_NOTE, NO_ANSWER, NO_REFS, NOT_INSTALLED, PICK_REF, PUSH_TITLE, REMOVE_DESC, SUB, TITLE,
    VaultRefOption, auto_backup_line, check_text, dest_summary, edit_title, installed_banner,
    kind_label, list_text, load_error, parse_destinations, parse_refs, pull_text, pulled_desc,
    push_desc, push_text, ref_option_label, remove_title, reply_ok, saved_desc, stale_note,
};

const UNREACHABLE: &str = "the engine could not be reached";
const UNREADABLE_REPLY: &str = "the engine answered with something this build cannot read";
const REMOVE_TIP: &str =
    "Remove this destination|Removes it from LUCID only; nothing is deleted at the destination.";
const HEADER_H: f32 = 34.0;
/// The client-secret picker's label and accessible name.
const REF_PICKER: &str = "Client secret (vault entry)";

type ApiResult = Result<Value, String>;
type Inbox = Arc<Mutex<Vec<Landed>>>;

/// A row's connector action.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Check,
    List,
    Push,
    Pull,
}

impl Act {
    const ALL: [Self; 4] = [Self::Check, Self::List, Self::Push, Self::Pull];

    fn label(self) -> &'static str {
        match self {
            Self::Check => "Test",
            Self::List => "Contents",
            Self::Push => "Push all now",
            Self::Pull => "Pull to this machine",
        }
    }

    fn busy_label(self) -> &'static str {
        match self {
            Self::Check => "Testing\u{2026}",
            Self::List => "Reading\u{2026}",
            Self::Push => "Pushing\u{2026}",
            Self::Pull => "Pulling\u{2026}",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Self::Check => "Check sign-in and that the destination is reachable",
            Self::List => "See which LUCID entries the destination holds (names and dates only)",
            Self::Push => "Push every entry in this machine's vault to the destination",
            Self::Pull => {
                "Bring entries this machine lacks, or holds older copies of, into the vault (newer wins)"
            }
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Check => "/api/vault/destinations/check",
            Self::List => "/api/vault/destinations/list",
            Self::Push => "/api/vault/push",
            Self::Pull => "/api/vault/pull",
        }
    }
}

enum Landed {
    View {
        generation: u64,
        res: ApiResult,
    },
    Refs {
        generation: u64,
        res: ApiResult,
    },
    Row {
        /// [`DestCard::revision`] when the action was sent.
        revision: u64,
        id: String,
        name: String,
        act: Act,
        res: ApiResult,
    },
    Save {
        editing: bool,
        res: ApiResult,
    },
    Remove(ApiResult),
    Auto(ApiResult),
    /// A fresh vault list for the entry count and the secret picker.
    Count(ApiResult),
}

/// What the card shows.
enum Load {
    Loading,
    Data(DestinationsData),
    Error(String),
}

/// An open inline confirmation (the original's toast with actions).
#[derive(Clone, PartialEq, Eq)]
enum Confirm {
    Push { id: String, name: String },
    Remove { id: String, name: String },
}

impl Confirm {
    fn id(&self) -> &str {
        match self {
            Self::Push { id, .. } | Self::Remove { id, .. } => id,
        }
    }
}

/// What a row asked for this frame.
#[derive(Clone)]
enum RowAsk {
    Run(Act),
    Edit,
    Remove,
    Auto(bool),
    /// The confirmation the user pressed, so it cannot turn into another action.
    Confirmed(Confirm),
    Canceled,
}

fn api_result(r: Result<String, EngineError>) -> ApiResult {
    match r {
        Err(EngineError::NotStarted) => Err(UNREACHABLE.into()),
        Err(EngineError::Failed(why)) => Err(why),
        Ok(body) => {
            let mut v: Value = lucid_base::json::from_slice(body.as_bytes())
                .map_err(|_| UNREADABLE_REPLY.to_owned())?;
            match (v.get("ok"), v.get("data")) {
                (Some(Value::Bool(true)), Some(_)) => Ok(v["data"].take()),
                _ => Err(v
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or(UNREADABLE_REPLY)
                    .to_owned()),
            }
        }
    }
}

/// The Vault destinations (Enterprise) card.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI flags, one per control"
)]
pub struct DestCard {
    open: bool,
    started: bool,
    load: Load,
    refs: Vec<VaultRefOption>,
    inbox: Inbox,
    generation: u64,
    pending_view: Option<ApiResult>,
    pending_refs: Option<ApiResult>,
    /// Row outcomes by destination id: (ok, line).
    results: Vec<(String, bool, String)>,
    busy: Vec<(String, Act)>,
    auto_busy: Vec<String>,
    confirm: Option<Confirm>,
    form: DestForm,
    form_open: bool,
    editing: Option<String>,
    focus_name: bool,
    saving: bool,
    /// Bumped by each saved form: an older action's outcome describes settings now gone.
    revision: u64,
    /// The vault is being re-read before a push is confirmed.
    counting: bool,
    /// The egui context of the last frame drawn, for replies that land while hidden.
    ectx: Option<Context>,
}

// Prints counts and flags only: names and form contents stay out of logs.
impl fmt::Debug for DestCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let destinations = match &self.load {
            Load::Data(d) => Some(d.destinations.len()),
            _ => None,
        };
        f.debug_struct("DestCard")
            .field("open", &self.open)
            .field("destinations", &destinations)
            .field("refs", &self.refs.len())
            .field("busy", &self.busy.len())
            .field("confirming", &self.confirm.is_some())
            .field("editing", &self.editing.is_some())
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

impl Default for DestCard {
    fn default() -> Self {
        Self::new()
    }
}

impl DestCard {
    /// A collapsed card that loads on its first frame.
    pub fn new() -> Self {
        Self {
            open: false,
            started: false,
            load: Load::Loading,
            refs: Vec::new(),
            inbox: Inbox::default(),
            generation: 0,
            pending_view: None,
            pending_refs: None,
            results: Vec::new(),
            busy: Vec::new(),
            auto_busy: Vec::new(),
            confirm: None,
            form: DestForm::default(),
            form_open: false,
            editing: None,
            focus_name: false,
            saving: false,
            revision: 0,
            counting: false,
            ectx: None,
        }
    }

    /// Open or collapse the card (Settings keeps the user's choice across repaints).
    #[expect(clippy::fn_params_excessive_bools, reason = "a plain setter")]
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// The card's body without its own header, for a host that draws one (the Settings "Vault
    /// destinations" card).
    pub(crate) fn card_body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let ectx = ui.ctx().clone();
        if self.ectx.is_none() {
            self.ectx = Some(ectx.clone());
        }
        self.land(&ectx, ctx);
        if !self.started {
            self.started = true;
            self.hydrate(&ectx, ctx.engine());
        }
        // Consumed, so Esc closes the confirm row and not Settings with it.
        if self.confirm.is_some()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.confirm = None;
        }
        self.body(ui, &ectx, ctx);
    }

    /// The host showed the card again: secrets may have been added elsewhere since it loaded.
    pub(crate) fn shown_again(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if !self.started {
        } else if matches!(self.load, Load::Error(_)) {
            self.load = Load::Loading;
            self.hydrate(ui.ctx(), ctx.engine());
        } else {
            self.recount(ui.ctx(), ctx.engine());
        }
    }

    /// Lands replies while the card is not drawn.
    pub(crate) fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(ectx) = self.ectx.clone() {
            self.land(&ectx, ctx);
        }
    }

    /// A call is under way, so the card must outlive a Settings reopen.
    pub(crate) fn is_busy(&self) -> bool {
        super::in_flight(&self.inbox)
    }

    /// Draws the card and runs its engine calls.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.warm(ui, ctx);
        self.header(ui, ctx);
        if self.open {
            let ectx = ui.ctx().clone();
            self.body(ui, &ectx, ctx);
        }
    }

    fn warm(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let ectx = ui.ctx().clone();
        if self.ectx.is_none() {
            self.ectx = Some(ectx.clone());
        }
        self.land(&ectx, ctx);
        if !self.started {
            self.started = true;
            self.hydrate(&ectx, ctx.engine());
        }
        if self.confirm.is_some() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.confirm = None;
        }
    }

    /// `hydrateVaultDestinations`: the view and the vault refs in parallel; a stale pair is dropped.
    fn hydrate(&mut self, ectx: &Context, engine: &dyn Engine) {
        self.generation += 1;
        let generation = self.generation;
        self.pending_view = None;
        self.pending_refs = None;
        self.send(
            ectx,
            engine,
            EngineCall::get("/api/vault/destinations"),
            move |res| Landed::View { generation, res },
        );
        self.send(
            ectx,
            engine,
            EngineCall::get("/api/vault/list"),
            move |res| Landed::Refs { generation, res },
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

    fn land(&mut self, ectx: &Context, actx: &AreaCtx<'_>) {
        let landed = match self.inbox.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        let mut rehydrate = false;
        for l in landed {
            match l {
                Landed::View { generation, res } if generation == self.generation => {
                    self.pending_view = Some(res);
                }
                Landed::Refs { generation, res } if generation == self.generation => {
                    self.pending_refs = Some(res);
                }
                Landed::View { .. } | Landed::Refs { .. } => {}
                Landed::Row {
                    revision,
                    id,
                    name,
                    act,
                    res,
                } => self.land_row(actx, revision, id, &name, act, res),
                Landed::Count(res) => {
                    self.counting = false;
                    if let Ok(d) = res {
                        self.refs = parse_refs(&d);
                    }
                }
                Landed::Save { editing, res } => {
                    match res {
                        Err(e) => {
                            self.saving = false;
                            actx.toast(danger("Destination not saved", e, 7000.0));
                        }
                        // `saving` stays set until the reload clears the filled form.
                        Ok(d) => {
                            self.revision += 1;
                            let title = if editing {
                                "Destination updated"
                            } else {
                                "Destination added"
                            };
                            let name = d.get("name").and_then(Value::as_str).unwrap_or("");
                            actx.toast(
                                ToastOpts::new(title, saved_desc(name))
                                    .tone(ToastTone::Ok)
                                    .timeout(5000.0),
                            );
                            rehydrate = true;
                        }
                    }
                }
                Landed::Remove(res) => {
                    if let Err(e) = res {
                        actx.toast(danger("Not removed", e, 5000.0));
                    }
                    rehydrate = true;
                }
                Landed::Auto(res) => {
                    if let Err(e) = res {
                        actx.toast(danger("Auto-backup not changed", e, 5000.0));
                    }
                    rehydrate = true;
                }
            }
        }
        if self.pending_view.is_some() && self.pending_refs.is_some() {
            self.apply_hydrate();
        }
        if rehydrate {
            self.hydrate(ectx, actx.engine());
        }
    }

    /// The original repaints the whole section: the form, notes and busy buttons start fresh.
    fn apply_hydrate(&mut self) {
        let (Some(view), Some(refs)) = (self.pending_view.take(), self.pending_refs.take()) else {
            return;
        };
        self.load = match view {
            Err(e) => Load::Error(load_error(&e)),
            Ok(d) => parse_destinations(&d)
                .map_or_else(|| Load::Error(load_error(UNREADABLE_REPLY)), Load::Data),
        };
        self.refs = refs.map(|d| parse_refs(&d)).unwrap_or_default();
        self.results.clear();
        self.busy.clear();
        self.auto_busy.clear();
        self.confirm = None;
        self.form = DestForm::default();
        self.form_open = false;
        self.editing = None;
        self.saving = false;
    }

    fn land_row(
        &mut self,
        actx: &AreaCtx<'_>,
        revision: u64,
        id: String,
        name: &str,
        act: Act,
        res: ApiResult,
    ) {
        self.busy.retain(|(i, a)| !(i == &id && *a == act));
        let (ok, line) = match res {
            Err(e) if e.is_empty() => (false, NO_ANSWER.to_owned()),
            Err(e) => (false, e),
            Ok(d) => {
                let line = match act {
                    Act::Check => check_text(&d),
                    Act::List => list_text(&d),
                    Act::Push => push_text(&d),
                    Act::Pull => {
                        let (line, changed) = pull_text(&d);
                        if let Some((a, u)) = changed {
                            actx.toast(
                                ToastOpts::new("Vault updated", pulled_desc(a, u, name))
                                    .tone(ToastTone::Ok)
                                    .timeout(5000.0),
                            );
                        }
                        line
                    }
                };
                (reply_ok(&d), line)
            }
        };
        if revision == self.revision {
            self.results.retain(|(i, _, _)| i != &id);
            self.results.push((id, ok, line));
        }
    }

    fn run(&mut self, ectx: &Context, actx: &AreaCtx<'_>, d: &DestRow, act: Act) {
        self.busy.push((d.id.clone(), act));
        let (id, name, revision) = (d.id.clone(), d.name.clone(), self.revision);
        let body = json!({ "id": id }).to_string();
        self.send(
            ectx,
            actx.engine(),
            EngineCall::post(act.path(), body),
            move |res| Landed::Row {
                revision,
                id,
                name,
                act,
                res,
            },
        );
    }

    fn recount(&mut self, ectx: &Context, engine: &dyn Engine) {
        self.counting = true;
        self.send(
            ectx,
            engine,
            EngineCall::get("/api/vault/list"),
            Landed::Count,
        );
    }

    fn header(&mut self, ui: &mut Ui, actx: &AreaCtx<'_>) {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::click());
        let open = self.open;
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, TITLE));
        if resp.clicked() {
            self.open = !self.open;
            // Secrets may have been added elsewhere since the card loaded.
            if self.open {
                if matches!(self.load, Load::Error(_)) {
                    self.load = Load::Loading;
                    self.hydrate(ui.ctx(), actx.engine());
                } else {
                    self.recount(ui.ctx(), actx.engine());
                }
            }
        }
        let txt = color(actx, "txt", ui.visuals().text_color());
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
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
        p.add(chevron(pos2(rect.right() - 14.0, y), self.open, muted));
    }

    fn body(&mut self, ui: &mut Ui, ectx: &Context, actx: &AreaCtx<'_>) {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        note_lead(ui);
        let data = match &self.load {
            Load::Loading => {
                skeleton(ui, "Loading the vault destinations");
                return;
            }
            Load::Error(e) => {
                note_rich(ui, NoteTone::Warn, "info", &[Span::T(e)]);
                return;
            }
            Load::Data(d) => d,
        };
        let installed = data.addon.installed;
        if installed {
            let text = installed_banner(data.addon.version.as_deref());
            note_rich(ui, NoteTone::Ok, "shield", &[Span::T(&text)]);
        } else {
            note_rich(ui, NoteTone::Warn, "shield", &[Span::T(NOT_INSTALLED)]);
            note_rich(ui, NoteTone::Plain, "info", &[Span::T(&data.addon.note)]);
            if !data.destinations.is_empty() {
                let text = stale_note(data.destinations.len());
                note_rich(ui, NoteTone::Plain, "info", &[Span::T(&text)]);
            }
        }
        if installed && data.destinations.is_empty() {
            note_rich(ui, NoteTone::Plain, "info", &[Span::T(EMPTY)]);
        }
        let mut asks: Vec<(DestRow, RowAsk)> = Vec::new();
        for d in &data.destinations {
            // By id, not position: a reload must not move a pressed button to another row.
            let result = self.results.iter().find(|(i, _, _)| i == &d.id);
            let busy: Vec<Act> = self
                .busy
                .iter()
                .filter(|(i, _)| i == &d.id)
                .map(|(_, a)| *a)
                .collect();
            let st = RowState {
                installed,
                busy: &busy,
                auto_busy: self.auto_busy.contains(&d.id),
                confirm: self.confirm.as_ref().filter(|c| c.id() == d.id),
                result: result.map(|(_, ok, l)| (*ok, l.as_str())),
                entries: (!self.counting).then_some(self.refs.len()),
            };
            if let Some(a) = ui.push_id(&d.id, |ui| row(ui, d, &st)).inner {
                asks.push((d.clone(), a));
            }
        }
        for (d, ask) in asks {
            self.on_ask(ectx, actx, &d, ask);
        }
        if installed {
            self.form_ui(ui, ectx, actx);
        }
    }

    fn on_ask(&mut self, ectx: &Context, actx: &AreaCtx<'_>, d: &DestRow, ask: RowAsk) {
        let (id, name) = (d.id.clone(), d.name.clone());
        match ask {
            RowAsk::Run(Act::Push) => {
                self.confirm = Some(Confirm::Push { id, name });
                self.recount(ectx, actx.engine());
            }
            RowAsk::Run(act) => self.run(ectx, actx, d, act),
            RowAsk::Remove => self.confirm = Some(Confirm::Remove { id, name }),
            RowAsk::Canceled => self.confirm = None,
            // Another request replaced this confirmation in the same frame: do nothing.
            RowAsk::Confirmed(c) if c.id() != id || self.confirm.as_ref() != Some(&c) => {}
            RowAsk::Confirmed(_) => match self.confirm.take() {
                Some(Confirm::Push { .. }) => self.run(ectx, actx, d, Act::Push),
                Some(Confirm::Remove { id, .. }) => {
                    let body = json!({ "id": id }).to_string();
                    self.send(
                        ectx,
                        actx.engine(),
                        EngineCall::post("/api/vault/destinations/remove", body),
                        Landed::Remove,
                    );
                }
                None => {}
            },
            RowAsk::Edit => {
                self.form = DestForm::from_row(d);
                self.editing = Some(name);
                self.form_open = true;
                self.focus_name = true;
            }
            RowAsk::Auto(on) => {
                if let Load::Data(data) = &mut self.load
                    && let Some(r) = data.destinations.iter_mut().find(|r| r.id == id)
                {
                    r.auto_backup = on;
                }
                self.auto_busy.push(id.clone());
                let body = json!({ "id": id, "on": on }).to_string();
                self.send(
                    ectx,
                    actx.engine(),
                    EngineCall::post("/api/vault/destinations/auto-backup", body),
                    Landed::Auto,
                );
            }
        }
    }

    fn form_ui(&mut self, ui: &mut Ui, ectx: &Context, actx: &AreaCtx<'_>) {
        let title = self
            .editing
            .as_deref()
            .map_or_else(|| FORM_ADD_TITLE.to_owned(), edit_title);
        let mut save = false;
        let mut cancel = false;
        let mut open = self.form_open;
        fold_form(ui, &title, &mut open, |ui| {
            let full = ui.available_width();
            let half = (full - 6.0) / 2.0;
            let f = &mut self.form;
            let field = TextInput::new(&mut f.name, "Name").hint("Name (e.g. Team Key Vault)");
            let r = ui.add(field.width(full));
            if std::mem::take(&mut self.focus_name) {
                r.request_focus();
            }
            cap(&mut f.name, 80);
            let field = TextInput::new(&mut f.vault, "Key Vault name")
                .hint("Key Vault name (e.g. contoso-lucid-kv)");
            ui.add(field.width(full));
            cap(&mut f.vault, 24);
            ui.horizontal(|ui| {
                select(ui, "Cloud", half, &mut f.cloud, &CLOUDS);
                select(ui, "Sign-in", half, &mut f.auth, &AUTHS);
            });
            let field = TextInput::new(&mut f.tenant, "Tenant id or domain")
                .hint("Tenant id or domain (optional for Azure CLI)");
            ui.add(field.width(full));
            if f.client_secret_auth() {
                let name = "Application (client) id";
                ui.add(TextInput::new(&mut f.client, name).hint(name).width(full));
                ref_select(ui, full, &mut f.secret_ref, &self.refs);
            }
            check(ui, &mut f.auto_backup, AUTO_LABEL, AUTO_LABEL);
            ui.horizontal(|ui| {
                let label = if self.saving {
                    "Saving\u{2026}"
                } else {
                    "Save destination"
                };
                save = ui
                    .add_enabled_ui(!self.saving, |ui| {
                        icon_btn(ui, "check", label, ButtonKind::Ok).clicked()
                    })
                    .inner;
                if self.editing.is_some() {
                    cancel = ui.add(Button::new("Cancel edit")).clicked();
                }
            });
            note_rich(ui, NoteTone::Plain, "info", &[Span::T(FORM_NOTE)]);
        });
        self.form_open = open;
        if cancel {
            self.form = DestForm::default();
            self.editing = None;
        }
        if save {
            self.saving = true;
            let editing = !self.form.id.trim().is_empty();
            let body = self.form.save_body().to_string();
            self.send(
                ectx,
                actx.engine(),
                EngineCall::post("/api/vault/destinations/save", body),
                move |res| Landed::Save { editing, res },
            );
        }
    }
}

/// What one row draws with.
struct RowState<'a> {
    installed: bool,
    busy: &'a [Act],
    auto_busy: bool,
    confirm: Option<&'a Confirm>,
    result: Option<(bool, &'a str)>,
    /// Vault entries a push would send; `None` while they are being re-read.
    entries: Option<usize>,
}

fn row(ui: &mut Ui, d: &DestRow, st: &RowState<'_>) -> Option<RowAsk> {
    let mut ask = None;
    saved_row(ui, |ui| {
        let l = look(ui.ctx());
        let kind = kind_label(&d.kind);
        split_row(
            ui,
            name_lines_height(1),
            |ui| {
                let gone = IconButton::new("close", REMOVE_TIP).kind(IconButtonKind::Boxed);
                if ui.add(gone.glyph_size(12.0)).clicked() {
                    ask = Some(RowAsk::Remove);
                }
            },
            |ui| {
                let summary = dest_summary(d);
                name_lines(ui, &d.name, (kind, Tone::Green, kind), &[&summary]);
            },
        );
        if st.installed {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for act in Act::ALL {
                    let busy = st.busy.contains(&act);
                    let label = if busy { act.busy_label() } else { act.label() };
                    let r = ui.add_enabled(!busy, Button::new(label));
                    if tooltip(r, act.tip()).clicked() {
                        ask = Some(RowAsk::Run(act));
                    }
                }
                if tooltip(ui.add(Button::new("Edit")), "Edit this destination").clicked() {
                    ask = Some(RowAsk::Edit);
                }
            });
            let mut on = d.auto_backup;
            let r = ui.add_enabled_ui(!st.auto_busy, |ui| {
                check(ui, &mut on, AUTO_LABEL, AUTO_LABEL)
            });
            if r.inner.changed() {
                ask = Some(RowAsk::Auto(on));
            }
        }
        let auto = auto_backup_line(d);
        if !auto.is_empty() {
            let failed = d.last_auto_backup.as_ref().is_some_and(|l| !l.ok);
            let ink = if failed { l.amber } else { l.txt_2 };
            LABEL.line_label(ui, &auto, ink);
        }
        if let Some((ok, line)) = st.result {
            let (tone, icon) = if ok {
                (NoteTone::Ok, "check")
            } else {
                (NoteTone::Warn, "info")
            };
            note_rich(ui, tone, icon, &[Span::T(line)]);
        }
        if let Some(c) = st.confirm
            && let Some(a) = confirm_row(ui, c, st.entries)
        {
            ask = Some(a);
        }
    });
    ask
}

fn confirm_row(ui: &mut Ui, c: &Confirm, entries: Option<usize>) -> Option<RowAsk> {
    let (title, desc, label, kind) = match c {
        Confirm::Push { name, .. } => (
            PUSH_TITLE.to_owned(),
            entries.map_or_else(
                || "Counting the vault entries\u{2026}".to_owned(),
                |n| push_desc(n, name),
            ),
            "Push",
            ButtonKind::Ok,
        ),
        Confirm::Remove { name, .. } => (
            remove_title(name),
            REMOVE_DESC.to_owned(),
            "Remove",
            ButtonKind::Danger,
        ),
    };
    let ask = [Span::B(&title), Span::T(" "), Span::T(&desc)];
    note_with(ui, NoteTone::Warn, "info", &ask, |ui| {
        ui.horizontal(|ui| {
            if ui.add(Button::new("Cancel")).clicked() {
                return Some(RowAsk::Canceled);
            }
            // A push waits for the fresh count it states.
            let ready = entries.is_some() || !matches!(c, Confirm::Push { .. });
            let r = ui.add_enabled(ready, Button::new(label).kind(kind));
            r.clicked().then(|| RowAsk::Confirmed(c.clone()))
        })
        .inner
    })
    .inner
}

/// Right when collapsed, down when open.
#[expect(clippy::fn_params_excessive_bools, reason = "the open flag it draws")]
fn chevron(c: egui::Pos2, open: bool, fill: Color32) -> Shape {
    let pts = if open {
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
    Shape::convex_polygon(pts, fill, Stroke::NONE)
}

/// The `maxlength` of an input.
fn cap(s: &mut String, max: usize) {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
}

fn select(ui: &mut Ui, name: &str, width: f32, idx: &mut usize, options: &[(&str, &str)]) {
    let now = options.get(*idx).map_or("", |o| o.0);
    if let Some(v) = pick(ui, name, now, width, options).1 {
        *idx = options.iter().position(|o| o.0 == v).unwrap_or(*idx);
    }
}

/// The client-secret picker: vault references only, never a typed value.
fn ref_select(ui: &mut Ui, width: f32, picked: &mut String, refs: &[VaultRefOption]) {
    let none = if refs.is_empty() { NO_REFS } else { PICK_REF };
    let labels: Vec<String> = refs.iter().map(ref_option_label).collect();
    let options: Vec<(&str, &str)> = std::iter::once(("", none))
        .chain(
            refs.iter()
                .zip(&labels)
                .map(|(r, l)| (r.reference.as_str(), l.as_str())),
        )
        .collect();
    // A reference that is no longer in the vault shows as none picked.
    let now = if refs.iter().any(|r| &r.reference == picked) {
        picked.as_str()
    } else {
        ""
    };
    if let Some(v) = pick(ui, REF_PICKER, now, width, &options).1 {
        v.clone_into(picked);
    }
}

fn color(actx: &AreaCtx<'_>, token: &str, fallback: Color32) -> Color32 {
    actx.palette().color(token).unwrap_or(fallback)
}

fn danger(title: &str, desc: String, ms: f64) -> ToastOpts {
    let desc = if desc.is_empty() {
        NO_ANSWER.to_owned()
    } else {
        desc
    };
    ToastOpts::new(title, desc)
        .tone(ToastTone::Danger)
        .timeout(ms)
}
