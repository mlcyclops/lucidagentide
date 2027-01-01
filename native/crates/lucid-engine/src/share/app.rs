// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The app's side of a hosted share (`collabManager` of `desktop/dev.ts`): what the protocol of `lucid-relay-client`
//! asks about the session, the policy and the relay, and what a guest may reach. A guest's prompt, abort and picks wait
//! at the [`Desk`] for the window, which runs them through its own composer, so the scan gate and the approvals apply.
//! What only the TypeScript engine knows or can do goes there through `/internal/share/*`; without an answer the
//! posture is unknown (the strictest), nothing is replayed and nothing is done.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_policy::managed_config::{Policy, managed_policy_now};
use lucid_relay_client::crypto::ShareKey;
use lucid_relay_client::frames::{
    Access, AnswerScope, CollabOptions, Frame, HostFrame, Participant, Posture, SessionHeader,
    SttSource,
};
use lucid_relay_client::host::{GuestPrompt, HostHooks, ParticipantChange};
use lucid_relay_client::manager::{Ended, RoomSetup, ShareApp, ShareStatus, ShareTransport};
use lucid_relay_client::relay_client::{CollabSocket, CollabSocketOptions};
use lucid_relay_client::relay_policy::{
    HostingPolicy, RelayTarget, is_hosted_relay, token_transport_ok,
};
use lucid_relay_client::relay_token_cache::RelayTokenCache;
use lucid_relay_client::turn_journal::TranscriptTurn;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::time::timeout;

use super::host::Cmd;
use super::socket::{self, Bell, Wake};
use super::{
    configured_relay, display_name, managed_sections, relay_served, serving_base, utf16_prefix,
};
use crate::internal::InternalCalls;
use crate::local::Asker;
use crate::settings::SettingsGroup;

/// For an answer of the TypeScript engine that a guest waits for.
const ENGINE_WAIT: Duration = Duration::from_secs(10);
/// How long what the engine said about the session counts for the posture.
const CONTEXT_FOR: Duration = Duration::from_millis(250);
/// The largest answer with the session's context, and with a lane's turns.
const CONTEXT_MAX: usize = 4 * 1024 * 1024;
const LANE_MAX: usize = 32 * 1024 * 1024;
/// Longest author label the chat route takes.
const LABEL_UNITS: usize = 48;
/// The phone page of the hosted relay.
const HOSTED_PWA: &str = "https://lucid-agent.web.app/remote";

/// What guests asked for, until the window takes it.
#[derive(Debug, Default)]
pub(super) struct Inbox {
    /// Counts the shares, so nothing of an ended one arrives later.
    pub(super) share: u64,
    pub(super) prompt: Option<Value>,
    pub(super) abort: bool,
    pub(super) model: Option<Value>,
    pub(super) workspace: Option<Value>,
}

impl Inbox {
    /// A fresh one, for the next share or after the last.
    pub(super) fn clear(&mut self) {
        *self = Self {
            share: self.share + 1,
            ..Self::default()
        };
    }

    /// The answer of `guest-inbox`; what was taken is gone.
    pub(super) fn take(&mut self) -> Value {
        json!({
            "prompt": self.prompt.take(),
            "abort": std::mem::take(&mut self.abort),
            "model": self.model.take(),
            "workspace": self.workspace.take(),
        })
    }
}

/// What the routes and the thread of the share both touch.
#[derive(Debug, Default)]
pub(super) struct Desk {
    inbox: Mutex<Inbox>,
    /// Whether guests may drive the running share.
    pub(super) editing: AtomicBool,
}

impl Desk {
    pub(super) fn inbox(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the TypeScript engine says about the session (`/internal/share/context`).
struct Context {
    session: Value,
    posture: Posture,
    options: Option<CollabOptions>,
    /// The folder behind each workspace id of `options`.
    paths: HashMap<String, String>,
}

impl Context {
    /// `None` without a posture: what is unknown is not taken as off.
    fn read(data: &Value) -> Option<Self> {
        let posture = &data["posture"];
        let options = json!({ "t": "options", "options": data["options"] });
        let options = match Frame::from_json(&options) {
            Some(Frame::Host(HostFrame::Options(options))) => Some(options),
            _ => None,
        };
        let paths = data["workspacePaths"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, path)| Some((id.clone(), path.as_str()?.to_owned())))
            .collect();
        Some(Self {
            session: data["session"].clone(),
            posture: Posture {
                cui: posture["cui"].as_bool()?,
                lockdown: posture["lockdown"].as_bool()?,
            },
            options,
            paths,
        })
    }
}

/// The app of one share thread.
pub(super) struct Inner {
    pub(super) calls: InternalCalls,
    pub(super) runtime: Handle,
    pub(super) settings: Arc<SettingsGroup>,
    pub(super) asker: Arc<Asker>,
    pub(super) desk: Arc<Desk>,
    /// To the thread itself.
    pub(super) ask: Sender<Cmd>,
    /// What the sockets ring.
    pub(super) bell: Wake,
    /// The address of this device's relay, when the running share is on it.
    pub(super) embedded: RefCell<Option<String>>,
    /// A look at what this device serves is on its way.
    pub(super) looking: Cell<bool>,
    /// The favorite models of the window that started the share.
    pub(super) favorites: RefCell<Vec<String>>,
    context: RefCell<Option<(Instant, Rc<Context>)>>,
    /// The folders offered to guests, by id.
    offered: RefCell<HashMap<String, String>>,
    pub(super) token: Rc<RefCell<RelayTokenCache>>,
    /// Why the relay check last ended a share; shown until the next start.
    pub(super) ended: RefCell<Option<String>>,
    /// The room of the running share, for the audit.
    pub(super) room: RefCell<String>,
    /// Counts starts and stops, for the taps.
    pub(super) shares: Cell<u64>,
}

impl Inner {
    pub(super) fn new(
        calls: InternalCalls,
        runtime: Handle,
        settings: Arc<SettingsGroup>,
        asker: Arc<Asker>,
        desk: Arc<Desk>,
        ask: Sender<Cmd>,
    ) -> Self {
        let rung = Mutex::new(ask.clone());
        let bell = Bell::new(move || {
            let ask = rung.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = ask.send(Cmd::Wake);
        });
        Self {
            bell,
            embedded: RefCell::default(),
            looking: Cell::new(false),
            calls,
            runtime,
            settings,
            asker,
            desk,
            ask,
            favorites: RefCell::default(),
            context: RefCell::default(),
            offered: RefCell::default(),
            token: Rc::new(RefCell::new(RelayTokenCache::new(None, None))),
            ended: RefCell::default(),
            room: RefCell::default(),
            shares: Cell::new(0),
        }
    }

    /// Looks, off the thread, whether this device still serves the relay of the running share. False when there is
    /// nothing to look at or a look is on its way.
    pub(super) fn look(&self) -> bool {
        if self.embedded.borrow().is_none() || self.looking.replace(true) {
            return false;
        }
        let (asker, ask, share) = (Arc::clone(&self.asker), self.ask.clone(), self.shares.get());
        self.runtime.spawn_blocking(move || {
            let _ = ask.send(Cmd::Serving(share, relay_served(&asker)));
        });
        true
    }

    /// Asks `/internal/share/{what}`; `None` without an answer.
    pub(super) fn engine(&self, what: &str, body: &Value, max: usize) -> Option<Value> {
        self.runtime
            .block_on(async { timeout(ENGINE_WAIT, self.calls.share_ask(what, body, max)).await })
            .ok()?
            .inspect_err(|e| crate::log::log(format_args!("share: {what}: {e}")))
            .ok()?
    }

    /// Puts what happened to the share or a guest into the audit.
    pub(super) fn audit(&self, action: &str, meta: &Value) {
        let recorded = self.runtime.block_on(async {
            // The record is sent by a task of its own: to stop waiting does not lose it.
            timeout(ENGINE_WAIT, self.calls.share_audit(action, meta)).await
        });
        match recorded {
            Ok(Ok(())) => {}
            Ok(Err(e)) => crate::log::log(format_args!("share: the audit of {action} failed: {e}")),
            Err(_) => crate::log::log(format_args!("share: the audit of {action} is not done yet")),
        }
    }

    /// The session as it is no longer than `old` ago.
    fn context(&self, old: Duration) -> Option<Rc<Context>> {
        let kept = (self.context.borrow().as_ref())
            .filter(|(at, _)| at.elapsed() < old)
            .map(|(_, context)| Rc::clone(context));
        if kept.is_some() {
            return kept;
        }
        let body = json!({ "favModels": *self.favorites.borrow() });
        let data = self.engine("context", &body, CONTEXT_MAX)?;
        let context = Rc::new(Context::read(&data)?);
        *self.context.borrow_mut() = Some((Instant::now(), Rc::clone(&context)));
        Some(context)
    }

    fn act(&self, act: &Value) -> Option<Value> {
        self.engine("act", act, CONTEXT_MAX)
    }

    /// Puts a guest's prompt at the desk, unless its share has ended.
    fn stage(desk: &Desk, share: u64, prompt: Value) {
        let mut inbox = desk.inbox();
        if inbox.share == share {
            inbox.prompt = Some(prompt);
        }
    }
}

/// The prompt as the window takes it; `None` when there is nothing in it. The author's label keeps the note on where the
/// words were transcribed.
fn staged(text: &str, images: &[String], from: &str, source: Option<SttSource>) -> Option<Value> {
    if text.trim().is_empty() && images.is_empty() {
        return None;
    }
    let mark = match source {
        Some(SttSource::DeviceLocal) => " (voice: on-device)",
        Some(SttSource::DeviceCloud) => " (voice: vendor cloud)",
        Some(SttSource::Host) | None => "",
    };
    let from = if mark.is_empty() {
        from.to_owned()
    } else {
        format!("{}{mark}", utf16_prefix(from, LABEL_UNITS - mark.len()))
    };
    let mut prompt = json!({ "text": utf16_prefix(text, 20_000), "from": from });
    if !images.is_empty() {
        prompt["images"] = images.iter().take(6).cloned().collect();
    }
    if let Some(source) = source {
        prompt["sttSource"] = source.as_str().into();
    }
    Some(prompt)
}

pub(super) struct Hooks(pub(super) Rc<Inner>);

impl HostHooks for Hooks {
    fn guest_prompt(&self, prompt: GuestPrompt, guest: &Participant) {
        let app = &self.0;
        let share = app.desk.inbox().share;
        let GuestPrompt {
            text,
            images,
            audio,
            stt_source,
        } = prompt;
        let Some(audio) = audio else {
            if let Some(prompt) = staged(&text, &images, &guest.name, stt_source) {
                Inner::stage(&app.desk, share, prompt);
            }
            return;
        };
        // A slow transcription must not hold up the relay.
        let (calls, desk) = (app.calls.clone(), Arc::clone(&app.desk));
        let from = guest.name.clone();
        app.runtime.spawn(async move {
            let clip = json!({ "data": audio.b64, "mime": audio.mime });
            let answer = calls.share_ask("transcribe", &clip, CONTEXT_MAX).await;
            let words = answer.ok().flatten();
            let words = words.as_ref().and_then(|a| a["text"].as_str());
            let words = words.unwrap_or_default().trim();
            let text = [text.trim(), words]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let source = if words.is_empty() {
                stt_source
            } else {
                Some(SttSource::Host)
            };
            if let Some(prompt) = staged(&text, &images, &from, source) {
                Inner::stage(&desk, share, prompt);
            }
        });
    }

    fn guest_abort(&self, _: &Participant) {
        self.0.desk.inbox().abort = true;
    }

    fn guest_set_model(&self, value: &str, guest: &Participant) {
        let pick = json!({ "value": utf16_prefix(value, 200), "from": guest.name });
        self.0.desk.inbox().model = Some(pick);
    }

    fn guest_set_workspace(&self, id: &str, guest: &Participant) {
        let path = self.0.offered.borrow().get(id).cloned();
        if let Some(path) = path {
            self.0.desk.inbox().workspace = Some(json!({ "path": path, "from": guest.name }));
        }
    }

    fn guest_fleet_prompt(&self, lane_id: &str, text: &str, _: &Participant) {
        self.0
            .act(&json!({ "action": "fleet-prompt", "laneId": lane_id, "text": text }));
    }

    fn guest_fleet_stop(&self, lane_id: &str, _: &Participant) {
        self.0
            .act(&json!({ "action": "fleet-stop", "laneId": lane_id }));
    }

    fn guest_fleet_answer(
        &self,
        lane_id: &str,
        ask_id: &str,
        allow: bool,
        scope: Option<AnswerScope>,
        guest: &Participant,
    ) -> Option<String> {
        let mut act = json!({
            "action": "fleet-answer",
            "laneId": lane_id,
            "askId": ask_id,
            "allow": allow,
            "guest": guest.name,
        });
        if let Some(scope) = scope {
            act["scope"] = match scope {
                AnswerScope::Once => "once".into(),
                AnswerScope::Session => "session".into(),
            };
        }
        match self.0.act(&act) {
            Some(answer) => answer["refused"].as_str().map(str::to_owned),
            None => Some("the host could not take the answer".to_owned()),
        }
    }

    fn guest_interject(&self, target: &str, text: &str, _: &Participant) {
        self.0
            .act(&json!({ "action": "interject", "target": target, "text": text }));
    }

    fn participant(&self, change: ParticipantChange, guest: &Participant) {
        let access = match guest.access {
            Access::View => "view",
            Access::Edit => "edit",
        };
        let meta = json!({
            "transport": "relay",
            "access": access,
            "roomId": *self.0.room.borrow(),
            "guest": guest.name,
        });
        let action = match change {
            ParticipantChange::Join => "guest_joined",
            ParticipantChange::Leave => "guest_left",
        };
        self.0.audit(action, &meta);
    }

    fn posture(&self) -> Option<Posture> {
        self.0.context(CONTEXT_FOR).map(|c| c.posture)
    }

    fn lane_transcript(&self, lane_id: &str) -> Vec<TranscriptTurn> {
        let Some(data) = self
            .0
            .engine("lane", &json!({ "laneId": lane_id }), LANE_MAX)
        else {
            return Vec::new();
        };
        let sync = json!({ "t": "lane-sync", "lane": lane_id, "transcript": data["turns"] });
        match Frame::from_json(&sync) {
            Some(Frame::Host(HostFrame::LaneSync { transcript, .. })) => transcript,
            _ => Vec::new(),
        }
    }
}

pub(super) struct App(pub(super) Rc<Inner>);

impl App {
    /// The managed policy on hosting, as it is now.
    pub(super) fn hosting_policy() -> HostingPolicy {
        match managed_policy_now().policy {
            Policy::Unmanaged => HostingPolicy::unmanaged(),
            Policy::Managed(_) => HostingPolicy::from_config(&managed_sections()),
            Policy::Unusable { .. } => HostingPolicy::unreadable(),
        }
    }
}

impl ShareApp for App {
    fn relay(&self) -> Option<RelayTarget> {
        let env = |name: &str| {
            let value = std::env::var(name).unwrap_or_default();
            Some(value.trim().to_owned()).filter(|v| !v.is_empty())
        };
        let pwa = env("LUCID_REMOTE_PWA_BASE");
        if let Some(own) = serving_base(&self.0.asker) {
            let origin = own.trim_start_matches("ws://").to_owned();
            return Some(RelayTarget {
                ws_base: format!("ws://{origin}"),
                http_base: format!("http://{origin}"),
                label: "this device (embedded relay)".to_owned(),
                source: "embedded".to_owned(),
                pwa_base: pwa,
                gated: false,
            });
        }
        let values = self.0.settings.stored().ok()?;
        let relay = configured_relay(&values)?;
        let hosted = is_hosted_relay(&relay.ws_base);
        let pwa = pwa.or_else(|| hosted.then(|| HOSTED_PWA.to_owned()));
        // The token goes over wss, or over plain ws only to this machine, whatever turned it on.
        let gated = env("LUCID_RELAY_GATED").map_or(pwa.is_some() || hosted, |v| {
            v == "1" || v.eq_ignore_ascii_case("true")
        }) && token_transport_ok(&relay.ws_base);
        Some(RelayTarget {
            source: if hosted {
                "lucid".to_owned()
            } else {
                relay.source.to_owned()
            },
            ws_base: relay.ws_base,
            http_base: relay.http_base,
            label: relay.label,
            pwa_base: pwa,
            gated,
        })
    }

    fn serving(&self) -> Option<String> {
        serving_base(&self.0.asker)
    }

    fn policy(&self) -> HostingPolicy {
        Self::hosting_policy()
    }

    fn session(&self) -> SessionHeader {
        let context = self.0.context(CONTEXT_FOR);
        let said = |key: &str, or: &str| {
            let session = context.as_ref().map(|c| &c.session[key]);
            session.and_then(Value::as_str).unwrap_or(or).to_owned()
        };
        let mut host_name = said("hostName", "");
        if host_name.is_empty() {
            let values = self.0.settings.stored().unwrap_or_default();
            host_name = display_name(&values);
        }
        SessionHeader {
            session_id: said("sessionId", "local"),
            title: said("title", "LUCID session"),
            model: said("model", "model"),
            host_name,
            started_at: 0.0,
        }
    }

    fn transport(&self, room: RoomSetup) -> Result<Rc<dyn ShareTransport>, String> {
        let factory = socket::factory(self.0.runtime.clone(), Arc::clone(&self.0.bell));
        let mut opts = CollabSocketOptions::<ShareKey>::new(room.url, room.key, factory);
        if room.sends_token {
            let token = Rc::clone(&self.0.token);
            opts.auth_token = Some(Box::new(move || token.borrow().get()));
        }
        Ok(Rc::new(CollabSocket::new(opts)))
    }

    fn now_ms(&self) -> f64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        // `Date.now()` is whole milliseconds.
        since.map_or(0.0, |d| (d.as_secs_f64() * 1000.0).floor())
    }

    fn hooks(&self) -> Rc<dyn HostHooks> {
        Rc::new(Hooks(Rc::clone(&self.0)))
    }

    fn options(&self) -> Option<CollabOptions> {
        let context = self.0.context(Duration::ZERO)?;
        (*self.0.offered.borrow_mut()).clone_from(&context.paths);
        context.options.clone()
    }

    fn relay_ended(&self, reason: &str, why: Ended, share: &ShareStatus) {
        let app = &self.0;
        *app.ended.borrow_mut() = Some(reason.to_owned());
        app.shares.set(app.shares.get() + 1);
        app.desk.inbox().clear();
        let mut meta = super::host::audited(share);
        meta["reason"] = match why {
            Ended::Unreachable => "relay_unreachable".into(),
            Ended::Refused => "relay_not_approved".into(),
        };
        app.audit("share_stopped", &meta);
    }
}
