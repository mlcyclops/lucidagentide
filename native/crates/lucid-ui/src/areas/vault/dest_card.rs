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

use egui::{
    Align, Checkbox, Color32, ComboBox, Context, CornerRadius, Frame, Key, Label, Layout, Margin,
    RichText, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::widgets::tip_text::tip_esc;
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, icon_button, one_line_label, text_field, tooltip,
};
use serde_json::{Value, json};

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
const FIELD_LABEL_W: f32 = 280.0;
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
        self.header(ui, ctx);
        if self.open {
            self.body(ui, &ectx, ctx);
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
        let red = color(actx, "red-txt", ui.visuals().error_fg_color);
        let amber = color(actx, "amber-txt", ui.visuals().warn_fg_color);
        let green = color(actx, "green-txt", ui.visuals().text_color());
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
        let data = match &self.load {
            Load::Loading => {
                one_line_label(ui, "Loading the vault destinations");
                return;
            }
            Load::Error(e) => {
                ui.label(RichText::new(e).color(amber));
                return;
            }
            Load::Data(d) => d,
        };
        let installed = data.addon.installed;
        if installed {
            ui.label(RichText::new(installed_banner(data.addon.version.as_deref())).color(green));
        } else {
            ui.label(RichText::new(NOT_INSTALLED).color(amber));
            ui.label(RichText::new(&data.addon.note).color(muted));
            if !data.destinations.is_empty() {
                ui.label(RichText::new(stale_note(data.destinations.len())).color(muted));
            }
        }
        ui.add_space(6.0);
        if installed && data.destinations.is_empty() {
            ui.label(RichText::new(EMPTY).color(muted));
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
                red,
            };
            if let Some(a) = ui.push_id(&d.id, |ui| row(ui, actx, d, &st)).inner {
                asks.push((d.clone(), a));
            }
            ui.add_space(6.0);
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
        let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
        let title = self
            .editing
            .as_deref()
            .map_or_else(|| FORM_ADD_TITLE.to_owned(), edit_title);
        let mut save = false;
        let mut cancel = false;
        frame(actx, ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let r = ui.add(
                egui::Button::new(format!("+ {title}"))
                    .frame(false)
                    .truncate()
                    .min_size(vec2(0.0, 28.0)),
            );
            let open = self.form_open;
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, open, &title));
            if tooltip(r, &tip_esc(&title)).clicked() {
                self.form_open = !self.form_open;
            }
            if !self.form_open {
                return;
            }
            ui.spacing_mut().item_spacing.y = 8.0;
            let f = &mut self.form;
            labeled(ui, "Name (e.g. Team Key Vault)", |ui| {
                let r = text_field(ui, &mut f.name, "Name");
                if std::mem::take(&mut self.focus_name) {
                    r.request_focus();
                }
            });
            cap(&mut f.name, 80);
            labeled(ui, "Key Vault name (e.g. contoso-lucid-kv)", |ui| {
                text_field(ui, &mut f.vault, "Key Vault name");
            });
            cap(&mut f.vault, 24);
            labeled(ui, "Cloud", |ui| {
                select(ui, "Cloud", &mut f.cloud, &CLOUDS);
            });
            labeled(ui, "Sign-in", |ui| {
                select(ui, "Sign-in", &mut f.auth, &AUTHS);
            });
            labeled(ui, "Tenant id or domain (optional for Azure CLI)", |ui| {
                text_field(ui, &mut f.tenant, "Tenant id or domain");
            });
            if f.client_secret_auth() {
                labeled(ui, "Application (client) id", |ui| {
                    text_field(ui, &mut f.client, "Application (client) id");
                });
                labeled(ui, REF_PICKER, |ui| {
                    ref_select(ui, &mut f.secret_ref, &self.refs);
                });
            }
            ui.add(Checkbox::new(&mut f.auto_backup, AUTO_LABEL));
            ui.horizontal(|ui| {
                let label = if self.saving {
                    "Saving\u{2026}"
                } else {
                    "Save destination"
                };
                save = ui
                    .add_enabled_ui(!self.saving, |ui| button(ui, label))
                    .inner
                    .clicked();
                if self.editing.is_some() {
                    cancel = button(ui, "Cancel edit").clicked();
                }
            });
            ui.label(RichText::new(FORM_NOTE).color(muted));
        });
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
    red: Color32,
}

fn row(ui: &mut Ui, actx: &AreaCtx<'_>, d: &DestRow, st: &RowState<'_>) -> Option<RowAsk> {
    let muted = color(actx, "txt-3", ui.visuals().weak_text_color());
    let green = color(actx, "green-txt", ui.visuals().text_color());
    let amber = color(actx, "amber-txt", ui.visuals().warn_fg_color);
    let mut ask = None;
    frame(actx, ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, "\u{d7}", REMOVE_TIP).clicked() {
                    ask = Some(RowAsk::Remove);
                }
                badge(ui, actx, kind_label(&d.kind));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let r = ui.add(Label::new(RichText::new(&d.name).strong()).truncate());
                    tooltip(r, &tip_esc(&d.name));
                });
            });
        });
        ui.add(Label::new(RichText::new(dest_summary(d)).color(muted)).truncate())
            .on_hover_text(dest_summary(d));
        if st.installed {
            ui.horizontal(|ui| {
                for act in Act::ALL {
                    let busy = st.busy.contains(&act);
                    let label = if busy { act.busy_label() } else { act.label() };
                    let r = ui.add_enabled_ui(!busy, |ui| button(ui, label)).inner;
                    if tooltip(r, act.tip()).clicked() {
                        ask = Some(RowAsk::Run(act));
                    }
                }
                if tooltip(button(ui, "Edit"), "Edit this destination").clicked() {
                    ask = Some(RowAsk::Edit);
                }
            });
            let mut on = d.auto_backup;
            let r = ui.add_enabled_ui(!st.auto_busy, |ui| {
                ui.add(Checkbox::new(&mut on, AUTO_LABEL))
            });
            if r.inner.changed() {
                ask = Some(RowAsk::Auto(on));
            }
        }
        let auto = auto_backup_line(d);
        if !auto.is_empty() {
            let failed = d.last_auto_backup.as_ref().is_some_and(|l| !l.ok);
            let c = if failed { st.red } else { muted };
            let r = ui.add(Label::new(RichText::new(&auto).color(c)).truncate());
            tooltip(r, &tip_esc(&auto));
        }
        if let Some((ok, line)) = st.result {
            let r = ui.add(
                Label::new(RichText::new(line).color(if ok { green } else { amber })).truncate(),
            );
            tooltip(r, &tip_esc(line));
        }
        if let Some(c) = st.confirm
            && let Some(a) = confirm_row(ui, actx, c, st.entries)
        {
            ask = Some(a);
        }
    });
    ask
}

fn confirm_row(
    ui: &mut Ui,
    actx: &AreaCtx<'_>,
    c: &Confirm,
    entries: Option<usize>,
) -> Option<RowAsk> {
    let amber = color(actx, "amber", ui.visuals().warn_fg_color);
    let red = color(actx, "red-txt", ui.visuals().error_fg_color);
    let (title, desc, label, danger) = match c {
        Confirm::Push { name, .. } => (
            PUSH_TITLE.to_owned(),
            push_desc(entries.unwrap_or_default(), name),
            "Push",
            false,
        ),
        Confirm::Remove { name, .. } => {
            (remove_title(name), REMOVE_DESC.to_owned(), "Remove", true)
        }
    };
    Frame::new()
        .stroke(Stroke::new(1.0, amber))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let r = ui.add(Label::new(RichText::new(&title).strong()).truncate());
            tooltip(r, &tip_esc(&title));
            if entries.is_none() && matches!(c, Confirm::Push { .. }) {
                ui.label("Counting the vault entries\u{2026}");
            } else {
                ui.label(desc);
            }
            ui.horizontal(|ui| {
                if button(ui, "Cancel").clicked() {
                    return Some(RowAsk::Canceled);
                }
                let text = if danger {
                    RichText::new(label).color(red)
                } else {
                    RichText::new(label)
                };
                // A push waits for the fresh count it states.
                let ready = entries.is_some() || !matches!(c, Confirm::Push { .. });
                let r = ui.add_enabled(ready, egui::Button::new(text).min_size(vec2(0.0, 28.0)));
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

fn badge(ui: &mut Ui, actx: &AreaCtx<'_>, text: &str) {
    let fg = color(actx, "green-txt", ui.visuals().text_color());
    let bg = color(actx, "bg-3", ui.visuals().faint_bg_color);
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).small().color(fg)).selectable(false));
        });
}

/// A field with its one-line label (the original's placeholder) in a fixed column on the left.
fn labeled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui(vec2(FIELD_LABEL_W, 28.0), |ui| {
            ui.set_min_width(FIELD_LABEL_W);
            one_line_label(ui, label);
        });
        add(ui);
    });
}

/// The `maxlength` of an input.
fn cap(s: &mut String, max: usize) {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
}

fn select(ui: &mut Ui, name: &str, idx: &mut usize, options: &[(&str, &str)]) {
    let current = options.get(*idx).map_or("", |o| o.1);
    ComboBox::from_id_salt(name)
        .width(280.0)
        .truncate()
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (i, (_, label)) in options.iter().enumerate() {
                ui.selectable_value(idx, i, *label);
            }
        })
        .response
        .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, name));
}

/// The client-secret picker: vault references only, never a typed value.
fn ref_select(ui: &mut Ui, picked: &mut String, refs: &[VaultRefOption]) {
    let none = if refs.is_empty() { NO_REFS } else { PICK_REF };
    let current = refs
        .iter()
        .find(|r| &r.reference == picked)
        .map_or_else(|| none.to_owned(), ref_option_label);
    ComboBox::from_id_salt("vd-secret-ref")
        .width(280.0)
        .truncate()
        .selected_text(current)
        .show_ui(ui, |ui| {
            ui.selectable_value(picked, String::new(), none);
            for r in refs {
                ui.selectable_value(picked, r.reference.clone(), ref_option_label(r));
            }
        })
        .response
        .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, REF_PICKER));
}

fn frame(actx: &AreaCtx<'_>, ui: &Ui) -> Frame {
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
