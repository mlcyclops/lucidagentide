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

use egui::{
    Align, Checkbox, Color32, ComboBox, CornerRadius, FontId, Frame, Key, Layout, Margin, Response,
    RichText, Role, ScrollArea, Stroke, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, icon_button, one_line_label, secret_field, text_field, tooltip,
};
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
    RowDiscovered(LocalProviderDef, Reply),
    RowSaved(LocalProviderDef, Vec<String>, Vec<String>, Reply),
    KeyStored(KeyFor, Reply),
    Saved(LocalProviderDef, Reply),
    Enclave(String, bool, Reply),
    Rebound(String),
    EndpointAdded(String, Reply),
    Refresh,
    /// A reply app.ts ignores (the enable toggle).
    Ignored,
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
    focus_url: bool,
    pending_preset: Option<String>,
    inbox: Inbox,
    /// The egui pass the embedded card was last drawn in; a gap reads the engine again.
    last_pass: Option<u64>,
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
            last_pass: None,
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
        self.rekey = None;
        self.rekey_text.0.clear();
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
                Msg::RowDiscovered(def, r) => self.row_discovered(ctx, &def, r),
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
                Msg::KeyStored(_, Err(why)) => ctx.toast(danger("Couldn't store the key", why)),
                Msg::KeyStored(KeyFor::Add(def), Ok(_)) => self.upsert(ctx, &def, {
                    let d = def.clone();
                    move |r| Msg::Saved(d, r)
                }),
                Msg::KeyStored(KeyFor::Row(def, Bind::Yes), Ok(_)) => {
                    let name = def.name.clone();
                    self.upsert(ctx, &def, move |_| Msg::Rebound(name));
                }
                Msg::KeyStored(KeyFor::Row(def, Bind::No), Ok(_)) => {
                    refresh = true;
                    ctx.toast(ToastOpts::new(
                        "Key stored in the vault",
                        format!("{} - restart to apply.", def.name),
                    ));
                }
                Msg::Rebound(name) => {
                    refresh = true;
                    ctx.toast(ToastOpts::new(
                        "Key stored in the vault",
                        format!("{name} - restart to apply."),
                    ));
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
                Msg::Refresh => refresh = true,
                Msg::Ignored => {}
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

    fn row_discovered(&self, ctx: &AreaCtx<'_>, def: &LocalProviderDef, r: Reply) {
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
                    |_| Msg::Ignored,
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
                let Some(def) = self.provider(&id).cloned() else {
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
                    move |r| Msg::RowDiscovered(def, r),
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
                let Some(def) = self.provider(&id).cloned() else {
                    return;
                };
                let key = self.rekey_text.0.trim().to_owned();
                self.rekey_text.0.clear();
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
                let mut next = def.clone();
                next.vault_ref = Some(vault_ref.clone());
                self.store_key(ctx, &def, &vault_ref, &key, KeyFor::Row(next, bind));
            }
            Action::Remove(id) => self.post(
                ctx,
                "/api/local-providers/delete",
                &json!({ "id": id }),
                |_| Msg::Refresh,
            ),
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
            self.upsert(ctx, &def, {
                let d = def.clone();
                move |r| Msg::Saved(d, r)
            });
            return;
        }
        let key = self.key.0.trim().to_owned();
        self.key.0.clear();
        if key.is_empty() {
            ctx.toast(warn(
                "Paste the API key",
                "It goes straight to the OS-encrypted vault.",
            ));
            return;
        }
        let vault_ref = own_vault_ref(&def.id);
        def.vault_ref = Some(vault_ref.clone());
        self.store_key(ctx, &def, &vault_ref, &key, KeyFor::Add(def.clone()));
    }

    /// Draws the screen: its title over the scrolling card.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.tick(ui, ctx);
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        ui.horizontal(|ui| {
            ui.label(RichText::new(TITLE.0).size(15.0).strong().color(col("txt")));
            ui.add(
                egui::Label::new(RichText::new(TITLE.1).size(11.5).color(col("txt-3"))).truncate(),
            );
        });
        ui.separator();
        let mut act = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| self.content(ui, ctx, &mut act));
        if let Some(a) = act {
            self.act(ctx, a);
        }
    }

    /// The card without its title and scroll area, for the Settings "Local Providers" card
    /// (`hydrateLocalProviders`). Drawn again after being away, it reads the engine again.
    pub(crate) fn embed(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_pass_nr();
        if self.last_pass.is_some_and(|p| pass > p + 1) {
            self.load(ctx);
        }
        self.last_pass = Some(pass);
        self.tick(ui, ctx);
        let mut act = None;
        self.content(ui, ctx, &mut act);
        if let Some(a) = act {
            self.act(ctx, a);
        }
    }

    /// The first load, landed replies and Escape.
    fn tick(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.list == Load::Idle {
            self.load(ctx);
        }
        self.background(ctx);
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.rekey = None;
            self.rekey_text.0.clear();
            self.confirms.clear();
            self.reset_add();
        }
    }

    fn content(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        match &self.list {
            Load::Idle | Load::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    one_line_label(ui, "Loading local providers");
                });
                return;
            }
            Load::NotRunning => {
                one_line_label(
                    ui,
                    "The engine is not running, so local providers cannot load.",
                );
                if button(ui, "Retry").clicked() {
                    *act = Some(Action::Retry);
                }
                return;
            }
            Load::Failed(why) => {
                ui.label(
                    RichText::new(format!("Couldn't load local providers: {why}"))
                        .color(col("red")),
                );
                if button(ui, "Retry").clicked() {
                    *act = Some(Action::Retry);
                }
                return;
            }
            Load::Ready(_) => {}
        }
        self.body(ui, ctx, act);
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let Load::Ready(list) = &self.list else {
            return;
        };
        let list = list.clone();
        note(ui, ctx, INTRO);
        if list.is_empty() {
            note(ui, ctx, EMPTY);
        }
        for pr in &list {
            self.provider_row(ui, ctx, pr, act);
        }
        if let Some(l) = self.endpoints.as_ref().filter(|l| !l.is_empty()) {
            note(ui, ctx, MAILBOX_NOTE);
            for (c, r) in l.rows() {
                self.endpoint_row(ui, ctx, c, r, act);
            }
            let skipped = l.skipped_text();
            if !skipped.is_empty() {
                note(ui, ctx, &skipped);
            }
        }
        if let Some(w) = &self.window {
            window_control(ui, ctx, w, act);
        }
        if list.iter().any(|p| p.enabled) {
            one_line_label(
                ui,
                "New or changed providers apply after a restart: quit and reopen LUCID.",
            );
        }
        ui.add_space(8.0);
        self.add_form(ui, ctx, act);
    }

    fn provider_row(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        pr: &LocalProviderDef,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let authed = pr.auth_kind != AuthKind::None;
        let (label, tone) = provider_status(pr, &self.vault);
        row_frame(ui, ctx, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "x", "Remove this provider").clicked() {
                        *act = Some(Action::Remove(pr.id.clone()));
                    }
                    if authed && tooltip(button(ui, "Key"), "Add / update the key in the vault").clicked() {
                        *act = Some(Action::ToggleKey(pr.id.clone()));
                    }
                    if tooltip(button(ui, "Discover"), "Ask this endpoint what it serves and refresh the model list (uses the key from the vault)").clicked() {
                        *act = Some(Action::Discover(pr.id.clone()));
                    }
                    if tooltip(button(ui, "Test"), TEST_TIP).clicked() {
                        *act = Some(Action::Test(pr.base_url.clone()));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let mut on = pr.enabled;
                        if named_check(ui, &mut on, "Enable / disable").changed() {
                            *act = Some(Action::Enable(pr.id.clone(), on));
                        }
                        ui.vertical(|ui| {
                            name_and_pill(ui, ctx, &pr.name, label, if tone == Tone::Warn { col("amber") } else { col("green-txt") }, label);
                            sub(ui, ctx, &provider_subline(pr));
                            if !pr.external {
                                let mut on = pr.enclave == Some(true);
                                ui.horizontal(|ui| {
                                    if named_check(ui, &mut on, ENCLAVE_LABEL).changed() {
                                        *act = Some(Action::Enclave(pr.id.clone(), on));
                                    }
                                    tooltip(one_line_label(ui, ENCLAVE_LABEL), &format!("{ENCLAVE_LABEL}|{ENCLAVE_TIP}"));
                                });
                            }
                        });
                    });
                });
            });
            if authed && self.rekey.as_deref() == Some(pr.id.as_str()) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().text_edit_width = (ui.available_width() - 110.0).max(120.0);
                    {
                        let r = secret_field(ui, &mut self.rekey_text.0, PH_REKEY);
                        placeholder(ui, ctx, &r, PH_REKEY, &self.rekey_text.0);
                    }
                    if button(ui, "Save key").clicked() {
                        *act = Some(Action::SaveKey(pr.id.clone()));
                    }
                });
            }
        });
    }

    fn endpoint_row(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        cfg: &EndpointCfg,
        rv: &EndpointReview,
        act: &mut Option<Action>,
    ) {
        let pal = ctx.palette();
        let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
        let busy = self.busy.as_deref() == Some(cfg.id.as_str());
        row_frame(ui, ctx, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match rv.action {
                        EndpointAction::Added => {
                            let name = rv
                                .provider_name
                                .clone()
                                .unwrap_or_else(|| cfg.label.clone());
                            pill(ui, "added", col("txt-3"))
                                .on_hover_text(format!("Saved as {name}"));
                        }
                        a => {
                            let (text, tip) = if a == EndpointAction::Update {
                                (
                                    "Update",
                                    format!(
                                        "Update {} from this file",
                                        rv.provider_name.as_deref().unwrap_or(&cfg.label)
                                    ),
                                )
                            } else {
                                ("Add", "Add this endpoint as a local provider".to_owned())
                            };
                            let b = ui.add_enabled(
                                !busy,
                                egui::Button::new(text).min_size(vec2(0.0, 28.0)),
                            );
                            if tooltip(b, &tip).clicked() {
                                *act = Some(Action::EndpointAdd(cfg.id.clone()));
                            }
                        }
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        let tone = if rv.host_class == HostClass::Public {
                            col("amber")
                        } else {
                            col("txt-2")
                        };
                        name_and_pill(ui, ctx, &cfg.label, &rv.host, tone, &rv.host_tip());
                        sub(ui, ctx, &cfg.subline(&self.vault));
                    });
                });
            });
            if rv.action != EndpointAction::Added
                && !rv.confirm.is_empty()
                && self.confirms.contains(&cfg.id)
            {
                note(ui, ctx, &rv.confirm_text());
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new("Cancel")).clicked() {
                        *act = Some(Action::EndpointCancel(cfg.id.clone()));
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new(rv.confirm_button()))
                        .clicked()
                    {
                        *act = Some(Action::EndpointConfirm(
                            cfg.id.clone(),
                            rv.origin.clone(),
                            rv.vault_ref.clone(),
                        ));
                    }
                });
            }
        });
    }

    fn add_form(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let head = format!(
            "+ Add a local provider {}",
            if self.add_open { "v" } else { ">" }
        );
        let r = ui.add(egui::Button::new(RichText::new(head).color(col("txt"))).frame(false));
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a local provider"));
        if r.clicked() {
            *act = Some(Action::ToggleAdd);
        }
        if !self.add_open {
            return;
        }
        one_line_label(ui, CHIPS_LABEL);
        ui.horizontal_wrapped(|ui| {
            for pr in &LOCAL_MODEL_PRESETS {
                if tooltip(button(ui, &preset_chip_label(pr)), &preset_chip_tip(pr)).clicked() {
                    *act = Some(Action::Preset(pr.id));
                }
            }
        });
        ui.spacing_mut().text_edit_width = ui.available_width() - 14.0;
        let f = &mut self.form;
        {
            let r = text_field(ui, &mut f.name, PH_NAME);
            placeholder(ui, ctx, &r, PH_NAME, &f.name);
        }
        let url = text_field(ui, &mut f.base_url, PH_URL);
        if std::mem::take(&mut self.focus_url) {
            url.request_focus();
        }
        placeholder(ui, ctx, &url, PH_URL, &f.base_url);
        {
            let r = text_field(ui, &mut f.models, PH_MODELS);
            placeholder(ui, ctx, &r, PH_MODELS, &f.models);
        }
        let r = text_field(ui, &mut f.context_window, PH_CTX);
        placeholder(ui, ctx, &r, PH_CTX, &f.context_window);
        tooltip(
            r,
            "Context window|The most tokens the server holds per request (vLLM max_model_len). Blank keeps the catalog value, else 8192.",
        );
        ui.horizontal(|ui| {
            let cur = AuthKind::parse(&f.auth);
            ComboBox::from_id_salt("lpAuth")
                .selected_text(cur.label())
                .show_ui(ui, |ui| {
                    for k in AuthKind::FORM {
                        if ui.selectable_label(cur == k, k.label()).clicked() {
                            k.as_str().clone_into(&mut f.auth);
                        }
                    }
                })
                .response
                .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, cur.label()));
            ui.spacing_mut().text_edit_width = ui.available_width() - 14.0;
            {
                let r = secret_field(ui, &mut self.key.0, PH_KEY);
                placeholder(ui, ctx, &r, PH_KEY, &self.key.0);
            }
        });
        ui.horizontal(|ui| {
            named_check(ui, &mut f.external, EXTERNAL_LABEL);
            one_line_label(ui, EXTERNAL_LABEL);
        });
        ui.horizontal(|ui| {
            named_check(ui, &mut f.enclave, ENCLAVE_LABEL);
            let text = format!(
                "{ENCLAVE_LABEL}: allowed under CUI lockdown. Never for an external endpoint."
            );
            tooltip(
                one_line_label(ui, &text),
                &format!("{ENCLAVE_LABEL}|{ENCLAVE_TIP}"),
            );
        });
        ui.horizontal(|ui| {
            if tooltip(button(ui, "Test connection"), TEST_TIP).clicked() {
                *act = Some(Action::Test(f.base_url.clone()));
            }
            if tooltip(
                button(ui, "Discover models"),
                "Ask the endpoint what it serves and fill the model ids from its answer",
            )
            .clicked()
            {
                *act = Some(Action::FormDiscover);
            }
            if button(ui, "Add provider").clicked() {
                *act = Some(Action::Add);
            }
        });
    }
}

fn window_control(ui: &mut Ui, ctx: &AreaCtx<'_>, w: &ResultWindowView, act: &mut Option<Action>) {
    let opts = w.options();
    let cur = opts
        .iter()
        .find(|(s, _)| *s == w.setting)
        .map(|(_, l)| l.clone())
        .unwrap_or_default();
    ui.horizontal(|ui| {
        one_line_label(ui, "Tool output window");
        ComboBox::from_id_salt("lpResultWindow")
            .selected_text(cur.clone())
            .width(240.0)
            .show_ui(ui, |ui| {
                for (s, l) in &opts {
                    if ui.selectable_label(*s == w.setting, l).clicked() && *s != w.setting {
                        *act = Some(Action::Window(*s));
                    }
                }
            })
            .response
            .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, &cur));
    });
    note(ui, ctx, &w.note());
}

fn note(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    let c = ctx.palette().color("txt-2").unwrap_or(Color32::GRAY);
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(c)).wrap());
    ui.add_space(4.0);
}

fn sub(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    let c = ctx.palette().color("txt-3").unwrap_or(Color32::GRAY);
    ui.add(
        egui::Label::new(RichText::new(text).size(11.5).color(c))
            .truncate()
            .show_tooltip_when_elided(true),
    );
}

fn row_frame(ui: &mut Ui, ctx: &AreaCtx<'_>, add: impl FnOnce(&mut Ui)) {
    let p = ctx.palette();
    Frame::new()
        .fill(p.color("bg-2").unwrap_or(Color32::GRAY))
        .stroke(Stroke::new(1.0, p.color("line").unwrap_or(Color32::GRAY)))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(6.0);
}

fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    Frame::new()
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(10.5).color(color)).extend())
        })
        .inner
}

/// A one-line name, ellipsized with a tooltip, then a pill with its own tip.
fn name_and_pill(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    name: &str,
    pill_text: &str,
    tone: Color32,
    tip: &str,
) {
    let c = ctx.palette().color("txt").unwrap_or(Color32::GRAY);
    ui.horizontal(|ui| {
        let pill_w = ui.fonts_mut(|f| {
            f.layout_no_wrap(pill_text.to_owned(), FontId::proportional(10.5), tone)
                .size()
                .x
        }) + 24.0;
        let w = (ui.available_width() - pill_w).max(40.0);
        ui.allocate_ui(vec2(w, 18.0), |ui| {
            ui.add(
                egui::Label::new(RichText::new(name).color(c))
                    .truncate()
                    .show_tooltip_when_elided(true),
            );
        });
        pill(ui, pill_text, tone).on_hover_text(tip);
    });
}

/// A checkbox with no visible text whose accessible name is `name`.
fn named_check(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let r = ui.add(Checkbox::without_text(on));
    let (en, sel) = (r.enabled(), *on);
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, en, sel, name));
    r
}

/// Paints `text` over an empty field, clipped to it.
fn placeholder(ui: &Ui, ctx: &AreaCtx<'_>, r: &Response, text: &str, value: &str) {
    if value.is_empty() {
        ui.painter_at(r.rect).text(
            r.rect.left_center() + vec2(6.0, 0.0),
            egui::Align2::LEFT_CENTER,
            text,
            FontId::proportional(12.5),
            ctx.palette().color("txt-3").unwrap_or(Color32::GRAY),
        );
    }
}
