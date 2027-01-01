// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Plugins drawer, ported from `desktop/renderer/plugins_flyout.ts`.
//!
//! The Rust app has no store seam, so the drawer behaves as the renderer's `nullProvider`: signed
//! out, nothing entitled. Store presses (Sign in, Buy, Request a quote) say so in a toast. No add-on
//! or plugin price is ever drawn. Engine routes are the bridge's: `GET /api/plugins`,
//! `POST /api/plugins/install-offered`, `POST /api/plugins/start`, `POST /api/plugins/uninstall`,
//! `GET /api/plugins/license?id=`.

mod from_file;
mod installed;
mod look;
mod posters;
mod view;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use egui::Ui;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::catalog::{self, AddonAction, CardAction, DrawerTab, FreePlugin, PremiumPlugin, Source};
use super::json::{self, Value, quote};
use crate::areas::{AreaCtx, DialogTicket, EngineCall, EngineError};
use crate::old_window::{self, Place};
use installed::InstalledPlugin;

/// Title of the toast a store press shows (no store seam in the Rust app).
pub const STORE_TITLE: &str = "Store not available yet";
/// Body of the store toast.
pub const STORE_DESC: &str =
    "Sign-in and purchases are not in the Rust app yet. Use the Electron app for them.";
/// Title of the toast an Open shows after the engine started the plugin (no web-view seam).
pub const TABS_TITLE: &str = "Plugin tabs are not in the Rust app yet";
const NO_ANSWER: &str = "The install service did not answer. Is the LUCID engine running?";

/// A card's status note (`CardNote`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Info,
    Ok,
    Danger,
}

/// One note under a card footer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) tone: Tone,
    pub(crate) text: String,
}

fn note(tone: Tone, text: impl Into<String>) -> Note {
    Note {
        tone,
        text: text.into(),
    }
}

/// An open sheet over the drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sheet {
    /// `licenseTextSheetHtml`: name, version, text.
    License(String, String, String),
    /// `addonOpenSheetHtml`: the add-on id.
    AddonRunning(&'static str),
    /// `removeSheetHtml`: id, name, and the "Also delete its data folder" box.
    Remove(String, String, bool),
    /// The review of a picked package file.
    Private(from_file::Review),
}

#[derive(Debug)]
enum Msg {
    List(Option<Value>),
    AddonInstalled(&'static str, Option<Value>),
    /// The number is the drawer open that asked: a later open shows no sheet for it.
    Started(String, Via, u64, Option<Value>),
    License(String, u64, Option<Value>),
    Removed(String, bool, Option<Value>),
    /// The picked path and what `inspect-file` said.
    Inspected(String, u64, Option<Value>),
    /// The id and name of a package installed from a file.
    FileInstalled(String, String, Option<Value>),
}

/// Where an Open came from: an add-on's opens its running sheet, and the Installed tab shows its
/// own notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    Card,
    Addon,
    /// An installed add-on's Open on the Installed tab.
    Installed,
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// A press the drawer acts on after drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    Close,
    Tab(DrawerTab),
    Search,
    External(String),
    Store,
    Card(&'static str),
    License(&'static str),
    Addon(&'static str),
    AskRemove(String),
    Remove,
    CloseSheet,
    ToggleWorlds,
    PickFile,
    InstallFile,
}

/// The Plugins drawer (`createPluginsFlyout`).
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent drawer flags, as in the TS"
)]
pub struct PluginsDrawer {
    open: bool,
    /// How many times the drawer opened.
    opens: u64,
    /// The first frame after an open: refresh, restore and focus the tab.
    fresh: bool,
    tab: DrawerTab,
    query: String,
    worlds_open: bool,
    /// An arrow key moved the tab: focus follows it next frame.
    focus_tab: bool,
    /// `None` until the engine's list first answers (`offered === null`).
    offered: Option<HashMap<String, String>>,
    /// `GET /api/plugins` rows, the one copy both tabs read; `None` until the first answer.
    installed: Option<Vec<InstalledPlugin>>,
    /// The last list call brought no list.
    list_failed: bool,
    /// The file picker that is open.
    picking: Option<DialogTicket>,
    pictures: look::Pictures,
    busy: Vec<String>,
    /// Installed add-ons that stay busy until the next list lands, so Install cannot post twice.
    settling: Vec<String>,
    notes: HashMap<String, Note>,
    sheet: Option<Sheet>,
    installed_tab: installed::InstalledTab,
    inbox: Inbox,
}

impl PluginsDrawer {
    /// Opens the drawer on `tab`; while open it only switches tab (`open(tier)`).
    pub fn open_tab(&mut self, tab: DrawerTab) {
        if !self.open {
            self.open = true;
            self.opens += 1;
            self.fresh = true;
            self.worlds_open = false;
        }
        self.tab = tab;
    }

    /// Opens on Premium, the tab every open without a named tab lands on.
    pub fn open(&mut self) {
        if !self.open {
            self.open_tab(DrawerTab::Premium);
        }
    }

    /// Closes the drawer and any sheet.
    pub fn close(&mut self) {
        self.open = false;
        self.sheet = None;
        self.picking = None;
        self.pictures.clear();
    }

    /// Whether the drawer is open (`isOpen`).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The tab on show.
    pub fn tab(&self) -> DrawerTab {
        self.tab
    }

    /// Draws the drawer into `ui` while open.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
        self.installed_tab.drain(ctx);
        if self.installed_tab.take_wants_list() {
            self.refresh(ctx);
        }
        if !self.open {
            return;
        }
        let fresh = std::mem::take(&mut self.fresh);
        if fresh {
            self.refresh(ctx);
            self.installed_tab.restore_auto(ctx);
        }
        self.poll_picker(ctx);
        let had_sheet = self.sheet.is_some();
        self.focus_tab |= fresh;
        let acts = view::draw(ui, ctx, self);
        for a in acts {
            self.act(ctx, a);
        }
        if let Some(id) = self.installed_tab.take_open_addon()
            && let Some(p) = addon(&id)
        {
            self.start(ctx, p.id, p.name, Via::Installed);
        }
        if !had_sheet && ui.input(|i| i.key_pressed(egui::Key::Escape)) && self.open {
            self.close();
        }
    }

    fn post(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: String,
        wrap: impl FnOnce(Option<Value>) -> Msg + Send + 'static,
    ) {
        self.call(ctx, EngineCall::post(path, body), wrap);
    }

    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Option<Value>) -> Msg + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r: Result<String, EngineError>| {
                let v = r.ok().as_deref().and_then(json::envelope_data);
                inbox.lock().expect("plugins inbox poisoned").push(wrap(v));
            }),
        );
    }

    /// `refresh`: the installed list and the offered add-ons (signed out: no entitlements).
    fn refresh(&self, ctx: &AreaCtx<'_>) {
        self.call(ctx, EngineCall::get("/api/plugins"), Msg::List);
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let msgs = std::mem::take(&mut *self.inbox.lock().expect("plugins inbox poisoned"));
        for m in msgs {
            self.land(ctx, m);
        }
    }

    fn land(&mut self, ctx: &AreaCtx<'_>, m: Msg) {
        match m {
            Msg::List(v) => {
                self.busy.retain(|b| !self.settling.contains(b));
                self.settling.clear();
                // A list that did not come says so and keeps the rows of the last one: no answer is
                // not "nothing installed".
                let listed = v.filter(|v| v.get("plugins").and_then(Value::as_array).is_some());
                self.list_failed = listed.is_none();
                let Some(v) = listed else { return };
                self.installed = Some(rows_of(&v));
                self.offered = Some(
                    v.get("offered")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .map(|o| {
                            (
                                json::str_or_empty(o, "id"),
                                json::str_or_empty(o, "version"),
                            )
                        })
                        .collect(),
                );
            }
            Msg::AddonInstalled(id, v) => self.addon_installed(ctx, id, v),
            Msg::Inspected(path, opened, v) => self.inspected(ctx, path, opened, v.as_ref()),
            Msg::FileInstalled(id, name, v) => self.file_installed(ctx, &id, &name, v.as_ref()),
            Msg::Started(id, via, opened, v) => {
                self.started(ctx, &id, via, opened, v.as_ref());
            }
            Msg::License(id, opened, v) => {
                if !self.shows(opened) {
                    return;
                }
                let text = v
                    .as_ref()
                    .filter(|v| v.get("ok").and_then(Value::as_bool) == Some(true))
                    .and_then(|v| v.get("text").and_then(Value::as_str))
                    .filter(|t| !t.is_empty());
                let (Some(text), Some(p)) = (text, premium(&id)) else {
                    Self::external(ctx, catalog::PLUGIN_LICENSE_URL);
                    return;
                };
                let version = v
                    .as_ref()
                    .and_then(|v| v.get("version").and_then(Value::as_str))
                    .map(str::to_owned)
                    .or_else(|| self.row(&id).map(|r| r.version.clone()))
                    .unwrap_or_default();
                self.sheet = Some(Sheet::License(p.name.to_owned(), version, text.to_owned()));
            }
            Msg::Removed(id, keep, v) => {
                let name = self.row(&id).map_or_else(|| id.clone(), |r| r.name.clone());
                let ok = v
                    .as_ref()
                    .and_then(|v| v.get("ok"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if !ok {
                    let why = v
                        .as_ref()
                        .and_then(|v| v.get("error").and_then(Value::as_str))
                        .map_or_else(|| ".".to_owned(), |e| format!(": {e}"));
                    self.notes.insert(
                        id,
                        note(Tone::Danger, format!("{name} was not removed{why}")),
                    );
                    return;
                }
                self.notes.remove(&id);
                self.refresh(ctx);
                let desc = if keep {
                    "Its data folder was kept."
                } else {
                    "Its data folder was deleted too."
                };
                ctx.toast(ToastOpts::new(format!("{name} was removed"), desc).timeout(5000.0));
            }
        }
    }

    fn addon_installed(&mut self, ctx: &AreaCtx<'_>, id: &'static str, v: Option<Value>) {
        let ok = v
            .as_ref()
            .and_then(|v| v.get("ok"))
            .and_then(Value::as_bool)
            == Some(true);
        if ok {
            // `finally` runs after `await refresh()`: busy until the list lands.
            self.settling.push(id.to_owned());
        } else {
            self.busy.retain(|b| b != id);
        }
        let name = addon(id).map_or(id, |p| p.name);
        let Some(v) = v else {
            self.notes
                .insert(id.to_owned(), note(Tone::Danger, NO_ANSWER));
            return;
        };
        if v.get("ok").and_then(Value::as_bool) != Some(true) {
            let gate = json::str_or_empty(&v, "gate");
            let why = format!(
                "{}: {}",
                catalog::gate_text(&gate).unwrap_or(&gate),
                json::str_or_empty(&v, "reason")
            );
            self.notes.insert(
                id.to_owned(),
                note(Tone::Danger, format!("Not installed. {why}")),
            );
            ctx.toast(
                ToastOpts::new(format!("{name} was not installed"), why).tone(ToastTone::Danger),
            );
            return;
        }
        self.refresh(ctx);
        let version = json::str_or_empty(&v, "version");
        self.notes.insert(
            id.to_owned(),
            note(
                Tone::Ok,
                format!("Installed version {version}. Nothing runs until you open it."),
            ),
        );
        ctx.toast(
            ToastOpts::new(
                format!("{name} is installed"),
                "Open it to start it and see how to use it.",
            )
            .timeout(6000.0),
        );
    }

    /// Whether the drawer open that sent a request is still the one on screen.
    fn shows(&self, opened: u64) -> bool {
        self.open && self.opens == opened
    }

    fn started(&mut self, ctx: &AreaCtx<'_>, id: &str, via: Via, opened: u64, v: Option<&Value>) {
        let name = premium(id)
            .map(|p| p.name.to_owned())
            .or_else(|| addon(id).map(|p| p.name.to_owned()))
            .or_else(|| self.row(id).map(|r| r.name.clone()))
            .unwrap_or_else(|| id.to_owned());
        let ok = v.and_then(|v| v.get("ok")).and_then(Value::as_bool) == Some(true);
        if !ok {
            let why = v
                .and_then(|v| v.get("error").and_then(Value::as_str))
                .filter(|e| !e.is_empty())
                .map_or_else(|| ".".to_owned(), |e| format!(": {e}"));
            let text = format!("{name} did not start{why}");
            if via == Via::Installed {
                self.installed_tab
                    .set_note(id, Some((installed::NoteTone::Danger, text)));
            } else {
                self.notes.insert(id.to_owned(), note(Tone::Danger, text));
            }
            return;
        }
        if via == Via::Installed {
            self.installed_tab.set_note(id, None);
        } else {
            self.notes.remove(id);
        }
        match addon(id).filter(|_| via != Via::Card) {
            Some(a) => {
                if a.page {
                    old_window::open_or(ctx, Place::new(&name, format!("plugin/{id}")), || {
                        tabs_toast(&name)
                    });
                }
                if self.shows(opened) {
                    self.sheet = Some(Sheet::AddonRunning(a.id));
                }
            }
            None => old_window::open_or(ctx, Place::new(&name, format!("plugin/{id}")), || {
                tabs_toast(&name)
            }),
        }
    }

    fn row(&self, id: &str) -> Option<&InstalledPlugin> {
        self.installed.as_deref()?.iter().find(|r| r.id == id)
    }

    fn external(ctx: &AreaCtx<'_>, url: &str) {
        if ctx.open_external(url).is_err() {
            ctx.toast(
                ToastOpts::new(
                    "This link cannot be opened",
                    "Only http and https links open in the browser.",
                )
                .tone(ToastTone::Warn)
                .timeout(6000.0),
            );
        }
    }

    /// `actionFor`: signed out, nothing entitled, gov `none`.
    pub(crate) fn action_for(&self, p: &PremiumPlugin) -> CardAction {
        let facts = self.row(p.id).map(InstalledPlugin::facts);
        let installed = facts.as_ref();
        catalog::decide_card_action(
            p,
            &catalog::CardFacts {
                signed_in: false,
                entitlement: None,
                sponsor: None,
                gov: catalog::GovAccessStatus::None,
                installed_version: catalog::store_installed_version(installed),
                busy: self.busy.iter().any(|b| b == p.id),
                now_iso: "",
            },
        )
    }

    /// `addonActionFor`.
    pub(crate) fn addon_action_for(&self, id: &str) -> AddonAction {
        let facts = self.row(id).map(InstalledPlugin::facts);
        catalog::decide_addon_action(&catalog::AddonFacts {
            listed: self.offered.is_some(),
            offered_version: self
                .offered
                .as_ref()
                .and_then(|o| o.get(id))
                .map(String::as_str),
            installed: facts.as_ref(),
            busy: self.busy.iter().any(|b| b == id),
        })
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, a: Act) {
        match a {
            Act::Close => self.close(),
            Act::Tab(t) => self.tab = t,
            Act::Search => {}
            Act::External(url) => Self::external(ctx, &url),
            Act::Store => {
                old_window::open_or(ctx, Place::new("Plugin store", "plugins"), store_toast);
            }
            Act::PickFile => self.pick_file(ctx),
            Act::InstallFile => self.install_reviewed(ctx),
            Act::CloseSheet => self.sheet = None,
            Act::ToggleWorlds => self.worlds_open = !self.worlds_open,
            Act::License(id) => {
                let facts = self.row(id).map(InstalledPlugin::facts);
                if catalog::store_installed_version(facts.as_ref()).is_none() {
                    Self::external(ctx, catalog::PLUGIN_LICENSE_URL);
                } else {
                    let path = format!("/api/plugins/license?id={}", encode(id));
                    let opened = self.opens;
                    self.call(ctx, EngineCall::get(path), move |v| {
                        Msg::License(id.to_owned(), opened, v)
                    });
                }
            }
            Act::Card(id) => self.card(ctx, id),
            Act::Addon(id) => self.addon_act(ctx, id),
            Act::AskRemove(id) => {
                if let Some(r) = self.row(&id).filter(|r| r.source == Source::Private) {
                    self.sheet = Some(Sheet::Remove(id, r.name.clone(), false));
                }
            }
            Act::Remove => {
                let Some(Sheet::Remove(id, _, delete)) = self.sheet.take() else {
                    return;
                };
                // The list may have changed under the sheet, and the engine removes by id alone.
                if !self.row(&id).is_some_and(|r| r.source == Source::Private) {
                    return;
                }
                let keep = !delete;
                let body = format!(r#"{{"id":{},"keepData":{keep}}}"#, quote(&id));
                self.post(ctx, "/api/plugins/uninstall", body, move |v| {
                    Msg::Removed(id, keep, v)
                });
            }
        }
    }

    fn card(&mut self, ctx: &AreaCtx<'_>, id: &'static str) {
        let Some(p) = premium(id) else { return };
        match self.action_for(p) {
            CardAction::Visit { url, .. } => Self::external(ctx, &url),
            CardAction::Signin
            | CardAction::RequestAccess { .. }
            | CardAction::Buy { .. }
            | CardAction::Redeem
            | CardAction::Install
            | CardAction::Update { .. } => {
                old_window::open_or(ctx, Place::new("Plugin store", "plugins"), store_toast);
            }
            CardAction::Open => self.start(ctx, p.id, p.name, Via::Card),
            CardAction::OpenWorld => ctx.toast(
                ToastOpts::new(
                    format!("{} is installed", p.name),
                    "Open the Visualize view and pick it in the style picker.",
                )
                .timeout(6000.0),
            ),
            CardAction::AccessPending
            | CardAction::Installing
            | CardAction::ComingSoon
            | CardAction::Owned { .. } => {}
        }
    }

    fn start(&mut self, ctx: &AreaCtx<'_>, id: &'static str, name: &str, via: Via) {
        let text = format!("Starting {name}.");
        if via == Via::Installed {
            self.installed_tab
                .set_note(id, Some((installed::NoteTone::Info, text)));
        } else {
            self.notes.insert(id.to_owned(), note(Tone::Info, text));
        }
        let opened = self.opens;
        self.post(
            ctx,
            "/api/plugins/start",
            format!(r#"{{"id":{}}}"#, quote(id)),
            move |v| Msg::Started(id.to_owned(), via, opened, v),
        );
    }

    fn addon_act(&mut self, ctx: &AreaCtx<'_>, id: &'static str) {
        let Some(p) = addon(id) else { return };
        match self.addon_action_for(id) {
            AddonAction::Install { .. } | AddonAction::Update { .. } => {
                self.busy.push(id.to_owned());
                self.notes.insert(
                    id.to_owned(),
                    note(
                        Tone::Info,
                        "Checking the signature, checksums, and security scan.",
                    ),
                );
                self.post(
                    ctx,
                    "/api/plugins/install-offered",
                    format!(r#"{{"id":{}}}"#, quote(id)),
                    move |v| Msg::AddonInstalled(id, v),
                );
            }
            AddonAction::Open => self.start(ctx, p.id, p.name, Via::Addon),
            AddonAction::Checking | AddonAction::NotOffered | AddonAction::Installing => {}
        }
    }
}

fn store_toast() -> ToastOpts {
    ToastOpts::new(STORE_TITLE, STORE_DESC)
        .tone(ToastTone::Warn)
        .timeout(6000.0)
}

/// The toast after the engine started a plugin: there is no web view seam to show it in a tab.
fn tabs_toast(name: &str) -> ToastOpts {
    ToastOpts::new(
        TABS_TITLE,
        format!("{name} is running. Open it in the Electron app to see it."),
    )
    .tone(ToastTone::Info)
    .timeout(6000.0)
}

/// `GET /api/plugins` rows.
fn rows_of(v: &Value) -> Vec<InstalledPlugin> {
    v.get("plugins")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(InstalledPlugin::from_value)
        .collect()
}

/// `encodeURIComponent` for an id.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn premium(id: &str) -> Option<&'static PremiumPlugin> {
    catalog::PREMIUM_PLUGINS.iter().find(|p| p.id == id)
}

fn addon(id: &str) -> Option<&'static FreePlugin> {
    catalog::FREE_PLUGINS
        .iter()
        .find(|p| p.id == id && p.status == catalog::FreeStatus::AddOn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_encode_uri_component() {
        assert_eq!(encode("world-utah"), "world-utah");
        assert_eq!(encode("a b/c&"), "a%20b%2Fc%26");
    }
}
