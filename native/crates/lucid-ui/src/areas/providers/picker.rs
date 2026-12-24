// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The model picker (`app.ts` `openConfigPopover`, `familyListHTML`, `modelRow`,
//! `loginRowHtml`): search, the pinned Local section with pending rows, Favorites, collapsible
//! family sections, per-row stars, the Login row, the Gov pill and Currently Unavailable rows, and
//! the "Add or manage providers" footer. Engine replies land in an inbox read on the next frame.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{
    Color32, Key, Pos2, RichText, Role, ScrollArea, Sense, Shape, Stroke, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, text_field, tooltip};
use serde_json::{Value, json};

use super::ModelsRefreshed;
use super::auth::{AuthStatus, ProviderAuth, truthy};
use super::hub::{configured_provider_count, credentialed_provider_ids};
use super::hub_signin::{is_paste_flow, show_code_flow};
use super::picker_families::{
    ASKSAGE_FAMILY_ORDER, LocalProviderRef, ManagedLock, ModelOption, ModelUsage,
    enclave_provider_set, filter_models, group_by_family, is_api_only_model, is_auxiliary_model,
    is_china_model, is_deprecated_model, is_gov_model, is_lockdown_routable,
    is_unconfigured_ambient_model, local_prefix_set, order_by_usage, pending_local_models,
    provider_allowed_on_platform, provider_label, provider_prefix_of, sort_gov_first_by_level,
    split_local_models, starred_of, toggle_fav, usage_from_sessions,
};
use super::relogin::{LOGIN_TIP, LoginState, login_choices, provider_short_name};
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError, ShellEvent};

/// The footer button.
pub const ADD_PROVIDERS: &str = "Add or manage providers";
/// The footer button's tip.
pub const ADD_PROVIDERS_TIP: &str = "Connect a provider|Open the Provider Hub - sign in (OAuth) or paste a key. New providers' models show up here.";
/// Why an API-only Claude row is unavailable.
pub const FABLE_NEEDS_AUTH: &str = "Connect a Claude account to enable this model - sign in with Claude OAuth or add an ANTHROPIC_API_KEY in Providers. It bills as pay-as-you-go API credits, not from your plan's included usage.";
/// The privacy notice on API-only Claude rows.
pub const FABLE_PRIVACY_WARN: &str =
    "Chat history for this model has NO expectation of absolute privacy from the U.S. government.";
/// The lasting notice after a user picks an API-only Claude model (`app.ts` `applyConfig`).
pub const FABLE_PICKED_WARN: &str = "Chat history for this model has NO expectation of absolute privacy from the U.S. government. It also bills as pay-as-you-go API credits, outside your plan's included usage. New turns use this model; you can switch anytime.";
/// Shown instead of the list when the lockdown setting could not be read.
pub const POLICY_FAILED: &str =
    "Couldn't read the lockdown setting, so the model list is hidden. Retry, or check the engine.";
/// Star tip, unstarred.
pub const STAR_TIP: &str = "Star|Pin to a Favorites section at the top of the picker";
/// Star tip, starred.
pub const UNSTAR_TIP: &str = "Unstar|Remove from Favorites";

/// The offline model list (`bridge.ts` `FALLBACK_CONFIG`), shown while the engine is down.
pub fn fallback_models() -> ModelConfig {
    ModelConfig {
        current: "anthropic/claude-opus-5-6".to_owned(),
        options: [
            ("anthropic/claude-opus-5-6", "Claude Opus 5.6"),
            ("anthropic/claude-opus-5-5", "Claude Opus 5.5"),
            ("anthropic/claude-sonnet-5-6", "Claude Sonnet 5.6"),
            ("anthropic/claude-haiku-4-5", "Claude Haiku 4.5"),
        ]
        .into_iter()
        .map(|(v, n)| ModelOption::new(v, n))
        .collect(),
    }
}

/// The engine's `model` config option.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelConfig {
    /// The selected model id.
    pub current: String,
    /// Every model omp reports.
    pub options: Vec<ModelOption>,
}

impl ModelConfig {
    /// The `model` entry of a `/api/config` `data` array.
    pub fn from_json(data: &Value) -> Self {
        let Some(m) = data.as_array().and_then(|a| {
            a.iter()
                .find(|c| c.get("id").and_then(Value::as_str) == Some("model"))
        }) else {
            return Self::default();
        };
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            current: s(m, "currentValue"),
            options: m
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|o| ModelOption::new(s(o, "value"), s(o, "name")))
                .collect(),
        }
    }
}

/// What curation reads besides the catalog.
#[derive(Debug, Clone, Default)]
pub struct CurateOpts {
    /// An `AskSage` key is configured.
    pub gov_ok: bool,
    /// China-origin models were acknowledged.
    pub china_ok: bool,
    /// Enabled local provider prefixes.
    pub local: HashSet<String>,
    /// Providers holding a credential.
    pub credentialed: HashSet<String>,
    /// The engine's platform, once known.
    pub platform: Option<String>,
    /// Under CUI lockdown, the enclave provider set ([`enclave_provider_set`]); `None` when off.
    pub lockdown: Option<HashSet<String>>,
    /// Model usage from the session list ([`usage_from_sessions`]).
    pub usage: HashMap<String, ModelUsage>,
}

/// A display name without its gov suffix (`app.ts` `cleanModelName`:
/// `\s*·\s*(?:AskSage(?:\s+Gov)?|Gov)\s*$`, case-insensitive, then trimmed, else the name).
pub fn clean_model_name(name: &str) -> &str {
    let lc = name.to_ascii_lowercase();
    let t = lc.trim_end();
    // Every place the suffix token may start: after "gov", after "asksage", or "asksage<ws>gov".
    let mut heads: Vec<&str> = Vec::new();
    if let Some(h) = t.strip_suffix("gov") {
        heads.push(h);
        let hh = h.trim_end();
        if hh.len() < h.len()
            && let Some(a) = hh.strip_suffix("asksage")
        {
            heads.push(a);
        }
    }
    if let Some(h) = t.strip_suffix("asksage") {
        heads.push(h);
    }
    for h in heads {
        if let Some(before) = h.trim_end().strip_suffix('\u{b7}') {
            let out = name[..before.len()].trim();
            return if out.is_empty() { name } else { out };
        }
    }
    let out = name.trim();
    if out.is_empty() { name } else { out }
}

/// The picker's list (`app.ts` `curatedModels`): hidden kinds filtered, identical rows dropped,
/// gov first by level, usage order, and the current model always kept.
pub fn curated_models(cfg: &ModelConfig, o: &CurateOpts) -> Vec<ModelOption> {
    let visible: Vec<ModelOption> = cfg
        .options
        .iter()
        .filter(|m| {
            let v = m.value.as_str();
            !is_auxiliary_model(v)
                && !is_deprecated_model(v)
                && !is_unconfigured_ambient_model(v, &o.credentialed)
                && provider_allowed_on_platform(provider_prefix_of(v), o.platform.as_deref())
                && (o.gov_ok || !is_gov_model(v))
                && (o.china_ok || o.local.contains(provider_prefix_of(v)) || !is_china_model(v))
        })
        .filter(|m| {
            o.lockdown
                .as_ref()
                .is_none_or(|enc| is_lockdown_routable(&m.value, enc))
        })
        .cloned()
        .collect();
    let mut seen = HashSet::new();
    let deduped: Vec<ModelOption> = sort_gov_first_by_level(&visible)
        .into_iter()
        .filter(|m| {
            let route = if is_gov_model(&m.value) {
                "gov".to_owned()
            } else {
                provider_label(&m.value)
            };
            seen.insert(format!("{route}|{}", clean_model_name(&m.name)))
        })
        .collect();
    let mut out = order_by_usage(&deduped, &o.usage);
    if !out.iter().any(|m| m.value == cfg.current)
        && let Some(cur) = cfg.options.iter().find(|m| m.value == cfg.current)
    {
        out.insert(0, cur.clone());
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
enum Load {
    Loading,
    Ready(ModelConfig),
    /// The engine is down: the offline list shows.
    Offline(ModelConfig),
    Failed(String),
}

#[derive(Debug)]
enum Msg {
    Config(Result<ModelConfig, EngineError>),
    Auth(AuthStatus),
    /// The lockdown setting; `None` when the read failed.
    Gov(Option<GovState>, u64),
    /// The org-managed lock; `None` when the read failed.
    Managed(Option<ManagedLock>, u64),
    Sessions(Vec<(String, f64)>),
    China(bool),
    Local(Vec<LocalProviderRef>),
    Platform(String),
    Oauth(Result<Option<String>, String>),
    Picked(Result<ModelConfig, String>),
    /// The re-read after a key or sign-in, with its number.
    Refreshed(Result<ModelConfig, String>, u64),
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// What a click asked for.
enum Action {
    Pick(String),
    Star(String),
    Toggle(String),
    /// A sign-in by oauth id; with a provider id when it needs that provider's card in the hub.
    Login(String, Option<String>),
    Refresh,
    /// Read everything again (after a failed lockdown read).
    Reload,
}

/// The model picker's state across frames. Favorites and collapsed sections live here (the
/// Electron app keeps them in `localStorage`; the Rust app has no store for them yet).
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent answers and flags"
)]
pub struct PickerScreen {
    config: Option<Load>,
    auth: Option<AuthStatus>,
    /// `/api/asksage`; the list waits for it and hides on a failed read.
    gov: Read<GovState>,
    /// `/api/managed`; the list waits for it and hides on a failed read.
    managed: Read<ManagedLock>,
    /// Number of the last policy read sent; only its answers apply.
    policy_read: u64,
    usage: HashMap<String, ModelUsage>,
    claude_ok: bool,
    china_ok: bool,
    locals: Vec<LocalProviderRef>,
    platform: Option<String>,
    /// Number of the last re-read sent, and whether its answer is still out.
    refresh: u64,
    refreshing: bool,
    /// The curated list; `None` after anything it reads changed.
    curated: Option<Vec<ModelOption>>,
    favs: Vec<String>,
    collapsed: HashSet<String>,
    search: String,
    login_open: Option<bool>,
    manage: bool,
    /// The provider card the hub should open (a Login that needs the card's own flow).
    focus: Option<String>,
    /// The egui pass this screen was last drawn in; a gap means the user came back.
    last_pass: Option<u64>,
    inbox: Inbox,
}

fn reply_data(res: Result<String, EngineError>) -> Result<Value, EngineError> {
    let body = res?;
    let v: Value = serde_json::from_str(&body)
        .map_err(|e| EngineError::Failed(format!("unreadable reply: {e}")))?;
    if v.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    } else {
        let why = v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the engine refused the request");
        Err(EngineError::Failed(why.to_owned()))
    }
}

fn locals_of(d: &Value) -> Vec<LocalProviderRef> {
    d.get("providers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| LocalProviderRef {
            omp_provider: p
                .get("ompProvider")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            // Only a literal `true`, as `lockdown_route.ts` (`enabled === true`).
            enabled: p.get("enabled").and_then(Value::as_bool) == Some(true),
            // Fail closed: only a literal `true` attests an enclave host.
            enclave: p.get("enclave").and_then(Value::as_bool) == Some(true),
            models: p
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect(),
        })
        .collect()
}

impl PickerScreen {
    /// A picker that loads on its first frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a press of "Add or manage providers": the area then shows the Provider Hub.
    pub fn take_manage(&mut self) -> bool {
        std::mem::take(&mut self.manage)
    }

    /// Takes the provider card a Login asked the hub to open.
    pub fn take_focus(&mut self) -> Option<String> {
        self.focus.take()
    }

    /// A key was saved or a sign-in finished: the engine reads the models again, as the Refresh
    /// button does.
    pub fn providers_changed(&mut self, ctx: &AreaCtx<'_>) {
        self.refresh += 1;
        self.refreshing = true;
        let n = self.refresh;
        self.call(
            ctx,
            EngineCall::post("/api/config/refresh", "{}"),
            move |r| {
                let r = r
                    .map(|d| ModelConfig::from_json(&d))
                    .map_err(|e| e.to_string());
                Some(Msg::Refreshed(r, n))
            },
        );
        self.call(ctx, EngineCall::get("/api/auth"), |r| {
            r.ok().map(|d| Msg::Auth(AuthStatus::from_json(&d)))
        });
    }

    /// Whether that re-read is still out.
    pub fn refreshing(&self) -> bool {
        self.refreshing
    }

    /// Lands the re-read while the picker is not on screen.
    pub fn background(&mut self, ctx: &AreaCtx<'_>) {
        if self.refreshing {
            self.drain(ctx);
        }
    }

    /// The starred model ids, oldest first.
    pub fn favorites(&self) -> &[String] {
        &self.favs
    }

    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        f: impl FnOnce(Result<Value, EngineError>) -> Option<Msg> + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |res| {
                if let Some(m) = f(reply_data(res)) {
                    inbox.lock().unwrap_or_else(PoisonError::into_inner).push(m);
                }
            }),
        );
    }

    fn load(&mut self, ctx: &AreaCtx<'_>) {
        // A reload keeps the drawn list until the new answers land.
        if !matches!(self.config, Some(Load::Ready(_) | Load::Offline(_))) {
            self.config = Some(Load::Loading);
        }
        // The lockdown setting may have changed: the list waits for this read's answers.
        self.gov = Read::Pending;
        self.managed = Read::Pending;
        self.policy_read += 1;
        let read = self.policy_read;
        self.call(ctx, EngineCall::get("/api/config"), |r| {
            Some(Msg::Config(r.map(|d| ModelConfig::from_json(&d))))
        });
        self.call(ctx, EngineCall::get("/api/auth"), |r| {
            r.ok().map(|d| Msg::Auth(AuthStatus::from_json(&d)))
        });
        self.call(ctx, EngineCall::get("/api/asksage"), move |r| {
            let gov = r.ok().map(|d| GovState {
                configured: d.get("configured").is_some_and(truthy),
                only: d.get("only").is_some_and(truthy),
            });
            Some(Msg::Gov(gov, read))
        });
        self.call(ctx, EngineCall::get("/api/managed"), move |r| {
            let lock = r.ok().map(|d| {
                if d.get("asksageOnly").is_some_and(truthy) {
                    ManagedLock::On
                } else {
                    ManagedLock::Off
                }
            });
            Some(Msg::Managed(lock, read))
        });
        self.call(ctx, EngineCall::get("/api/sessions"), |r| {
            r.ok().map(|d| Msg::Sessions(sessions_of(&d)))
        });
        self.call(ctx, EngineCall::get("/api/china-ack"), |r| {
            r.ok()
                .map(|d| Msg::China(d.get("acknowledged").is_some_and(truthy)))
        });
        self.call(ctx, EngineCall::get("/api/local-providers"), |r| {
            r.ok().map(|d| Msg::Local(locals_of(&d)))
        });
        self.call(ctx, EngineCall::get("/api/build-info"), |r| {
            r.ok().and_then(|d| {
                d.get("platform")
                    .and_then(Value::as_str)
                    .map(|p| Msg::Platform(p.to_owned()))
            })
        });
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        if !msgs.is_empty() {
            self.curated = None;
        }
        for m in msgs {
            match m {
                Msg::Config(Ok(c)) => self.config = Some(Load::Ready(c)),
                Msg::Picked(Ok(c)) => {
                    if is_api_only_model(&c.current) && !is_gov_model(&c.current) {
                        let label = c
                            .options
                            .iter()
                            .find(|o| o.value == c.current)
                            .map_or(c.current.as_str(), |o| clean_model_name(&o.name));
                        // Lasts until dismissed, as app.ts's "I understand" toast.
                        ctx.toast(
                            ToastOpts::new(
                                format!("{label} selected - privacy and billing notice"),
                                FABLE_PICKED_WARN,
                            )
                            .tone(ToastTone::Danger),
                        );
                    }
                    self.config = Some(Load::Ready(c));
                }
                Msg::Refreshed(r, n) if n == self.refresh => {
                    self.refreshing = false;
                    match r {
                        Ok(c) => {
                            self.config = Some(Load::Ready(c));
                            ctx.raise(ShellEvent::of(ModelsRefreshed));
                        }
                        Err(why) => ctx.toast(
                            ToastOpts::new("Couldn't update the model list", why)
                                .tone(ToastTone::Danger),
                        ),
                    }
                }
                Msg::Config(Err(EngineError::NotStarted)) => {
                    self.config = Some(Load::Offline(fallback_models()));
                }
                Msg::Config(Err(e)) => self.config = Some(Load::Failed(e.to_string())),
                Msg::Auth(a) => {
                    self.claude_ok = a
                        .majors
                        .iter()
                        .any(|m| m.id == "anthropic" && (m.oauth_active || m.key_set));
                    self.auth = Some(a);
                }
                Msg::Gov(g, n) if n == self.policy_read => {
                    self.gov = g.map_or(Read::Failed, Read::Got);
                }
                Msg::Managed(m, n) if n == self.policy_read => {
                    self.managed = m.map_or(Read::Failed, Read::Got);
                }
                Msg::Sessions(rows) => self.usage = usage_from_sessions(&rows),
                Msg::China(on) => self.china_ok = on,
                Msg::Local(l) => self.locals = l,
                Msg::Platform(p) => self.platform = Some(p),
                Msg::Oauth(Ok(Some(url))) => {
                    if ctx.open_external(&url).is_err() {
                        ctx.toast(
                            ToastOpts::new(
                                "Sign-in failed",
                                "The sign-in link was not a web address.",
                            )
                            .tone(ToastTone::Danger),
                        );
                    }
                }
                // No page to open, or an answer to an older policy read.
                Msg::Oauth(Ok(None)) | Msg::Gov(..) | Msg::Managed(..) | Msg::Refreshed(..) => {}
                Msg::Oauth(Err(why)) | Msg::Picked(Err(why)) => {
                    ctx.toast(
                        ToastOpts::new("The engine refused that", why).tone(ToastTone::Danger),
                    );
                }
            }
        }
    }

    fn opts(&self) -> CurateOpts {
        let gov = self.gov.got().unwrap_or_default();
        CurateOpts {
            gov_ok: gov.configured,
            china_ok: self.china_ok,
            local: local_prefix_set(&self.locals),
            credentialed: credentialed_provider_ids(self.auth.as_ref()),
            platform: self.platform.clone(),
            lockdown: gov.only.then(|| {
                enclave_provider_set(&self.locals, self.managed.got().unwrap_or_default())
            }),
            usage: self.usage.clone(),
        }
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, a: Action) {
        match a {
            Action::Pick(v) => {
                // A user pick is the sticky default for the next launch (`bridge.setChosenModel`).
                let chosen = json!({ "value": v }).to_string();
                self.call(ctx, EngineCall::post("/api/model/chosen", chosen), |_| None);
                let body = json!({ "configId": "model", "value": v }).to_string();
                self.call(ctx, EngineCall::post("/api/setConfig", body), |r| {
                    Some(Msg::Picked(
                        r.map(|d| ModelConfig::from_json(&d))
                            .map_err(|e| e.to_string()),
                    ))
                });
            }
            Action::Star(v) => self.favs = toggle_fav(&self.favs, &v),
            Action::Toggle(id) => {
                if !self.collapsed.remove(&id) {
                    self.collapsed.insert(id);
                }
            }
            Action::Login(_, Some(prov)) => {
                // Risk-gated, device-code and Copilot sign-ins need the card's own boxes
                // (`app.ts` `loginWithProvider`): the area opens the hub at that card.
                self.focus = Some(prov);
                self.manage = true;
                ctx.open(AreaId::Providers);
            }
            Action::Login(id, None) => {
                let body = json!({ "oauthId": id }).to_string();
                self.call(ctx, EngineCall::post("/api/auth/oauth", body), |r| {
                    Some(Msg::Oauth(
                        r.map(|d| d.get("url").and_then(Value::as_str).map(str::to_owned))
                            .map_err(|e| e.to_string()),
                    ))
                });
            }
            Action::Reload => self.load(ctx),
            Action::Refresh => {
                self.config = Some(Load::Loading);
                self.call(ctx, EngineCall::post("/api/config/refresh", "{}"), |r| {
                    Some(Msg::Config(r.map(|d| ModelConfig::from_json(&d))))
                });
            }
        }
    }

    /// Draws the picker.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_pass_nr();
        // First draw, or back after the user was elsewhere: accounts, local providers and
        // policy may have changed there.
        // Settings draws on top without stopping this screen, so being covered counts as away.
        let covered = ui.ctx().memory(|m| m.top_modal_layer().is_some());
        let back = !covered && self.last_pass.is_none_or(|p| pass > p + 1);
        self.last_pass = (!covered).then_some(pass);
        if self.config.is_none() || back {
            self.load(ctx);
        }
        self.drain(ctx);
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.search.is_empty() {
                self.login_open = Some(false);
            } else {
                self.search.clear();
            }
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        let p = ctx.palette();
        let col = move |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let mut act = None;
        let cfg = match &self.config {
            Some(Load::Ready(c) | Load::Offline(c)) => Some(c.clone()),
            _ => None,
        };
        if self.curated.is_none() {
            self.curated = Some(
                cfg.as_ref()
                    .map(|c| curated_models(c, &self.opts()))
                    .unwrap_or_default(),
            );
        }
        let models = self.curated.clone().unwrap_or_default();
        let current = cfg.as_ref().map(|c| c.current.clone()).unwrap_or_default();
        let cur_name = cfg
            .as_ref()
            .and_then(|c| c.options.iter().find(|o| o.value == current))
            .map_or(current.clone(), |o| clean_model_name(&o.name).to_owned());

        ui.horizontal(|ui| {
            ui.label(RichText::new("Model").strong().color(col("txt")));
            one_line_label(ui, &cur_name);
            if self.refreshing || matches!(self.config, Some(Load::Loading)) {
                ui.spinner();
                one_line_label(ui, "updating\u{2026}");
            }
        });
        self.login_row(ui, &mut act);
        let hint = if models.is_empty() {
            "Search models\u{2026}".to_owned()
        } else {
            format!("Search {} models\u{2026}", models.len())
        };
        ui.horizontal(|ui| {
            one_line_label(ui, &hint);
            text_field(ui, &mut self.search, "Search models");
        });
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height((ui.available_height() - FOOTER_H).max(80.0))
            .show(ui, |ui| self.list(ui, ctx, &models, &current, &mut act));
        ui.separator();
        if tooltip(button(ui, ADD_PROVIDERS), ADD_PROVIDERS_TIP).clicked() {
            // The hub lives in this same area, so the area switches to it (`take_manage`).
            self.manage = true;
            ctx.open(AreaId::Providers);
        }
        if let Some(a) = act {
            self.act(ctx, a);
        }
    }

    fn login_row(&mut self, ui: &mut Ui, act: &mut Option<Action>) {
        let choices = login_choices(self.auth.as_ref());
        if choices.is_empty() {
            return;
        }
        let open = *self
            .login_open
            .get_or_insert(configured_provider_count(self.auth.as_ref()) == 0);
        for c in choices.iter().filter(|c| c.state == LoginState::Relogin) {
            let label = format!("Log in to {} again", provider_short_name(&c.provider.name));
            if tooltip(button(ui, &label), LOGIN_TIP).clicked() {
                *act = Some(login(c.provider));
            }
        }
        let toggle = tooltip(
            button(ui, if open { "Login v" } else { "Login >" }),
            LOGIN_TIP,
        );
        let enabled = toggle.enabled();
        toggle.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, LOGIN_MENU));
        ui.ctx()
            .accesskit_node_builder(toggle.id, |n| n.set_expanded(open));
        if toggle.clicked() {
            self.login_open = Some(!open);
        }
        if !open {
            return;
        }
        for c in &choices {
            ui.horizontal(|ui| {
                one_line_label(ui, provider_short_name(&c.provider.name));
                let label = match c.state {
                    LoginState::SignedIn => {
                        one_line_label(ui, "Signed in");
                        return;
                    }
                    LoginState::Relogin => "Log in again",
                    _ => "Login",
                };
                if tooltip(button(ui, label), LOGIN_TIP).clicked() {
                    *act = Some(login(c.provider));
                }
            });
        }
    }

    #[expect(clippy::too_many_lines, reason = "one list top to bottom")]
    fn list(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        models: &[ModelOption],
        current: &str,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = move |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        match &self.config {
            None | Some(Load::Loading) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    one_line_label(ui, "Loading models\u{2026}");
                });
                return;
            }
            Some(Load::Failed(why)) => {
                ui.label(RichText::new(format!("Couldn't load models: {why}")).color(col("red")));
                if button(ui, "Refresh").clicked() {
                    *act = Some(Action::Refresh);
                }
                return;
            }
            Some(Load::Offline(_)) => {
                one_line_label(ui, "The engine is not running. Showing the offline list.");
            }
            Some(Load::Ready(_)) => {
                if !self.policy_known(ui, col("red"), act) {
                    return;
                }
            }
        }
        if models.is_empty() {
            if self.refreshing {
                one_line_label(ui, "Updating models\u{2026}");
                return;
            }
            one_line_label(ui, "No models yet. Connect a provider, then Refresh.");
            if button(ui, "Refresh").clicked() {
                *act = Some(Action::Refresh);
            }
            return;
        }
        let q = self.search.as_str();
        let filtered = filter_models(models, q);
        if filtered.is_empty() {
            one_line_label(ui, &format!("No models match \u{201c}{q}\u{201d}"));
            return;
        }
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for o in &filtered {
            *counts.entry(clean_model_name(&o.name)).or_default() += 1;
        }
        let rows = RowCtx {
            current,
            colliding: counts
                .into_iter()
                .filter(|(_, n)| *n > 1)
                .map(|(k, _)| k.to_owned())
                .collect(),
        };
        let prefixes = local_prefix_set(&self.locals);
        let (local, rest) = split_local_models(&filtered, &prefixes);
        let pending = filter_models(&pending_local_models(&self.locals, models), q);
        if (!local.is_empty() || !pending.is_empty())
            && self.header(
                ui,
                ctx,
                "local",
                "Local (self-hosted)",
                local.len() + pending.len(),
                act,
            )
        {
            for m in &local {
                self.row(ui, ctx, m, &rows, act);
            }
            for pm in &pending {
                if culled(ui) {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(ROW_H);
                    one_line_label(
                        ui,
                        &format!("{} loads after a restart. {RESTART_HINT}", pm.name),
                    )
                    .on_hover_text(&pm.value);
                });
            }
        }
        let starred = starred_of(&filtered, &self.favs);
        if !starred.is_empty() && self.header(ui, ctx, "favs", "Favorites", starred.len(), act) {
            for m in &starred {
                self.row(ui, ctx, m, &rows, act);
            }
        }
        let order = self
            .gov
            .got()
            .is_some_and(|g| g.configured)
            .then_some(&ASKSAGE_FAMILY_ORDER[..]);
        for (fam, ms) in group_by_family(&rest, order) {
            if self.header(ui, ctx, fam.id, fam.label, ms.len(), act) {
                for m in &ms {
                    self.row(ui, ctx, m, &rows, act);
                }
            }
        }
    }

    /// Whether lockdown is known. Until it is, direct models could look available when they
    /// are not, so this draws a spinner or the failed read instead of the list.
    fn policy_known(&self, ui: &mut Ui, red: Color32, act: &mut Option<Action>) -> bool {
        if matches!(self.gov, Read::Failed) || matches!(self.managed, Read::Failed) {
            ui.label(RichText::new(POLICY_FAILED).color(red));
            if button(ui, "Retry").clicked() {
                *act = Some(Action::Reload);
            }
            return false;
        }
        if self.gov.got().is_none() || self.managed.got().is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                one_line_label(ui, "Loading models\u{2026}");
            });
            return false;
        }
        true
    }

    /// A section header; returns whether the section is open.
    fn header(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        id: &str,
        label: &str,
        n: usize,
        act: &mut Option<Action>,
    ) -> bool {
        let open = !self.search.trim().is_empty() || !self.collapsed.contains(id);
        if culled(ui) {
            return open;
        }
        let txt = format!("{} {label}  {n}", if open { "v" } else { ">" });
        let r = ui.add(
            egui::Button::new(
                RichText::new(txt)
                    .strong()
                    .color(ctx.palette().color("txt-2").unwrap_or(Color32::GRAY)),
            )
            .frame(false)
            .min_size(vec2(0.0, ROW_H)),
        );
        if r.clicked() {
            *act = Some(Action::Toggle(id.to_owned()));
        }
        open
    }

    fn row(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        m: &ModelOption,
        rows: &RowCtx<'_>,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = move |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        if culled(ui) {
            return;
        }
        let name = clean_model_name(&m.name);
        let needs_claude = is_api_only_model(&m.value) && !is_gov_model(&m.value);
        // `app.ts` skips the tag on gov rows: the Gov pill already tells the routes apart.
        let tag = (!is_gov_model(&m.value) && rows.colliding.contains(name))
            .then(|| provider_label(&m.value))
            .filter(|t| !t.is_empty());
        ui.horizontal(|ui| {
            ui.set_min_height(ROW_H);
            if needs_claude && !self.claude_ok {
                let r =
                    ui.add(egui::Label::new(RichText::new(name).color(col("txt-4"))).truncate());
                tooltip(r, FABLE_NEEDS_AUTH);
                ui.label(
                    RichText::new("Currently Unavailable")
                        .small()
                        .color(col("txt-4")),
                );
                return;
            }
            let fav = if self.favs.contains(&m.value) {
                Starred::Yes
            } else {
                Starred::No
            };
            let tone = col(if fav == Starred::Yes {
                "yellow"
            } else {
                "txt-4"
            });
            if star(ui, fav, tone).clicked() {
                *act = Some(Action::Star(m.value.clone()));
            }
            if needs_claude {
                tooltip(
                    ui.label(RichText::new("!").color(col("yellow"))),
                    &format!("U.S.-gov privacy notice|{FABLE_PRIVACY_WARN}"),
                );
            }
            if let Some(t) = &tag {
                tooltip(
                    ui.label(RichText::new(t).small().color(col("txt-3"))),
                    "Login",
                );
            }
            if is_gov_model(&m.value) {
                ui.label(RichText::new("Gov").small().strong().color(col("accent")));
            }
            let sel = m.value == rows.current;
            let w = ui.available_width();
            let r = ui
                .add(
                    egui::Button::selectable(sel, name)
                        .right_text("")
                        .truncate()
                        .min_size(vec2(w, ROW_H)),
                )
                .on_hover_text(&m.value);
            let enabled = r.enabled();
            r.widget_info(|| WidgetInfo::selected(Role::Button, enabled, sel, name));
            if r.clicked() {
                *act = Some(Action::Pick(m.value.clone()));
            }
        });
    }
}

/// The star toggle: a painted five-point star (the bundled fonts have no star glyph), named
/// Star or Unstar for screen readers, with the TypeScript tips.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Starred {
    Yes,
    No,
}

fn star(ui: &mut Ui, starred: Starred, color: Color32) -> egui::Response {
    let on = starred == Starred::Yes;
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let tip = if on { UNSTAR_TIP } else { STAR_TIP };
    let enabled = resp.enabled();
    resp.widget_info(|| {
        WidgetInfo::labeled(Role::Button, enabled, if on { "Unstar" } else { "Star" })
    });
    let c = rect.center();
    let pts: Vec<Pos2> = (0..10_u8)
        .map(|i| {
            let r = if i % 2 == 0 { 7.0 } else { 3.0 };
            let a = std::f32::consts::PI * (f32::from(i) / 5.0 - 0.5);
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    let p = ui.painter_at(rect);
    if on {
        for i in (0..10).step_by(2) {
            p.add(Shape::convex_polygon(
                vec![c, pts[(i + 9) % 10], pts[i], pts[i + 1]],
                color,
                Stroke::NONE,
            ));
        }
    }
    p.add(Shape::closed_line(pts, Stroke::new(1.2, color)));
    tooltip(resp, tip)
}

/// Height of the footer under the list.
const FOOTER_H: f32 = 52.0;
/// Height of one list line (rows, headers, pending lines); item spacing comes on top.
const ROW_H: f32 = 22.0;
/// Accessible name of the Login row toggle (its text carries a chevron).
pub const LOGIN_MENU: &str = "Login menu";
/// What a pending local model needs; the Rust app cannot relaunch itself yet.
pub const RESTART_HINT: &str = "Restart LUCID to load it.";

/// `/api/asksage`: a key is configured; the user's CUI lockdown is on.
#[derive(Debug, Default, Clone, Copy)]
struct GovState {
    configured: bool,
    only: bool,
}

/// What every row of one list draw shares.
struct RowCtx<'a> {
    current: &'a str,
    /// Display names shown more than once; those rows get a provider tag.
    colliding: HashSet<String>,
}

fn sessions_of(d: &Value) -> Vec<(String, f64)> {
    let rows = d.get("sessions").unwrap_or(d);
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            (
                s.get("model")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                s.get("updatedAt")
                    .and_then(Value::as_f64)
                    .unwrap_or_default(),
            )
        })
        .collect()
}

/// Reserves a line that is scrolled out of view instead of drawing it, so off-screen rows make
/// no widgets (and no accessibility nodes under the footer). True when culled.
fn culled(ui: &mut Ui) -> bool {
    let rect =
        egui::Rect::from_min_size(ui.next_widget_position(), vec2(ui.available_width(), ROW_H));
    if ui.is_rect_visible(rect) {
        return false;
    }
    ui.allocate_space(vec2(ui.available_width(), ROW_H));
    true
}

/// A Login click. Sign-ins that need the card's own boxes (the account-risk warning, a device or
/// pasted code, Copilot's enterprise domain) open the provider's card in the hub; the rest post
/// the sign-in straight away (`app.ts` `loginWithProvider`).
fn login(p: &ProviderAuth) -> Action {
    let id = &p.oauth_id;
    let card =
        p.risk_gated || id == "github-copilot" || is_paste_flow(id) || show_code_flow(id).is_some();
    Action::Login(id.clone(), card.then(|| p.id.clone()))
}

/// One policy read: not answered yet, answered, or failed.
#[derive(Debug, Default, Clone, Copy)]
enum Read<T> {
    #[default]
    Pending,
    Got(T),
    Failed,
}

impl<T: Copy> Read<T> {
    fn got(&self) -> Option<T> {
        match self {
            Self::Got(t) => Some(*t),
            Self::Pending | Self::Failed => None,
        }
    }
}
