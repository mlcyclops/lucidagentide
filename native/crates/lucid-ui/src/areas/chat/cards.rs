// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cards of a turn that failed, or never left (app.ts `renderNoResponseNotice`,
//! `offerAccountSwitch`, `showNetStandby`, `renderStartupFailed`): "No response" with its
//! buttons, the usage-limit offer, the network stand-by card and the offline send hold.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Ui, vec2};
use lucid_base::model_families::{ModelOption, recommend_fallbacks};
use lucid_ui_kit::look::look;
use lucid_ui_kit::markdown::prose::PROSE;
use lucid_ui_kit::parts::thread::{Speaker, THREAD_GAP, boxed, message};
use lucid_ui_kit::type_scale::{BODY, ROW, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value as Json, json};

use super::composer::Outgoing;
use super::composer::kinds::{StagedAttachment, limits};
use super::composer::tray::sent_files_ui;
use super::events::ChatEvent;
use super::transcript::{SentImage, sent_images_ui};
use super::turn_end;
use super::views::common::{PartSize, part_button};
use super::{ChatArea, guest_key, next_turn};
use crate::areas::palette::ShowProviders;
use crate::areas::providers::Screen;
use crate::areas::providers::auth::{AuthStatus, ProviderAuth};
use crate::areas::providers::hub::{configured_provider_count, provider_configured};
use crate::areas::providers::picker::ModelConfig;
use crate::areas::providers::picker_families::{
    LocalProviderRef, RestartInput, is_auxiliary_model, is_local_model, local_prefix_set,
    no_response_restart_hint,
};
use crate::areas::providers::{ModelsRefreshed, ProvidersChanged, ShowModels};
use crate::areas::settings::security::budget_gate::{self, AuthGroups, provider_for_model};
use crate::areas::settings::security::net_monitor::{StandbyCard, StandbyEvent, StandbyPhase};
use crate::areas::settings::security::net_status::{
    FailureCause, NetState, OsNet, classify_turn_failure, effective_state,
};
use crate::areas::{AreaCtx, AreaId, EngineCall, ShellEvent};
use crate::shell::AtRisk;

// ponytail: egui does not report the OS connection; the engine's probe notices a dead link.
const OS: OsNet = OsNet::Online;

/// What the engine answered to one of a card's calls; `None` when it did not.
#[derive(Debug)]
enum Reply {
    Config(Option<Json>),
    Auth(Option<Json>),
    Locals(Option<Json>),
    Offer(Option<Offer>),
    /// `/api/accounts`: the name of the account in use.
    Accounts(Option<Json>),
    /// `/api/setConfig` for the model, and the send counter at the press.
    Switched(Option<Json>, String, u64),
    /// `/api/accounts/switch`, and the send counter at the press.
    Account(Option<Json>, u64),
    Refreshed(Option<Json>),
}

type Inbox = Arc<Mutex<Vec<Reply>>>;

/// The other account to offer after a usage limit (`SwitchOffer`).
#[derive(Debug, Clone)]
struct Offer {
    provider_id: String,
    from: Option<String>,
    to_id: String,
    to_name: String,
    /// The other account is an API key, billed per use.
    key: bool,
}

impl Offer {
    fn from_json(d: &Json) -> Option<Self> {
        let s = |v: &Json| v.as_str().map(str::to_owned);
        Some(Self {
            provider_id: s(&d["providerId"])?,
            from: s(&d["from"]),
            to_id: s(&d["to"]["id"])?,
            to_name: s(&d["to"]["name"])?,
            key: d["to"]["kind"] == "key",
        })
    }
}

/// Why the turn produced no answer.
#[derive(Debug, Clone, Default)]
struct Failed {
    model: String,
    stop_reason: Option<String>,
    reason: Option<String>,
}

/// Whether a turn carried pictures or files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Files {
    #[default]
    None,
    Had,
}

/// Who wrote a prompt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Author {
    #[default]
    User,
    Guest,
    /// A guest whose share ended while the prompt's turn was the latest: it does not go again by itself.
    GuestGone,
}

/// What a pressed model or account switch still has to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Owed {
    #[default]
    Nothing,
    /// Its answer is awaited, and nothing is sent after it.
    Answer,
    /// Its answer is awaited, and the prompt goes again after it.
    Resend,
}

#[derive(Debug)]
enum Kind {
    /// The model returned nothing.
    Silent,
    /// The agent process never came up.
    Startup,
    /// The session did not start; `reason` says why.
    Refused,
    /// The turn died on the network: waiting for the link.
    Standby(StandbyCard),
    /// A usage limit mid-run: only the offer, once there is one.
    Limit,
    /// The provider refused the request with this status; its words are the reply above.
    Provider(u16),
}

/// What a press on a card asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Press {
    Restart,
    Switch(String),
    Pick,
    /// "Open Providers".
    Providers,
    Refresh,
    Account,
    SendNow,
}

/// One turn's card.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent answers and presses"
)]
pub(super) struct Card {
    kind: Kind,
    failed: Failed,
    /// The prompt of the turn, which a retry sends again.
    prompt: String,
    by: Author,
    /// The turn stopped on a usage limit.
    limit: bool,
    /// The turn carried pictures or files, which a resend cannot take along.
    files: Files,
    offer: Option<Offer>,
    offer_asked: bool,
    /// The name of the account in use, for a refusal.
    account: Option<String>,
    accounts: Option<Json>,
    models: Option<ModelConfig>,
    auth: Option<AuthStatus>,
    locals: Vec<LocalProviderRef>,
    /// A switch was pressed: it goes out once.
    spent: bool,
    /// The model or account switch that is out.
    owed: Owed,
    refreshing: bool,
    inbox: Inbox,
}

/// The network stand-by and the prompts held while offline.
#[derive(Debug, Default)]
pub(super) struct Cards {
    held: Vec<Held>,
    /// Account switches still on their way when their card left with its thread.
    left: Vec<Inbox>,
    /// Automatic resends already spent on one prompt, so a flapping link ends at the model card.
    resent: Option<(String, u32)>,
}

impl Cards {
    /// Whether a held prompt is on screen.
    pub(super) fn holds(&self) -> bool {
        !self.held.is_empty()
    }
}

/// A prompt that was never sent: the network was gone.
#[derive(Debug)]
struct Held {
    text: String,
    by: Author,
    /// Its pictures and files, as shown under its words.
    pictures: Vec<SentImage>,
    files: Vec<StagedAttachment>,
    /// What goes to the engine: its "/" commands ran when it was held.
    wire: String,
    /// What goes along; the message box holds none of it. `None` once it went out or was given up.
    out: Option<Outgoing>,
    card: StandbyCard,
}

fn ask(
    inbox: &Inbox,
    ctx: &AreaCtx<'_>,
    call: EngineCall,
    f: impl FnOnce(Option<Json>) -> Reply + Send + 'static,
) {
    let inbox = Arc::clone(inbox);
    ctx.engine().call(
        call,
        Box::new(move |r| {
            let data = r
                .ok()
                .and_then(|b| serde_json::from_str::<Json>(&b).ok())
                .filter(|v| v["ok"].as_bool() != Some(false))
                .map(|mut v| v["data"].take())
                .filter(|d| !d.is_null());
            inbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(f(data));
        }),
    );
}

fn locals_of(d: &Json) -> Vec<LocalProviderRef> {
    d["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| LocalProviderRef {
            omp_provider: p["ompProvider"].as_str().unwrap_or_default().to_owned(),
            enabled: p["enabled"].as_bool() == Some(true),
            enclave: p["enclave"].as_bool() == Some(true),
            models: Vec::new(),
        })
        .collect()
}

/// The provider whose credential governs `model`.
fn provider_of<'a>(auth: &'a AuthStatus, model: &str) -> Option<&'a ProviderAuth> {
    let rows = |v: &[ProviderAuth]| {
        v.iter()
            .map(|p| budget_gate::ProviderAuth {
                id: p.id.clone(),
                key_set: p.key_set,
            })
            .collect()
    };
    let groups = AuthGroups {
        gateway: rows(&auth.gateway),
        majors: rows(&auth.majors),
        others: rows(&auth.others),
    };
    let id = &provider_for_model(Some(&groups), model)?.id;
    auth.gateway
        .iter()
        .chain(&auth.majors)
        .chain(&auth.others)
        .find(|p| &p.id == id)
}

impl Card {
    fn new(kind: Kind, failed: Failed, prompt: String) -> Self {
        Self {
            kind,
            failed,
            prompt,
            by: Author::User,
            limit: false,
            files: Files::None,
            offer: None,
            offer_asked: false,
            account: None,
            accounts: None,
            models: None,
            auth: None,
            locals: Vec::new(),
            spent: false,
            owed: Owed::Nothing,
            refreshing: false,
            inbox: Inbox::default(),
        }
    }

    /// The card of a session that did not start.
    pub(super) fn refused(why: &str) -> Self {
        let failed = Failed {
            reason: Some(why.to_owned()),
            ..Failed::default()
        };
        Self::new(Kind::Refused, failed, String::new())
    }

    /// The agent process never came up: Restart agent is the way out.
    pub(super) fn is_startup(&self) -> bool {
        matches!(self.kind, Kind::Startup)
    }

    /// Reads what the "No response" buttons and the account offer need.
    fn read(&self, ctx: &AreaCtx<'_>) {
        ask(
            &self.inbox,
            ctx,
            EngineCall::get("/api/config"),
            Reply::Config,
        );
        ask(&self.inbox, ctx, EngineCall::get("/api/auth"), Reply::Auth);
        ask(
            &self.inbox,
            ctx,
            EngineCall::get("/api/local-providers"),
            Reply::Locals,
        );
    }

    /// Asks for the other account, once the provider of the failed model is known.
    fn ask_offer(&mut self, ctx: &AreaCtx<'_>) {
        if !self.limit || self.offer_asked {
            return;
        }
        let Some(p) = self
            .auth
            .as_ref()
            .and_then(|a| provider_of(a, &self.failed.model))
        else {
            return;
        };
        self.offer_asked = true;
        let body = json!({ "providerId": p.id }).to_string();
        ask(
            &self.inbox,
            ctx,
            EngineCall::post("/api/accounts/after-limit", body),
            |d| Reply::Offer(d.as_ref().and_then(Offer::from_json)),
        );
    }

    /// The name of the account in use at the provider of the refused model, once both are known.
    fn name_account(&mut self) {
        let (Kind::Provider(_), Some(accounts), Some(auth)) =
            (&self.kind, &self.accounts, &self.auth)
        else {
            return;
        };
        let used = provider_of(auth, &self.failed.model).and_then(|p| {
            accounts[&p.id]
                .as_array()?
                .iter()
                .find(|a| a["active"] == true)?["name"]
                .as_str()
                .map(str::to_owned)
        });
        self.account = used;
    }

    fn options(&self) -> Vec<ModelOption> {
        self.models
            .iter()
            .flat_map(|c| &c.options)
            .map(|o| ModelOption::new(o.value.clone(), o.name.clone()))
            .collect()
    }

    fn name_of(&self, value: &str) -> String {
        self.models
            .iter()
            .flat_map(|c| &c.options)
            .find(|o| o.value == value)
            .map_or_else(|| value.to_owned(), |o| o.name.clone())
    }

    /// Draws the card. `restarting` is the HUD's: a restart is in flight.
    #[expect(clippy::fn_params_excessive_bools, reason = "the HUD's own answer")]
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, restarting: bool) -> Option<Press> {
        match &mut self.kind {
            Kind::Standby(card) => {
                let net = ctx.net();
                return match card.ui(ui, ctx.palette(), net.view.as_ref(), OS) {
                    Some(StandbyEvent::Resend) => Some(Press::SendNow),
                    _ => None,
                };
            }
            Kind::Refused => {
                let why = self.failed.reason.as_deref().unwrap_or_default();
                turn_end::no_response_ui(ui, turn_end::DID_NOT_START, why, restarting);
                return None;
            }
            Kind::Startup => {
                let (head, body) = turn_end::startup_failed(self.failed.reason.as_deref());
                return turn_end::no_response_ui(ui, head, &body, restarting)
                    .then_some(Press::Restart);
            }
            Kind::Limit if self.offer.is_none() => return None,
            Kind::Silent | Kind::Limit | Kind::Provider(_) => {}
        }
        self.silent_ui(ui)
    }

    fn silent_ui(&self, ui: &mut Ui) -> Option<Press> {
        let l = look(ui.ctx());
        let mut press = None;
        let limit_only = matches!(self.kind, Kind::Limit);
        let refused = match self.kind {
            Kind::Provider(status) => Some(status),
            _ => None,
        };
        boxed(ui, &l.no_response, Some(l.amber), |ui| {
            ui.set_min_width(ui.available_width());
            let (head, body) = if let Some(status) = refused {
                turn_end::refusal(&self.failed.model, self.account.as_deref(), status)
            } else if limit_only {
                ("Usage limit reached".to_owned(), String::new())
            } else {
                turn_end::no_response(
                    &self.failed.model,
                    &self.name_of(&self.failed.model),
                    self.failed.stop_reason.as_deref(),
                    self.failed.reason.as_deref(),
                )
            };
            BODY.weight(600.0).label(ui, &head, l.txt);
            if let Some(o) = &self.offer {
                ui.add_space(8.0);
                let billed = if o.key {
                    ", an API key billed per use"
                } else {
                    ""
                };
                let from = o.from.as_deref().unwrap_or("This account");
                ROW.line(1.5).label(
                    ui,
                    &format!(
                        "{from} reached its usage limit. You can continue on {}{billed}; LUCID never switches accounts on its own.",
                        o.to_name
                    ),
                    l.txt_2,
                );
                ui.add_space(8.0);
                ui.add_enabled_ui(!self.spent, |ui| {
                    let label = format!("Continue on {}", o.to_name);
                    let r = part_button(ui, &l.button, Some(("refresh", 12.0)), &label, PartSize::Fit);
                    let tip = format!(
                        "Switch account and retry|Makes {} the account in use and sends your last message again, in this chat. Switch back any time in Settings > Providers.",
                        o.to_name
                    );
                    if tooltip(r, &tip).clicked() {
                        press = Some(Press::Account);
                    }
                });
            }
            if limit_only {
                return;
            }
            // The offer already says which account reached its limit and what to do.
            if !(self.offer.is_some() && refused == Some(429)) {
                ui.add_space(8.0);
                ROW.line(1.5).label(ui, &body, l.txt_2);
            }
            if refused.is_some() {
                ui.add_space(10.0);
                if part_button(
                    ui,
                    &l.button,
                    Some(("sliders", 12.0)),
                    "Open Providers",
                    PartSize::Fit,
                )
                .clicked()
                {
                    press = Some(Press::Providers);
                }
                return;
            }
            ui.add_space(10.0);
            self.switch_buttons(ui, &mut press);
            if part_button(
                ui,
                &l.button,
                Some(("sliders", 12.0)),
                "Pick another model\u{2026}",
                PartSize::Fit,
            )
            .clicked()
            {
                press = Some(Press::Pick);
            }
            ui.add_space(8.0);
            let hint = self.hint();
            let ink = if hint.strong { l.txt } else { l.txt_3 };
            SMALL.line(1.5).label(ui, hint.text, ink);
            ui.add_space(8.0);
            ui.add_enabled_ui(!self.refreshing, |ui| {
                let r = part_button(ui, &l.button, Some(("refresh", 12.0)), "Refresh providers", PartSize::Fit);
                let tip = "Restart the engine so it re-reads your providers and the model list (your chat is kept)";
                if tooltip(r, tip).clicked() {
                    press = Some(Press::Refresh);
                }
            });
        });
        press
    }

    /// "<model> & retry": a model of the same family and one of another provider.
    fn switch_buttons(&self, ui: &mut Ui, press: &mut Option<Press>) {
        let l = look(ui.ctx());
        let options = self.options();
        let rec = recommend_fallbacks(&self.failed.model, &options);
        let other = rec
            .other_provider
            .filter(|o| rec.same_family.is_none_or(|s| s.value != o.value));
        let rows = [
            (rec.same_family, "lower model, same family"),
            (other, "another provider"),
        ];
        for (m, note) in rows {
            let Some(m) = m else { continue };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                ui.add_enabled_ui(!self.spent, |ui| {
                    let label = format!("{} & retry", m.name);
                    let r = part_button(
                        ui,
                        &l.button,
                        Some(("refresh", 12.0)),
                        &label,
                        PartSize::Fit,
                    );
                    let tip = "Switch the model and re-send your last message";
                    if tooltip(r, tip).clicked() {
                        *press = Some(Press::Switch(m.value.clone()));
                    }
                });
                SMALL.label(ui, note, l.txt_3);
            });
            ui.add_space(8.0);
        }
    }

    fn hint(&self) -> crate::areas::providers::picker_families::RestartHint {
        let local = local_prefix_set(&self.locals);
        let listed = self.options().iter().any(|o| {
            !is_local_model(&o.value, &local)
                && !is_auxiliary_model(&o.value)
                && self
                    .auth
                    .as_ref()
                    .and_then(|a| provider_of(a, &o.value))
                    .is_some_and(provider_configured)
        });
        no_response_restart_hint(RestartInput {
            cloud_connected: configured_provider_count(self.auth.as_ref()) > 0,
            cloud_models_listed: listed,
            failed_is_local: is_local_model(&self.failed.model, &local),
        })
    }
}

/// Outcome of a resend attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Yes,
    /// A turn runs, or Send is paused.
    Busy,
    /// The user is writing something else.
    Draft,
    /// The turn had files; the prompt waits in the composer for them.
    NeedsFiles,
}

impl ChatArea {
    /// Sends the prompt of the card at entry `i` again, only when nothing the user is doing would be
    /// overwritten and nothing the turn carried would be left behind.
    fn resend(&mut self, i: usize, ctx: &AreaCtx<'_>, now: f64) -> Sent {
        let Some(card) = self.turns.get(&i).and_then(|v| v.card.as_ref()) else {
            return Sent::Busy;
        };
        let (prompt, files, by) = (card.prompt.clone(), card.files, card.by);
        // A turn of pictures only has no words, and still has something to say.
        if (prompt.is_empty() && files == Files::None)
            || self.busy()
            || self.composer.is_paused()
            || self.waits_for_share(by)
        {
            return Sent::Busy;
        }
        if self.composer.has_draft() {
            return Sent::Draft;
        }
        if files == Files::Had {
            self.composer.set_text(prompt.clone());
            ctx.toast(
                ToastOpts::new(
                    "Not sent again",
                    if prompt.is_empty() {
                        "Add its pictures and files again, then send them."
                    } else {
                        "Your message is back in the composer. Add its pictures and files again, then send it."
                    },
                )
                .tone(ToastTone::Warn)
                .timeout(9000.0),
            );
            return Sent::NeedsFiles;
        }
        self.send(prompt, ctx, now);
        Sent::Yes
    }

    /// The share is being stopped: a guest's prompt goes out only once that failed.
    fn waits_for_share(&self, by: Author) -> bool {
        self.guests_held && by == Author::Guest
    }

    /// The share ended: no guest's prompt goes out by itself any more. Whether one still would have.
    pub(super) fn end_guests(&mut self) -> bool {
        if self.last_author == Author::Guest {
            self.last_author = Author::GuestGone;
        }
        let mut waited = false;
        let cards = self.turns.values_mut().filter_map(|v| v.card.as_mut());
        for card in cards.filter(|c| c.by == Author::Guest) {
            if card.owed == Owed::Resend {
                card.owed = Owed::Answer;
                waited = true;
            }
            if let Kind::Standby(s) = &mut card.kind
                && s.phase() == StandbyPhase::Waiting
            {
                s.stop();
                waited = true;
            }
        }
        for held in &mut self.cards.held {
            if held.by == Author::Guest && held.out.take().is_some() {
                held.card.stop();
                waited = true;
            }
        }
        // One that was refused and stands behind the user's draft stays there for Send now.
        for q in &self.staged {
            if self.guest_of(&guest_key(&q.text, &q.atts)).is_some()
                && !self.from_before.iter().any(|b| Arc::ptr_eq(b, q))
            {
                self.from_before.push(Arc::clone(q));
            }
        }
        waited
    }

    /// Stops every waiting stand-by card of `prompt`: it is going out, or waits, already.
    pub(super) fn stop_waiting_cards(&mut self, prompt: &str) {
        for card in self.turns.values_mut().filter_map(|v| v.card.as_mut()) {
            if card.prompt == prompt
                && let Kind::Standby(s) = &mut card.kind
            {
                s.stop();
            }
        }
    }

    /// What closing the window now would lose of the cards.
    pub(super) fn cards_at_risk(&self) -> Vec<AtRisk> {
        let held = self
            .cards
            .held
            .iter()
            .any(|h| h.out.is_some() && h.card.phase() == StandbyPhase::Waiting);
        let resend = self
            .turns
            .values()
            .filter_map(|v| v.card.as_ref())
            .any(|c| {
                c.owed == Owed::Resend
                    || matches!(&c.kind, Kind::Standby(s) if s.phase() == StandbyPhase::Waiting)
            });
        let held = held.then_some(AtRisk::Held);
        held.into_iter()
            .chain(resend.then_some(AtRisk::Resend))
            .collect()
    }

    /// The user sends a prompt that is still held: the held one goes, so it is not sent twice, and
    /// its pictures and files go with this send. With other pictures or files in the box, a held one
    /// that has its own is another prompt and stays.
    pub(super) fn drop_held(&mut self, text: &str) {
        let mut n = 0;
        while let Some(held) = self.cards.held.get(n) {
            let same = held.out.as_ref().filter(|_| held.text == text);
            if same.is_none_or(|out| !is_bare(out) && self.composer.draft_atts() > 0) {
                n += 1;
                continue;
            }
            if let Some(out) = self.cards.held.remove(n).out {
                self.composer.put_back_images(out.staged);
                self.composer.tray_mut().restore(&out.files);
            }
        }
    }

    /// A `no-response` event of the live turn: the model card, or the stand-by card when the
    /// link failed, not the model.
    pub(super) fn on_no_response(&mut self, e: &ChatEvent, ctx: &AreaCtx<'_>, now: f64) {
        let ChatEvent::NoResponse {
            model,
            stop_reason,
            reason,
            usage_limit,
        } = e
        else {
            return;
        };
        let prompt = self.last_prompt.clone();
        let failed = Failed {
            model: model.clone(),
            stop_reason: stop_reason.clone(),
            reason: reason.clone(),
        };
        let cause = classify_turn_failure(
            reason.as_deref().unwrap_or_default(),
            ctx.net().view.as_ref(),
            OS,
        );
        let kind = if cause == FailureCause::Model {
            Kind::Silent
        } else {
            let attempts = match &self.cards.resent {
                Some((p, n)) if *p == prompt => *n,
                _ => 0,
            };
            let mut wait = StandbyCard::new(cause, reason.clone(), attempts, now * 1000.0);
            if self.last_author == Author::GuestGone {
                wait.stop();
            }
            Kind::Standby(wait)
        };
        let mut card = Card::new(kind, failed, prompt);
        card.by = self.last_author;
        card.limit = *usage_limit;
        card.files = self.last_files;
        if matches!(card.kind, Kind::Silent) {
            card.read(ctx);
        }
        if let Some(v) = self.live_view() {
            v.card = Some(card);
        }
    }

    /// The `done` of the turn at entry `i`: a usage limit mid-run gets the offer; an answer ends
    /// the resend budget.
    pub(super) fn on_done_card(&mut self, i: usize, e: &ChatEvent, ctx: &AreaCtx<'_>, now: f64) {
        let ChatEvent::Done {
            model,
            usage_limit,
            provider_status,
            ..
        } = e
        else {
            return;
        };
        let prompt = self.last_prompt.clone();
        let Some(v) = self.turns.get_mut(&i) else {
            return;
        };
        if v.card.is_some() {
            return;
        }
        self.cards.resent = None;
        // A refusal is not a finished answer: say so, and whose it was.
        if let Some(status) = *provider_status {
            v.hud.refuse(now);
            let failed = Failed {
                model: model.clone().unwrap_or_default(),
                ..Failed::default()
            };
            let mut card = Card::new(Kind::Provider(status), failed, prompt);
            card.by = self.last_author;
            card.limit = *usage_limit;
            card.files = self.last_files;
            card.read(ctx);
            ask(
                &card.inbox,
                ctx,
                EngineCall::get("/api/accounts"),
                Reply::Accounts,
            );
            v.card = Some(card);
            return;
        }
        // The offer names the provider of the model the turn ran on, not the picker's.
        if let Some(model) = model.as_ref().filter(|_| *usage_limit) {
            let failed = Failed {
                model: model.clone(),
                ..Failed::default()
            };
            let mut card = Card::new(Kind::Limit, failed, prompt);
            card.by = self.last_author;
            card.limit = true;
            card.files = self.last_files;
            card.read(ctx);
            v.card = Some(card);
        }
    }

    /// A press on the card of the turn at entry `i`.
    pub(super) fn card_press(&mut self, i: usize, press: &Press, ctx: &AreaCtx<'_>, now: f64) {
        let (busy, paused, seq) = (self.busy(), self.composer.is_paused(), self.seq);
        let Some(card) = self.turns.get_mut(&i).and_then(|v| v.card.as_mut()) else {
            return;
        };
        match press {
            Press::Restart => {
                if let Some(v) = self.turns.get_mut(&i) {
                    v.hud.restart(ctx, now);
                }
            }
            Press::Providers => {
                ctx.open(AreaId::Providers);
                ctx.raise(ShellEvent::of(ShowProviders(Screen::Hub)));
            }
            Press::Pick => {
                ctx.open(AreaId::Providers);
                ctx.raise(ShellEvent::of(ShowModels));
            }
            Press::Refresh => {
                // The restart would end a running turn.
                if busy || paused {
                    ctx.toast(still_running("Nothing was refreshed."));
                    return;
                }
                card.refreshing = true;
                ctx.toast(
                    ToastOpts::new(
                        "Refreshing models\u{2026}",
                        "Restarting omp to re-read your providers. Your next turn will pick up the new list.",
                    )
                    .timeout(4000.0),
                );
                ask(
                    &card.inbox,
                    ctx,
                    EngineCall::post("/api/config/refresh", "{}"),
                    Reply::Refreshed,
                );
            }
            Press::Switch(value) => {
                if card.spent {
                    return;
                }
                if busy || paused {
                    ctx.toast(still_running("The model was not switched."));
                    return;
                }
                card.spent = true;
                card.owed = Owed::Resend;
                let body = json!({ "configId": "model", "value": value }).to_string();
                let value = value.clone();
                ask(
                    &card.inbox,
                    ctx,
                    EngineCall::post("/api/setConfig", body),
                    move |d| Reply::Switched(d, value, seq),
                );
            }
            Press::Account => {
                let Some(o) = card.offer.clone().filter(|_| !card.spent) else {
                    return;
                };
                if busy || paused {
                    ctx.toast(
                        ToastOpts::new(
                            "A turn is still running",
                            format!(
                                "Wait for it to finish, or stop it, then continue on {}. The account was not switched.",
                                o.to_name
                            ),
                        )
                        .tone(ToastTone::Warn)
                        .timeout(6000.0),
                    );
                    return;
                }
                card.spent = true;
                card.owed = Owed::Resend;
                let body = json!({ "providerId": o.provider_id, "accountId": o.to_id }).to_string();
                ask(
                    &card.inbox,
                    ctx,
                    EngineCall::post("/api/accounts/switch", body),
                    move |d| Reply::Account(d, seq),
                );
            }
            Press::SendNow => {
                if matches!(card.kind, Kind::Standby(_)) {
                    self.standby_resend(i, ctx, now);
                }
            }
        }
    }

    fn standby_resend(&mut self, i: usize, ctx: &AreaCtx<'_>, now: f64) {
        let sent = self.resend(i, ctx, now);
        if matches!(sent, Sent::Busy | Sent::Draft) {
            return;
        }
        let Some(Card {
            kind: Kind::Standby(s),
            prompt,
            ..
        }) = self.turns.get_mut(&i).and_then(|v| v.card.as_mut())
        else {
            return;
        };
        if sent == Sent::Yes {
            self.cards.resent = Some((prompt.clone(), s.attempts + 1));
            s.sent();
        } else {
            s.stop();
        }
    }

    /// Lands the cards' replies and runs the stand-by verdicts; drawn or not.
    pub(super) fn tick_cards(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        let mut turns: Vec<usize> = self
            .turns
            .iter()
            .filter(|(_, v)| v.card.is_some())
            .map(|(&i, _)| i)
            .collect();
        turns.sort_unstable();
        for i in turns {
            self.tick_card(i, ctx, now);
        }
        self.tick_held(ctx, now);
        self.tick_left(ctx);
    }

    fn tick_card(&mut self, i: usize, ctx: &AreaCtx<'_>, now: f64) {
        let Some(card) = self.turns.get_mut(&i).and_then(|v| v.card.as_mut()) else {
            return;
        };
        let replies =
            std::mem::take(&mut *card.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let mut again = None;
        for r in replies {
            match r {
                Reply::Config(Some(d)) => card.models = Some(ModelConfig::from_json(&d)),
                Reply::Auth(Some(d)) => card.auth = Some(AuthStatus::from_json(&d)),
                Reply::Locals(Some(d)) => card.locals = locals_of(&d),
                Reply::Config(None) | Reply::Auth(None) | Reply::Locals(None) => {}
                Reply::Offer(o) => card.offer = o,
                Reply::Accounts(d) => card.accounts = d,
                Reply::Refreshed(d) => {
                    card.refreshing = false;
                    if d.is_some() {
                        ctx.raise(ShellEvent::of(ModelsRefreshed));
                        card.read(ctx);
                    } else {
                        ctx.toast(
                            ToastOpts::new(
                                "Couldn't refresh providers",
                                "The engine did not answer. Try again, or restart LUCID.",
                            )
                            .tone(ToastTone::Warn)
                            .timeout(6000.0),
                        );
                    }
                }
                Reply::Switched(d, value, seq) => {
                    let resend = std::mem::take(&mut card.owed) == Owed::Resend;
                    if d.is_some_and(|d| ModelConfig::from_json(&d).current == value) {
                        ctx.raise(ShellEvent::of(ModelsRefreshed));
                        again = resend.then_some(seq);
                    } else {
                        card.spent = false;
                        ctx.toast(
                            ToastOpts::new(
                                "Couldn't confirm Model",
                                "The backend didn't acknowledge the change - it may not have applied. Try again if new turns don't use it.",
                            )
                            .tone(ToastTone::Warn)
                            .timeout(4200.0),
                        );
                    }
                }
                Reply::Account(Some(_), seq) => {
                    let resend = std::mem::take(&mut card.owed) == Owed::Resend;
                    ctx.raise(ShellEvent::of(ProvidersChanged::Known));
                    ctx.raise(ShellEvent::of(ModelsRefreshed));
                    again = resend.then_some(seq);
                }
                Reply::Account(None, _) => {
                    card.owed = Owed::Nothing;
                    card.spent = false;
                    ctx.toast(
                        ToastOpts::new(
                            "The account did not switch",
                            "The engine did not confirm the switch. Try again, or switch in Settings > Providers.",
                        )
                        .tone(ToastTone::Warn)
                        .timeout(6000.0),
                    );
                }
            }
        }
        card.ask_offer(ctx);
        card.name_account();
        let verdict = match &mut card.kind {
            Kind::Standby(s) => s.tick(&ctx.net(), OS, now * 1000.0),
            _ => None,
        };
        // A press answered late sends nothing once another turn ran.
        if again == Some(self.seq) && self.resend(i, ctx, now) == Sent::Draft {
            ctx.toast(
                ToastOpts::new(
                    "Switched",
                    "Your draft is unchanged. Send your message again when you are ready.",
                )
                .timeout(6000.0),
            );
        }
        match verdict {
            Some(StandbyEvent::Resend) => self.standby_resend(i, ctx, now),
            Some(StandbyEvent::GiveUp) => self.give_up(i, ctx),
            None => {}
        }
    }

    /// The stand-by budget is spent: the engine card for a start that never happened, else the
    /// model card.
    fn give_up(&mut self, i: usize, ctx: &AreaCtx<'_>) {
        let Some(card) = self.turns.get_mut(&i).and_then(|v| v.card.as_mut()) else {
            return;
        };
        let Kind::Standby(s) = &card.kind else {
            return;
        };
        if s.cause == FailureCause::Starting {
            card.kind = Kind::Startup;
        } else {
            card.kind = Kind::Silent;
            card.read(ctx);
        }
    }

    /// Holds a prompt that cannot leave because the network is gone; true when it did.
    pub(super) fn hold_offline(
        &mut self,
        text: &str,
        wire: &str,
        ctx: &AreaCtx<'_>,
        now: f64,
    ) -> bool {
        let offline = effective_state(ctx.net().view.as_ref(), OS) == NetState::Offline;
        if !offline || !ctx.engine().is_running() {
            return false;
        }
        let out = self.composer.take_outgoing();
        // They leave the box with it: a newer draft has its own.
        let ids: Vec<String> = out.files.iter().map(|f| f.id.clone()).collect();
        self.composer.tray_mut().settle(&ids, true);
        self.stop_waiting_cards(text);
        let by = match self.guest_of(&guest_key(text, &out.staged)) {
            Some(_) => Author::Guest,
            None => Author::User,
        };
        let pictures = out.staged.iter().map(|a| a.data_url.clone());
        self.cards.held.push(Held {
            text: text.to_owned(),
            by,
            pictures: pictures.map(SentImage::new).collect(),
            files: out.files.clone(),
            wire: wire.to_owned(),
            out: Some(out),
            card: StandbyCard::new(FailureCause::Network, None, 0, now * 1000.0).offline_hold(),
        });
        true
    }

    fn tick_held(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        for n in 0..self.cards.held.len() {
            let held = &mut self.cards.held[n];
            let verdict = held.card.tick(&ctx.net(), OS, now * 1000.0);
            if verdict == Some(StandbyEvent::Resend) {
                self.send_held(n, ctx, now);
            }
        }
        // A sent prompt is in the thread now.
        self.cards
            .held
            .retain(|h| h.card.phase() != StandbyPhase::Sent);
    }

    /// Sends held prompt `n` once the composer is free and the link is up.
    fn send_held(&mut self, n: usize, ctx: &AreaCtx<'_>, now: f64) {
        let offline = effective_state(ctx.net().view.as_ref(), OS) == NetState::Offline;
        if offline || self.busy() || self.composer.is_paused() {
            return;
        }
        if self
            .cards
            .held
            .get(n)
            .is_none_or(|h| self.waits_for_share(h.by))
        {
            return;
        }
        let held = &mut self.cards.held[n];
        let Some(out) = held.out.take() else {
            return;
        };
        let (text, wire) = (held.text.clone(), held.wire.clone());
        held.card.sent();
        // On the bar until the engine took them, as with any send.
        self.composer.tray_mut().restore_sending(&out.files);
        self.send_out(text, wire, out, None, ctx, now);
    }

    /// The held prompts and their cards, after the thread.
    pub(super) fn held_ui(
        cards: &mut Cards,
        asker: &str,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
    ) -> Option<HeldPress> {
        let l = look(ui.ctx());
        let mut press = None;
        for (n, h) in cards.held.iter_mut().enumerate() {
            ui.add_space(THREAD_GAP);
            ui.push_id(("chat-held", n), |ui| {
                // As a sent prompt reads, with its card under it.
                message(ui, Speaker::User, asker, |ui| {
                    if !h.text.is_empty() {
                        PROSE.label(ui, &h.text, l.txt);
                    }
                    sent_images_ui(ui, &mut h.pictures);
                    if !h.files.is_empty() {
                        ui.add_space(8.0);
                        sent_files_ui(ui, &h.files, limits::RETENTION_DAYS);
                    }
                });
                ui.add_space(THREAD_GAP);
                message(ui, Speaker::Agent, "LucidAgent", |ui| {
                    let net = ctx.net();
                    let was = h.card.phase();
                    let got = h.card.ui(ui, ctx.palette(), net.view.as_ref(), OS);
                    if got == Some(StandbyEvent::Resend) {
                        press = Some(HeldPress::Send(n));
                    }
                    if was == StandbyPhase::Waiting && h.card.phase() == StandbyPhase::Stopped {
                        press = Some(HeldPress::Stop(n));
                    }
                });
            });
        }
        press
    }

    pub(super) fn held_press(&mut self, press: HeldPress, ctx: &AreaCtx<'_>, now: f64) {
        match press {
            HeldPress::Send(n) => self.send_held(n, ctx, now),
            // "Stopped waiting": plain words stay in the thread. Pictures and files are the user's
            // again, with the words they belong to, and only he sends them.
            HeldPress::Stop(n) => {
                let Some(held) = self.cards.held.get_mut(n) else {
                    return;
                };
                held.card.stop();
                if let Some(out) = held.out.take().filter(|out| !is_bare(out)) {
                    let text = self.cards.held.remove(n).text;
                    let behind = self.put_back(next_turn(text, out.staged, out.files));
                    self.from_before.extend(behind);
                }
            }
        }
    }

    /// The thread starts over: its cards go, and a prompt still held returns to the user rather
    /// than leaving in another thread. Call before the turns are cleared.
    pub(super) fn drop_cards(&mut self) {
        let mut cards = std::mem::take(&mut self.cards);
        // An account switch that was pressed still has to be heard of.
        for card in self.turns.values().filter_map(|v| v.card.as_ref()) {
            if card.owed != Owed::Nothing {
                cards.left.push(Arc::clone(&card.inbox));
            }
        }
        self.cards.left = std::mem::take(&mut cards.left);
        for held in cards.held.into_iter().rev() {
            // Without `out` it was stopped or sent.
            if let Some(out) = held.out {
                self.put_back(next_turn(held.text, out.staged, out.files));
            }
        }
    }

    /// The account switches whose thread is gone: the model list and the picker hear of them.
    fn tick_left(&mut self, ctx: &AreaCtx<'_>) {
        self.cards.left.retain(|inbox| {
            let replies =
                std::mem::take(&mut *inbox.lock().unwrap_or_else(PoisonError::into_inner));
            let answered = !replies.is_empty();
            if replies
                .iter()
                .any(|r| matches!(r, Reply::Account(Some(_), _)))
            {
                ctx.raise(ShellEvent::of(ProvidersChanged::Known));
                ctx.raise(ShellEvent::of(ModelsRefreshed));
            }
            !answered
        });
    }
}

/// Whether a prompt is its words alone.
fn is_bare(out: &Outgoing) -> bool {
    out.staged.is_empty() && out.files.is_empty()
}

/// A press on a held prompt's card.
#[derive(Debug, Clone, Copy)]
pub(super) enum HeldPress {
    Send(usize),
    Stop(usize),
}

fn still_running(tail: &str) -> ToastOpts {
    ToastOpts::new(
        "A turn is still running",
        format!("Wait for it to finish, or stop it. {tail}"),
    )
    .tone(ToastTone::Warn)
    .timeout(6000.0)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::Press;
    use crate::areas::chat::ChatArea;
    use crate::areas::chat::composer::attachments::accept_attachment;
    use crate::areas::chat::parts::guest::GuestPrompt;
    use crate::areas::chat::parts::retry_released::{BlockReleased, ReleaseAsked};
    use crate::areas::settings::security::net_status::{NetView, Readiness};
    use crate::areas::{
        Area, AreaCtx, Engine, EngineCall, EngineReply, EngineStream, Requests, ShellEvent,
        StreamCall,
    };
    use crate::shell::AtRisk;

    /// As [`Turns`], and no call is ever answered.
    #[derive(Debug, Default)]
    struct Silent(Turns);

    impl Engine for Silent {
        fn call(&self, _: EngineCall, _: EngineReply) {}

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, call: StreamCall) -> EngineStream {
            self.0.stream(call)
        }
    }

    const SWITCHED: &str =
        r#"{"ok":true,"data":[{"id":"model","currentValue":"b/two","options":[]}]}"#;

    /// Who each turn was sent for, and with what words. The first turn gets no response.
    #[derive(Debug, Default)]
    struct Turns(RefCell<Vec<(Option<String>, String)>>);

    impl Engine for Turns {
        fn call(&self, call: EngineCall, reply: EngineReply) {
            if call.path == "/api/setConfig" {
                reply(Ok(SWITCHED.to_owned()));
            }
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, call: StreamCall) -> EngineStream {
            let StreamCall::Send(p) = call else {
                panic!("not scripted");
            };
            let first = self.0.borrow().is_empty();
            self.0.borrow_mut().push((p.from, p.text));
            let (stream, sink) = EngineStream::new();
            if first {
                sink.push(lucid_api::ChatEvent::from_value(
                    serde_json::json!({ "type": "no-response", "model": "a/one" }),
                ));
            }
            sink.push(lucid_api::ChatEvent::Done {
                text: None,
                model: None,
                usage_limit: None,
                provider_status: None,
            });
            stream
        }
    }

    #[test]
    fn a_prompt_sent_again_keeps_who_wrote_it() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        let prompt = ShellEvent::of(GuestPrompt {
            from: "Ana".into(),
            text: "/tidy it".into(),
            images: Vec::new(),
        });
        Area::on_event(&mut chat, &prompt, &ctx);
        for _ in 0..3 {
            chat.background(&ctx);
        }
        let turn = *chat.turns.keys().next().expect("a turn");
        chat.card_press(turn, &Press::Switch("b/two".into()), &ctx, 1.0);
        chat.background(&ctx);
        let sent = engine.0.borrow();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[1], sent[0]);
        assert_eq!(sent[1].0.as_deref(), Some("Ana"));
    }

    fn guest(chat: &mut ChatArea, ctx: &AreaCtx<'_>, text: &str) {
        let prompt = ShellEvent::of(GuestPrompt {
            from: "Ana".into(),
            text: text.into(),
            images: Vec::new(),
        });
        Area::on_event(chat, &prompt, ctx);
        for _ in 0..3 {
            chat.background(ctx);
        }
    }

    #[test]
    fn a_released_block_keeps_who_wrote_the_prompt() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        guest(&mut chat, &ctx, "clean up");
        Area::on_event(&mut chat, &ShellEvent::of(ReleaseAsked), &ctx);
        Area::on_event(
            &mut chat,
            &ShellEvent::of(BlockReleased {
                tool: "bash".into(),
            }),
            &ctx,
        );
        let sent = engine.0.borrow();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[1].0.as_deref(), Some("Ana"));
    }

    fn picture(chat: &mut ChatArea) {
        let a = accept_attachment(&[], "data:image/png;base64,iVBORw0KGgo=", "img_1", None)
            .expect("a picture");
        chat.composer.put_back_images(vec![a]);
    }

    fn link(q: &Requests, (state, stable): (&str, bool)) {
        let view = NetView::from_json(&serde_json::json!({ "state": state, "stable": stable }));
        q.set_net(
            view.as_ref(),
            Readiness {
                engine: true,
                network: stable,
                models: true,
                settings: true,
            },
        );
    }

    #[test]
    fn a_turn_with_a_picture_is_not_sent_again_without_it() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        picture(&mut chat);
        chat.send("what is in this".into(), &ctx, 0.0);
        chat.background(&ctx);
        let turn = *chat.turns.keys().next().expect("a turn");
        chat.card_press(turn, &Press::Switch("b/two".into()), &ctx, 1.0);
        chat.background(&ctx);
        assert_eq!(engine.0.borrow().len(), 1);
        assert_eq!(chat.composer.text(), "what is in this");
        assert!(q.take_toasts().iter().any(|t| t.title == "Not sent again"));
    }

    #[test]
    fn a_message_a_running_turn_did_not_take_is_in_the_box_again() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        picture(&mut chat);
        chat.send("look at this".into(), &ctx, 0.0);
        assert!(!chat.composer.has_draft());
        let returned = r#"{"type":"note","text":"text only","returned":true}"#;
        let returned = crate::areas::chat::ChatEvent::parse(returned).expect("an event");
        ChatArea::on_event(&mut chat, &returned, &ctx, 1.0);
        assert_eq!(chat.composer.text(), "look at this");
        assert_eq!(chat.composer.take_outgoing().images.len(), 1);
    }

    #[test]
    fn a_turn_of_pictures_only_says_why_it_is_not_sent_again() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        picture(&mut chat);
        chat.send(String::new(), &ctx, 0.0);
        chat.background(&ctx);
        let turn = *chat.turns.keys().next().expect("a turn");
        chat.card_press(turn, &Press::Switch("b/two".into()), &ctx, 1.0);
        chat.background(&ctx);
        assert_eq!(engine.0.borrow().len(), 1);
        assert!(q.take_toasts().iter().any(|t| t.title == "Not sent again"));
    }

    #[test]
    fn a_held_prompt_and_its_picture_come_back_together() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        link(&q, ("offline", false));
        picture(&mut chat);
        chat.send("look at this".into(), &ctx, 0.0);
        assert!(!chat.composer.has_draft(), "held with its picture");
        Area::on_event(&mut chat, &ShellEvent::SessionReset, &ctx);
        assert_eq!(chat.composer.text(), "look at this");
        assert_eq!(chat.staged().len(), 0);
        assert_eq!(chat.composer.take_outgoing().images.len(), 1);
    }

    #[test]
    fn a_guests_pictures_that_were_refused_are_still_the_guests() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        let prompt = ShellEvent::of(GuestPrompt {
            from: "Ana".into(),
            text: String::new(),
            images: vec!["data:image/png;base64,iVBORw0KGgo=".into()],
        });
        Area::on_event(&mut chat, &prompt, &ctx);
        for _ in 0..3 {
            chat.background(&ctx);
        }
        // As a refused send does it: the pictures land on the user's strip.
        let back = accept_attachment(&[], "data:image/png;base64,iVBORw0KGgo=", "img_9", None)
            .expect("a picture");
        chat.composer.put_back_images(vec![back]);
        chat.send(String::new(), &ctx, 0.0);
        let sent = engine.0.borrow();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[1].0.as_deref(), Some("Ana"));
    }

    #[test]
    fn a_guests_prompt_held_offline_is_still_the_guests_when_it_goes() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        guest(&mut chat, &ctx, "look at it");
        link(&q, ("offline", false));
        chat.send("look at it".into(), &ctx, 0.0);
        assert_eq!(engine.0.borrow().len(), 1, "held");
        link(&q, ("online", true));
        chat.background(&ctx);
        let sent = engine.0.borrow();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[1].0.as_deref(), Some("Ana"));
    }

    #[test]
    fn closing_would_lose_a_held_prompt_and_a_resend_that_waits() {
        let engine = Turns::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        chat.send("first".into(), &ctx, 0.0);
        chat.background(&ctx);
        assert!(
            Area::at_risk(&chat).is_empty(),
            "a card alone loses nothing"
        );
        link(&q, ("offline", false));
        chat.send("from the train".into(), &ctx, 0.0);
        assert_eq!(Area::at_risk(&chat), [AtRisk::Held]);
        link(&q, ("online", true));
        chat.background(&ctx);
        chat.background(&ctx);
        assert!(Area::at_risk(&chat).is_empty(), "it went out");
    }

    #[test]
    fn closing_would_lose_a_prompt_that_waits_on_a_switch_or_the_link() {
        let engine = Silent::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
        let mut chat = ChatArea::default();
        chat.send("first".into(), &ctx, 0.0);
        chat.background(&ctx);
        let turn = *chat.turns.keys().next().expect("a turn");
        chat.card_press(turn, &Press::Switch("b/two".into()), &ctx, 1.0);
        assert_eq!(Area::at_risk(&chat), [AtRisk::Resend]);
    }
}
