// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Local Providers card (`app.ts` `hydrateLocalProviders` and its click handlers, built by
//! `local_providers_ui.ts` `localProvidersCardBody`): provider rows with status pill, enable and
//! enclave toggles, Test, Discover, Key and remove; the model endpoint mailbox rows with their
//! in-row host confirm; the tool-output window select; and the add form with preset chips.
//! Engine replies land in an inbox and are read on the next frame, as in [`super::hub_ui`].

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::areas::settings::form::{after_last_row, clicked_once};
use egui::{Color32, Key, RichText, ScrollArea, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Chip, Span, check, note_rich, select, skeleton};
use lucid_ui_kit::parts::{Button, ButtonKind, NoteTone, TextInput, Tone as KitTone, keyed, tag};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::hub_ui::Typed;
use super::local_model::{
    AuthKind, EndpointAction, EndpointCfg, EndpointListing, EndpointReview, HostClass,
    LocalProviderDef, LpForm, MAILBOX_NOTE, MIN_CONTEXT_WINDOW, ResultWindowView, RwSetting, Tone,
    commas, context_field_value, draft_from_form, is_vault_ref, models_field_value, own_vault_ref,
    provider_status, provider_subline, provider_with_discovered,
};
use super::local_presets::{
    CHIPS_LABEL, LOCAL_MODEL_PRESETS, LocalModelDef, preset_chip_label, preset_chip_tip,
};
use crate::areas::settings::form::{
    COL_GAP, ROW_GAP, bare_row, field_width, fold_form, icon_btn, name_lines, name_lines_height,
    note_lead, pick, plain_row, rule, saved_row, select_width, split_row, split_row_in_order,
    trail_width,
};
use crate::areas::{AreaCtx, EngineCall, EngineError};

/// Card title and subtitle (`LP_CARD_TITLE`, `LP_CARD_SUB`).
pub const TITLE: (&str, &str) = (
    "Local Providers",
    "self-hosted \u{b7} Ollama \u{b7} vLLM \u{b7} VPN",
);
/// The intro note.
pub const INTRO: &str = "Point LUCID at a self-hosted or custom OpenAI-compatible LLM - Ollama, llama.cpp, vLLM, LM Studio, or a box reached over a VPN tunnel (bring the tunnel up in your VPN client first). The endpoint + models live here; the API key goes only into the OS-encrypted vault. Changes apply on the next app restart.";
/// The empty state.
pub const EMPTY: &str =
    "No local providers yet. Add a self-hosted or custom OpenAI-compatible endpoint below.";
/// Enclave attestation label.
pub const ENCLAVE_LABEL: &str = "DGX enclave host, CUI-authorized";
const ENCLAVE_TIP: &str = "Tick only for a DGX box inside your enclave. Under CUI lockdown its models become an allowed route next to AskSage (your own lockdown only; an organization-managed lockdown stays AskSage-only).";
/// Add form placeholders, also the fields' accessible names.
pub const PH_NAME: &str = "Name (e.g. Hybrid/Private Cloud LLM)";
/// Base URL placeholder.
pub const PH_URL: &str = "Base URL (e.g. http://localhost:11434/v1)";
/// Model ids placeholder.
pub const PH_MODELS: &str = "Model ids, comma-separated (e.g. llama3.1:8b, gemma3:12b)";
/// Context window placeholder.
pub const PH_CTX: &str =
    "Context window in tokens, for every model above (default 8192; Discover fills it)";
/// Key placeholder.
pub const PH_KEY: &str = "API key / token (stored in the vault)";
/// Row key placeholder.
pub const PH_REKEY: &str = "Paste the key/token -> OS-encrypted vault";
/// External tick label.
pub const EXTERNAL_LABEL: &str = "This endpoint is on the public internet (external). Leave off for a LAN / VPN / localhost box.";
const TEST_TIP: &str = "Check the endpoint is reachable (no key sent)";

type Inbox = Arc<Mutex<Vec<Msg>>>;
type Reply = Result<Value, String>;

/// What `GET /api/local-providers` gave.
#[derive(Debug, Clone, PartialEq)]
enum Load {
    Idle,
    Loading,
    Ready(Vec<LocalProviderDef>),
    NotRunning,
    Failed(String),
}

#[derive(Debug)]
enum Msg {
    List(Reply, Started),
    Vault(HashSet<String>),
    Window(Option<ResultWindowView>),
    Endpoints(Option<EndpointListing>),
    WindowSaved(bool),
    Tested(String, Reply),
    FormDiscovered(String, Reply),
    RowDiscovered(String, Reply),
    RowSaved(LocalProviderDef, Vec<String>, Vec<String>, Reply),
    /// The providers as they are before a row's key is written: the provider as the row showed it, the
    /// entry the key goes to, and the key.
    Checked(LocalProviderDef, Bind, Typed, Reply),
    KeyStored(KeyFor, Reply),
    /// The providers as they are after a key was stored: the one it belongs to is saved with its ref.
    Bind(LocalProviderDef, Reply),
    Saved(LocalProviderDef, Reply),
    Enclave(String, bool, Reply),
    Rebound(String, Reply),
    Enabled(String, bool, Result<(), String>),
    EndpointAdded(String, Reply),
    Removed(Result<(), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Started {
    Yes,
    No,
}

/// Which save a vault store precedes.
#[derive(Debug)]
enum KeyFor {
    /// The add form's new provider, saved with this vault ref next.
    Add(LocalProviderDef),
    /// A row's key; `bind` when the provider must be saved with the ref.
    Row(LocalProviderDef, Bind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bind {
    Yes,
    No,
}

/// The Local Providers card's state across frames.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one thing the card remembers"
)]
#[derive(Debug)]
pub struct LocalScreen {
    list: Load,
    vault: HashSet<String>,
    window: Option<ResultWindowView>,
    endpoints: Option<EndpointListing>,
    add_open: bool,
    form: LpForm,
    key: Typed,
    rekey: Option<String>,
    rekey_text: Typed,
    confirms: Vec<String>,
    /// An endpoint the engine asked to confirm again, with its reasons.
    reconfirm: Option<(String, String)>,
    busy: Option<String>,
    /// The provider of the form is being saved; it is added once.
    adding: bool,
    /// A provider is being removed; Remove is off until the list without it is here.
    removing: bool,
    /// A row's key is on its way to the vault and its provider; the field is off until that ended.
    rekeying: bool,
    /// The next load leaves the open key field and what is typed in it.
    keep_key: bool,
    focus_url: bool,
    pending_preset: Option<String>,
    inbox: Inbox,
}

impl Default for LocalScreen {
    fn default() -> Self {
        Self::new()
    }
}

/// The `data` of an `{ok, data, error}` reply, or a short reason.
fn reply_data(res: Result<String, EngineError>) -> Reply {
    let body = res.map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("unreadable reply: {e}"))?;
    if v.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the engine refused the request")
            .to_owned())
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn unreachable_hint(url: &str) -> &'static str {
    if url.starts_with("https") {
        " Check the VPN tunnel, TLS cert, and port."
    } else {
        " Check the host/port - is the server running?"
    }
}

fn status_of(d: &Value) -> String {
    d.get("status")
        .and_then(Value::as_u64)
        .map_or_else(|| "undefined".to_owned(), |n| n.to_string())
}

fn flag(d: &Value, k: &str) -> bool {
    d.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn error_or(d: &Value, fallback: &str) -> String {
    d.get("error")
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_owned()
}

fn models_of(d: &Value) -> Vec<LocalModelDef> {
    d.get("models")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(LocalModelDef::from_json).collect())
        .unwrap_or_default()
}

fn warn(title: &str, desc: impl Into<String>) -> ToastOpts {
    ToastOpts::new(title, desc).tone(ToastTone::Warn)
}

fn danger(title: &str, desc: impl Into<String>) -> ToastOpts {
    ToastOpts::new(title, desc).tone(ToastTone::Danger)
}

/// A key that is in the vault while its provider was not saved with the reference.
fn unbound(name: &str, why: &str) -> ToastOpts {
    let desc = format!("The key is in the vault, but {name} does not use it yet. {why}");
    danger("Couldn't save the provider", desc)
}

/// Said when a key was typed for another address than the provider has now.
const ADDRESS_CHANGED: &str =
    "Its address was changed meanwhile: check it, then save the key again.";

/// A click to act on after the frame's drawing.
#[derive(Debug)]
enum Action {
    Retry,
    Enable(String, bool),
    Enclave(String, bool),
    Test(String),
    Discover(String),
    ToggleKey(String),
    SaveKey(String),
    Remove(String),
    Window(RwSetting),
    ToggleAdd,
    Preset(&'static str),
    FormDiscover,
    Add,
    EndpointAdd(String),
    EndpointConfirm(String, String, String),
    EndpointCancel(String),
}

impl LocalScreen {
    /// A card that loads on its first frame.
    pub fn new() -> Self {
        Self {
            list: Load::Idle,
            vault: HashSet::new(),
            window: None,
            endpoints: None,
            add_open: false,
            form: LpForm {
                auth: "none".to_owned(),
                ..LpForm::default()
            },
            key: Typed::default(),
            rekey: None,
            rekey_text: Typed::default(),
            confirms: Vec::new(),
            reconfirm: None,
            busy: None,
            adding: false,
            removing: false,
            rekeying: false,
            keep_key: false,
            focus_url: false,
            pending_preset: None,
            inbox: Arc::default(),
        }
    }

    /// Pre-fills the add form with a preset's model id once the card has loaded, as a hub
    /// "Local & self-hosted" preset tile does (`pendingLocalPreset`).
    pub fn apply_preset(&mut self, id: &str) {
        self.pending_preset = Some(id.to_owned());
    }

    fn sink(&self) -> impl Fn(Msg) + Send + 'static {
        let inbox = Arc::clone(&self.inbox);
        move |m| inbox.lock().unwrap_or_else(PoisonError::into_inner).push(m)
    }

    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Reply) -> Msg + Send + 'static,
    ) {
        let push = self.sink();
        ctx.engine()
            .call(call, Box::new(move |res| push(wrap(reply_data(res)))));
    }

    fn post(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: &Value,
        wrap: impl FnOnce(Reply) -> Msg + Send + 'static,
    ) {
        self.call(ctx, EngineCall::post(path, body.to_string()), wrap);
    }

    /// `hydrateLocalProviders`: the list, the vault refs, the window and the mailbox. The card is
    /// redrawn from scratch in app.ts, so the add form, key fields and confirms reset too.
    fn load(&mut self, ctx: &AreaCtx<'_>) {
        if !matches!(self.list, Load::Ready(_)) {
            self.list = Load::Loading;
        }
        self.reset_add();
        if !std::mem::take(&mut self.keep_key) {
            self.rekey = None;
            self.rekey_text.0.clear();
        }
        self.confirms.clear();
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/local-providers"),
            Box::new(move |res| {
                let started = if matches!(res, Err(EngineError::NotStarted)) {
                    Started::No
                } else {
                    Started::Yes
                };
                push(Msg::List(reply_data(res), started));
            }),
        );
        self.call(ctx, EngineCall::get("/api/vault/list"), |r| {
            Msg::Vault(
                r.ok()
                    .and_then(|d| d.get("entries").and_then(Value::as_array).cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|c| c.get("ref").and_then(Value::as_str).map(str::to_owned))
                    .collect(),
            )
        });
        self.call(ctx, EngineCall::get("/api/result-window"), |r| {
            Msg::Window(
                r.ok()
                    .filter(Value::is_object)
                    .map(|d| ResultWindowView::from_json(&d)),
            )
        });
        self.call(ctx, EngineCall::get("/api/model-endpoints"), |r| {
            Msg::Endpoints(
                r.ok()
                    .filter(Value::is_object)
                    .map(|d| EndpointListing::from_json(&d)),
            )
        });
    }

    /// Closes the add form and drops everything typed into it, the key first of all.
    fn reset_add(&mut self) {
        self.add_open = false;
        self.form = LpForm {
            auth: "none".to_owned(),
            ..LpForm::default()
        };
        self.key.0.clear();
    }

    /// Reads landed replies, drawn or not: a key that is stored still has to be bound to its
    /// provider when the user has moved on.
    pub fn background(&mut self, ctx: &AreaCtx<'_>) {
        if self.drain(ctx) {
            self.load(ctx);
        }
    }

    fn provider(&self, id: &str) -> Option<&LocalProviderDef> {
        match &self.list {
            Load::Ready(l) => l.iter().find(|p| p.id == id),
            _ => None,
        }
    }

    fn provider_mut(&mut self, id: &str) -> Option<&mut LocalProviderDef> {
        match &mut self.list {
            Load::Ready(l) => l.iter_mut().find(|p| p.id == id),
            _ => None,
        }
    }

    fn upsert(
        &self,
        ctx: &AreaCtx<'_>,
        def: &LocalProviderDef,
        wrap: impl FnOnce(Reply) -> Msg + Send + 'static,
    ) {
        self.post(
            ctx,
            "/api/local-providers",
            &json!({ "provider": def.to_json() }),
            wrap,
        );
    }

    fn store_key(
        &self,
        ctx: &AreaCtx<'_>,
        def: &LocalProviderDef,
        vault_ref: &str,
        secret: &str,
        then: KeyFor,
    ) {
        let kind = if def.auth_kind == AuthKind::Basic {
            "basic"
        } else {
            "apikey"
        };
        let body = json!({ "ref": vault_ref, "kind": kind, "value": secret, "label": format!("Local Provider \u{b7} {}", def.name) });
        self.post(ctx, "/api/vault/put", &body, move |r| {
            Msg::KeyStored(then, r)
        });
    }

    /// Applies landed replies; true when the card should load again.
    #[expect(clippy::too_many_lines, reason = "one arm per reply, each a few lines")]
    fn drain(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let mut refresh = false;
        for m in msgs {
            if matches!(m, Msg::List(..)) {
                self.removing = false;
            }
            if matches!(m, Msg::Saved(..) | Msg::KeyStored(KeyFor::Add(_), Err(_))) {
                self.adding = false;
            }
            if let Msg::KeyStored(KeyFor::Row(_, bind), r) = &m {
                // A stored key leaves its field once its provider uses it; a refused one stays for
                // another try.
                if r.is_ok() && *bind == Bind::No {
                    self.rekey_text.0.clear();
                }
                self.rekeying = r.is_ok() && *bind == Bind::Yes;
            }
            if matches!(m, Msg::Rebound(..)) {
                self.rekeying = false;
            }
            match m {
                Msg::List(Ok(d), _) => {
                    let list = d
                        .get("providers")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(LocalProviderDef::from_json).collect())
                        .unwrap_or_default();
                    self.list = Load::Ready(list);
                    if let Some(id) = self.pending_preset.take() {
                        self.fill_preset(&id);
                    }
                }
                Msg::List(Err(_), Started::No) => self.list = Load::NotRunning,
                Msg::List(Err(why), Started::Yes) => {
                    if matches!(self.list, Load::Ready(_)) {
                        ctx.toast(danger("Couldn't refresh local providers", why));
                    } else {
                        self.list = Load::Failed(why);
                    }
                }
                Msg::Vault(v) => self.vault = v,
                Msg::Window(w) => self.window = w,
                Msg::Endpoints(e) => {
                    if let Some((id, why)) = self.reconfirm.take() {
                        let fresh = e.as_ref().is_some_and(|l| {
                            l.rows().any(|(c, r)| {
                                c.id == id
                                    && !r.confirm.is_empty()
                                    && r.action != EndpointAction::Added
                            })
                        });
                        if fresh {
                            self.confirms.push(id);
                        } else {
                            ctx.toast(warn("Confirm the host first", why));
                        }
                    }
                    self.endpoints = e;
                }
                Msg::WindowSaved(ok) => {
                    refresh = true;
                    ctx.toast(if ok {
                        ToastOpts::new(
                            "Tool output window saved",
                            "It applies the next time LUCID starts.",
                        )
                        .timeout(3200.0)
                    } else {
                        warn("Couldn't save", "The tool output window was not changed.")
                            .timeout(4000.0)
                    });
                }
                Msg::Tested(u, r) => match r {
                    Ok(d) if flag(&d, "reachable") => {
                        let auth = if flag(&d, "authed") {
                            " \u{b7} auth required (the key is sent at run time, from the vault)"
                        } else {
                            ""
                        };
                        ctx.toast(ToastOpts::new(
                            "Endpoint reachable",
                            format!("HTTP {}{auth}.", status_of(&d)),
                        ));
                    }
                    r => {
                        let why = r.ok().map_or_else(
                            || "no response.".to_owned(),
                            |d| error_or(&d, "no response."),
                        );
                        ctx.toast(danger(
                            "Not reachable",
                            format!("{why}{}", unreachable_hint(&u)),
                        ));
                    }
                },
                Msg::FormDiscovered(u, r) => self.form_discovered(ctx, &u, r),
                Msg::RowDiscovered(id, r) => self.row_discovered(ctx, &id, r),
                Msg::RowSaved(def, added, removed, r) => match r {
                    Ok(d) if flag(&d, "saved") => {
                        refresh = true;
                        let changes = [
                            if added.is_empty() {
                                String::new()
                            } else {
                                format!("+{}", added.len())
                            },
                            if removed.is_empty() {
                                String::new()
                            } else {
                                format!("-{}", removed.len())
                            },
                        ]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                        let n = def.models.len();
                        ctx.toast(ToastOpts::new(
                            format!(
                                "{n} model{} from the endpoint",
                                if n == 1 { "" } else { "s" }
                            ),
                            format!(
                                "{}. Restart LUCID to apply.",
                                if changes.is_empty() {
                                    "no change"
                                } else {
                                    &changes
                                }
                            ),
                        ));
                    }
                    r => ctx.toast(danger(
                        "Could not save",
                        r.err()
                            .unwrap_or_else(|| "the provider was rejected.".to_owned()),
                    )),
                },
                Msg::Checked(shown, bind, key, r) => {
                    let ended = self.store_checked(ctx, &shown, bind, &key.0, r);
                    self.rekeying &= !ended;
                    refresh |= ended;
                }
                Msg::KeyStored(_, Err(why)) => ctx.toast(danger("Couldn't store the key", why)),
                Msg::KeyStored(KeyFor::Add(def), Ok(_)) => self.upsert(ctx, &def, {
                    let d = def.clone();
                    move |r| Msg::Saved(d, r)
                }),
                Msg::KeyStored(KeyFor::Row(def, Bind::Yes), Ok(_)) => {
                    let list = EngineCall::get("/api/local-providers");
                    self.call(ctx, list, move |r| Msg::Bind(def, r));
                }
                Msg::Bind(stored, r) => {
                    let ended = self.bind_key(ctx, stored, r);
                    self.rekeying &= !ended;
                    refresh |= ended;
                }
                Msg::KeyStored(KeyFor::Row(def, Bind::No), Ok(_)) => {
                    refresh = true;
                    ctx.toast(ToastOpts::new(
                        "Key stored in the vault",
                        format!("{} - restart to apply.", def.name),
                    ));
                }
                Msg::Rebound(name, r) => {
                    refresh = true;
                    ctx.toast(match r {
                        Ok(d) if flag(&d, "saved") => ToastOpts::new(
                            "Key stored in the vault",
                            format!("{name} - restart to apply."),
                        ),
                        r => unbound(&name, &r.err().unwrap_or_else(|| "Try again.".to_owned())),
                    });
                }
                Msg::Enabled(id, on, r) => {
                    if let Err(why) = r {
                        if let Some(p) = self.provider_mut(&id) {
                            p.enabled = !on;
                        }
                        ctx.toast(danger("Provider not changed", why));
                        refresh = true;
                    }
                }
                Msg::Saved(def, r) => match r {
                    Ok(d) if flag(&d, "saved") => {
                        refresh = true;
                        ctx.toast(ToastOpts::new(
                            "Local provider added",
                            format!("{} - takes effect on the next app restart.", def.name),
                        ));
                    }
                    r => ctx.toast(danger(
                        "Couldn't save the provider",
                        r.err().unwrap_or_else(|| "save error".to_owned()),
                    )),
                },
                Msg::Enclave(id, on, r) => {
                    refresh = true;
                    let name = self
                        .provider(&id)
                        .map(|p| p.name.clone())
                        .unwrap_or_default();
                    match r {
                        Ok(d) if flag(&d, "saved") => ctx.toast(
                            ToastOpts::new(
                                if on { "Marked as a DGX enclave host" } else { "Enclave attestation removed" },
                                if on {
                                    format!("{name}: an allowed route under your CUI lockdown (an organization-managed lockdown stays AskSage-only).")
                                } else {
                                    format!("{name} is no longer allowed under CUI lockdown.")
                                },
                            )
                            .timeout(3600.0),
                        ),
                        r => {
                            if let Some(p) = self.provider_mut(&id) {
                                p.enclave = Some(!on);
                            }
                            ctx.toast(danger("Couldn't save the attestation", r.err().unwrap_or_else(|| "save error".to_owned())));
                        }
                    }
                }
                Msg::EndpointAdded(id, r) => {
                    self.busy = None;
                    refresh |= self.endpoint_added(ctx, id, r);
                }
                Msg::Removed(r) => {
                    refresh = true;
                    if let Err(why) = r {
                        ctx.toast(danger("Provider not removed", why));
                    }
                }
            }
        }
        refresh
    }

    fn form_discovered(&mut self, ctx: &AreaCtx<'_>, u: &str, r: Reply) {
        let d = match r {
            Ok(d) if flag(&d, "reachable") => d,
            r => {
                let why = r.ok().map_or_else(
                    || "no response.".to_owned(),
                    |d| error_or(&d, "no response."),
                );
                ctx.toast(danger(
                    "Not reachable",
                    format!("{why}{}", unreachable_hint(u)),
                ));
                return;
            }
        };
        if flag(&d, "authRequired") {
            ctx.toast(warn("This endpoint needs a key", "Add the provider with its key first (the key goes to the OS-encrypted vault), then press Discover on its row. LUCID never sends a key through this probe."));
            return;
        }
        let models = models_of(&d);
        if models.is_empty() {
            ctx.toast(warn(
                "No models reported",
                format!(
                    "The endpoint answered HTTP {} with an empty list. Type the model ids by hand.",
                    status_of(&d)
                ),
            ));
            return;
        }
        self.form.models = models_field_value(&models);
        let cw = context_field_value(&models);
        if !cw.is_empty() {
            self.form.context_window.clone_from(&cw);
        }
        let sized = models
            .iter()
            .filter(|m| m.context_window.unwrap_or(0) > 0)
            .count();
        let dropped = d.get("dropped").and_then(Value::as_u64).unwrap_or(0);
        let extra = [
            if sized > 0 {
                format!("{sized} with a real context window")
            } else {
                "no context windows reported".to_owned()
            },
            if sized > 0 && cw.is_empty() {
                format!(
                    "the smallest is under {} tokens, so Context window was left for you to fill",
                    commas(MIN_CONTEXT_WINDOW)
                )
            } else {
                String::new()
            },
            if dropped > 0 {
                format!(
                    "{dropped} entr{} skipped as unusable",
                    if dropped == 1 { "y" } else { "ies" }
                )
            } else {
                String::new()
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
        let n = models.len();
        ctx.toast(ToastOpts::new(
            format!("Found {n} model{}", if n == 1 { "" } else { "s" }),
            format!("{extra}. Edit the list if you only want some of them."),
        ));
    }

    /// Writes a row's key to the vault when the provider still has the address the row showed at the
    /// press; after a change nothing is written and the key stays in its field. True when it ended here
    /// and the card should load again.
    fn store_checked(
        &mut self,
        ctx: &AreaCtx<'_>,
        shown: &LocalProviderDef,
        bind: Bind,
        key: &str,
        r: Reply,
    ) -> bool {
        let not_stored = |why: String| danger("Couldn't store the key", why);
        let list = match r {
            Ok(d) => d.get("providers").and_then(Value::as_array).cloned(),
            Err(why) => {
                ctx.toast(not_stored(why));
                self.keep_key = true;
                return true;
            }
        };
        let now = list.as_ref().map(|l| {
            let mut all = l.iter().map(LocalProviderDef::from_json);
            all.find(|p| p.id == shown.id)
        });
        let why = match now {
            Some(Some(p)) if p.base_url == shown.base_url => {
                let vault_ref = shown.vault_ref.clone().unwrap_or_default();
                self.store_key(
                    ctx,
                    &shown,
                    &vault_ref,
                    key,
                    KeyFor::Row(shown.clone(), bind),
                );
                return false;
            }
            Some(Some(_)) => format!("{} was not given the key. {ADDRESS_CHANGED}", shown.name),
            Some(None) => format!("{} was removed meanwhile.", shown.name),
            None => "The provider could not be read. Try again.".to_owned(),
        };
        ctx.toast(not_stored(why));
        self.keep_key = true;
        true
    }

    /// Saves the provider of a just stored key as it is now, with only the key's vault ref set: it may
    /// have been changed or removed while the vault was busy. True when the card should load again.
    fn bind_key(&mut self, ctx: &AreaCtx<'_>, stored: LocalProviderDef, r: Reply) -> bool {
        let name = stored.name;
        let d = match r {
            Ok(d) => d,
            Err(why) => {
                ctx.toast(unbound(&name, &why));
                return true;
            }
        };
        let Some(list) = d.get("providers").and_then(Value::as_array) else {
            ctx.toast(unbound(&name, "Try again."));
            return true;
        };
        let mut all = list.iter().map(LocalProviderDef::from_json);
        let now = all.find(|p| p.id == stored.id);
        let Some(mut def) = now else {
            let why = format!("{name} was removed meanwhile, so no provider uses it.");
            ctx.toast(warn("Key stored in the vault", why));
            return true;
        };
        // The key was typed for the address the row showed: after a change it stays in its field.
        if def.base_url != stored.base_url {
            ctx.toast(unbound(&name, ADDRESS_CHANGED));
            self.keep_key = true;
            return true;
        }
        def.vault_ref = stored.vault_ref;
        self.upsert(ctx, &def, move |r| Msg::Rebound(name, r));
        false
    }

    fn row_discovered(&self, ctx: &AreaCtx<'_>, id: &str, r: Reply) {
        let d = match r {
            Ok(d) if flag(&d, "reachable") => d,
            r => {
                let why = r.ok().map_or_else(
                    || "no response.".to_owned(),
                    |d| error_or(&d, "no response."),
                );
                ctx.toast(danger("Not reachable", why));
                return;
            }
        };
        if flag(&d, "authRequired") {
            ctx.toast(warn(
                "The endpoint refused the key",
                "Add or update the key with the Key button, then try again.",
            ));
            return;
        }
        // The provider as it is now: the user may have changed or removed it while the endpoint was asked.
        let Some(def) = self.provider(id) else {
            return;
        };
        let Some((next, added, removed)) = provider_with_discovered(def, &models_of(&d), now_ms())
        else {
            ctx.toast(warn(
                "No models reported",
                format!(
                    "HTTP {} with an empty list. The saved list was left alone.",
                    status_of(&d)
                ),
            ));
            return;
        };
        let n2 = next.clone();
        self.upsert(ctx, &next, move |r| Msg::RowSaved(n2, added, removed, r));
    }

    /// The `/api/model-endpoints/add` reply; true when the card should load again.
    fn endpoint_added(&mut self, ctx: &AreaCtx<'_>, id: String, r: Reply) -> bool {
        let d = match r {
            Ok(d) => d,
            Err(why) => {
                ctx.toast(danger("Couldn't add the endpoint", why));
                return false;
            }
        };
        let review = d.get("review").map(EndpointReview::from_json);
        match d.get("status").and_then(Value::as_str) {
            Some("confirm") => {
                let why = review.map(|r| r.confirm.join("; ")).unwrap_or_default();
                self.reconfirm = Some((id, why));
                return true;
            }
            Some("added") => {
                let name = review
                    .and_then(|r| r.provider_name)
                    .unwrap_or_else(|| "This endpoint".to_owned());
                ctx.toast(ToastOpts::new(
                    "Already added",
                    format!(
                        "{name} is already a local provider with these settings. Nothing changed."
                    ),
                ));
                return true;
            }
            _ => {}
        }
        let Some(p) = d.get("provider").filter(|p| p.is_object()) else {
            let why = d
                .get("errors")
                .and_then(|e| e.get(0))
                .and_then(Value::as_str)
                .unwrap_or("save error");
            ctx.toast(danger("Couldn't add the endpoint", why));
            return false;
        };
        let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
        let key_note = p
            .get("vaultRef")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
            .map(|r| {
                let host = review.as_ref().map_or("its host", |rv| rv.host.as_str());
                format!(" It sends the key in vault entry {r} to {host}; if the provider row says it needs a key, press Key to store it.")
            })
            .unwrap_or_default();
        let title = if d.get("status").and_then(Value::as_str) == Some("updated") {
            "Local provider updated"
        } else {
            "Local provider added"
        };
        ctx.toast(ToastOpts::new(
            title,
            format!("{name}.{key_note} Takes effect on the next app restart."),
        ));
        true
    }

    /// `applyLocalPreset`: append the id, nudge auth to bearer, name an empty provider, open the form.
    fn fill_preset(&mut self, id: &str) {
        self.add_open = true;
        let mut cur: Vec<String> = self
            .form
            .models
            .split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !cur.iter().any(|m| m == id) {
            cur.push(id.to_owned());
        }
        self.form.models = cur.join(", ");
        if self.form.auth == "none" {
            "bearer".clone_into(&mut self.form.auth);
        }
        if self.form.name.trim().is_empty() {
            "Unified LLM gateway".clone_into(&mut self.form.name);
        }
        self.focus_url = true;
    }

    #[expect(clippy::too_many_lines, reason = "one arm per control")]
    fn act(&mut self, ctx: &AreaCtx<'_>, a: Action) {
        match a {
            Action::Retry => self.load(ctx),
            Action::Enable(id, on) => {
                if let Some(p) = self.provider_mut(&id) {
                    p.enabled = on;
                }
                self.post(
                    ctx,
                    "/api/local-providers/enable",
                    &json!({ "id": id, "enabled": on }),
                    move |r| Msg::Enabled(id, on, r.map(|_| ())),
                );
            }
            Action::Enclave(id, on) => {
                let Some(p) = self.provider_mut(&id) else {
                    return;
                };
                p.enclave = Some(on);
                let mut def = p.clone();
                def.updated_at = now_ms();
                self.upsert(ctx, &def, move |r| Msg::Enclave(id, on, r));
            }
            Action::Test(u) => {
                let u = u.trim().to_owned();
                if u.is_empty() {
                    ctx.toast(warn(
                        "Enter a base URL first",
                        "Type the endpoint's base URL, then test it.",
                    ));
                    return;
                }
                ctx.toast(ToastOpts::new("Testing connection\u{2026}", u.clone()).timeout(1400.0));
                let body = json!({ "baseUrl": u });
                self.post(ctx, "/api/local-providers/test", &body, move |r| {
                    Msg::Tested(u, r)
                });
            }
            Action::Discover(id) => {
                let Some(def) = self.provider(&id) else {
                    return;
                };
                ctx.toast(
                    ToastOpts::new("Asking the endpoint\u{2026}", def.base_url.clone())
                        .timeout(1400.0),
                );
                self.post(
                    ctx,
                    "/api/local-providers/discover",
                    &json!({ "id": id }),
                    move |r| Msg::RowDiscovered(id, r),
                );
            }
            Action::ToggleKey(id) => {
                self.rekey_text.0.clear();
                self.rekey = if self.rekey.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id)
                };
            }
            Action::SaveKey(id) => {
                let Some(def) = self.provider(&id).cloned().filter(|_| !self.rekeying) else {
                    return;
                };
                let key = self.rekey_text.0.trim().to_owned();
                if key.is_empty() {
                    ctx.toast(warn(
                        "Paste the key first",
                        "It goes straight to the OS-encrypted vault.",
                    ));
                    return;
                }
                let vault_ref = def
                    .vault_ref
                    .clone()
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| own_vault_ref(&def.id));
                if !is_vault_ref(&vault_ref) {
                    ctx.toast(danger(
                        "Couldn't store the key",
                        "This provider points at a vault entry this card may not write (invalid-ref). Remove it and add it again.",
                    ));
                    return;
                }
                let bind = if def.vault_ref.as_deref() == Some(vault_ref.as_str()) {
                    Bind::No
                } else {
                    Bind::Yes
                };
                let mut next = def;
                next.vault_ref = Some(vault_ref);
                self.rekeying = true;
                // The key is for the address this row shows: read what the provider is now first.
                let list = EngineCall::get("/api/local-providers");
                self.call(ctx, list, move |r| Msg::Checked(next, bind, Typed(key), r));
            }
            Action::Remove(_) if self.removing => {}
            Action::Remove(id) => {
                self.removing = true;
                self.post(
                    ctx,
                    "/api/local-providers/delete",
                    &json!({ "id": id }),
                    |r| Msg::Removed(r.map(|_| ())),
                );
            }
            Action::Window(setting) => self.post(
                ctx,
                "/api/result-window",
                &json!({ "setting": setting.to_json() }),
                |r| Msg::WindowSaved(r.is_ok_and(|d| !d.is_null())),
            ),
            Action::ToggleAdd if self.add_open => self.reset_add(),
            Action::ToggleAdd => self.add_open = true,
            Action::Preset(id) => self.fill_preset(id),
            Action::FormDiscover => {
                let u = self.form.base_url.trim().to_owned();
                if u.is_empty() {
                    ctx.toast(warn(
                        "Enter a base URL first",
                        "Type the endpoint's base URL, then discover its models.",
                    ));
                    return;
                }
                ctx.toast(ToastOpts::new("Asking the endpoint\u{2026}", u.clone()).timeout(1400.0));
                let body = json!({ "baseUrl": u });
                self.post(ctx, "/api/local-providers/discover", &body, move |r| {
                    Msg::FormDiscovered(u, r)
                });
            }
            Action::Add if self.adding => {}
            Action::Add => self.add_from_form(ctx),
            Action::EndpointAdd(id) => {
                let needs = self.endpoints.as_ref().is_some_and(|l| {
                    l.rows().any(|(c, r)| {
                        c.id == id && !r.confirm.is_empty() && r.action != EndpointAction::Added
                    })
                });
                if needs {
                    if !self.confirms.contains(&id) {
                        self.confirms.push(id);
                    }
                    return;
                }
                self.busy = Some(id.clone());
                self.post(
                    ctx,
                    "/api/model-endpoints/add",
                    &json!({ "id": id }),
                    move |r| Msg::EndpointAdded(id, r),
                );
            }
            Action::EndpointConfirm(id, origin, vault_ref) => {
                self.busy = Some(id.clone());
                let body =
                    json!({ "id": id, "confirmOrigin": origin, "confirmVaultRef": vault_ref });
                self.post(ctx, "/api/model-endpoints/add", &body, move |r| {
                    Msg::EndpointAdded(id, r)
                });
            }
            Action::EndpointCancel(id) => self.confirms.retain(|c| *c != id),
        }
    }

    fn add_from_form(&mut self, ctx: &AreaCtx<'_>) {
        let draft = draft_from_form(&self.form, now_ms());
        let Some(mut def) = draft.def.filter(|_| draft.errors.is_empty()) else {
            let why = draft
                .errors
                .first()
                .cloned()
                .unwrap_or_else(|| "invalid".to_owned());
            ctx.toast(warn("Check the provider details", why));
            return;
        };
        if !draft.needs_key {
            self.adding = true;
            self.upsert(ctx, &def, {
                let d = def.clone();
                move |r| Msg::Saved(d, r)
            });
            return;
        }
        let key = self.key.0.trim().to_owned();
        if key.is_empty() {
            ctx.toast(warn(
                "Paste the API key",
                "It goes straight to the OS-encrypted vault.",
            ));
            return;
        }
        self.adding = true;
        let vault_ref = own_vault_ref(&def.id);
        def.vault_ref = Some(vault_ref.clone());
        self.store_key(ctx, &def, &vault_ref, &key, KeyFor::Add(def.clone()));
    }

    /// Draws the card as its own screen: title, then the body in a scroll area.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let col = |t: &str| ctx.palette().color(t).unwrap_or(Color32::GRAY);
        ui.horizontal(|ui| {
            ui.label(RichText::new(TITLE.0).size(15.0).strong().color(col("txt")));
            ui.add(
                egui::Label::new(RichText::new(TITLE.1).size(11.5).color(col("txt-3"))).truncate(),
            );
        });
        ui.separator();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| self.card_body(ui, ctx));
    }

    /// The card without title or scroll area, for a host that draws both (the Settings "Local
    /// Providers" card).
    pub(crate) fn card_body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.tick(ui, ctx);
        let mut act = None;
        self.content(ui, &mut act);
        if let Some(a) = act {
            self.act(ctx, a);
        }
    }

    /// Reads the engine again on the next frame, keeping the form and any call under way.
    pub(crate) fn reload(&mut self) {
        self.list = Load::Idle;
    }

    /// The first load, landed replies and Escape.
    fn tick(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.list == Load::Idle {
            self.load(ctx);
        }
        self.background(ctx);
        // Taken only when the card has something to close: Settings must not close with it.
        let open = self.rekey.is_some() || !self.confirms.is_empty() || self.add_open;
        if open && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.rekey = None;
            self.rekey_text.0.clear();
            self.confirms.clear();
            self.reset_add();
        }
    }

    fn content(&mut self, ui: &mut Ui, act: &mut Option<Action>) {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let why = match &self.list {
            Load::Idle | Load::Loading => {
                skeleton(ui, "Loading local providers");
                return;
            }
            Load::NotRunning => {
                "The engine is not running, so local providers cannot load.".to_owned()
            }
            Load::Failed(why) => format!("Couldn't load local providers: {why}"),
            Load::Ready(_) => {
                self.body(ui, act);
                return;
            }
        };
        note_rich(ui, NoteTone::Warn, "info", &[Span::T(&why)]);
        if icon_btn(ui, "refresh", "Retry", ButtonKind::Default).clicked() {
            *act = Some(Action::Retry);
        }
    }

    fn body(&mut self, ui: &mut Ui, act: &mut Option<Action>) {
        let Load::Ready(list) = &self.list else {
            return;
        };
        let list = list.clone();
        note_lead(ui);
        note(ui, INTRO);
        if list.is_empty() {
            note(ui, EMPTY);
        }
        if !list.is_empty() {
            rows(ui, |ui| {
                for pr in &list {
                    keyed(ui, &pr.id, |ui| self.provider_row(ui, pr, act));
                }
            });
        }
        if let Some(l) = self.endpoints.as_ref().filter(|l| !l.is_empty()) {
            note(ui, MAILBOX_NOTE);
            rows(ui, |ui| {
                for (c, r) in l.rows() {
                    keyed(ui, &c.id, |ui| self.endpoint_row(ui, c, r, act));
                }
            });
            let skipped = l.skipped_text();
            if !skipped.is_empty() {
                note(ui, &skipped);
            }
        }
        if let Some(w) = &self.window {
            window_control(ui, w, act);
        }
        if list.iter().any(|p| p.enabled) {
            let quiet = look(ui.ctx()).txt_2;
            CAPTION.label(
                ui,
                "New or changed providers apply after a restart: quit and reopen LUCID.",
                quiet,
            );
        }
        self.add_form(ui, act);
    }

    fn provider_row(&mut self, ui: &mut Ui, pr: &LocalProviderDef, act: &mut Option<Action>) {
        let authed = pr.auth_kind != AuthKind::None;
        let (label, tone) = provider_status(pr, &self.vault);
        let tone = if tone == Tone::Warn {
            KitTone::Amber
        } else {
            KitTone::Green
        };
        // The box and the buttons stand in the middle of all the lines (`.lp-row`).
        let height = if pr.external {
            name_lines_height(1).max(27.0)
        } else {
            name_lines_height(1) + ENCLAVE_H
        };
        saved_row(ui, |ui| {
            let mut flipped = None;
            let mut enclave = None;
            // Left to right, as they stand.
            let test = Button::new("Test");
            let discover = Button::new("Discover");
            let key = authed.then(|| Button::new("Key"));
            let gone = Button::new("Remove this provider").icon("close");
            let gone = gone.kind(ButtonKind::Danger).glyph(vec2(8.0, 4.0));
            let buttons = [Some(&test), Some(&discover), key.as_ref(), Some(&gone)];
            let widths = buttons.into_iter().flatten().map(|b| b.measure(ui));
            let width = widths.fold(-COL_GAP, |sum, w| sum + w + COL_GAP);
            split_row_in_order(
                ui,
                height,
                width,
                |ui| {
                    if tooltip(ui.add(test), TEST_TIP).clicked() {
                        *act = Some(Action::Test(pr.base_url.clone()));
                    }
                    let tip = "Ask this endpoint what it serves and refresh the model list (uses the key from the vault)";
                    if tooltip(ui.add(discover), tip).clicked() {
                        *act = Some(Action::Discover(pr.id.clone()));
                    }
                    if let Some(key) = key
                        && tooltip(ui.add(key), "Add / update the key in the vault").clicked()
                    {
                        *act = Some(Action::ToggleKey(pr.id.clone()));
                    }
                    if clicked_once(&ui.add_enabled(!self.removing, gone)) {
                        *act = Some(Action::Remove(pr.id.clone()));
                    }
                },
                |ui| {
                    let mut on = pr.enabled;
                    let r = check(ui, &mut on, "Enable / disable", "");
                    if tooltip(r, "Enable / disable").changed() {
                        flipped = Some(on);
                    }
                    ui.add_space(LP_BOX_GAP);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space((ui.available_height() - height).max(0.0) / 2.0);
                        let line = vec2(ui.available_width(), name_lines_height(1));
                        ui.allocate_ui_with_layout(
                            line,
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let sub = provider_subline(pr);
                                name_lines(ui, &pr.name, (label, tone, label), &[&sub]);
                            },
                        );
                        if pr.external {
                            return;
                        }
                        ui.add_space(ENCLAVE_H - 18.0);
                        let mut on = pr.enclave == Some(true);
                        let r = check(ui, &mut on, ENCLAVE_LABEL, ENCLAVE_LABEL);
                        if tooltip(r, &format!("{ENCLAVE_LABEL}|{ENCLAVE_TIP}")).changed() {
                            enclave = Some(on);
                        }
                    });
                },
            );
            if let Some(on) = flipped {
                *act = Some(Action::Enable(pr.id.clone(), on));
            }
            if let Some(on) = enclave {
                *act = Some(Action::Enclave(pr.id.clone(), on));
            }
            if authed && self.rekey.as_deref() == Some(pr.id.as_str()) && self.rekey_row(ui) {
                *act = Some(Action::SaveKey(pr.id.clone()));
            }
        });
    }

    /// The key field under a provider row and its "Save key", both off while a key is on its way.
    /// True when Save key was pressed.
    fn rekey_row(&mut self, ui: &mut Ui) -> bool {
        rule(ui);
        let w = field_width(ui, trail_width(ui, &[&[("check", "Save key")]]));
        let busy = self.rekeying;
        let field = TextInput::new(&mut self.rekey_text.0, PH_REKEY).hint(PH_REKEY);
        let (_, save) = bare_row(
            ui,
            w,
            |ui| ui.add_enabled(!busy, field.secret().width(w)),
            |ui| {
                if busy {
                    ui.disable();
                }
                icon_btn(ui, "check", "Save key", ButtonKind::Ok).clicked()
            },
        );
        save
    }

    fn endpoint_row(
        &self,
        ui: &mut Ui,
        cfg: &EndpointCfg,
        rv: &EndpointReview,
        act: &mut Option<Action>,
    ) {
        let busy = self.busy.as_deref() == Some(cfg.id.as_str());
        saved_row(ui, |ui| {
            split_row(
                ui,
                name_lines_height(1).max(27.0),
                |ui| {
                    if rv.action == EndpointAction::Added {
                        let name = rv.provider_name.as_deref().unwrap_or(&cfg.label);
                        tag(ui, "added", KitTone::Neutral)
                            .on_hover_text(format!("Saved as {name}"));
                        return;
                    }
                    let (icon, text, tip) = if rv.action == EndpointAction::Update {
                        let name = rv.provider_name.as_deref().unwrap_or(&cfg.label);
                        ("refresh", "Update", format!("Update {name} from this file"))
                    } else {
                        let tip = "Add this endpoint as a local provider";
                        ("plus", "Add", tip.to_owned())
                    };
                    let b = ui.add_enabled(!busy, Button::new(text).icon(icon));
                    if tooltip(b, &tip).clicked() {
                        *act = Some(Action::EndpointAdd(cfg.id.clone()));
                    }
                },
                |ui| {
                    let tone = if rv.host_class == HostClass::Public {
                        KitTone::Amber
                    } else {
                        KitTone::Neutral
                    };
                    let sub = cfg.subline(&self.vault);
                    let tip = rv.host_tip();
                    name_lines(ui, &cfg.label, (&rv.host, tone, &tip), &[&sub]);
                },
            );
            if rv.action != EndpointAction::Added
                && !rv.confirm.is_empty()
                && self.confirms.contains(&cfg.id)
            {
                rule(ui);
                let text = rv.confirm_text();
                note_rich(ui, NoteTone::Plain, "shield", &[Span::T(&text)]);
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ui.add(Button::new("Cancel")).clicked() {
                            *act = Some(Action::EndpointCancel(cfg.id.clone()));
                        }
                        let go = rv.confirm_button();
                        if icon_btn(ui, "check", &go, ButtonKind::Default).clicked() {
                            *act = Some(Action::EndpointConfirm(
                                cfg.id.clone(),
                                rv.origin.clone(),
                                rv.vault_ref.clone(),
                            ));
                        }
                    });
                });
            }
        });
    }

    fn add_form(&mut self, ui: &mut Ui, act: &mut Option<Action>) {
        let mut open = self.add_open;
        fold_form(ui, "Add a local provider", &mut open, |ui| {
            let l = look(ui.ctx());
            CAPTION.line_label(ui, CHIPS_LABEL, l.txt_3);
            ui.horizontal_wrapped(|ui| {
                for pr in &LOCAL_MODEL_PRESETS {
                    let label = preset_chip_label(pr);
                    let r = ui.add(Chip::new(&l.preset, &label));
                    if tooltip(r, &preset_chip_tip(pr)).clicked() {
                        *act = Some(Action::Preset(pr.id));
                    }
                }
            });
            let full = ui.available_width();
            let adding = self.adding;
            let f = &mut self.form;
            ui.add(
                TextInput::new(&mut f.name, PH_NAME)
                    .hint(PH_NAME)
                    .width(full),
            );
            let url = ui.add(
                TextInput::new(&mut f.base_url, PH_URL)
                    .hint(PH_URL)
                    .width(full),
            );
            if std::mem::take(&mut self.focus_url) {
                url.request_focus();
            }
            let field = TextInput::new(&mut f.models, PH_MODELS).hint(PH_MODELS);
            ui.add(field.width(full));
            let field = TextInput::new(&mut f.context_window, PH_CTX).hint(PH_CTX);
            tooltip(
                ui.add(field.width(full)),
                "Context window|The most tokens the server holds per request (vLLM max_model_len). Blank keeps the catalog value, else 8192.",
            );
            ui.horizontal(|ui| {
                let auths = AuthKind::FORM.map(|k| (k.as_str(), k.label()));
                // `.lp-auth-sel`: as wide as its longest choice, at most 52%.
                let auth_w = select_width(ui, AuthKind::FORM.map(AuthKind::label)).min(full * 0.52);
                let now = AuthKind::parse(&f.auth).as_str();
                if let Some(k) = pick(ui, "Auth", now, auth_w, &auths).1 {
                    k.clone_into(&mut f.auth);
                }
                let field = TextInput::new(&mut self.key.0, PH_KEY).hint(PH_KEY);
                ui.add(field.secret().width(full - auth_w - 6.0));
            });
            check(ui, &mut f.external, EXTERNAL_LABEL, EXTERNAL_LABEL);
            let text = format!(
                "{ENCLAVE_LABEL}: allowed under CUI lockdown. Never for an external endpoint."
            );
            let r = check(ui, &mut f.enclave, ENCLAVE_LABEL, &text);
            tooltip(r, &format!("{ENCLAVE_LABEL}|{ENCLAVE_TIP}"));
            ui.horizontal_wrapped(|ui| {
                let plain = ButtonKind::Default;
                let r = icon_btn(ui, "shield", "Test connection", plain);
                if tooltip(r, TEST_TIP).clicked() {
                    *act = Some(Action::Test(f.base_url.clone()));
                }
                let r = icon_btn(ui, "bolt", "Discover models", plain);
                let tip = "Ask the endpoint what it serves and fill the model ids from its answer";
                if tooltip(r, tip).clicked() {
                    *act = Some(Action::FormDiscover);
                }
                ui.add_enabled_ui(!adding, |ui| {
                    if after_last_row(icon_btn(ui, "check", "Add provider", ButtonKind::Ok))
                        .clicked()
                    {
                        *act = Some(Action::Add);
                    }
                });
            });
        });
        if open != self.add_open {
            *act = Some(Action::ToggleAdd);
        }
    }
}

/// The enclave line under a provider's address, with the space above it.
const ENCLAVE_H: f32 = 20.0;
/// The empty text and the padding of the row's `.set-toggle`.
const LP_BOX_GAP: f32 = 10.0;

/// `.lp-list`: boxes 7px apart.
fn rows(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        add(ui);
    });
}

fn window_control(ui: &mut Ui, w: &ResultWindowView, act: &mut Option<Action>) {
    let opts = w.options();
    let cur = opts
        .iter()
        .find(|(s, _)| *s == w.setting)
        .map_or("", |(_, l)| l.as_str());
    plain_row(ui, "Tool output window", |ui, _| {
        let width = ui.available_width();
        let r = select(ui, "lpResultWindow", width, cur, |ui| {
            for (s, l) in &opts {
                if ui.selectable_label(*s == w.setting, l).clicked() && *s != w.setting {
                    *act = Some(Action::Window(*s));
                }
            }
        });
        ui.ctx()
            .accesskit_node_builder(r.response.id, |n| n.set_label("Tool output window"));
    });
    note(ui, &w.note());
}

fn note(ui: &mut Ui, text: &str) {
    note_rich(ui, NoteTone::Plain, "info", &[Span::T(text)]);
}
