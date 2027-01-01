// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Installed tab of the Plugins drawer and its restore flow, ported from
//! `desktop/renderer/plugins_flyout.ts` (`installedBodyHtml`, `installedCardHtml`,
//! `installedFootHtml`, `removeSheetHtml`, `removePrivate`, `openPlugin` and `restorePurchases`).
//!
//! The Rust app has no store seam, so a restore runs as the renderer's `nullProvider` does:
//! signed out and the store not reachable. What the engine cannot put back from its own backups
//! is reported as pending (or, for an item the store does not sell, as not restorable).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use egui::{Id, Modal, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};

use super::super::catalog::{
    ChipTone, FREE_PLUGINS, FreeStatus, InstalledFacts, PREMIUM_PLUGINS, Poster, PosterTone,
    Source, matches_query, provenance_chip,
};
use super::super::json::{self, Value};
use super::super::restore::{
    self, HealthRef, HealthStatus, NamedKind, Pending, PluginKind, RepairView, RestoreCopy,
    RestoreFacts,
};
use super::Act as DrawerAct;
use super::NO_ANSWER;
use super::look::{self, Art, Card as Face, Enabled, Kind, Pictures};
use crate::areas::{AreaCtx, EngineCall, EngineError};
use crate::old_window::{self, Place};

/// Gap between controls; the kit's box audit wants at least 6.
const GAP: f32 = 8.0;
/// Width of the remove sheet.
const SHEET_W: f32 = 460.0;
/// Shown instead of an empty list when the list call brought none.
const LIST_FAILED: &str =
    "Could not read the installed plugins. The install service did not answer.";
/// `TIP` of the Restore purchases button.
const RESTORE_TIP: &str = "Check every store plugin and world installed on this machine, and reinstall any that is missing or damaged.";
/// The Installed lede.
const LEDE: &str = "Plugins on this machine. Store plugins install and update from their cards. A private plugin is a .lplugin.zip you install here yourself: it runs in the same sandbox as a store plugin, is marked when it is unsigned, and is never updated automatically.";

/// Toast keys of the restore outcomes that stay up: a later check replaces or clears them.
const PENDING_KEY: &str = "plugins-restore-pending";
const NOT_ENTITLED_KEY: &str = "plugins-restore-not-entitled";
const NOT_IN_STORE_KEY: &str = "plugins-restore-not-in-store";

/// One row of `GET /api/plugins` (`InstalledPluginView`), the fields this tab reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstalledPlugin {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) kind: String,
    pub(crate) state: String,
    pub(crate) source: Source,
    pub(crate) signed: bool,
}

impl InstalledPlugin {
    pub(crate) fn from_value(v: &Value) -> Self {
        Self {
            id: json::str_or_empty(v, "id"),
            name: json::str_or_empty(v, "name"),
            version: json::str_or_empty(v, "version"),
            kind: json::str_or_empty(v, "kind"),
            state: json::str_or_empty(v, "state"),
            source: match v.get("source").and_then(Value::as_str) {
                Some("catalog") => Source::Catalog,
                Some("private") => Source::Private,
                _ => Source::Unknown,
            },
            signed: v.get("signed").and_then(Value::as_bool) == Some(true),
        }
    }

    pub(crate) fn facts(&self) -> InstalledFacts {
        InstalledFacts {
            id: self.id.clone(),
            version: self.version.clone(),
            source: self.source,
            signed: self.signed,
        }
    }

    fn is_world(&self) -> bool {
        self.kind == "world"
    }
}

/// `KIND_LABEL`; an unknown kind shows as the engine sent it.
pub(super) fn kind_label(kind: &str) -> &str {
    match kind {
        "web" => "Web app",
        "server" => "Local server",
        "daemon" => "Local program",
        "world" => "Lucid Agent World",
        other => other,
    }
}

/// `installedDesc`.
fn installed_desc(p: &InstalledPlugin) -> &'static str {
    if p.is_world() {
        "A Lucid Agent World for the Visualize view. Pick it in Visualize's style picker; it never runs as a program."
    } else if p.source == Source::Catalog {
        "From the LUCID store. Updates come from its card on the Premium tab."
    } else if p.signed {
        "Installed from a file you chose, signed by TECHLEAD 187 LLC. Never updated automatically: install a newer file to update it."
    } else {
        "Installed from a file you chose. LUCID cannot confirm who made it. It runs in the same sandbox as store plugins and is never updated automatically."
    }
}

/// The run-state meta of a non-world row.
fn state_label(state: &str) -> &'static str {
    match state {
        "running" => "Running",
        "starting" => "Starting",
        "error" => "Stopped with an error",
        _ => "Not running",
    }
}

/// How the drawer's last list call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListCall {
    Answered,
    Failed,
}

/// A card status note (`CardNote`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteTone {
    Info,
    Ok,
    Danger,
}

/// Whether a restore was asked for (Restore purchases) or runs on its own (every drawer open).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Auto,
    Manual,
}

/// A reply landed by an engine callback, read on a later frame.
#[derive(Debug)]
enum Msg {
    Health(Mode, Option<Value>),
    Restored(Mode, Value, Option<Value>),
    Started(String, String, Result<Option<Value>, EngineError>),
    Removed(String, String, KeepData, Option<Value>),
}

/// The remove sheet's "Also delete its data folder" choice, read when Remove is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeepData {
    Keep,
    Delete,
}

/// The open remove sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoveSheet {
    id: String,
    name: String,
    delete_data: bool,
}

/// A press this frame, acted on after drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Restore,
    Open(String),
    AskRemove(String),
    Remove,
    CloseSheet,
}

/// The INSTALLED tab.
#[derive(Debug, Default)]
pub(crate) struct InstalledTab {
    inbox: Arc<Mutex<Vec<Msg>>>,
    /// The drawer owns the installed list; this asks it to list again after a change here.
    wants_list: bool,
    notes: HashMap<String, (NoteTone, String)>,
    sheet: Option<RemoveSheet>,
    /// A restore check is in flight; another press joins it (`restoring ??=`).
    restoring: bool,
    /// `REPAIRS_SEEN_KEY`: the newest repair already announced. Held for the session (no storage seam).
    repairs_seen: Option<String>,
    /// `RESTORE_GIVEN_UP_KEY`: held for the session (no storage seam).
    given_up: HashSet<String>,
    /// The key of the "needs restoring" toast last shown, so an automatic re-check does not stack it.
    needs_restoring_key: Option<String>,
    /// An installed add-on's Open, for the drawer to open through its add-on sheet.
    open_addon: Option<String>,
}

impl InstalledTab {
    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Result<String, EngineError>) -> Msg + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox.lock().expect("inbox lock poisoned").push(wrap(r));
            }),
        );
    }

    /// `refresh`: the drawer lists again (it owns `GET /api/plugins`).
    fn refresh(&mut self) {
        self.wants_list = true;
    }

    /// Whether something here changed what is installed; the drawer then lists again.
    pub(crate) fn take_wants_list(&mut self) -> bool {
        std::mem::take(&mut self.wants_list)
    }

    /// Lands every engine reply. The drawer calls this every frame, so an automatic restore
    /// reports while another tab is on screen.
    pub(crate) fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let msgs = std::mem::take(&mut *self.inbox.lock().expect("inbox lock poisoned"));
        for m in msgs {
            self.on_msg(m, ctx);
        }
    }

    /// `restorePurchases("auto")`: every drawer open.
    pub(crate) fn restore_auto(&mut self, ctx: &AreaCtx<'_>) {
        self.restore(ctx, Mode::Auto);
    }

    /// Takes the id of an installed add-on whose Open was pressed; the drawer opens it as its
    /// FREE card does (`openAddon`).
    pub(crate) fn take_open_addon(&mut self) -> Option<String> {
        self.open_addon.take()
    }

    fn restore(&mut self, ctx: &AreaCtx<'_>, mode: Mode) {
        if self.restoring {
            return;
        }
        self.restoring = true;
        self.send(ctx, EngineCall::get("/api/plugins/health"), move |r| {
            Msg::Health(mode, health_of(r))
        });
    }

    pub(super) fn set_note(&mut self, id: &str, note: Option<(NoteTone, String)>) {
        match note {
            Some(n) => self.notes.insert(id.to_owned(), n),
            None => self.notes.remove(id),
        };
    }

    fn on_msg(&mut self, msg: Msg, ctx: &AreaCtx<'_>) {
        match msg {
            Msg::Health(mode, None) => {
                self.restoring = false;
                if mode == Mode::Manual {
                    ctx.toast(
                        ToastOpts::new("Purchases were not checked", NO_ANSWER)
                            .tone(ToastTone::Danger)
                            .timeout(6000.0),
                    );
                }
            }
            Msg::Health(mode, Some(first)) => {
                // The engine first, from its own verified backups.
                let needs = mode == Mode::Manual
                    || items(&first).iter().any(|i| {
                        json::str_or_empty(i, "status") != "ok"
                            && i.get("backup").and_then(Value::as_bool) == Some(true)
                    });
                if needs {
                    self.send(
                        ctx,
                        EngineCall::post("/api/plugins/restore", "{}"),
                        move |r| Msg::Restored(mode, first, health_of(r)),
                    );
                } else {
                    self.after_health(ctx, mode, &first);
                }
            }
            Msg::Restored(mode, first, health) => {
                self.after_health(ctx, mode, health.as_ref().unwrap_or(&first));
            }
            Msg::Started(id, name, r) => match r {
                Ok(Some(v)) if v.get("ok").and_then(Value::as_bool) == Some(true) => {
                    self.set_note(&id, None);
                    let place = Place::new(&name, format!("plugin/{id}"));
                    old_window::open_or(ctx, place, || super::tabs_toast(&name));
                }
                other => {
                    let err = match other {
                        Ok(Some(v)) => json::str_or_empty(&v, "error"),
                        _ => String::new(),
                    };
                    let text = if err.is_empty() {
                        format!("{name} did not start.")
                    } else {
                        format!("{name} did not start: {err}")
                    };
                    self.set_note(&id, Some((NoteTone::Danger, text)));
                }
            },
            Msg::Removed(id, name, keep, v) => {
                let ok = v
                    .as_ref()
                    .and_then(|v| v.get("ok"))
                    .and_then(Value::as_bool);
                if ok == Some(true) {
                    self.notes.remove(&id);
                    self.refresh();
                    let desc = match keep {
                        KeepData::Keep => "Its data folder was kept.",
                        KeepData::Delete => "Its data folder was deleted too.",
                    };
                    ctx.toast(
                        ToastOpts::new(format!("{name} was removed"), desc)
                            .tone(ToastTone::Ok)
                            .timeout(5000.0),
                    );
                } else {
                    let text = match (ok, v.as_ref()) {
                        (Some(false), Some(v)) => {
                            format!("{name} was not removed: {}", json::str_or_empty(v, "error"))
                        }
                        _ => format!("{name} was not removed."),
                    };
                    self.set_note(&id, Some((NoteTone::Danger, text)));
                }
            }
        }
    }

    /// `runRestore` after the health (and any engine restore) answered.
    fn after_health(&mut self, ctx: &AreaCtx<'_>, mode: Mode, health: &Value) {
        self.restoring = false;
        self.announce_repairs(ctx, health);
        let all = items(health);
        let broken: Vec<&Value> = all
            .iter()
            .filter(|i| json::str_or_empty(i, "status") != "ok")
            .collect();
        if broken.is_empty() {
            for key in [PENDING_KEY, NOT_ENTITLED_KEY, NOT_IN_STORE_KEY] {
                ctx.dismiss_toast(key);
            }
            self.needs_restoring_key = None;
            self.refresh();
            if mode == Mode::Manual {
                let n = all.len();
                let desc = match n {
                    0 => "Nothing from the LUCID store is recorded on this machine yet.".to_owned(),
                    1 => "All 1 store item on this machine is installed and intact.".to_owned(),
                    n => format!("All {n} store items on this machine are installed and intact."),
                };
                ctx.toast(
                    ToastOpts::new("Your purchases are in place", desc)
                        .tone(ToastTone::Ok)
                        .timeout(5000.0),
                );
            }
            return;
        }
        let label = |id: &str| -> String {
            restore::restorable_store_item(id).map_or_else(
                || {
                    broken
                        .iter()
                        .find(|i| json::str_or_empty(i, "id") == id)
                        .map_or_else(|| id.to_owned(), |i| json::str_or_empty(i, "name"))
                },
                |p| p.name.to_owned(),
            )
        };
        let ids: Vec<HealthRef> = broken
            .iter()
            .map(|i| HealthRef {
                id: json::str_or_empty(i, "id"),
                status: HealthStatus::parse(&json::str_or_empty(i, "status"))
                    .unwrap_or(HealthStatus::Broken),
            })
            .collect();
        // `nullProvider`: signed out, store not configured, so no entitlement is ever asked.
        let facts = RestoreFacts {
            given_up: std::mem::take(&mut self.given_up),
            manual: mode == Mode::Manual,
            ..RestoreFacts::default()
        };
        let plan = restore::plan_restore(&ids, &facts);
        self.given_up = facts.given_up;
        // Told once, then left alone: only Restore purchases asks again about these.
        self.given_up
            .extend(plan.not_entitled.iter().chain(&plan.not_in_store).cloned());
        let names = |ids: &[String]| ids.iter().map(|id| label(id)).collect::<Vec<_>>();
        if !plan.not_entitled.is_empty() {
            ctx.toast(
                copy_toast(
                    restore::not_entitled_copy(&names(&plan.not_entitled)),
                    ToastTone::Warn,
                    0.0,
                )
                .key(NOT_ENTITLED_KEY),
            );
        }
        if !plan.not_in_store.is_empty() {
            ctx.toast(
                copy_toast(
                    restore::not_in_store_copy(&names(&plan.not_in_store)),
                    ToastTone::Warn,
                    0.0,
                )
                .key(NOT_IN_STORE_KEY),
            );
        }
        self.report_pending(ctx, mode, &plan, &label);
        self.refresh();
    }

    /// `showPending`: one lasting "needs restoring" toast, replaced or cleared by a later check.
    fn report_pending(
        &mut self,
        ctx: &AreaCtx<'_>,
        mode: Mode,
        plan: &restore::RestorePlan,
        label: &dyn Fn(&str) -> String,
    ) {
        let names = |ids: &[String]| ids.iter().map(|id| label(id)).collect::<Vec<_>>();
        let still_missing: Vec<String> = plan
            .signin
            .iter()
            .chain(&plan.offline)
            .chain(&plan.install)
            .cloned()
            .collect();
        let signed_out = !plan.signin.is_empty();
        if still_missing.is_empty() {
            ctx.dismiss_toast(PENDING_KEY);
            self.needs_restoring_key = None;
        } else {
            let key = format!("{signed_out}:{}", still_missing.join(","));
            if mode == Mode::Manual || self.needs_restoring_key.as_deref() != Some(key.as_str()) {
                let why = if signed_out {
                    Pending::SignedOut
                } else {
                    Pending::Offline
                };
                ctx.toast(
                    copy_toast(
                        restore::pending_copy(&names(&still_missing), why),
                        ToastTone::Warn,
                        0.0,
                    )
                    .key(PENDING_KEY),
                );
            }
            self.needs_restoring_key = Some(key);
        }
    }

    /// `announceRepairs`: each engine reinstall from backup, announced once.
    fn announce_repairs(&mut self, ctx: &AreaCtx<'_>, health: &Value) {
        let repairs: Vec<RepairView> = health
            .get("repairs")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|r| RepairView {
                id: json::str_or_empty(r, "id"),
                name: json::str_or_empty(r, "name"),
                // An unknown kind is not a world (`purchaseNoun` counts only "world"), so it
                // reads as a plugin.
                kind: PluginKind::parse(&json::str_or_empty(r, "kind")).unwrap_or(PluginKind::Web),
                version: json::str_or_empty(r, "version"),
                at: json::str_or_empty(r, "at"),
            })
            .collect();
        let seen = self.repairs_seen.as_deref();
        let fresh = restore::unseen_repairs(&repairs, seen);
        if fresh.is_empty() {
            return;
        }
        let named: Vec<NamedKind> = fresh
            .iter()
            .map(|r| NamedKind {
                name: restore::restorable_store_item(&r.id)
                    .map_or_else(|| r.name.clone(), |p| p.name.to_owned()),
                kind: r.kind,
            })
            .collect();
        let fresh_owned: Vec<RepairView> = fresh.into_iter().cloned().collect();
        self.repairs_seen = restore::newest_repair_at(&fresh_owned, seen).map(str::to_owned);
        ctx.toast(copy_toast(
            restore::repaired_copy(&named),
            ToastTone::Ok,
            10_000.0,
        ));
    }

    fn act(&mut self, act: Act, ctx: &AreaCtx<'_>, list: &[InstalledPlugin]) {
        match act {
            Act::Restore => self.restore(ctx, Mode::Manual),
            Act::Open(id) => {
                let Some(p) = list.iter().find(|p| p.id == id).cloned() else {
                    return;
                };
                if p.is_world() {
                    // No openWorld seam: the TS fallback when app.ts has not wired it.
                    ctx.toast(
                        ToastOpts::new(
                            format!("{} is installed", p.name),
                            "Open the Visualize view and pick it in the style picker.",
                        )
                        .timeout(6000.0),
                    );
                } else if FREE_PLUGINS
                    .iter()
                    .any(|f| f.id == id && f.status == FreeStatus::AddOn)
                {
                    self.open_addon = Some(id);
                } else {
                    self.set_note(&id, Some((NoteTone::Info, format!("Starting {}.", p.name))));
                    let (sid, name) = (id.clone(), p.name);
                    self.send(
                        ctx,
                        EngineCall::post(
                            "/api/plugins/start",
                            format!("{{\"id\":{}}}", json::quote(&id)),
                        ),
                        move |r| Msg::Started(sid, name, r.map(|b| json::envelope_data(&b))),
                    );
                }
            }
            Act::AskRemove(id) => {
                if let Some(p) = list
                    .iter()
                    .find(|p| p.id == id && p.source == Source::Private)
                {
                    self.sheet = Some(RemoveSheet {
                        id,
                        name: p.name.clone(),
                        delete_data: false,
                    });
                }
            }
            Act::CloseSheet => self.sheet = None,
            Act::Remove => {
                let Some(s) = self.sheet.take() else { return };
                if !list
                    .iter()
                    .any(|p| p.id == s.id && p.source == Source::Private)
                {
                    return;
                }
                let keep = if s.delete_data {
                    KeepData::Delete
                } else {
                    KeepData::Keep
                };
                let body = format!(
                    "{{\"id\":{},\"keepData\":{}}}",
                    json::quote(&s.id),
                    keep == KeepData::Keep
                );
                self.send(
                    ctx,
                    EngineCall::post("/api/plugins/uninstall", body),
                    move |r| {
                        Msg::Removed(
                            s.id,
                            s.name,
                            keep,
                            r.ok().and_then(|b| json::envelope_data(&b)),
                        )
                    },
                );
            }
        }
    }

    /// Draws the tab body for `query` over the drawer's `list` (`None` until it first answers)
    /// and its remove sheet.
    #[expect(
        clippy::too_many_arguments,
        reason = "what the drawer owns and the tab reads, each a different thing"
    )]
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        pictures: &Pictures,
        query: &str,
        list: Option<&[InstalledPlugin]>,
        outcome: ListCall,
        drawer_acts: &mut Vec<DrawerAct>,
    ) {
        let listed = list.is_some();
        let list_failed = outcome == ListCall::Failed;
        let list = list.unwrap_or_default();
        let mut acts = Vec::new();
        super::view::lede(ui, ctx, LEDE);
        ui.horizontal(|ui| {
            let restore = look::act(
                ui,
                ctx,
                "Restore purchases",
                "Restore purchases",
                Kind::Accent,
                Enabled::Yes,
            );
            if tooltip(restore, RESTORE_TIP).clicked() {
                acts.push(Act::Restore);
            }
            if look::act(
                ui,
                ctx,
                "Install from file",
                "Install from file",
                Kind::Go,
                Enabled::Yes,
            )
            .clicked()
            {
                drawer_acts.push(DrawerAct::PickFile);
            }
        });
        ui.add_space(6.0);
        let shown: Vec<&InstalledPlugin> = list
            .iter()
            .filter(|p| {
                let chip = provenance_chip(&p.facts());
                matches_query(&[&p.name, &p.id, kind_label(&p.kind), chip.label], query)
            })
            .collect();
        if list_failed {
            let red = look::tok(ctx, "red-txt");
            lucid_ui_kit::type_scale::ROW.label(ui, LIST_FAILED, red);
        }
        if list.is_empty() {
            if listed && !list_failed {
                super::view::empty_line(ui, ctx, "No plugins are installed yet.");
            }
        } else if shown.is_empty() {
            let text = format!("No plugins match \"{}\".", query.trim());
            super::view::empty_line(ui, ctx, &text);
        } else {
            let notes = &self.notes;
            look::grid(ui, "installed", &shown, |ui, p, w, h| {
                card(ui, ctx, pictures, p, notes.get(&p.id), w, h, &mut acts)
            });
        }
        if let Some(s) = &mut self.sheet {
            remove_sheet(ui, ctx, s, &mut acts);
        }
        for a in acts {
            self.act(a, ctx, list);
        }
    }

    /// The note of a package just installed from a file.
    pub(super) fn set_installed_note(&mut self, id: &str, tone: super::Tone, text: &str) {
        let tone = match tone {
            super::Tone::Ok => NoteTone::Ok,
            super::Tone::Info => NoteTone::Info,
            super::Tone::Danger => NoteTone::Danger,
        };
        self.set_note(id, Some((tone, text.to_owned())));
    }
}

/// A health reply. One without the `items` list was not read, so it cannot say all is well.
fn health_of(r: Result<String, EngineError>) -> Option<Value> {
    json::envelope_data(&r.ok()?).filter(|v| v.get("items").and_then(Value::as_array).is_some())
}

fn items(health: &Value) -> &[Value] {
    health
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn copy_toast(c: RestoreCopy, tone: ToastTone, ms: f64) -> ToastOpts {
    ToastOpts::new(c.title, c.desc).tone(tone).timeout(ms)
}

/// `installedCardHtml` and `installedFootHtml`: Open for every plugin, Remove for a private one.
/// Export of a world needs a download seam the app does not have, so it is not drawn.
#[expect(
    clippy::too_many_arguments,
    reason = "one card's facts and its place in the grid"
)]
fn card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    pictures: &Pictures,
    p: &InstalledPlugin,
    note: Option<&(NoteTone, String)>,
    w: f32,
    h: f32,
    acts: &mut Vec<Act>,
) -> f32 {
    let tone = if p.source == Source::Catalog {
        PosterTone::Green
    } else if p.signed {
        PosterTone::Cyan
    } else {
        PosterTone::Amber
    };
    // A store install shows its store card's picture; a private package, the glyph.
    let store = PREMIUM_PLUGINS
        .iter()
        .find(|x| p.source == Source::Catalog && x.id == p.id);
    let art = match store {
        Some(x) if x.media.poster == Poster::Webp => {
            Art::Picture(x.id, x.media.glyph, x.media.tone)
        }
        _ => Art::Generated("plugins", tone),
    };
    let chip = provenance_chip(&p.facts());
    let warn = chip.tone == ChipTone::Warn;
    let colour = look::tok(ctx, if warn { "amber-txt" } else { "green" });
    let kind = format!("{} {}", kind_label(&p.kind), p.version);
    let face = Face {
        id: &p.id,
        name: &p.name,
        art,
        kind: &kind,
        chip: Some((chip.label, colour)),
        pitch: installed_desc(p),
        lucid: "",
    };
    look::card(ui, ctx, pictures, w, h, &face, |ui| {
        let meta = if p.is_world() {
            format!("Version {}", p.version)
        } else {
            state_label(&p.state).to_owned()
        };
        let mut open = false;
        let mut remove = false;
        look::foot_row(
            ui,
            ctx,
            &meta,
            |ui| {
                if !p.is_world() && p.source == Source::Private {
                    let name = format!("Remove {}", p.name);
                    remove = look::link(ui, ctx, "Remove", &name).clicked();
                }
            },
            |ui| {
                let label = if p.is_world() {
                    "Open in Visualize"
                } else {
                    "Open"
                };
                let name = format!("{label} {}", p.name);
                open = look::act(ui, ctx, label, &name, Kind::Go, Enabled::Yes).clicked();
            },
        );
        if open {
            acts.push(Act::Open(p.id.clone()));
        }
        if remove {
            acts.push(Act::AskRemove(p.id.clone()));
        }
        if let Some((tone, text)) = note {
            let c = match tone {
                NoteTone::Info => "txt-2",
                NoteTone::Ok => "green",
                NoteTone::Danger => "red-txt",
            };
            ui.add_space(8.0);
            lucid_ui_kit::type_scale::LABEL
                .line(1.45)
                .label(ui, text, look::tok(ctx, c));
        }
    })
}

/// `removeSheetHtml`.
fn remove_sheet(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut RemoveSheet, acts: &mut Vec<Act>) {
    lucid_ui_kit::parts::ask_question(ui.ctx());
    let resp = Modal::new(Id::NULL.with("lucid-plugins-remove")).show(ui.ctx(), |ui| {
        ui.set_width(SHEET_W.min(ui.ctx().content_rect().width() * 0.92));
        ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
        ui.add(egui::Label::new(RichText::new(format!("Remove {}?", s.name)).strong()).truncate());
        ui.label("It stops if it is running, and its files are deleted from this machine.");
        ui.checkbox(&mut s.delete_data, "Also delete its data folder");
        ui.horizontal(|ui| {
            if look::act(ui, ctx, "Cancel", "Cancel", Kind::Quiet, Enabled::Yes).clicked() {
                acts.push(Act::CloseSheet);
            }
            if look::act(ui, ctx, "Remove", "Remove", Kind::Remove, Enabled::Yes).clicked() {
                acts.push(Act::Remove);
            }
        });
    });
    if resp.should_close() {
        acts.push(Act::CloseSheet);
    }
}
