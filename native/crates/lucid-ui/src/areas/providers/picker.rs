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

use super::auth::{AuthStatus, truthy};
use super::hub::{configured_provider_count, credentialed_provider_ids};
use super::picker_families::{
    ASKSAGE_FAMILY_ORDER, LocalProviderRef, ModelOption, filter_models, group_by_family,
    is_api_only_model, is_auxiliary_model, is_china_model, is_deprecated_model, is_gov_model,
    is_unconfigured_ambient_model, local_prefix_set, order_by_usage, pending_local_models,
    provider_allowed_on_platform, provider_prefix_of, sort_gov_first_by_level, split_local_models,
    starred_of, toggle_fav,
};
use super::relogin::{LOGIN_TIP, LoginState, login_choices, provider_short_name};
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError};

/// The footer button.
pub const ADD_PROVIDERS: &str = "Add or manage providers";
/// The footer button's tip.
pub const ADD_PROVIDERS_TIP: &str = "Connect a provider|Open the Provider Hub - sign in (OAuth) or paste a key. New providers' models show up here.";
/// Why an API-only Claude row is unavailable.
pub const FABLE_NEEDS_AUTH: &str = "Connect a Claude account to enable this model - sign in with Claude OAuth or add an ANTHROPIC_API_KEY in Providers. It bills as pay-as-you-go API credits, not from your plan's included usage.";
/// The privacy notice on API-only Claude rows.
pub const FABLE_PRIVACY_WARN: &str =
    "Chat history for this model has NO expectation of absolute privacy from the U.S. government.";
/// Star tip, unstarred.
pub const STAR_TIP: &str = "Star|Pin to a Favorites section at the top of the picker";
/// Star tip, starred.
pub const UNSTAR_TIP: &str = "Unstar|Remove from Favorites";

/// The offline model list (`bridge.ts` `FALLBACK_CONFIG`), shown while the engine is down.
pub fn fallback_models() -> ModelConfig {
    ModelConfig {
        current: "anthropic/claude-opus-5-5".to_owned(),
        options: [
            ("anthropic/claude-opus-5-5", "Claude Opus 5.5"),
            ("anthropic/claude-opus-5", "Claude Opus 5"),
            ("anthropic/claude-sonnet-4-6", "Claude Sonnet 4.6"),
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
}

/// A display name without its gov suffix (`app.ts` `cleanModelName`).
pub fn clean_model_name(name: &str) -> &str {
    let t = name.trim_end();
    let lc = t.to_ascii_lowercase();
    for suf in ["asksage gov", "asksage", "gov"] {
        if let Some(head) = lc.strip_suffix(suf).map(str::trim_end)
            && let Some(h) = head.strip_suffix('\u{b7}')
        {
            let out = t[..h.len()].trim();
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
        .cloned()
        .collect();
    let mut seen = HashSet::new();
    let deduped: Vec<ModelOption> = sort_gov_first_by_level(&visible)
        .into_iter()
        .filter(|m| {
            let route = if is_gov_model(&m.value) {
                "gov".to_owned()
            } else {
                provider_tag(&m.value)
            };
            seen.insert(format!("{route}|{}", clean_model_name(&m.name)))
        })
        .collect();
    let mut out = order_by_usage(&deduped, &HashMap::new());
    if !out.iter().any(|m| m.value == cfg.current)
        && let Some(cur) = cfg.options.iter().find(|m| m.value == cfg.current)
    {
        out.insert(0, cur.clone());
    }
    out
}

/// The provider tag of a model id (its prefix, `asksage-` stripped).
fn provider_tag(v: &str) -> String {
    let p = provider_prefix_of(v);
    p.strip_prefix("asksage-").unwrap_or(p).to_owned()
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
    Gov(bool),
    China(bool),
    Local(Vec<LocalProviderRef>),
    Platform(String),
    Oauth(Result<Option<String>, String>),
    Picked(Result<ModelConfig, String>),
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// What a click asked for.
enum Action {
    Pick(String),
    Star(String),
    Toggle(String),
    Login(String),
    Restart,
    Refresh,
}

/// The model picker's state across frames. Favorites and collapsed sections live here (the
/// Electron app keeps them in `localStorage`; the Rust app has no store for them yet).
#[derive(Debug, Default)]
pub struct PickerScreen {
    config: Option<Load>,
    auth: Option<AuthStatus>,
    gov_ok: bool,
    china_ok: bool,
    locals: Vec<LocalProviderRef>,
    platform: Option<String>,
    favs: Vec<String>,
    collapsed: HashSet<String>,
    search: String,
    login_open: Option<bool>,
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
            enabled: p.get("enabled").is_some_and(truthy),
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
        self.config = Some(Load::Loading);
        self.call(ctx, EngineCall::get("/api/config"), |r| {
            Some(Msg::Config(r.map(|d| ModelConfig::from_json(&d))))
        });
        self.call(ctx, EngineCall::get("/api/auth"), |r| {
            r.ok().map(|d| Msg::Auth(AuthStatus::from_json(&d)))
        });
        self.call(ctx, EngineCall::get("/api/asksage"), |r| {
            r.ok()
                .map(|d| Msg::Gov(d.get("configured").is_some_and(truthy)))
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
        for m in msgs {
            match m {
                Msg::Config(Ok(c)) | Msg::Picked(Ok(c)) => self.config = Some(Load::Ready(c)),
                Msg::Config(Err(EngineError::NotStarted)) => {
                    self.config = Some(Load::Offline(fallback_models()));
                }
                Msg::Config(Err(e)) => self.config = Some(Load::Failed(e.to_string())),
                Msg::Auth(a) => self.auth = Some(a),
                Msg::Gov(on) => self.gov_ok = on,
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
                Msg::Oauth(Ok(None)) => {}
                Msg::Oauth(Err(why)) | Msg::Picked(Err(why)) => {
                    ctx.toast(
                        ToastOpts::new("The engine refused that", why).tone(ToastTone::Danger),
                    );
                }
            }
        }
    }

    fn opts(&self) -> CurateOpts {
        CurateOpts {
            gov_ok: self.gov_ok,
            china_ok: self.china_ok,
            local: local_prefix_set(&self.locals),
            credentialed: credentialed_provider_ids(self.auth.as_ref()),
            platform: self.platform.clone(),
        }
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, a: Action) {
        match a {
            Action::Pick(v) => {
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
            Action::Login(id) => {
                let body = json!({ "oauthId": id }).to_string();
                self.call(ctx, EngineCall::post("/api/auth/oauth", body), |r| {
                    Some(Msg::Oauth(
                        r.map(|d| d.get("url").and_then(Value::as_str).map(str::to_owned))
                            .map_err(|e| e.to_string()),
                    ))
                });
            }
            Action::Restart => {
                ctx.toast(
                    ToastOpts::new("Restarting LUCID\u{2026}", "Applying your local providers.")
                        .timeout(2000.0),
                );
            }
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
        if self.config.is_none() {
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
        let models = cfg
            .as_ref()
            .map(|c| curated_models(c, &self.opts()))
            .unwrap_or_default();
        let current = cfg.as_ref().map(|c| c.current.clone()).unwrap_or_default();
        let cur_name = cfg
            .as_ref()
            .and_then(|c| c.options.iter().find(|o| o.value == current))
            .map_or(current.clone(), |o| clean_model_name(&o.name).to_owned());

        ui.horizontal(|ui| {
            ui.label(RichText::new("Model").strong().color(col("txt")));
            one_line_label(ui, &cur_name);
            if matches!(self.config, Some(Load::Loading)) {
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
                *act = Some(Action::Login(c.provider.oauth_id.clone()));
            }
        }
        if tooltip(
            button(ui, if open { "Login v" } else { "Login >" }),
            LOGIN_TIP,
        )
        .clicked()
        {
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
                    *act = Some(Action::Login(c.provider.oauth_id.clone()));
                }
            });
        }
    }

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
            Some(Load::Ready(_)) => {}
        }
        if models.is_empty() {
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
                self.row(ui, ctx, m, current, act);
            }
            for pm in &pending {
                ui.horizontal(|ui| {
                    one_line_label(ui, &format!("{} loads after a restart", pm.name))
                        .on_hover_text(&pm.value);
                    if button(ui, "Restart now").clicked() {
                        *act = Some(Action::Restart);
                    }
                });
            }
        }
        let starred = starred_of(&filtered, &self.favs);
        if !starred.is_empty() && self.header(ui, ctx, "favs", "Favorites", starred.len(), act) {
            for m in &starred {
                self.row(ui, ctx, m, current, act);
            }
        }
        let order = self.gov_ok.then_some(&ASKSAGE_FAMILY_ORDER[..]);
        for (fam, ms) in group_by_family(&rest, order) {
            if self.header(ui, ctx, fam.id, fam.label, ms.len(), act) {
                for m in &ms {
                    self.row(ui, ctx, m, current, act);
                }
            }
        }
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
        let open_now = !self.search.trim().is_empty() || !self.collapsed.contains(id);
        if culled(ui) {
            return open_now;
        }
        let open = !self.search.trim().is_empty() || !self.collapsed.contains(id);
        let txt = format!("{} {label}  {n}", if open { "v" } else { ">" });
        let r = ui.add(
            egui::Button::new(
                RichText::new(txt)
                    .strong()
                    .color(ctx.palette().color("txt-2").unwrap_or(Color32::GRAY)),
            )
            .frame(false),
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
        current: &str,
        act: &mut Option<Action>,
    ) {
        let claude_ok = self.auth.as_ref().is_some_and(|a| {
            a.majors
                .iter()
                .any(|m| m.id == "anthropic" && (m.oauth_active || m.key_set))
        });
        let p = ctx.palette();
        let col = move |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        if culled(ui) {
            return;
        }
        let name = clean_model_name(&m.name);
        let needs_claude = is_api_only_model(&m.value) && !is_gov_model(&m.value);
        ui.horizontal(|ui| {
            if needs_claude && !claude_ok {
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
            if is_gov_model(&m.value) {
                ui.label(RichText::new("Gov").small().strong().color(col("accent")));
            }
            let sel = m.value == current;
            let w = ui.available_width();
            let r = ui
                .add(
                    egui::Button::selectable(sel, name)
                        .right_text("")
                        .truncate()
                        .min_size(vec2(w, 22.0)),
                )
                .on_hover_text(&m.value);
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, sel, name));
            if r.interact(Sense::click()).clicked() {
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
/// Height of one list line with its spacing.
const LINE_H: f32 = 30.0;

/// Reserves a line that is scrolled out of view instead of drawing it, so off-screen rows make
/// no widgets (and no accessibility nodes under the footer). True when culled.
fn culled(ui: &mut Ui) -> bool {
    let rect = egui::Rect::from_min_size(
        ui.next_widget_position(),
        vec2(ui.available_width(), LINE_H),
    );
    if ui.is_rect_visible(rect) {
        return false;
    }
    ui.allocate_space(vec2(
        ui.available_width(),
        LINE_H - ui.spacing().item_spacing.y,
    ));
    true
}
