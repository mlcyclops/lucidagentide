// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Provider Hub (`app.ts` `openProviderHub`, styles `.provhub*`): sections of
//! same-size tiles, the ACKNOWLEDGE gate of the open-weight section, and the tile accordion with
//! its key field (Save, Clear) and OAuth Connect / Log out. Engine replies land in an inbox behind
//! an `Arc<Mutex<_>>` and are read on the next frame.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use egui::text::LayoutJob;
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, RichText, Role, ScrollArea,
    Sense, Stroke, TextFormat, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, link, note_rich, note_with, rich, skeleton};
use lucid_ui_kit::parts::thread::{chevron, turned};
use lucid_ui_kit::parts::{Button, ButtonKind, NoteTone, TextInput, Tone, badge, keyed, surface};
use lucid_ui_kit::type_scale::{NOTE, ROW_LARGE};
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone, button, text_field, tooltip};

use super::ProvidersChanged;
use super::auth::{AuthStatus, ProviderAuth, ProviderField};
use super::budgets::{Reports, budgets_of, quota_body};
use super::hub::{
    HubOpts, HubProvider, HubSection, HubSectionKey, QUOTA_LINKS, QUOTA_NOTICE, build_hub_sections,
    prov_hint, tile_badge,
};
use super::hub_accounts::{
    Accounts, AcctAction, AcctEdit, account_pill, accounts_block, accounts_from_json, field_hint,
    status_badges,
};
use super::hub_signin::{
    ASKSAGE_ACTIVE, ASKSAGE_ADD_KEY, Baseline, Flow, FlowAction, POLL_EVERY_S, POLL_TRIES,
    RiskStage, Usage, Verdict, connect_label, failure_note, flow_ui, is_paste_flow, poll_verdict,
    provider_card_of, show_code_flow, usage, usage_ui,
};
use super::picker::Claude;
use super::relogin::provider_short_name;
use super::restore::{Landed, Restore};
use serde_json::{Value, json};

use super::auth::truthy;
use crate::areas::settings::form::{
    self, bare_row, field_width, icon_btn, prov, prov_head, trail_width,
};
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError, ShellEvent};

/// The onboarding note at the top of the hub (SETTINGS-549).
pub const ONBOARD_NOTE: &str = "New here? Open the guided setup for a walkthrough: what each provider costs, which free tiers exist, and which plan fits your work. Or type /providers plus what you are trying to do, and the agent walks you through it live.";
/// The onboarding button.
pub const ONBOARD_BUTTON: &str = "Guided setup: choose a provider";
/// The sign-out-all button and its tip (SETTINGS-063).
pub const SIGN_OUT_ALL: &str = "Sign out of all providers";
const SIGN_OUT_ALL_TIP: &str = "Delete EVERY saved OAuth login - all providers, including stale or orphaned ones. Your API keys are kept. Use this to fully reset provider logins (e.g. after reinstalling).";
const SIGN_OUT_ALL_ASK: &str = "Deletes every saved OAuth login, including any stale or orphaned ones. Your API keys are kept; you'll just reconnect providers next time you need them.";

/// Now, epoch milliseconds.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default()
}

/// `encodeURIComponent` for an id in a query string.
pub(crate) fn encode_component(s: &str) -> String {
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

/// Which sign-in a `/api/auth/oauth` reply answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OauthKind {
    Normal,
    Accepted,
    ShowCode,
    Copilot,
    /// Asked by the re-login notice or the picker: no card, so no attempt to match.
    Outside,
}

/// An account mutation route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AcctOp {
    Switch,
    Add,
    Rename,
    Remove,
}

/// The toast that asks to finish in the browser; it goes when the last poll ends.
const FINISH_TOAST: &str = "oauth-finish";

/// A running sign-in poll.
#[derive(Debug)]
struct Poll {
    oauth_id: String,
    /// `HubUi::attempt` when a card started it: only that attempt's flow box closes on the
    /// verdict. `None` for a sign-in from outside the cards.
    attempt: Option<u64>,
    base: Baseline,
    tries: u32,
    next_at: f64,
}

type PollPair = Arc<Mutex<(Option<Option<AuthStatus>>, Option<Option<Accounts>>)>>;

/// The heading.
pub const TITLE: &str = "Connect a provider";
/// The line under the heading.
pub const SUBTITLE: &str = "Sign in with a subscription (OAuth) or paste an API key. Models appear in the picker automatically.";
/// The word that unlocks the open-weight section.
pub const ACK_WORD: &str = "ACKNOWLEDGE";
/// Accessible name and placeholder of the acknowledgment field.
pub const ACK_FIELD: &str = "Type ACKNOWLEDGE to reveal";
/// The warning over the acknowledgment field.
pub const OPEN_WARNING: &str = "Open-weight & non-U.S. providers - DeepSeek, Kimi/Moonshot, Qwen, GLM (Z.AI), MiniMax, Groq, OpenRouter. These route to third-party or non-U.S. servers (or aggregate many origins) with no U.S. data-sovereignty guarantee; review each provider's terms before use.";
/// The danger toast of a key the vault refused (`app.ts` `KEY_NOT_SAVED`).
pub const KEY_NOT_SAVED: &str = "The OS vault could not store it, so nothing was saved. Check that you are signed in to this account's keychain, then try again.";
/// The danger toast of a Clear the vault refused: the key is still stored.
pub const KEY_NOT_CLEARED: &str = "The OS vault could not remove it, so the key is still stored. Check that you are signed in to this account's keychain, then try again.";

/// Narrowest tile, as `.provhub-grid` `minmax(230px,1fr)`.
const TILE_MIN_W: f32 = 230.0;
/// Gap between tiles.
const GAP: f32 = 8.0;
/// Tile height (10px padding around a 12.5px line).
const TILE_H: f32 = 38.0;

/// What `/api/auth` gave.
#[derive(Debug, Clone, PartialEq)]
enum Load {
    Idle,
    Loading,
    Ready(AuthStatus),
    NotRunning,
    Failed(String),
}

/// A reply landed off-frame.
#[derive(Debug)]
enum Msg {
    Auth(Result<AuthStatus, String>, Started),
    /// The acknowledgment, which call asked, and that call's number (`HubUi::ack_seq`).
    Ack(Result<bool, String>, AckFrom, u64),
    Saved {
        env: String,
        ok: Result<(), String>,
        cleared: Cleared,
    },
    /// The sign-in attempt (`HubUi::attempt`) is the last field.
    OauthStarted(Result<OauthStart, String>, OauthKind, String, u64),
    LoggedOut(Result<(), String>),
    LoggedOutAll(Result<(), String>),
    Accounts(Option<Accounts>),
    /// An account call's answer: the new list, or the engine's reason for a refusal.
    AcctDone(AcctOp, String, String, Result<Accounts, Option<String>>),
    Asksage(bool),
    Tokens(Option<Usage>),
    Warning(Option<(String, bool)>, u64),
    CodeSent(Option<(bool, Option<String>)>, OauthKind, u64),
    /// The fresh snapshot a sign-in from outside the cards is judged against, with its id and
    /// start time.
    Baseline(String, u64, Option<AuthStatus>, Option<Accounts>),
    /// One poll check of the sign-in with this id.
    Polled(String, Option<AuthStatus>, Option<Accounts>),
    Budgets(Reports),
}

/// Whether an auth load failure means the engine is not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Started {
    Yes,
    No,
}

/// Whether a key post was the Clear button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cleared {
    Yes,
    No,
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// A field the user types a secret into; `Debug` prints its length only.
#[derive(Default)]
pub(crate) struct Typed(pub(crate) String);

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Redacted(self.0.len()).fmt(f)
    }
}

/// What an extra field shows before the user edits it: the engine's echo, never a secret.
fn field_seed(f: &ProviderField) -> String {
    if f.secret {
        return String::new();
    }
    f.value
        .clone()
        .or_else(|| f.options.first().map(|o| o.0.clone()))
        .unwrap_or_default()
}

/// The hub's state across frames. `Debug` is hand-written so typed secrets never print.
pub struct HubUi {
    auth: Load,
    ack: bool,
    ack_text: String,
    open_tile: Option<String>,
    /// Provider ids of the open rows of [`HubUi::embed`]; any number at once.
    rows: BTreeSet<String>,
    inbox: Inbox,
    accounts: Accounts,
    /// Account editor state, by provider id.
    acct_edit: BTreeMap<String, AcctEdit>,
    asksage: Option<bool>,
    asksage_stale: bool,
    tokens: Option<Usage>,
    /// omp's cached usage reports; `None` until answered.
    budgets: Option<Reports>,
    flow: Option<Flow>,
    /// The sign-in id `flow` was started for; its provider's card draws the box.
    flow_oauth: String,
    flow_text: String,
    /// One per sign-in still awaited.
    polls: Vec<Poll>,
    /// Sign-ins from outside the cards whose start has not been answered.
    starting: BTreeSet<String>,
    /// Models to put back after a lost sign-in landed again.
    restore: Restore,
    /// "Use <account>" on the toast after the account in use was removed: its button, provider and account.
    offer: Option<(ToastAction, String, String)>,
    /// The tile that was just opened is brought into view once.
    reveal: Option<()>,
    confirm_sign_out: bool,
    /// Typed values of the open cards' key and extra fields, by env; dropped once posted.
    field_text: BTreeMap<String, String>,
    /// The fields whose Save or Clear is under way, by env, and whether its reply has landed. The next auth
    /// status takes the landed ones out: until then the field may still show what was saved before.
    saving: BTreeMap<String, bool>,
    /// Sign-in attempt number. Bumped by every new sign-in and when the card closes, so a late
    /// reply of an older attempt (or of another provider's card) is dropped.
    attempt: u64,
    /// Number of the last acknowledgment call sent; only its reply is applied.
    ack_seq: u64,
    /// The egui pass this hub was last drawn in; a gap means the user came back to it.
    last_pass: Option<u64>,
}

impl std::fmt::Debug for HubUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubUi")
            .field("auth", &self.auth)
            .field("ack", &self.ack)
            .field("open_tile", &self.open_tile)
            .field("rows", &self.rows)
            .field("acct_edit", &self.acct_edit)
            .field("flow", &self.flow)
            .field("flow_text", &Redacted(self.flow_text.len()))
            .field(
                "field_text",
                &self
                    .field_text
                    .iter()
                    .map(|(k, v)| (k, Redacted(v.len())))
                    .collect::<Vec<_>>(),
            )
            .field("attempt", &self.attempt)
            .field("ack_seq", &self.ack_seq)
            .finish_non_exhaustive()
    }
}

/// Prints a typed secret as its length only.
pub(crate) struct Redacted(pub(crate) usize);

impl std::fmt::Debug for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<redacted {} chars>", self.0)
    }
}

impl Default for HubUi {
    fn default() -> Self {
        Self::new()
    }
}

/// The `data` of an `{ok, data, error}` reply, or a short reason.
fn reply_data(res: Result<String, EngineError>) -> Result<Value, String> {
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

impl HubUi {
    /// A hub that loads on its first frame.
    pub fn new() -> Self {
        Self {
            auth: Load::Idle,
            ack: false,
            ack_text: String::new(),
            open_tile: None,
            rows: BTreeSet::new(),
            inbox: Arc::default(),
            accounts: Accounts::default(),
            acct_edit: BTreeMap::new(),
            asksage: None,
            asksage_stale: true,
            tokens: None,
            budgets: None,
            flow: None,
            flow_oauth: String::new(),
            flow_text: String::new(),
            polls: Vec::new(),
            starting: BTreeSet::new(),
            restore: Restore::default(),
            offer: None,
            reveal: None,
            confirm_sign_out: false,
            field_text: BTreeMap::new(),
            saving: BTreeMap::new(),
            attempt: 0,
            ack_seq: 0,
            last_pass: None,
        }
    }

    fn get(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        f: impl FnOnce(Option<Value>) -> Msg + Send + 'static,
    ) {
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |res| push(f(reply_data(res).ok().filter(|d| !d.is_null())))),
        );
    }

    fn post(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: &Value,
        f: impl FnOnce(Result<Value, String>) -> Msg + Send + 'static,
    ) {
        let push = self.sink();
        ctx.engine().call(
            EngineCall::post(path, body.to_string()),
            Box::new(move |res| push(f(reply_data(res)))),
        );
    }

    fn load_accounts(&self, ctx: &AreaCtx<'_>) {
        self.get(ctx, "/api/accounts", |d| {
            Msg::Accounts(d.as_ref().map(accounts_from_json))
        });
    }

    fn load_asksage(&self, ctx: &AreaCtx<'_>) {
        self.get(ctx, "/api/asksage", |d| {
            Msg::Asksage(
                d.as_ref()
                    .and_then(|d| d.get("configured"))
                    .is_some_and(truthy),
            )
        });
    }

    fn account(&self, ctx: &AreaCtx<'_>, op: AcctOp, prov: &str, body: &Value) {
        let path = match op {
            AcctOp::Switch => "/api/accounts/switch",
            AcctOp::Add => "/api/accounts/add",
            AcctOp::Rename => "/api/accounts/rename",
            AcctOp::Remove => "/api/accounts/remove",
        };
        let prov = prov.to_owned();
        let name = body
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.post(ctx, path, body, move |r| {
            let done = match r {
                Ok(d) if !d.is_null() => Ok(accounts_from_json(&d)),
                Ok(_) => Err(None),
                Err(e) => Err(Some(e)),
            };
            Msg::AcctDone(op, prov, name, done)
        });
    }

    /// Reads the auth status and the accounts; the second to land sends both as `msg`.
    fn snapshot(
        &self,
        ctx: &AreaCtx<'_>,
        msg: impl Fn(Option<AuthStatus>, Option<Accounts>) -> Msg + Send + Sync + 'static,
    ) {
        let pair: PollPair = Arc::default();
        let msg = Arc::new(msg);
        let done = |pair: &PollPair, push: &dyn Fn(Msg), msg: &dyn Fn(_, _) -> Msg| {
            let mut g = pair.lock().unwrap_or_else(PoisonError::into_inner);
            if let (Some(_), Some(_)) = (&g.0, &g.1) {
                let (a, s) = (g.0.take().flatten(), g.1.take().flatten());
                push(msg(a, s));
            }
        };
        let (p1, s1, m1) = (Arc::clone(&pair), self.sink(), Arc::clone(&msg));
        ctx.engine().call(
            EngineCall::get("/api/auth"),
            Box::new(move |res| {
                let a = reply_data(res).ok().map(|d| AuthStatus::from_json(&d));
                p1.lock().unwrap_or_else(PoisonError::into_inner).0 = Some(a);
                done(&p1, &s1, m1.as_ref());
            }),
        );
        let (p2, s2) = (pair, self.sink());
        ctx.engine().call(
            EngineCall::get("/api/accounts"),
            Box::new(move |res| {
                let s = reply_data(res)
                    .ok()
                    .filter(|d| !d.is_null())
                    .map(|d| accounts_from_json(&d));
                p2.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(s);
                done(&p2, &s2, msg.as_ref());
            }),
        );
    }

    /// A card's sign-in: judged against the hub's snapshot.
    fn start_poll(&mut self, oauth_id: &str, now: f64) {
        if let Load::Ready(a) = &self.auth {
            let base = Baseline::of(a, &self.accounts, oauth_id, now_ms());
            self.add_poll(oauth_id, Some(self.attempt), base, now);
        }
    }

    /// Watches for `oauth_id` to land, in place of an earlier watch of it.
    fn add_poll(&mut self, oauth_id: &str, attempt: Option<u64>, base: Baseline, now: f64) {
        self.polls.retain(|p| p.oauth_id != oauth_id);
        self.polls.push(Poll {
            oauth_id: oauth_id.to_owned(),
            attempt,
            base,
            tries: 0,
            next_at: now + POLL_EVERY_S,
        });
    }

    /// Gives up watching `oauth_id`.
    fn drop_poll(&mut self, ctx: &AreaCtx<'_>, oauth_id: &str) {
        self.polls.retain(|p| p.oauth_id != oauth_id);
        if self.polls.is_empty() {
            ctx.dismiss_toast(FINISH_TOAST);
        }
    }

    /// Starts a browser sign-in asked from outside the cards (the re-login notice, the picker's
    /// Login row): a fresh baseline, then the sign-in, then the same poll as a card's. A second
    /// ask while the first is unanswered does nothing.
    pub(super) fn sign_in(&mut self, ctx: &AreaCtx<'_>, oauth_id: &str) {
        if !self.starting.insert(oauth_id.to_owned()) {
            return;
        }
        let (id, at) = (oauth_id.to_owned(), now_ms());
        self.snapshot(ctx, move |a, s| Msg::Baseline(id.clone(), at, a, s));
    }

    /// Whether a sign-in is awaited: frames have to keep coming for it.
    pub(super) fn polling(&self) -> bool {
        !self.polls.is_empty()
    }

    /// Checks every awaited sign-in in the next frame: the user came back from the browser.
    pub(super) fn check_now(&mut self) {
        for p in &mut self.polls {
            p.next_at = 0.0;
        }
    }

    fn sink(&self) -> impl Fn(Msg) + Send + 'static {
        let inbox = Arc::clone(&self.inbox);
        move |m| {
            inbox.lock().unwrap_or_else(PoisonError::into_inner).push(m);
        }
    }

    fn load(&mut self, ctx: &AreaCtx<'_>) {
        if self.auth == Load::Idle {
            self.auth = Load::Loading;
        }
        self.asksage_stale = true;
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/memory"),
            Box::new(move |res| {
                let rows = reply_data(res).ok().and_then(|d| budgets_of(&d));
                push(Msg::Budgets(rows.ok_or(())));
            }),
        );
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/auth"),
            Box::new(move |res| {
                let started = if matches!(res, Err(EngineError::NotStarted)) {
                    Started::No
                } else {
                    Started::Yes
                };
                push(Msg::Auth(
                    reply_data(res).map(|d| AuthStatus::from_json(&d)),
                    started,
                ));
            }),
        );
        self.load_accounts(ctx);
        self.ack_seq += 1;
        let seq = self.ack_seq;
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/thirdparty-ack"),
            Box::new(move |res| push(Msg::Ack(ack_reply(res), AckFrom::Load, seq))),
        );
    }

    fn set_ack(&mut self, ctx: &AreaCtx<'_>, on: Ack) {
        self.ack_seq += 1;
        let seq = self.ack_seq;
        let push = self.sink();
        let body = json!({ "acknowledge": on == Ack::On }).to_string();
        ctx.engine().call(
            EngineCall::post("/api/thirdparty-ack", body),
            Box::new(move |res| push(Msg::Ack(ack_reply(res), AckFrom::Post, seq))),
        );
    }

    fn save_key(&mut self, ctx: &AreaCtx<'_>, env: &str, key: &str, cleared: Cleared) {
        self.saving.insert(env.to_owned(), false);
        let push = self.sink();
        let env_owned = env.to_owned();
        let body = json!({ "env": env, "key": key }).to_string();
        ctx.engine().call(
            EngineCall::post("/api/auth/key", body),
            Box::new(move |res| {
                push(Msg::Saved {
                    env: env_owned,
                    ok: reply_data(res).map(|_| ()),
                    cleared,
                });
            }),
        );
    }

    fn oauth(&self, ctx: &AreaCtx<'_>, oauth_id: &str, kind: OauthKind, body: &Value) {
        let id = oauth_id.to_owned();
        let attempt = self.attempt;
        self.post(ctx, "/api/auth/oauth", body, move |r| {
            Msg::OauthStarted(
                r.map(|d| {
                    let st = |k: &str| {
                        d.get(k)
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    };
                    OauthStart {
                        started: d.get("started").is_some_and(truthy),
                        url: st("url"),
                        code: st("code"),
                        output: st("output").unwrap_or_default(),
                    }
                }),
                kind,
                id,
                attempt,
            )
        });
    }

    /// A Connect click: the card's own flow (`startProviderOauth`).
    fn connect(&mut self, ctx: &AreaCtx<'_>, oauth_id: &str, now: f64) {
        let gated = matches!(&self.auth, Load::Ready(a) if a.all().any(|p| p.risk_gated
            && (p.oauth_id == oauth_id || p.device_oauth_id.as_deref() == Some(oauth_id))));
        self.flow_text.clear();
        oauth_id.clone_into(&mut self.flow_oauth);
        self.attempt += 1;
        let attempt = self.attempt;
        if gated {
            self.flow = Some(Flow::Risk(RiskStage::Reading));
            let path = format!(
                "/api/auth/login-warning?oauthId={}",
                encode_component(oauth_id)
            );
            self.get(ctx, &path, move |d| {
                Msg::Warning(
                    d.map(|d| {
                        let w = d.get("warning").and_then(Value::as_str).unwrap_or_default();
                        (
                            w.to_owned(),
                            d.get("source").and_then(Value::as_str) == Some("fallback"),
                        )
                    }),
                    attempt,
                )
            });
        } else if show_code_flow(oauth_id).is_some() {
            self.flow = Some(Flow::ShowCode {
                started: false,
                code: None,
                url: None,
                failed: None,
            });
            self.oauth(
                ctx,
                oauth_id,
                OauthKind::ShowCode,
                &json!({ "oauthId": oauth_id }),
            );
            self.start_poll(oauth_id, now);
        } else if oauth_id == "github-copilot" {
            self.flow = Some(Flow::Copilot { out: None });
        } else {
            self.flow = is_paste_flow(oauth_id).then_some(Flow::Paste);
            self.oauth(
                ctx,
                oauth_id,
                OauthKind::Normal,
                &json!({ "oauthId": oauth_id }),
            );
            self.start_poll(oauth_id, now);
        }
    }

    fn flow_act(&mut self, ctx: &AreaCtx<'_>, oauth_id: &str, a: FlowAction, now: f64) {
        match a {
            FlowAction::Proceed => {
                self.flow = Some(Flow::Risk(RiskStage::Starting));
                self.oauth(
                    ctx,
                    oauth_id,
                    OauthKind::Accepted,
                    &json!({ "oauthId": oauth_id, "acceptRisk": true }),
                );
                self.start_poll(oauth_id, now);
            }
            FlowAction::Cancel => {
                self.flow = None;
                self.attempt += 1;
            }
            FlowAction::Open(u) => {
                let _ = ctx.open_external(&u);
            }
            FlowAction::Copy(title, desc) => ctx.toast(ToastOpts::new(title, desc).timeout(1800.0)),
            FlowAction::Copilot(domain) => {
                self.flow_text.clear();
                self.flow = Some(Flow::Copilot {
                    out: Some("Starting sign-in\u{2026}".into()),
                });
                self.oauth(
                    ctx,
                    oauth_id,
                    OauthKind::Copilot,
                    &json!({ "oauthId": oauth_id, "promptAnswer": domain }),
                );
                self.start_poll(oauth_id, now);
            }
            FlowAction::Submit(code) => {
                let kind = if matches!(self.flow, Some(Flow::Risk(_))) {
                    OauthKind::Accepted
                } else {
                    OauthKind::Normal
                };
                let attempt = self.attempt;
                if code.is_empty() {
                    if kind == OauthKind::Accepted {
                        ctx.toast(
                            ToastOpts::new(
                                "Nothing to send",
                                "Paste the authorization code or the address Google ends on.",
                            )
                            .tone(ToastTone::Warn)
                            .timeout(3000.0),
                        );
                    }
                    return;
                }
                self.post(
                    ctx,
                    "/api/auth/oauth-code",
                    &json!({ "oauthId": oauth_id, "code": code }),
                    move |r| {
                        Msg::CodeSent(
                            r.ok().filter(|d| !d.is_null()).map(|d| {
                                (
                                    d.get("sent").is_some_and(truthy),
                                    d.get("reason").and_then(Value::as_str).map(str::to_owned),
                                )
                            }),
                            kind,
                            attempt,
                        )
                    },
                );
            }
        }
    }

    fn logout(&self, ctx: &AreaCtx<'_>, oauth_id: &str) {
        let push = self.sink();
        let body = json!({ "oauthId": oauth_id }).to_string();
        ctx.engine().call(
            EngineCall::post("/api/auth/logout", body),
            Box::new(move |res| push(Msg::LoggedOut(reply_data(res).map(|_| ())))),
        );
    }

    /// Applies landed replies; true when auth should be fetched again.
    #[expect(clippy::too_many_lines, reason = "one match over every engine reply")]
    fn drain(&mut self, ctx: &AreaCtx<'_>, now: f64) -> bool {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let mut refresh = false;
        for m in msgs {
            if let Msg::Warning(_, n) | Msg::CodeSent(_, _, n) | Msg::OauthStarted(_, _, _, n) = &m
                && *n != self.attempt
                && !matches!(&m, Msg::OauthStarted(_, OauthKind::Outside, ..))
            {
                // An older sign-in, or one started on a card that has since closed.
                continue;
            }
            if let Msg::Ack(_, _, n) = &m
                && *n != self.ack_seq
            {
                // A newer acknowledgment call is in flight; its answer wins.
                continue;
            }
            if matches!(m, Msg::Auth(..)) {
                self.saving.retain(|_, landed| !*landed);
            }
            match m {
                Msg::Auth(Ok(a), _) => {
                    if self.asksage_stale && !a.gateway.is_empty() {
                        self.asksage_stale = false;
                        self.load_asksage(ctx);
                    }
                    // An untouched non-secret field re-seeds from the engine's new echo;
                    // what the user typed and has not saved stays.
                    if let Load::Ready(old) = &self.auth {
                        self.field_text.retain(|env, text| {
                            old.all()
                                .flat_map(|p| &p.fields)
                                .find(|f| f.env == *env)
                                .is_none_or(|f| f.secret || field_seed(f) != *text)
                        });
                    }
                    self.auth = Load::Ready(a);
                }
                Msg::Accounts(s) => {
                    if let Some(s) = s {
                        self.accounts = s;
                    }
                }
                Msg::Asksage(on) => {
                    self.asksage = Some(on);
                    if !on {
                        self.tokens = None;
                    }
                    if on {
                        self.get(ctx, "/api/asksage/tokens", |d| {
                            Msg::Tokens(d.map(|d| {
                                let n = |k: &str| d.get(k).and_then(Value::as_f64);
                                usage(
                                    n("used").unwrap_or(0.0),
                                    n("limit").unwrap_or(0.0),
                                    n("remaining"),
                                )
                            }))
                        });
                    }
                }
                Msg::Tokens(u) => self.tokens = u,
                Msg::LoggedOutAll(Err(why)) => {
                    refresh = true;
                    ctx.toast(
                        ToastOpts::new("Sign-out did not finish", why)
                            .tone(ToastTone::Danger)
                            .timeout(6000.0),
                    );
                }
                Msg::LoggedOutAll(Ok(())) => {
                    refresh = true;
                    ctx.toast(
                        ToastOpts::new("Signed out of all providers", "All OAuth logins cleared.")
                            .timeout(3000.0),
                    );
                }
                Msg::AcctDone(op, prov, name, done) => {
                    refresh = true;
                    let ok = done.is_ok();
                    if let Some(typed) = self.acct_edit.get_mut(&prov).filter(|_| op == AcctOp::Add)
                    {
                        if ok {
                            typed.add_taken();
                        } else {
                            typed.add_refused();
                        }
                    }
                    let mut why = None;
                    match done {
                        Ok(s) => self.accounts = s,
                        Err(reason) => {
                            why = reason;
                            self.load_accounts(ctx);
                        }
                    }
                    // The engine's own reason where it gave one ("a turn is running").
                    let warn = |t: &str, d: &str| {
                        let d = why.clone().unwrap_or_else(|| d.to_owned());
                        ToastOpts::new(t, d).tone(ToastTone::Warn).timeout(4200.0)
                    };
                    ctx.toast(match (op, ok) {
                        (AcctOp::Switch, true) => {
                            let name = self
                                .accounts
                                .get(&prov)
                                .and_then(|v| v.iter().find(|a| a.active))
                                .map_or("the selected account", |a| a.name.as_str());
                            ToastOpts::new(
                                format!("Switched to {name}"),
                                "The agent restarts with it and keeps this chat.",
                            )
                            .timeout(3600.0)
                        }
                        (AcctOp::Switch, false) => warn(
                            "Couldn't switch",
                            "The server rejected the switch; the account list has been refreshed.",
                        ),
                        (AcctOp::Add, true) => ToastOpts::new(
                            "Account added",
                            format!(
                                "{name} is saved on this machine. Switch to it to make omp use it."
                            ),
                        )
                        .timeout(3400.0),
                        (AcctOp::Add, false) => warn(
                            "Couldn't add the account",
                            "The server rejected it. Check the name and key, then try again.",
                        ),
                        (AcctOp::Rename, true) => {
                            ToastOpts::new("Account renamed", format!("Now listed as {name}."))
                                .timeout(2800.0)
                        }
                        (AcctOp::Rename, false) => warn(
                            "Couldn't rename",
                            "The server rejected the rename; the list has been refreshed.",
                        ),
                        (AcctOp::Remove, true) => self.removed_toast(&prov),
                        (AcctOp::Remove, false) => warn(
                            "Couldn't remove",
                            "The server rejected the removal; the list has been refreshed.",
                        ),
                    });
                }
                Msg::Warning(None, _) => {
                    self.flow = Some(Flow::Risk(RiskStage::Failed(
                        "Couldn't read the account-risk warning.".into(),
                        "The engine did not answer, so nothing was started. Try again in a moment."
                            .into(),
                    )));
                }
                Msg::Warning(Some((w, fallback)), _) => {
                    let warning = if w.is_empty() {
                        "omp returned no warning text for this sign-in.".into()
                    } else {
                        w
                    };
                    self.flow = Some(Flow::Risk(RiskStage::Warn {
                        warning,
                        fallback,
                        accepted: false,
                    }));
                }
                Msg::CodeSent(r, OauthKind::Accepted, _) => match r {
                    Some((true, _)) => self.flow = Some(Flow::Risk(RiskStage::Waiting)),
                    other => ctx.toast(
                        ToastOpts::new(
                            "Couldn't send the code",
                            other.and_then(|o| o.1).unwrap_or_else(|| {
                                "The sign-in helper may have exited. Start the sign-in again."
                                    .into()
                            }),
                        )
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                    ),
                },
                Msg::CodeSent(r, _, _) => match r {
                    Some((true, _)) => {
                        self.flow = None;
                        ctx.toast(
                            ToastOpts::new(
                                "Code sent",
                                "Waiting for the provider to verify\u{2026}",
                            )
                            .timeout(4000.0),
                        );
                    }
                    other => ctx.toast(
                        ToastOpts::new(
                            "Couldn't send code",
                            other
                                .and_then(|o| o.1)
                                .unwrap_or_else(|| "The broker may have exited. Try again.".into()),
                        )
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                    ),
                },
                Msg::Baseline(id, at, a, s) => {
                    // Without both, what was there before is not known, and the first good
                    // poll would read as a landed sign-in.
                    let (Some(a), Some(s)) = (a, s) else {
                        self.starting.remove(&id);
                        ctx.toast(
                            ToastOpts::new("Sign-in did not start", "The engine did not answer.")
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        );
                        continue;
                    };
                    let base = Baseline::of(&a, &s, &id, at);
                    self.add_poll(&id, None, base, now);
                    self.oauth(ctx, &id, OauthKind::Outside, &json!({ "oauthId": id }));
                }
                Msg::Polled(id, a, s) => self.polled(ctx, &id, a, s),
                Msg::Budgets(b) => self.budgets = Some(b),
                Msg::Auth(Err(_), Started::No) => self.auth = Load::NotRunning,
                Msg::Auth(Err(why), Started::Yes) => {
                    // A failed background refresh keeps the last good status.
                    if !matches!(self.auth, Load::Ready(_)) {
                        self.auth = Load::Failed(why);
                    }
                }
                Msg::Ack(Ok(on), _, _) => {
                    self.ack = on;
                    self.ack_text.clear();
                }
                Msg::Ack(Err(why), from, _) => {
                    // app.ts: `!!(await bridge.setThirdPartyAck(..))?.acknowledged` reads a failure as false.
                    self.ack = false;
                    if from == AckFrom::Post {
                        ctx.toast(
                            ToastOpts::new("Couldn't change the acknowledgment", why)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        );
                    }
                }
                Msg::Saved { env, ok, cleared } => {
                    refresh = true;
                    self.saving.insert(env.clone(), true);
                    // A choice stays in its field; a stored key leaves it.
                    if ok.is_ok() && cleared == Cleared::No && !self.is_choice(&env) {
                        self.field_text.remove(&env);
                    }
                    if ok.is_ok() {
                        ctx.raise(ShellEvent::of(ProvidersChanged::Known));
                    }
                    match (ok, cleared) {
                        (Ok(()), Cleared::No) => ctx.toast(
                            ToastOpts::new(
                                format!("{env} saved"),
                                "Stored on this machine and passed to omp. New turns use it.",
                            )
                            .timeout(2800.0),
                        ),
                        (Ok(()), Cleared::Yes) => {}
                        (Err(_), Cleared::No) => ctx.toast(
                            ToastOpts::new(format!("{env} not saved"), KEY_NOT_SAVED)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        ),
                        (Err(_), Cleared::Yes) => ctx.toast(
                            ToastOpts::new(format!("{env} not removed"), KEY_NOT_CLEARED)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        ),
                    }
                }
                Msg::OauthStarted(r, kind, id, _)
                    if !matches!(kind, OauthKind::Normal | OauthKind::Outside) =>
                {
                    refresh |= self.started(ctx, r, kind, &id);
                }
                Msg::OauthStarted(Ok(start), _, id, _) => {
                    self.starting.remove(&id);
                    refresh = true;
                    if is_paste_flow(&id) {
                        if let Some(u) = &start.url {
                            let _ = ctx.open_external(u);
                        }
                        ctx.toast(ToastOpts::new(
                            "Paste the code from the sign-in page",
                            "Copy the code shown in your browser, paste it below, and click Submit. If no page opened, use \u{201c}Open sign-in page\u{201d} below.",
                        ));
                        continue;
                    }
                    let start = OauthStart {
                        output: start.output.chars().take(160).collect(),
                        ..start
                    };
                    // `open_external` refuses anything but http(s) with a host (navigation_policy.ts).
                    let opened = start
                        .url
                        .as_deref()
                        .is_some_and(|u| ctx.open_external(u).is_ok());
                    let desc = if opened {
                        "A sign-in page should have opened. The model list updates automatically once you finish."
                            .to_owned()
                    } else if start.output.is_empty() {
                        "Follow omp's prompt in the GUI server window.".to_owned()
                    } else {
                        start.output
                    };
                    // With a page open it stays until the poll ends (`dismissFinish`).
                    let toast =
                        ToastOpts::new("Finish signing in in your browser", desc).key(FINISH_TOAST);
                    ctx.toast(if opened { toast } else { toast.timeout(6000.0) });
                }
                Msg::OauthStarted(Err(why), _, id, _) => {
                    self.starting.remove(&id);
                    self.drop_poll(ctx, &id);
                    ctx.toast(
                        ToastOpts::new("Sign-in did not start", why)
                            .tone(ToastTone::Danger)
                            .timeout(6000.0),
                    );
                }
                Msg::LoggedOut(res) => {
                    refresh = true;
                    if let Err(why) = res {
                        ctx.toast(
                            ToastOpts::new("Log out failed", why)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        );
                    }
                }
            }
        }
        refresh
    }

    /// A gated, show-code or Copilot sign-in started (or did not).
    #[expect(
        clippy::too_many_lines,
        reason = "one match over the three started flows"
    )]
    fn started(
        &mut self,
        ctx: &AreaCtx<'_>,
        r: Result<OauthStart, String>,
        kind: OauthKind,
        id: &str,
    ) -> bool {
        let fail_why = |s: &OauthStart, dflt: &str| {
            let t: String = s.output.trim().chars().take(240).collect();
            if t.is_empty() { dflt.to_owned() } else { t }
        };
        match (kind, r) {
            (OauthKind::Accepted, Err(why)) => {
                self.drop_poll(ctx, id);
                self.flow = Some(Flow::Risk(RiskStage::Failed(
                    "Sign-in did not start.".into(),
                    why,
                )));
            }
            (OauthKind::Accepted, Ok(s)) => match s.url.clone().filter(|_| s.started) {
                None => {
                    self.drop_poll(ctx, id);
                    let why = fail_why(&s, "the sign-in helper printed no sign-in page");
                    let name = match &self.auth {
                        Load::Ready(a) => provider_card_of(a, id).map(|p| p.name.clone()),
                        _ => None,
                    }
                    .unwrap_or_else(|| "Google".into());
                    ctx.toast(
                        ToastOpts::new(format!("Couldn't start the {name} sign-in"), why.clone())
                            .tone(ToastTone::Danger)
                            .timeout(8000.0),
                    );
                    self.flow = Some(Flow::Risk(RiskStage::Failed(
                        "Sign-in did not start.".into(),
                        why,
                    )));
                }
                Some(url) => {
                    let _ = ctx.open_external(&url);
                    self.flow = Some(Flow::Risk(RiskStage::Paste { url }));
                    ctx.toast(ToastOpts::new(
                        "Finish signing in in your browser",
                        "Then paste the authorization code into the card. The model list updates automatically once you are connected.",
                    ));
                }
            },
            (OauthKind::ShowCode, r) => {
                let mut s = r.unwrap_or_else(|_| OauthStart::default());
                // The card keeps the account's sign-in page (`deviceUrlAllowed`).
                s.url = s.url.filter(|u| device_page(u));
                if !s.started || (s.url.is_none() && s.code.is_none()) {
                    self.drop_poll(ctx, id);
                    let why = fail_why(&s, "the login helper printed no sign-in page");
                    ctx.toast(
                        ToastOpts::new("Couldn't start the device sign-in", why.clone())
                            .tone(ToastTone::Danger)
                            .timeout(8000.0),
                    );
                    self.flow = Some(Flow::ShowCode {
                        code: None,
                        url: None,
                        started: true,
                        failed: Some(why),
                    });
                    return false;
                }
                if let Some(u) = &s.url {
                    let _ = ctx.open_external(u);
                }
                let page = show_code_flow(id).map_or("", |(_, p)| p);
                ctx.toast(match &s.code {
                    Some(c) => ToastOpts::new(
                        format!("Your code: {c}"),
                        format!("Type it on {page}, then approve the sign-in."),
                    ),
                    None => ToastOpts::new(
                        "Finish the device sign-in in your browser",
                        "Follow the opened page.",
                    ),
                });
                self.flow = Some(Flow::ShowCode {
                    code: s.code,
                    url: s.url,
                    started: true,
                    failed: None,
                });
            }
            (_, r) => {
                let s = r.unwrap_or_else(|_| OauthStart::default());
                if let Some(u) = &s.url {
                    let _ = ctx.open_external(u);
                }
                let out = if s.output.trim().is_empty() {
                    "Follow the sign-in in your browser."
                } else {
                    s.output.trim()
                };
                self.flow = Some(Flow::Copilot {
                    out: Some(format!(
                        "{out}\n\nEnter the code above on the opened GitHub page. This card updates automatically once Copilot is connected."
                    )),
                });
                ctx.toast(ToastOpts::new(
                    "Finish in your browser",
                    "Enter the one-time code on the GitHub device page, then authorize Copilot.",
                ));
                return true;
            }
        }
        false
    }

    /// One poll check of `oauth_id` landed.
    fn polled(
        &mut self,
        ctx: &AreaCtx<'_>,
        oauth_id: &str,
        auth: Option<AuthStatus>,
        snap: Option<Accounts>,
    ) {
        let (Some(poll), Some(auth)) = (self.polls.iter().find(|p| p.oauth_id == oauth_id), auth)
        else {
            return;
        };
        let Some(verdict) = poll_verdict(&auth, snap.as_ref(), oauth_id, &poll.base) else {
            return;
        };
        let change = if poll.base.was_active {
            ProvidersChanged::Known
        } else {
            ProvidersChanged::FirstSignIn
        };
        if poll.attempt == Some(self.attempt) {
            self.flow = None;
        }
        self.drop_poll(ctx, oauth_id);
        let claude = Claude::of(&auth);
        let prov = provider_card_of(&auth, oauth_id);
        match verdict {
            Verdict::Failed(title, desc) => {
                ctx.toast(ToastOpts::new(title, desc).tone(ToastTone::Danger));
            }
            Verdict::Landed(title, desc) => {
                // A lost sign-in displaced a model: it goes back before the lists are read.
                if let Some((prov, target)) = prov.and_then(|p| {
                    let target = p.restore_model.as_ref().filter(|m| !m.is_empty())?;
                    Some((p, target))
                }) {
                    self.restore.start(
                        ctx,
                        Landed {
                            oauth_id: prov.oauth_id.clone(),
                            name: provider_short_name(&prov.name).to_owned(),
                            target: target.clone(),
                            change,
                            toast: (title, desc),
                            claude,
                            kept: String::new(),
                        },
                    );
                } else {
                    ctx.raise(ShellEvent::of(change));
                    ctx.toast(ToastOpts::new(title, desc).timeout(6000.0));
                }
            }
        }
        self.auth = Load::Ready(auth);
        if let Some(snap) = snap {
            self.accounts = snap;
        }
    }

    /// What every frame of the hub does, drawn whole or embedded: lands replies, loads, runs
    /// the sign-in poll and takes Escape. Returns the egui time.
    fn tick(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> f64 {
        let now = ui.input(|i| i.time);
        let pass = ui.ctx().cumulative_pass_nr();
        // Drawn for the first time, or again after the user was elsewhere: what changed there
        // (a key, an account) shows now, as app.ts re-renders the hub on every open.
        let back = if self.last_pass.is_none_or(|p| pass > p + 1) {
            Back::Yes
        } else {
            Back::No
        };
        self.last_pass = Some(pass);
        self.step(ctx, now, back);
        if self.polling() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(POLL_EVERY_S));
        }
        // Taken only when the hub has something to close: Settings must not close with it.
        let open = self.acct_edit.values().any(AcctEdit::has_open)
            || self.flow.is_some()
            || self.confirm_sign_out
            || self.open_tile.is_some();
        if open && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            if self.acct_edit.values().any(AcctEdit::has_open) {
                self.acct_edit.values_mut().for_each(AcctEdit::close_open);
            } else if self.flow.is_some() {
                self.flow = None;
                self.flow_text.clear();
                self.attempt += 1;
            } else if self.confirm_sign_out {
                self.confirm_sign_out = false;
            } else if self.open_tile.is_some() {
                self.close_tile();
            }
        }
        now
    }

    /// Lands replies, reloads and runs the sign-in poll, drawn or not.
    fn step(&mut self, ctx: &AreaCtx<'_>, now: f64, back: Back) {
        if self.drain(ctx, now) || back == Back::Yes {
            self.load(ctx);
        }
        self.restore.step(ctx);
        if let Some((action, prov, id)) = &self.offer {
            if action.take_press() {
                let (prov, id) = (prov.clone(), id.clone());
                self.act(ctx, Action::Acct(prov, AcctAction::Switch(id)), now);
                self.offer = None;
            } else if !action.is_offered() {
                self.offer = None;
            }
        }
        let mut due = Vec::new();
        for p in self.polls.iter_mut().filter(|p| now >= p.next_at) {
            p.tries += 1;
            p.next_at = now + POLL_EVERY_S;
            due.push((p.oauth_id.clone(), p.tries));
        }
        for (id, tries) in due {
            if tries > POLL_TRIES {
                self.drop_poll(ctx, &id);
            } else {
                self.snapshot(ctx, move |a, s| Msg::Polled(id.clone(), a, s));
            }
        }
    }

    /// [`HubUi::step`] for a frame the hub is not drawn in (`Card::background`).
    pub(crate) fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.step(ctx, ctx.time(), Back::No);
    }

    /// Whether a call, a sign-in poll or a sign-in box is still under way. Each call in flight
    /// holds the inbox.
    pub(crate) fn pending(&self) -> bool {
        self.polling()
            || self.restore.pending()
            || self.flow.is_some()
            || Arc::strong_count(&self.inbox) > 1
            || !self
                .inbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }

    /// Drops what the user typed and did not send.
    pub(crate) fn forget_typed(&mut self) {
        self.field_text.clear();
        self.acct_edit.clear();
        self.ack_text.clear();
        self.flow_text.clear();
    }

    /// Draws the hub.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let now = self.tick(ui, ctx);
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);

        ui.label(RichText::new(TITLE).size(18.0).strong().color(col("txt")));
        ui.label(RichText::new(SUBTITLE).size(12.5).color(col("txt-2")));
        ui.separator();

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !self.load_gate(ui, ctx) {
                    return;
                }
                let Load::Ready(auth) = &self.auth else {
                    return;
                };
                let sections = build_hub_sections(
                    Some(auth),
                    HubOpts {
                        third_party_ack: self.ack,
                    },
                );
                let mut act = None;
                quota_notice(ui, ctx);
                ui.add_space(12.0);
                Self::onboarding(ui, ctx, &mut act);
                ui.add_space(16.0);
                for sec in &sections {
                    self.section(ui, ctx, sec, &mut act);
                    ui.add_space(16.0);
                }
                self.sign_out_all(ui, ctx, &mut act);
                if let Some(a) = act {
                    self.act(ctx, a, now);
                }
            });
    }

    /// The loading, not-running and failed states; true once the status is here.
    fn load_gate(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        let why = match &self.auth {
            Load::Ready(_) => return true,
            Load::Idle | Load::Loading => {
                skeleton(ui, "Loading providers");
                return false;
            }
            Load::NotRunning => None,
            Load::Failed(why) => Some(why.clone()),
        };
        let text = why.map_or_else(
            || "The engine is not running, so providers cannot load.".to_owned(),
            |why| format!("Couldn't load providers: {why}"),
        );
        note_rich(ui, NoteTone::Warn, "info", &[Span::T(&text)]);
        if icon_btn(ui, "refresh", "Retry", ButtonKind::Default).clicked() {
            self.auth = Load::Loading;
            self.load(ctx);
        }
        false
    }

    /// One section's providers as full-width rows, several open at once, for the Settings cards
    /// that show them (`secProviders`, `secOthers` and `provAccordion`). `head` draws what
    /// stands above the rows, from the same status. The card owns the third-party gate: it asks
    /// for the Open section only once acknowledged.
    pub(crate) fn embed(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        key: HubSectionKey,
        head: impl FnOnce(&mut Ui, &AuthStatus),
    ) {
        let now = self.tick(ui, ctx);
        if !self.load_gate(ui, ctx) {
            return;
        }
        let Load::Ready(auth) = &self.auth else {
            return;
        };
        head(ui, auth);
        let sections = build_hub_sections(
            Some(auth),
            HubOpts {
                third_party_ack: true,
            },
        );
        let mut act = None;
        if let Some(sec) = sections.iter().find(|s| s.key == key) {
            for hp in &sec.providers {
                keyed(ui, &hp.id, |ui| self.row(ui, ctx, hp, &mut act));
            }
        }
        if let Some(a) = act {
            self.act(ctx, a, now);
        }
    }

    /// One row of [`HubUi::embed`]: the head with its status words, and the card when open.
    fn row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, hp: &HubProvider, act: &mut Option<Action>) {
        let Some(pa) = self.provider(&hp.id) else {
            return;
        };
        let open = if self.rows.contains(&hp.id) {
            Open::Yes
        } else {
            Open::No
        };
        let pill = self.accounts.get(&hp.id).and_then(|a| account_pill(a));
        let part = &look(ui.ctx()).accordion;
        let head = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW_H));
        let face = if ui.rect_contains_pointer(head) {
            &part.hover
        } else {
            &part.rest
        };
        surface(ui, part, face, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if row_head(ui, &pa, open, pill.as_deref()).clicked() {
                if open == Open::Yes {
                    self.rows.remove(&hp.id);
                } else {
                    self.rows.insert(hp.id.clone());
                }
            }
            if open == Open::Yes {
                // `.prov-acc-b { padding: 2px 11px 11px }`.
                let pad = Margin {
                    left: 11,
                    right: 11,
                    top: 2,
                    bottom: 11,
                };
                Frame::new().inner_margin(pad).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 10.0;
                    self.accounts_ui(ui, ctx, &pa, act);
                    prov(ui, |ui| self.card_body(ui, ctx, &pa, act));
                });
            }
        });
    }

    fn provider(&self, id: &str) -> Option<ProviderAuth> {
        match &self.auth {
            Load::Ready(a) => a.all().find(|x| x.id == id).cloned(),
            _ => None,
        }
    }

    /// Something outside the hub changed what it shows: read the engine again on the next frame.
    pub(crate) fn invalidate(&mut self) {
        self.last_pass = None;
    }

    /// The onboarding block (`openProviderHub` `onboardHtml`).
    fn onboarding(ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        let p = ctx.palette();
        ui.add(
            egui::Label::new(
                RichText::new(ONBOARD_NOTE)
                    .size(12.0)
                    .color(p.color("txt-2").unwrap_or(Color32::GRAY)),
            )
            .wrap(),
        );
        if button(ui, ONBOARD_BUTTON).clicked() {
            *act = Some(Action::Guide);
        }
    }

    /// "Sign out of all providers" and its confirm (Settings Providers, `data-oauth-logout-all`).
    fn sign_out_all(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        if !self.confirm_sign_out {
            if tooltip(button(ui, SIGN_OUT_ALL), SIGN_OUT_ALL_TIP).clicked() {
                self.confirm_sign_out = true;
            }
            return;
        }
        let p = ctx.palette();
        Frame::new()
            .fill(
                p.color("amber")
                    .unwrap_or(Color32::YELLOW)
                    .gamma_multiply(0.1),
            )
            .stroke(Stroke::new(1.0, p.color("line").unwrap_or(Color32::GRAY)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Sign out of all providers?").strong());
                ui.add(egui::Label::new(SIGN_OUT_ALL_ASK).wrap());
                ui.horizontal(|ui| {
                    if button(ui, "Sign out of all").clicked() {
                        *act = Some(Action::SignOutAll);
                    }
                    if button(ui, "Cancel").clicked() {
                        self.confirm_sign_out = false;
                    }
                });
            });
    }

    /// What a removal leaves behind: with no account in use, an offer of the next one.
    fn removed_toast(&mut self, prov: &str) -> ToastOpts {
        let left = self.accounts.get(prov).map_or(&[][..], Vec::as_slice);
        let gone = "Its credential is gone from this machine.";
        if left.iter().any(|a| a.active) {
            return ToastOpts::new("Account removed", gone).timeout(3000.0);
        }
        let Some(next) = left.first() else {
            return ToastOpts::new("Account removed", gone).timeout(3000.0);
        };
        let action = ToastAction::new(format!("Use {}", next.name));
        self.offer = Some((action.clone(), prov.to_owned(), next.id.clone()));
        ToastOpts::new(
            "No account is in use now",
            "The removed one was in use. Pick another before you send.",
        )
        .tone(ToastTone::Warn)
        .action(ToastAction::new("OK"))
        .action(action)
        .timeout(12_000.0)
    }

    /// Opens one provider's card, as `openProviderHub(_, focusId)` (a picker Login whose sign-in
    /// needs the card's own boxes).
    pub fn open_card(&mut self, provider_id: String) {
        self.close_tile();
        self.open_tile = Some(provider_id);
        self.reveal = Some(());
    }

    /// Whether `env` is a field whose value is shown again once saved, unlike a key.
    fn is_choice(&self, env: &str) -> bool {
        matches!(&self.auth, Load::Ready(auth) if auth
            .all()
            .flat_map(|p| &p.fields)
            .any(|f| f.env == env && !f.secret))
    }

    fn close_tile(&mut self) {
        self.open_tile = None;
        self.acct_edit.clear();
        self.flow = None;
        self.flow_text.clear();
        self.field_text.clear();
        self.attempt += 1;
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, a: Action, now: f64) {
        match a {
            Action::Toggle(id) => {
                let opening = self.open_tile.as_deref() != Some(id.as_str());
                self.close_tile();
                if opening {
                    self.open_tile = Some(id);
                    self.reveal = Some(());
                }
            }
            Action::Reveal => {
                if self.ack_text.trim() == ACK_WORD {
                    self.set_ack(ctx, Ack::On);
                } else {
                    ctx.toast(
                        ToastOpts::new(
                            "Type ACKNOWLEDGE",
                            "Confirm you accept the third-party / non-U.S. data risk.",
                        )
                        .timeout(3000.0),
                    );
                }
            }
            Action::Relock => self.set_ack(ctx, Ack::Off),
            Action::Save(env) | Action::Clear(env) if self.saving.contains_key(&env) => {}
            Action::Save(env) => {
                // The field keeps what is in it until the engine took it, so a refused key is not lost.
                let typed = self.field_text.get(&env);
                let key = typed.map_or("", |t| t.trim()).to_owned();
                if key.is_empty() {
                    ctx.toast(
                        ToastOpts::new("Nothing to save", "Paste a key first.")
                            .tone(ToastTone::Warn)
                            .timeout(2000.0),
                    );
                    return;
                }
                self.save_key(ctx, &env, &key, Cleared::No);
            }
            Action::Clear(env) => self.save_key(ctx, &env, "", Cleared::Yes),
            Action::Connect(id) => self.connect(ctx, &id, now),
            Action::Logout(id) => self.logout(ctx, &id),
            Action::Flow(id, f) => self.flow_act(ctx, &id, f, now),
            Action::Guide => ctx.open(AreaId::Onboarding),
            Action::SignOutAll => {
                self.confirm_sign_out = false;
                self.post(ctx, "/api/auth/logout-all", &json!({}), |r| {
                    Msg::LoggedOutAll(r.map(|_| ()))
                });
            }
            // Switching or removing restarts the agent, which would end the running answer.
            Action::Acct(_, AcctAction::Switch(_) | AcctAction::Remove(_))
                if ctx.turn_running() =>
            {
                ctx.toast(
                    ToastOpts::new(
                        "A turn is still running",
                        "Wait for it to finish, or stop it. No account was changed.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(6000.0),
                );
            }
            Action::Acct(prov, a) => match a {
                AcctAction::Switch(id) => self.account(
                    ctx,
                    AcctOp::Switch,
                    &prov,
                    &json!({ "providerId": prov, "accountId": id }),
                ),
                AcctAction::Add { name, key } => self.account(
                    ctx,
                    AcctOp::Add,
                    &prov,
                    &json!({ "providerId": prov, "name": name, "key": key }),
                ),
                AcctAction::Rename(id, name) => self.account(
                    ctx,
                    AcctOp::Rename,
                    &prov,
                    &json!({ "providerId": prov, "accountId": id, "name": name }),
                ),
                AcctAction::Remove(id) => self.account(
                    ctx,
                    AcctOp::Remove,
                    &prov,
                    &json!({ "providerId": prov, "accountId": id }),
                ),
                AcctAction::AddMissing => ctx.toast(
                    ToastOpts::new(
                        "Name and key required",
                        "Give the account a name (e.g. Work) and paste its API key.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(3400.0),
                ),
            },
        }
    }

    fn section(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        sec: &HubSection,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(sec.title)
                    .size(12.5)
                    .strong()
                    .color(col("txt")),
            );
            ui.add(
                egui::Label::new(RichText::new(sec.subtitle).size(11.0).color(col("txt-3")))
                    .truncate(),
            );
            if sec.key == HubSectionKey::Open && !sec.locked {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.link("Re-lock").clicked() {
                        *act = Some(Action::Relock);
                    }
                });
            }
        });
        ui.add_space(6.0);
        if sec.key == HubSectionKey::Open && sec.locked {
            Frame::new()
                .fill(col("red").gamma_multiply(0.12))
                .stroke(Stroke::new(1.0, col("red").gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(OPEN_WARNING).size(12.0).color(col("txt")));
                });
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 70.0).max(120.0);
                ui.scope(|ui| {
                    ui.set_width(w);
                    ui.spacing_mut().text_edit_width = w;
                    let r = text_field(ui, &mut self.ack_text, ACK_FIELD);
                    if self.ack_text.is_empty() {
                        ui.painter().text(
                            r.rect.left_center() + vec2(6.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            ACK_FIELD,
                            FontId::proportional(12.5),
                            col("txt-4"),
                        );
                    }
                });
                let ok = self.ack_text.trim() == ACK_WORD;
                if ui.add_enabled(ok, egui::Button::new("Reveal")).clicked() {
                    *act = Some(Action::Reveal);
                }
            });
            return;
        }
        self.tiles(ui, ctx, sec, act);
    }

    fn tiles(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        sec: &HubSection,
        act: &mut Option<Action>,
    ) {
        if sec.providers.is_empty() {
            let c = ctx.palette().color("txt-3").unwrap_or(Color32::GRAY);
            ui.label(RichText::new("none available").color(c));
            return;
        }
        let avail = ui.available_width();
        let cols = (((avail + GAP) / (TILE_MIN_W + GAP)).floor()).max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::as_conversions,
            reason = "a small positive column count"
        )]
        let n = cols as usize;
        let tile_w = (avail - GAP * (cols - 1.0)) / cols;
        let mut row: Vec<(&HubProvider, usize)> = Vec::with_capacity(n);
        let flush = |ui: &mut Ui,
                     row: &mut Vec<(&HubProvider, usize)>,
                     act: &mut Option<Action>| {
            if row.is_empty() {
                return;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for (hp, n_accts) in row.drain(..) {
                    let add = |ui: &mut Ui| tile(ui, ctx, hp, tile_w, Open::No, n_accts).clicked();
                    if keyed(ui, (&sec.key, &hp.id), add) {
                        *act = Some(Action::Toggle(hp.id.clone()));
                    }
                }
            });
            ui.add_space(GAP);
        };
        for hp in &sec.providers {
            if self.open_tile.as_deref() == Some(hp.id.as_str()) {
                flush(ui, &mut row, act);
                keyed(ui, (&sec.key, &hp.id), |ui| {
                    self.open_item(ui, ctx, hp, avail, act);
                });
                ui.add_space(GAP);
            } else {
                row.push((hp, self.accounts.get(&hp.id).map_or(0, Vec::len)));
                if row.len() == n {
                    flush(ui, &mut row, act);
                }
            }
        }
        flush(ui, &mut row, act);
    }

    fn open_item(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        hp: &HubProvider,
        w: f32,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let Some(pa) = self.provider(&hp.id) else {
            return;
        };
        let n_accts = self.accounts.get(&pa.id).map_or(0, Vec::len);
        let card = Frame::new()
            .fill(col("bg-2"))
            .stroke(Stroke::new(1.0, col("accent")))
            .corner_radius(CornerRadius::same(11))
            .show(ui, |ui| {
                ui.set_width(w);
                if tile(ui, ctx, hp, w, Open::Yes, n_accts).clicked() {
                    *act = Some(Action::Toggle(hp.id.clone()));
                }
                Frame::new()
                    .inner_margin(Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
                        self.accounts_ui(ui, ctx, &pa, act);
                        self.card_body(ui, ctx, &pa, act);
                    });
            });
        // Opened near the fold the card would be below it, and the press would seem to do nothing. One
        // taller than the view shows its head.
        if self.reveal.take().is_some() {
            let all = card.response.rect;
            let room = ui.clip_rect().height();
            let align = (all.height() > room).then_some(Align::Min);
            ui.scroll_to_rect(all, align);
            ui.ctx().request_repaint();
        }
    }

    /// The named accounts of one provider (`accountsBlock`).
    fn accounts_ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        pa: &ProviderAuth,
        act: &mut Option<Action>,
    ) {
        let accts = self.accounts.get(&pa.id).cloned().unwrap_or_default();
        let edit = self.acct_edit.entry(pa.id.clone()).or_default();
        if let Some(a) = accounts_block(ui, ctx, pa, &accts, edit) {
            *act = Some(Action::Acct(pa.id.clone(), a));
        }
    }

    /// The open card of one provider (`provCard`).
    fn card_body(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        pa: &ProviderAuth,
        act: &mut Option<Action>,
    ) {
        prov_head(ui, None, &pa.name, &[], |ui| {
            // Right to left.
            for (text, tone) in tones(pa).into_iter().rev() {
                badge(ui, &text, tone);
            }
        });
        if pa.id == "asksage" {
            if self.asksage == Some(true) {
                note_rich(ui, NoteTone::Ok, "check", &[Span::T(ASKSAGE_ACTIVE)]);
                usage_ui(ui, ctx, self.tokens.as_ref());
            } else {
                note_rich(ui, NoteTone::Plain, "info", &[Span::T(ASKSAGE_ADD_KEY)]);
            }
        }
        if pa.relogin.is_some() && !pa.oauth_active {
            note_rich(ui, NoteTone::Plain, "shield", &[Span::T(SIGN_IN_LOST)]);
        }
        if pa.can_oauth {
            let has = (pa.oauth_active, pa.key_set);
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "epoch ms"
            )]
            let now = now_ms() as f64;
            quota_body(ui, &pa.id, has, self.budgets.as_ref(), now);
            self.oauth_ui(ui, ctx, pa, act);
        }
        self.fields_ui(ui, pa, act);
        if let Some(h) = prov_hint(&pa.id) {
            form::prov_hint(ui, &[Span::T(h)], &[]);
        }
    }

    /// The sign-in row, why the last sign-in failed and the open sign-in box.
    fn oauth_ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        pa: &ProviderAuth,
        act: &mut Option<Action>,
    ) {
        let n_oauth = self
            .accounts
            .get(&pa.id)
            .map_or(0, |v| v.iter().filter(|a| a.oauth).count());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if pa.oauth_active {
                let who = pa.oauth_identity.as_deref().unwrap_or("connected");
                let ink = look(ui.ctx()).txt_2;
                NOTE.line_label(ui, who, ink);
                if !pa.risk_gated {
                    let tip = format!("Add another account|Signs in a second {} account beside this one; nothing is signed out. If the browser page signs you in as this same account, switch accounts on that page first. The new account becomes the one in use; switch back any time in the account list.", pa.name);
                    let b = icon_btn(ui, "plus", "Add another account", ButtonKind::Default);
                    if tooltip(b, &tip).clicked() {
                        *act = Some(Action::Connect(pa.oauth_id.clone()));
                    }
                }
                let (label, tip) = if n_oauth > 1 {
                    ("Disconnect all", format!("Disconnect all|Signs out all {n_oauth} {} accounts. To remove only one, use its trash button in the account list.", pa.name))
                } else {
                    ("Disconnect", String::new())
                };
                let out = ui.add(Button::new(label).kind(ButtonKind::Danger));
                if tooltip(out, &tip).clicked() {
                    *act = Some(Action::Logout(pa.oauth_id.clone()));
                }
                return;
            }
            if icon_btn(ui, "expand", &connect_label(pa), ButtonKind::Ok).clicked() {
                *act = Some(Action::Connect(pa.oauth_id.clone()));
            }
            if let Some(d) = &pa.device_oauth_id {
                let tip = "Connect with a device code|Use this when the normal sign-in opens the browser but never comes back (a blocked localhost callback or a proxy 403). LUCID shows a short code; you type it on the provider's device page.";
                let b = icon_btn(ui, "command", "Connect with a device code", ButtonKind::Default);
                if tooltip(b, tip).clicked() {
                    *act = Some(Action::Connect(d.clone()));
                }
            }
        });
        if let Some(note) = failure_note(pa, now_ms()) {
            note_rich(ui, NoteTone::Plain, "shield", &[Span::T(&note)]);
        }
        let mine =
            self.flow_oauth == pa.oauth_id || pa.device_oauth_id.as_ref() == Some(&self.flow_oauth);
        if let Some(flow) = self.flow.as_mut().filter(|_| mine) {
            let id = match flow {
                Flow::ShowCode { .. } => pa.device_oauth_id.clone().unwrap_or_default(),
                _ => pa.oauth_id.clone(),
            };
            if let Some(f) = flow_ui(ui, ctx, pa, flow, &mut self.flow_text) {
                *act = Some(Action::Flow(id, f));
            }
        }
    }

    /// The key field and the provider's own fields, one width for all (`.prov-grid`).
    fn fields_ui(&mut self, ui: &mut Ui, pa: &ProviderAuth, act: &mut Option<Action>) {
        const SAVE: &[(&str, &str)] = &[("check", "Save")];
        const BOTH: &[(&str, &str)] = &[("check", "Save"), ("", "Clear")];
        let any_set = pa.key_set || pa.fields.iter().any(|f| f.set);
        let trail = trail_width(ui, &[if any_set { BOTH } else { SAVE }]);
        let w = field_width(ui, trail);
        if !pa.env.is_empty() {
            let hint = if pa.key_set {
                format!(
                    "saved \u{2022}\u{2022}{} - type to replace",
                    pa.key_last4.as_deref().unwrap_or("")
                )
            } else {
                format!("Paste {}\u{2026}", pa.env)
            };
            let busy = self.saving.contains_key(&pa.env);
            let draft = self.field_text.entry(pa.env.clone()).or_default();
            let set = Set::from(pa.key_set);
            bare_row(
                ui,
                w,
                |ui| {
                    let field = TextInput::new(draft, &pa.env).hint(&hint);
                    ui.add_enabled(!busy, field.secret().width(w))
                },
                |ui| {
                    ui.add_enabled_ui(!busy, |ui| save_clear(ui, &pa.env, set, act));
                },
            );
        }
        for f in &pa.fields {
            let busy = self.saving.contains_key(&f.env);
            let text = self
                .field_text
                .entry(f.env.clone())
                .or_insert_with(|| field_seed(f));
            form::field_row(
                ui,
                &f.label,
                w,
                |ui| {
                    if f.options.is_empty() {
                        let hint = field_hint(f);
                        let field = TextInput::new(text, &f.env).hint(&hint).width(w);
                        return if f.secret {
                            ui.add_enabled(!busy, field.secret())
                        } else {
                            ui.add(field)
                        };
                    }
                    let options: Vec<(&str, &str)> = f
                        .options
                        .iter()
                        .map(|(v, l)| (v.as_str(), l.as_str()))
                        .collect();
                    let (r, picked) = form::pick(ui, &f.env, text, w, &options);
                    if let Some(v) = picked {
                        v.clone_into(text);
                    }
                    r
                },
                |ui| {
                    ui.add_enabled_ui(!busy, |ui| save_clear(ui, &f.env, Set::from(f.set), act));
                },
            );
        }
    }
}

/// The card's note for a sign-in that used to work and is gone.
const SIGN_IN_LOST: &str = "Your sign-in here ended. Log in again to bring its models back.";

/// Whether a value is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Set {
    Yes,
    No,
}

impl From<bool> for Set {
    fn from(set: bool) -> Self {
        if set { Self::Yes } else { Self::No }
    }
}

/// Save and, for a saved value, Clear.
fn save_clear(ui: &mut Ui, env: &str, set: Set, act: &mut Option<Action>) {
    if set == Set::No {
        if form::fill_btn(ui, "check", "Save", ButtonKind::Ok).clicked() {
            *act = Some(Action::Save(env.to_owned()));
        }
        return;
    }
    if icon_btn(ui, "check", "Save", ButtonKind::Ok).clicked() {
        *act = Some(Action::Save(env.to_owned()));
    }
    if ui.add(Button::new("Clear")).clicked() {
        *act = Some(Action::Clear(env.to_owned()));
    }
}

/// `provStatusBadges` with their colors.
fn tones(pa: &ProviderAuth) -> Vec<(String, Tone)> {
    status_badges(pa)
        .into_iter()
        .map(|(text, ok)| {
            let tone = if ok {
                Tone::Green
            } else if text == "not set" {
                Tone::Neutral
            } else {
                Tone::Cyan
            };
            (text, tone)
        })
        .collect()
}

/// Whether `url` is an `https` page on `auth.openai.com`.
fn device_page(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|r| r.split(['/', '?', '#', '\\']).next())
        == Some("auth.openai.com")
}

/// What `/api/auth/oauth` started: whether it did, the sign-in URL, a device code, the output.
#[derive(Debug, Default)]
struct OauthStart {
    started: bool,
    url: Option<String>,
    code: Option<String>,
    output: String,
}

/// Which call an acknowledgment reply answers; only a failed POST toasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AckFrom {
    Load,
    Post,
}

/// Whether a tile is the open one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Yes,
    No,
}

/// Whether this frame is the first after the hub was away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Back {
    Yes,
    No,
}

/// The acknowledgment to post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ack {
    On,
    Off,
}

/// A click to act on after the frame's drawing.
#[derive(Debug)]
enum Action {
    Toggle(String),
    Reveal,
    Relock,
    Save(String),
    Clear(String),
    Connect(String),
    Logout(String),
    Flow(String, FlowAction),
    Guide,
    SignOutAll,
    Acct(String, AcctAction),
}

/// The subscription notice (`app.ts` `providerQuotaNotice`).
pub(crate) fn quota_notice(ui: &mut Ui, ctx: &AreaCtx<'_>) {
    let [head, first, rest @ ..] = QUOTA_NOTICE;
    let mut spans = vec![Span::B(head), Span::T(" ")];
    spans.extend(form::marks(first));
    note_with(ui, NoteTone::Plain, "info", &spans, |ui| {
        let l = look(ui.ctx());
        let style = l.note.text;
        // The paragraphs follow each other without a gap.
        ui.add_space(-6.0);
        ui.spacing_mut().item_spacing = vec2(12.0, 0.0);
        for para in rest {
            rich(ui, &form::marks(para), style, l.note.rest.text);
        }
        // One line per vendor.
        let top = ui.cursor().min;
        ui.spacing_mut().interact_size.y = 0.0;
        for vendor in QUOTA_LINKS.chunks(3) {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (i, (label, url)) in vendor.iter().enumerate() {
                    if i > 0 {
                        ui.label(style.job(ui.ctx(), " \u{b7} ", l.note.rest.text, 40.0));
                    }
                    if link(ui, style, label).clicked() {
                        let _ = ctx.open_external(url);
                    }
                }
            });
        }
        let lines = egui::Rect::from_min_max(top, ui.min_rect().max);
        lucid_ui_kit::clip::report_tight(ui.ctx(), lines, 0.0);
    });
}

fn ack_reply(res: Result<String, EngineError>) -> Result<bool, String> {
    reply_data(res).map(|d| d.get("acknowledged").is_some_and(truthy))
}

/// One tile: the name on one ellipsized line, the badge, a chevron. A button named after the
/// provider for screen readers.
fn tile(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    hp: &HubProvider,
    w: f32,
    open: Open,
    n_accounts: usize,
) -> egui::Response {
    let p = ctx.palette();
    let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, TILE_H), Sense::click());
    let enabled = resp.enabled();
    let badge = tile_badge(hp, n_accounts);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &hp.name));
    // The badge as the description, so a screen reader tells connected from signed out.
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_description(badge.text.as_str()));
    let painter = ui.painter_at(rect);
    if open == Open::No {
        let stroke = if resp.hovered() {
            col("line-strong")
        } else {
            col("line")
        };
        painter.rect(
            rect,
            CornerRadius::same(11),
            if resp.hovered() {
                col("bg-3")
            } else {
                col("bg-2")
            },
            Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(11), col("bg-3"));
    }
    let badge_txt = badge.text.to_uppercase();
    let badge_col = if badge.ok {
        col("green-txt")
    } else {
        col("txt-4")
    };
    let chev = painter.layout_no_wrap(
        if open == Open::Yes { "v" } else { ">" }.to_owned(),
        FontId::proportional(14.0),
        col("txt-4"),
    );
    let badge_g = painter.layout_no_wrap(badge_txt, FontId::proportional(9.5), badge_col);
    let pad = 11.0;
    let gap = 9.0;
    let right = rect.right() - pad;
    let chev_x = right - chev.size().x;
    let badge_x = chev_x - gap - badge_g.size().x;
    let name_w = (badge_x - gap - (rect.left() + pad)).max(10.0);
    let mut job = LayoutJob::single_section(
        hp.name.clone(),
        TextFormat::simple(FontId::proportional(12.5), col("txt")),
    );
    job.wrap.max_width = name_w;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let name_g = painter.layout_job(job);
    let elided = name_g.elided;
    let cy = rect.center().y;
    painter.galley(
        egui::pos2(rect.left() + pad, cy - name_g.size().y / 2.0),
        name_g,
        col("txt"),
    );
    painter.galley(
        egui::pos2(badge_x, cy - badge_g.size().y / 2.0),
        badge_g,
        badge_col,
    );
    painter.galley(
        egui::pos2(chev_x, cy - chev.size().y / 2.0),
        chev,
        col("txt-4"),
    );
    if elided {
        resp.on_hover_text(hp.name.clone())
    } else {
        resp
    }
}

/// Height of a Settings provider row's head: 10px around a 13.5px line.
const ROW_H: f32 = 41.0;

/// The head of a Settings provider row (`.prov-acc > summary`): chevron, the name on one
/// ellipsized line, then the status badges and the account pill. A button named after the
/// provider; the badges are labels of their own, which do not take the click.
fn row_head(ui: &mut Ui, pa: &ProviderAuth, open: Open, pill: Option<&str>) -> egui::Response {
    const PAD: f32 = 12.0;
    let l = look(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &pa.name));
    lucid_ui_kit::clip::report_padded(ui.ctx(), rect);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let chev = egui::Rect::from_center_size(
        egui::pos2(rect.left() + PAD + 6.0, rect.center().y),
        egui::Vec2::splat(12.0),
    );
    let turn = turned(ui.ctx(), resp.id, open == Open::Yes);
    chevron(ui.painter(), chev, turn, l.txt_3);
    if resp.has_focus() {
        let ring = Stroke::new(2.0, l.accent_2);
        let kind = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, 10.0, ring, kind);
    }
    let mut words = tones(pa);
    words.extend(pill.map(|t| (t.to_owned(), Tone::Accent)));
    let area = rect
        .with_min_x(chev.right() + 8.0)
        .with_max_x(rect.right() - PAD);
    let mut right = area.right();
    // A child of its own: a scope would move the parent's cursor.
    let mut side = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Center)),
    );
    side.spacing_mut().item_spacing.x = 6.0;
    for (text, tone) in words.iter().rev() {
        right = badge(&mut side, text, *tone).rect.left() - 8.0;
    }
    let style = ROW_LARGE.weight(600.0).spacing(0.1);
    let room = (right - area.left()).max(10.0);
    let name = style.one_line(ui.ctx(), &pa.name, l.txt, room);
    let elided = name.elided;
    let at = egui::pos2(area.left(), rect.center().y - name.size().y / 2.0);
    ui.painter().galley(at, name, l.txt);
    if elided {
        resp.on_hover_text(pa.name.clone())
    } else {
        resp
    }
}
