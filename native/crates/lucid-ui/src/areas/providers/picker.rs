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
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, text_field, tooltip};
use serde_json::{Value, json};

use super::auth::{AuthStatus, ProviderAuth, truthy};
use super::hub::{configured_provider_count, credentialed_provider_ids};
use super::hub_signin::{is_paste_flow, show_code_flow};
use super::mode::ModeSwitch;
use super::model_info::{model_info, short_model_id};
use super::picker_families::{
    ASKSAGE_FAMILY_ORDER, LocalProviderRef, ManagedLock, ModelOption, ModelUsage,
    enclave_provider_set, filter_models, group_by_family, is_api_only_model, is_auxiliary_model,
    is_china_model, is_deprecated_model, is_gov_model, is_lockdown_routable,
    is_unconfigured_ambient_model, local_prefix_set, order_by_usage, parse_favs,
    pending_local_models, provider_allowed_on_platform, provider_label, provider_prefix_of,
    sort_gov_first_by_level, split_local_models, starred_of, toggle_fav, usage_from_sessions,
};
use super::relogin::{LOGIN_TIP, LoginState, login_choices, provider_short_name};
use super::{ModelsRefreshed, PromptSent, ProvidersChanged};
use crate::areas::chat::is_idle;
use crate::areas::omp_lists::{FRESH_CONFIG, list_is_old};
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError, ShellEvent};
use crate::areas::{ModeMark, RecoveryEvent};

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

/// Where the starred models are kept (`model_favorites.ts` `FAVS_KEY`).
pub const FAVS_KEY: &str = "lucid.model-favs";

/// Where the last model config is kept, so the next launch paints it at once.
pub const CONFIG_CACHE_KEY: &str = "lucid.config-cache.v1";
/// Why `claude-mythos-5` cannot be picked (`app.ts` `ITAR_REASON`).
pub const ITAR_REASON: &str = "Currently unavailable - restricted under U.S. ITAR export controls until the government clears it for use (expected soon).";
/// The advisory on gov-gateway models.
pub const GOV_ADVISORY: &str = "Government (AskSage) model - restricted to internal prototype use only until cleared for production by the U.S. government.";

/// The hover card appears this long after the pointer rests on a row.
const TIP_AFTER: f64 = 0.32;
const TIP_W: f32 = 266.0;

/// What each thinking level is for (`THINK_DESC`).
fn think_desc(level: &str) -> &'static str {
    match level {
        "off" => "Fastest replies - simple edits, lookups, and quick chat.",
        "auto" => "Lets the model choose how hard to think - a balanced default.",
        "minimal" => "Light reasoning for quick, well-scoped tasks.",
        "low" => "Small multi-step tasks and straightforward debugging.",
        "medium" => "Everyday coding, refactors, and code review.",
        "high" => "Hard bugs, architecture, and multi-file changes.",
        "xhigh" => "Deepest reasoning for the most complex, novel problems.",
        _ => "",
    }
}

/// `prettyLevel`.
fn pretty_level(name: &str) -> String {
    let v = name.to_lowercase();
    if v == "xhigh" {
        return "X-High".to_owned();
    }
    let mut c = v.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The engine's `thinking` config option.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Thinking {
    current: String,
    /// (value, name)
    options: Vec<(String, String)>,
}

impl Thinking {
    fn from_json(data: &Value) -> Option<Self> {
        let t = data
            .as_array()?
            .iter()
            .find(|c| c.get("id").and_then(Value::as_str) == Some("thinking"))?;
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let options: Vec<_> = t
            .get("options")?
            .as_array()?
            .iter()
            .map(|o| (s(o, "value"), s(o, "name")))
            .collect();
        (!options.is_empty()).then(|| Self {
            current: s(t, "currentValue"),
            options,
        })
    }

    fn label(&self, value: &str) -> String {
        let name = self.options.iter().find(|o| o.0 == value);
        pretty_level(name.map_or(value, |o| o.1.as_str()))
    }
}

/// Model and thinking level of one config reply.
type Configs = (ModelConfig, Option<Thinking>);

fn configs(d: &Value) -> Configs {
    (ModelConfig::from_json(d), Thinking::from_json(d))
}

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
    /// With the number of the last pick when it was asked.
    Config(Result<Configs, EngineError>, u64),
    /// The list of an earlier run of omp, `None` when there is none: ask for omp's own.
    OldConfig(Option<Configs>, u64),
    /// omp's own list did not come: what is known stays.
    KeepConfig,
    Auth(AuthStatus),
    /// The lockdown setting; `None` when the read failed.
    Gov(Option<GovState>, u64),
    /// The org-managed lock; `None` when the read failed.
    Managed(Option<ManagedLock>, u64),
    Sessions(Vec<(String, f64)>),
    China(bool),
    Local(Vec<LocalProviderRef>),
    Platform(String),
    /// The answer to a model pick, with the model and the pick's number.
    Picked(Result<Configs, String>, String, u64),
    Thought(Result<Configs, String>, String, String),
    /// The re-read after a key or sign-in, with its number and that of the last pick when it was asked.
    Refreshed(Result<Configs, String>, u64, u64),
    /// Whether a turn runs, for [`PickerScreen::restart_due`].
    TurnRuns(bool),
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// What a click asked for.
enum Action {
    Pick(String),
    Think(String),
    Star(String),
    Toggle(String),
    Login(LoginPress),
    Refresh,
    /// Read everything again (after a failed lockdown read).
    Reload,
}

/// A press on a Login button, for the area to carry out (`app.ts` `loginWithProvider`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoginPress {
    /// The sign-in with this OAuth id goes straight to the browser.
    Direct(String),
    /// It needs the provider card's own boxes (account-risk warning, device or pasted code,
    /// Copilot's enterprise domain): the hub opens at that card.
    Card {
        /// The OAuth id.
        oauth_id: String,
        /// The provider card.
        provider: String,
    },
}

/// The model config kept from the last launch.
pub(crate) fn cached_config(ctx: &AreaCtx<'_>) -> Option<ModelConfig> {
    parse_cached(&ctx.prefs().get(CONFIG_CACHE_KEY)?)
}

pub(crate) fn parse_cached(raw: &str) -> Option<ModelConfig> {
    let c = ModelConfig::from_json(&serde_json::from_str(raw).ok()?);
    (!c.current.is_empty()).then_some(c)
}

/// The model picker's state across frames. Stars are kept in the UI preferences; collapsed
/// sections live here only.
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
    china_ok: bool,
    locals: Vec<LocalProviderRef>,
    platform: Option<String>,
    thinking: Option<Thinking>,
    /// Agent, Ask or Plan.
    mode: ModeSwitch,
    /// The list shown is the kept copy; the engine has not answered yet.
    cached: bool,
    /// Thinking level picks whose answer is still out.
    thinks_out: u32,
    /// The thinking level the engine last confirmed, while a pick is out.
    think_before: Option<String>,
    /// Number of the last model pick.
    picks: u64,
    /// The model the engine last confirmed, while a pick is on its way.
    before: Option<String>,
    /// The row under the pointer and since when.
    hover: Option<(String, f64)>,
    /// Number of the last re-read sent, and whether its answer is still out.
    refresh: u64,
    refreshing: bool,
    /// The agent has to start again to list a new provider's models, once no turn runs.
    restart_due: bool,
    /// The curated list; `None` after anything it reads changed.
    curated: Option<Vec<ModelOption>>,
    /// Starred model ids; `None` until read from the preferences.
    favs: Option<Vec<String>>,
    collapsed: HashSet<String>,
    search: String,
    login_open: Option<bool>,
    manage: bool,
    /// A Login press the area has not carried out yet.
    login: Option<LoginPress>,
    /// The egui pass this screen was last drawn in; a gap means the user came back.
    last_pass: Option<u64>,
    inbox: Inbox,
}

pub(crate) fn reply_data(res: Result<String, EngineError>) -> Result<Value, EngineError> {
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

    /// Takes the last Login press.
    pub fn take_login(&mut self) -> Option<LoginPress> {
        self.login.take()
    }

    /// Whether the picker was drawn, uncovered, in egui pass `pass` or the one before it.
    pub(super) fn on_screen(&self, pass: u64) -> bool {
        self.last_pass.is_some_and(|p| pass <= p + 1)
    }

    /// A key was saved or an account added: reads the models again. The engine restarted the agent for it.
    pub(crate) fn reread(&mut self, ctx: &AreaCtx<'_>) {
        self.refresh_by(EngineCall::get(FRESH_CONFIG), ctx);
        self.read_auth(ctx);
    }

    /// A provider has its first sign-in: the agent starts again, as the Refresh button does, once no turn
    /// runs. Until then the list is only read.
    pub(crate) fn first_sign_in(&mut self, ctx: &AreaCtx<'_>) {
        self.refreshing = true;
        self.restart_due = true;
        self.ask_turn(ctx);
        self.read_auth(ctx);
    }

    /// A turn may have ended: a restart that waited for it is due, unless another one runs.
    pub(crate) fn turn_ended(&mut self, ctx: &AreaCtx<'_>) {
        self.mode.read(ctx);
        if self.restart_due {
            self.ask_turn(ctx);
        }
    }

    /// Asks whether a turn runs. An answer that cannot be read counts as one.
    fn ask_turn(&self, ctx: &AreaCtx<'_>) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/chat/status"),
            Box::new(move |r| {
                let idle = r.is_ok_and(|body| is_idle(&body));
                let mut inbox = inbox.lock().unwrap_or_else(PoisonError::into_inner);
                inbox.push(Msg::TurnRuns(!idle));
            }),
        );
    }

    /// Asks for the models with `call`; only the newest answer counts.
    fn refresh_by(&mut self, call: EngineCall, ctx: &AreaCtx<'_>) {
        self.refresh += 1;
        self.refreshing = true;
        let (n, picks) = (self.refresh, self.picks);
        self.call(ctx, call, move |r| {
            let r = r.map(|d| configs(&d)).map_err(|e| e.to_string());
            Some(Msg::Refreshed(r, n, picks))
        });
    }

    fn read_auth(&self, ctx: &AreaCtx<'_>) {
        self.call(ctx, EngineCall::get("/api/auth"), |r| {
            r.ok().map(|d| Msg::Auth(AuthStatus::from_json(&d)))
        });
    }

    /// Whether that re-read is still out.
    pub fn refreshing(&self) -> bool {
        self.refreshing
    }

    /// Lands the re-read and the answer to a pick while the picker is not on screen.
    pub fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.mode.follow(ctx);
        if self.refreshing || self.restart_due || self.before.is_some() {
            self.drain(ctx);
        }
    }

    /// What the title bar says of full auto.
    pub(crate) fn mode_mark(&self) -> ModeMark {
        self.mode.mark()
    }

    /// The mode is the engine's: a session, a folder or an engine that changed asks it again.
    pub(crate) fn follow_mode(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        // A switch of the model or the account restarts or changes the session: read again too.
        if event.get::<PromptSent>().is_some()
            || event.get::<ModelsRefreshed>().is_some()
            || event.get::<ProvidersChanged>().is_some()
        {
            self.mode.read(ctx);
        }
        match event {
            ShellEvent::SessionOpened { .. }
            | ShellEvent::SessionReset
            | ShellEvent::WorkspaceOpened(_) => self.mode.read(ctx),
            ShellEvent::Recovery(RecoveryEvent::EngineReplaced) => self.mode.replaced(ctx),
            _ => {}
        }
    }

    /// The starred model ids, oldest first.
    pub fn favorites(&self) -> &[String] {
        self.favs.as_deref().unwrap_or_default()
    }

    /// Reads what [`Self::choices`] lists, again when it was read before.
    pub(crate) fn refresh_choices(&mut self, ctx: &AreaCtx<'_>) {
        self.load(ctx);
    }

    /// Lands arrived replies (the reply to [`Self::choose`] included); true when any arrived.
    pub(crate) fn pump(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let arrived = !self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty();
        if arrived {
            self.drain(ctx);
        }
        arrived
    }

    /// The models a press can select, for global search: `(value, name, current)` under the
    /// picker's own gates. Empty until both policy reads answered.
    pub(crate) fn choices(&self) -> Vec<(String, String, bool)> {
        let Some(Load::Ready(cfg)) = &self.config else {
            return Vec::new();
        };
        if self.gov.got().is_none() || self.managed.got().is_none() {
            return Vec::new();
        }
        curated_models(cfg, &self.opts())
            .into_iter()
            .filter(|m| self.unavailable(&m.value).is_none())
            .map(|m| {
                let name = clean_model_name(&m.name).to_owned();
                let current = m.value == cfg.current;
                (m.value, name, current)
            })
            .collect()
    }

    /// Selects `value`, as a press on its row.
    pub(crate) fn choose(&mut self, ctx: &AreaCtx<'_>, value: String) {
        self.act(ctx, Action::Pick(value));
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
        // Read once: a star the store could not keep stays until the app quits.
        self.favs
            .get_or_insert_with(|| parse_favs(ctx.prefs().get(FAVS_KEY).as_deref()));
        self.mode.read(ctx);
        // A reload keeps the drawn list until the new answers land.
        if !matches!(self.config, Some(Load::Ready(_) | Load::Offline(_))) {
            let kept = cached_config(ctx);
            self.cached = kept.is_some();
            self.config = Some(kept.map_or(Load::Loading, Load::Ready));
        }
        // The lockdown setting may have changed: the list waits for this read's answers.
        self.gov = Read::Pending;
        self.managed = Read::Pending;
        self.policy_read += 1;
        let (read, picks) = (self.policy_read, self.picks);
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/config"),
            Box::new(move |res| {
                let old = res.as_deref().is_ok_and(list_is_old);
                let msg = match reply_data(res).map(|d| configs(&d)) {
                    Ok(c) if old => Msg::OldConfig((!c.0.options.is_empty()).then_some(c), picks),
                    config => Msg::Config(config, picks),
                };
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(msg);
            }),
        );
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

    /// Shows a list that was asked for after pick number `picks`. A pick made since keeps its model and
    /// thinking levels.
    fn land_config(&mut self, (mut c, thinking): Configs, picks: u64) {
        if picks == self.picks {
            self.thinking = thinking;
        } else if let Some(Load::Ready(shown) | Load::Offline(shown)) = &self.config {
            c.current.clone_from(&shown.current);
        }
        self.config = Some(Load::Ready(c));
    }

    #[expect(clippy::too_many_lines, reason = "one arm per reply")]
    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        if !msgs.is_empty() {
            self.curated = None;
        }
        for m in msgs {
            match m {
                Msg::Config(Ok(c), picks) => {
                    self.cached = false;
                    self.land_config(c, picks);
                }
                Msg::OldConfig(known, picks) => {
                    // Shown as "updating" until omp's own list is here.
                    self.cached = true;
                    if let Some(c) = known {
                        self.land_config(c, picks);
                    }
                    let nothing = !matches!(self.config, Some(Load::Ready(_)));
                    let picks = self.picks;
                    self.call(ctx, EngineCall::get(FRESH_CONFIG), move |r| {
                        if r.is_err() && !nothing {
                            return Some(Msg::KeepConfig);
                        }
                        Some(Msg::Config(r.map(|d| configs(&d)), picks))
                    });
                }
                Msg::KeepConfig => self.cached = false,
                // A newer pick replaced this one: its own answer decides, and falls back to this model.
                Msg::Picked(r, asked, n) if n != self.picks => {
                    if r.is_ok_and(|(c, _)| c.current == asked) && self.before.is_some() {
                        self.before = Some(asked);
                    }
                }
                Msg::Picked(Ok((c, thinking)), asked, _) if c.current == asked => {
                    self.before = None;
                    // The sticky default for the next launch (`bridge.setChosenModel`).
                    let chosen = json!({ "value": asked }).to_string();
                    self.call(ctx, EngineCall::post("/api/model/chosen", chosen), |_| None);
                    ctx.raise(ShellEvent::of(ModelsRefreshed));
                    let label = c
                        .options
                        .iter()
                        .find(|o| o.value == c.current)
                        .map_or(c.current.as_str(), |o| clean_model_name(&o.name))
                        .to_owned();
                    ctx.toast(privacy_toast(&c.current, &label).unwrap_or_else(|| {
                        ToastOpts::new(format!("Model: {label}"), "New turns use this model.")
                            .timeout(2400.0)
                    }));
                    self.thinking = thinking;
                    self.config = Some(Load::Ready(c));
                    ctx.raise(ShellEvent::of(ModelsRefreshed));
                }
                Msg::Picked(..) => {
                    self.unconfirmed(ctx, "Model");
                    if let Some(before) = self.before.take() {
                        self.set_current(before);
                    }
                }
                Msg::Thought(r, asked, before) => {
                    self.thinks_out = self.thinks_out.saturating_sub(1);
                    let applied = r.ok().and_then(|(_, t)| t).filter(|t| t.current == asked);
                    // A later pick is still out: its answer decides, and falls back to what applied.
                    if self.thinks_out > 0 {
                        if applied.is_some() {
                            self.think_before = Some(asked);
                        }
                        continue;
                    }
                    let before = self.think_before.take().unwrap_or(before);
                    if let Some(t) = applied {
                        ctx.toast(
                            ToastOpts::new(
                                format!("Thinking: {}", t.label(&asked)),
                                "Applied to the active session.",
                            )
                            .timeout(2400.0),
                        );
                        self.thinking = Some(t);
                    } else {
                        self.unconfirmed(ctx, "Thinking");
                        if let Some(t) = &mut self.thinking {
                            t.current = before;
                        }
                    }
                }
                Msg::Refreshed(r, n, picks) if n == self.refresh => {
                    self.refreshing = false;
                    match r {
                        Ok(c) => {
                            self.cached = false;
                            self.land_config(c, picks);
                            ctx.raise(ShellEvent::of(ModelsRefreshed));
                        }
                        Err(why) => ctx.toast(
                            ToastOpts::new("Couldn't update the model list", why)
                                .tone(ToastTone::Danger),
                        ),
                    }
                }
                Msg::TurnRuns(false) if self.restart_due => {
                    self.restart_due = false;
                    self.refresh_by(EngineCall::post("/api/config/refresh", "{}"), ctx);
                }
                // The first answer: the restart waits, the list does not.
                Msg::TurnRuns(true) if self.restart_due && self.refreshing => {
                    self.refresh_by(EngineCall::get(FRESH_CONFIG), ctx);
                }
                Msg::Config(Err(EngineError::NotStarted), _) => {
                    self.config = Some(Load::Offline(fallback_models()));
                }
                Msg::Config(Err(e), _) => self.config = Some(Load::Failed(e.to_string())),
                Msg::Auth(a) => self.auth = Some(a),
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
                // An answer to an older read.
                Msg::Gov(..) | Msg::Managed(..) | Msg::Refreshed(..) | Msg::TurnRuns(_) => {}
            }
        }
    }

    fn set_current(&mut self, value: String) {
        if let Some(Load::Ready(c) | Load::Offline(c)) = &mut self.config {
            c.current = value;
            self.curated = None;
        }
    }

    #[expect(clippy::unused_self, reason = "a method of the screen that asked")]
    fn unconfirmed(&self, ctx: &AreaCtx<'_>, what: &str) {
        ctx.toast(
            ToastOpts::new(
                format!("Couldn't confirm {what}"),
                "The backend didn't acknowledge the change - it may not have applied. Try again if new turns don't use it.",
            )
            .tone(ToastTone::Warn)
            .timeout(4200.0),
        );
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
                let body = json!({ "configId": "model", "value": v }).to_string();
                let shown = match &self.config {
                    Some(Load::Ready(c) | Load::Offline(c)) => c.current.clone(),
                    _ => String::new(),
                };
                // A second press on the model that was just picked.
                if self.before.is_some() && shown == v {
                    return;
                }
                self.before.get_or_insert(shown);
                self.picks += 1;
                let n = self.picks;
                // The switch shows at once; an answer that does not confirm it takes it back.
                self.set_current(v.clone());
                self.call(ctx, EngineCall::post("/api/setConfig", body), move |r| {
                    let r = r.map(|d| configs(&d)).map_err(|e| e.to_string());
                    Some(Msg::Picked(r, v, n))
                });
            }
            Action::Think(v) => {
                let Some(t) = &mut self.thinking else {
                    return;
                };
                let before = std::mem::replace(&mut t.current, v.clone());
                self.think_before.get_or_insert_with(|| before.clone());
                self.thinks_out += 1;
                let body = json!({ "configId": "thinking", "value": v }).to_string();
                self.call(ctx, EngineCall::post("/api/setConfig", body), |r| {
                    let r = r.map(|d| configs(&d)).map_err(|e| e.to_string());
                    Some(Msg::Thought(r, v, before))
                });
            }
            Action::Star(v) => {
                let favs = toggle_fav(self.favorites(), &v);
                if let Ok(kept) = serde_json::to_string(&favs) {
                    // As app.ts: a store that cannot write is not reported; the star stays here.
                    let _ = ctx.prefs().set(FAVS_KEY, &kept);
                }
                self.favs = Some(favs);
            }
            Action::Toggle(id) => {
                if !self.collapsed.remove(&id) {
                    self.collapsed.insert(id);
                }
            }
            Action::Login(press) => self.login = Some(press),
            Action::Reload => self.load(ctx),
            Action::Refresh => {
                self.restart_due = false;
                self.config = Some(Load::Loading);
                let picks = self.picks;
                self.call(
                    ctx,
                    EngineCall::post("/api/config/refresh", "{}"),
                    move |r| Some(Msg::Config(r.map(|d| configs(&d)), picks)),
                );
            }
        }
    }

    /// Draws the picker.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_pass_nr();
        // First draw, or back after the user was elsewhere: accounts, local providers and
        // policy may have changed there.
        // Settings draws on top without stopping this screen, so being covered counts as away. The window
        // this screen is drawn in does not cover it.
        let own = ui.layer_id();
        let covered = ui
            .ctx()
            .memory(|m| m.top_modal_layer().is_some_and(|l| l != own));
        let back = !covered && self.last_pass.is_none_or(|p| pass > p + 1);
        self.last_pass = (!covered).then_some(pass);
        if self.config.is_none() || back {
            self.load(ctx);
        }
        self.drain(ctx);
        if self.search.is_empty() {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.login_open = Some(false);
            }
        } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            // The search goes first, the window with the next press.
            self.search.clear();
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
            if self.cached || self.refreshing || matches!(self.config, Some(Load::Loading)) {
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
        let footer = if self.thinking.is_some() {
            FOOTER_H + self.mode.height() + 32.0
        } else {
            FOOTER_H + self.mode.height()
        };
        let mut over = None;
        let scrolled = ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height((ui.available_height() - footer).max(80.0))
            .show(ui, |ui| {
                self.list(ui, ctx, &models, &current, &mut act, &mut over);
            });
        self.hover_card(ui, ctx, over, scrolled.inner_rect);
        ui.separator();
        if tooltip(button(ui, ADD_PROVIDERS), ADD_PROVIDERS_TIP).clicked() {
            // The hub lives in this same area, so the area switches to it (`take_manage`).
            self.manage = true;
            ctx.open(AreaId::Providers);
        }
        self.mode.ui(ui, ctx);
        self.thinking_row(ui, &mut act);
        if let Some(a) = act {
            self.act(ctx, a);
        }
    }

    fn thinking_row(&self, ui: &mut Ui, act: &mut Option<Action>) {
        let Some(t) = &self.thinking else {
            return;
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            one_line_label(ui, "Thinking");
            let combo = egui::ComboBox::from_id_salt("lucid-thinking")
                .selected_text(t.label(&t.current))
                .show_ui(ui, |ui| {
                    for (value, name) in &t.options {
                        let label = pretty_level(name);
                        let tip = format!("{label} thinking|{}", think_desc(value));
                        let r = ui.selectable_label(*value == t.current, &label);
                        if tooltip(r, &tip).clicked() && *value != t.current {
                            *act = Some(Action::Think(value.clone()));
                        }
                    }
                });
            combo
                .response
                .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "Thinking level"));
        });
    }

    /// The card beside the row the pointer rests on (`showModelTip`). It takes no input.
    fn hover_card(
        &mut self,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
        over: Option<(String, egui::Rect)>,
        list: egui::Rect,
    ) {
        let Some((value, row)) = over.filter(|o| list.contains(o.1.center())) else {
            self.hover = None;
            return;
        };
        let now = ui.input(|i| i.time);
        let since = match &self.hover {
            Some((v, since)) if *v == value => *since,
            _ => {
                self.hover = Some((value.clone(), now));
                now
            }
        };
        let wait = TIP_AFTER - (now - since);
        if wait > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        let window = ui.ctx().content_rect();
        let height_id = egui::Id::unique("lucid-model-tip-height");
        let height: f32 = ui.data(|d| d.get_temp(height_id)).unwrap_or(220.0);
        let mut x = row.right() + 12.0;
        if x + TIP_W > window.right() - 8.0 {
            x = row.left() - TIP_W - 12.0;
        }
        let y = (row.top() - 4.0)
            .min(window.bottom() - height - 8.0)
            .max(8.0);
        let shown = egui::Area::new(egui::Id::unique("lucid-model-tip"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .fixed_pos(egui::pos2(x.max(8.0), y))
            .show(ui.ctx(), |ui| self.tip_body(ui, ctx, &value));
        let h = shown.response.rect.height();
        if (h - height).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(height_id, h));
            ui.ctx().request_repaint();
        }
    }

    /// Why `value` cannot be picked, if it cannot.
    fn unavailable(&self, value: &str) -> Option<&'static str> {
        let claude = self.auth.as_ref().map_or(Claude::Missing, Claude::of);
        unavailable_reason(value, claude)
    }

    #[expect(clippy::too_many_lines, reason = "one card top to bottom")]
    fn tip_body(&self, ui: &mut Ui, ctx: &AreaCtx<'_>, value: &str) {
        let p = ctx.palette();
        let col = move |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let info = model_info(value);
        let name = match &self.config {
            Some(Load::Ready(c) | Load::Offline(c)) => c.options.iter().find(|o| o.value == value),
            _ => None,
        }
        .map_or(value, |o| clean_model_name(&o.name));
        egui::Frame::new()
            .fill(col("bg-4"))
            .stroke(Stroke::new(1.0, col("line-strong")))
            .corner_radius(12)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_width(TIP_W - 26.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(name).size(13.0).strong().color(col("txt")))
                            .truncate(),
                    );
                    if is_gov_model(value) {
                        ui.label(RichText::new("Gov").small().strong().color(col("accent")));
                    }
                });
                let banner = |ui: &mut Ui, ink: &str, text: &str| {
                    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(col(ink))).wrap());
                };
                let reason = self.unavailable(value);
                if let Some(why) = reason {
                    banner(ui, "amber", why);
                } else if is_api_only_model(value) && !is_gov_model(value) {
                    banner(ui, "amber", FABLE_PRIVACY_WARN);
                }
                if is_gov_model(value) {
                    banner(ui, "txt-2", GOV_ADVISORY);
                }
                for (n, ink, label) in [
                    (info.exp, "red", "Token Expense"),
                    (info.iq, "green", "Intelligence Level"),
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (at, r) = ui.allocate_exact_size(vec2(88.0, 14.0), Sense::hover());
                        r.widget_info(|| {
                            WidgetInfo::labeled(Role::Label, true, format!("{label} {n} of 5"))
                        });
                        for i in 0..5_u8 {
                            let at =
                                egui::pos2(at.left() + 7.0 + f32::from(i) * 16.0, at.center().y);
                            let ink = col(if i < n { ink } else { "line-strong" });
                            paint_star(ui.painter(), at, i < n, ink);
                        }
                        ui.label(
                            RichText::new(label.to_uppercase())
                                .size(9.5)
                                .color(col("txt-4")),
                        );
                    });
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(info.eff.as_ref())
                            .size(12.0)
                            .color(col("txt-2")),
                    )
                    .wrap(),
                );
                let mut rows = vec![("Best for", info.best)];
                if let Some(c) = &info.ctx {
                    rows.push(("Context", c.as_ref()));
                }
                let context;
                if let Some((_, c)) = rows.get_mut(1) {
                    context = format!("{c} tokens");
                    *c = &context;
                }
                rows.push(("Model id", short_model_id(value)));
                for (k, v) in rows {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 9.0;
                        let (at, _) = ui.allocate_exact_size(vec2(54.0, 15.0), Sense::hover());
                        ui.painter().text(
                            at.left_center(),
                            egui::Align2::LEFT_CENTER,
                            k,
                            egui::FontId::proportional(11.5),
                            col("txt-4"),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(v).size(11.5).color(col("txt"))).wrap(),
                        );
                    });
                }
                ui.separator();
                ui.label(
                    RichText::new("Practical guidance \u{b7} not a benchmark")
                        .size(10.5)
                        .color(col("txt-4")),
                );
            });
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
            let resp = tooltip(button(ui, &label), LOGIN_TIP);
            // The second press of a double click starts no second sign-in.
            if resp.clicked() && !resp.double_clicked() {
                *act = Some(Action::Login(login_press(c.provider)));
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
                let resp = tooltip(button(ui, label), LOGIN_TIP);
                if resp.clicked() && !resp.double_clicked() {
                    *act = Some(Action::Login(login_press(c.provider)));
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
        over: &mut Option<(String, egui::Rect)>,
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
                self.row(ui, ctx, ("local", m), &rows, act, over);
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
        let starred = starred_of(&filtered, self.favorites());
        if !starred.is_empty() && self.header(ui, ctx, "favs", "Favorites", starred.len(), act) {
            for m in &starred {
                self.row(ui, ctx, ("favs", m), &rows, act, over);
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
                    self.row(ui, ctx, (fam.id, m), &rows, act, over);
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

    /// One model of `section`. The same model may stand in two sections.
    fn row(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        (section, m): (&str, &ModelOption),
        rows: &RowCtx<'_>,
        act: &mut Option<Action>,
        over: &mut Option<(String, egui::Rect)>,
    ) {
        keyed(ui, (section, &m.value), |ui| {
            self.row_ui(ui, ctx, m, rows, act, over);
        });
    }

    fn row_ui(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        m: &ModelOption,
        rows: &RowCtx<'_>,
        act: &mut Option<Action>,
        over: &mut Option<(String, egui::Rect)>,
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
        let line = ui.horizontal(|ui| {
            ui.set_min_height(ROW_H);
            if self.unavailable(&m.value).is_some() {
                ui.add(egui::Label::new(RichText::new(name).color(col("txt-4"))).truncate());
                ui.label(
                    RichText::new("Currently Unavailable")
                        .small()
                        .color(col("txt-4")),
                );
                return;
            }
            let fav = if self.favorites().contains(&m.value) {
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
            let r = ui.add(
                egui::Button::selectable(sel, name)
                    .right_text("")
                    .truncate()
                    .min_size(vec2(w, ROW_H)),
            );
            let enabled = r.enabled();
            r.widget_info(|| WidgetInfo::selected(Role::Button, enabled, sel, name));
            if r.clicked() {
                *act = Some(Action::Pick(m.value.clone()));
            }
        });
        if line.response.contains_pointer() {
            *over = Some((m.value.clone(), line.response.rect));
        }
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
    paint_star(&ui.painter_at(rect), rect.center(), on, color);
    tooltip(resp, tip)
}

#[expect(clippy::fn_params_excessive_bools, reason = "filled or outline")]
fn paint_star(p: &egui::Painter, c: Pos2, on: bool, color: Color32) {
    let pts: Vec<Pos2> = (0..10_u8)
        .map(|i| {
            let r = if i % 2 == 0 { 7.0 } else { 3.0 };
            let a = std::f32::consts::PI * (f32::from(i) / 5.0 - 0.5);
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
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

/// The lasting notice after a user picks an API-only Claude model, until dismissed as app.ts's
/// "I understand" toast; `None` for every other model.
pub(super) fn privacy_toast(value: &str, label: &str) -> Option<ToastOpts> {
    (is_api_only_model(value) && !is_gov_model(value)).then(|| {
        ToastOpts::new(
            format!("{label} selected - privacy and billing notice"),
            FABLE_PICKED_WARN,
        )
        .tone(ToastTone::Danger)
    })
}

/// What a Login press on `p` does: sign-ins with boxes of their own open the hub at the card, the
/// rest go straight to the browser.
pub(super) fn login_press(p: &ProviderAuth) -> LoginPress {
    let id = &p.oauth_id;
    let card =
        p.risk_gated || id == "github-copilot" || is_paste_flow(id) || show_code_flow(id).is_some();
    if card {
        LoginPress::Card {
            oauth_id: id.clone(),
            provider: p.id.clone(),
        }
    } else {
        LoginPress::Direct(id.clone())
    }
}

/// Why `value` cannot be picked, if it cannot (`app.ts` `unavailableReason`).
pub(super) fn unavailable_reason(value: &str, claude: Claude) -> Option<&'static str> {
    if is_api_only_model(value) && !is_gov_model(value) {
        return (claude == Claude::Missing).then_some(FABLE_NEEDS_AUTH);
    }
    (short_model_id(value) == "claude-mythos-5").then_some(ITAR_REASON)
}

/// Whether a Claude account or key is connected (`claudeAuthed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Claude {
    /// Signed in or a key is set.
    Connected,
    /// Neither.
    Missing,
}

impl Claude {
    pub(super) fn of(auth: &AuthStatus) -> Self {
        let on = auth
            .majors
            .iter()
            .any(|m| m.id == "anthropic" && (m.oauth_active || m.key_set));
        if on { Self::Connected } else { Self::Missing }
    }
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::areas::{Engine, EngineReply, Requests};

    /// Keeps every answer until the test gives it.
    #[derive(Default)]
    struct Held(RefCell<Vec<EngineReply>>);

    impl std::fmt::Debug for Held {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Held")
        }
    }

    impl Engine for Held {
        fn call(&self, _: EngineCall, reply: EngineReply) {
            self.0.borrow_mut().push(reply);
        }

        fn is_running(&self) -> bool {
            true
        }
    }

    const OPUS: &str = "anthropic/claude-opus-5-5";
    const MYTHOS: &str = "asksage-anthropic/claude-mythos-5";

    fn ready() -> PickerScreen {
        let options = [OPUS, MYTHOS].map(|v| ModelOption::new(v, v)).to_vec();
        PickerScreen {
            config: Some(Load::Ready(ModelConfig {
                current: OPUS.to_owned(),
                options,
            })),
            gov: Read::Got(GovState {
                configured: true,
                only: false,
            }),
            managed: Read::Got(ManagedLock::default()),
            thinking: Some(Thinking {
                current: "low".to_owned(),
                options: Vec::new(),
            }),
            ..PickerScreen::default()
        }
    }

    #[test]
    fn search_offers_no_model_the_list_calls_unavailable() {
        let s = ready();
        assert!(s.unavailable(MYTHOS).is_some());
        let offered: Vec<String> = s.choices().into_iter().map(|c| c.0).collect();
        assert_eq!(offered, [OPUS]);
    }

    /// The level shown after "high" and then "xhigh" were picked and answered in that order.
    fn level_after(answers: [Result<&str, &str>; 2]) -> String {
        let engine = Held::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut s = ready();
        s.act(&ctx, Action::Think("high".to_owned()));
        s.act(&ctx, Action::Think("xhigh".to_owned()));
        let replies = engine.0.take();
        for (reply, answer) in replies.into_iter().zip(answers) {
            reply(match answer {
                Ok(level) => Ok(json!({ "ok": true, "data": [
                    { "id": "thinking", "currentValue": level,
                      "options": [{ "value": level, "name": level }] }] })
                .to_string()),
                Err(why) => Err(EngineError::Failed(why.to_owned())),
            });
        }
        s.drain(&ctx);
        s.thinking.map(|t| t.current).unwrap_or_default()
    }

    #[test]
    fn two_quick_thinking_picks_end_on_the_level_that_applied_last() {
        assert_eq!(level_after([Err("500"), Err("500")]), "low");
        assert_eq!(level_after([Ok("high"), Err("500")]), "high");
        assert_eq!(level_after([Err("500"), Ok("xhigh")]), "xhigh");
        assert_eq!(level_after([Ok("high"), Ok("xhigh")]), "xhigh");
    }
}
