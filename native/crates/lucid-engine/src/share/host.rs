// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `share-host`: the hosting routes of `/api/collab/*` in `desktop/dev.ts`. One thread owns the
//! [`CollabManager`] and with it the room, its key and the guests; it runs for as long as the program does. The
//! TypeScript engine still makes what a guest sees of the session, and hands it over as taps.

use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use hyper::StatusCode;
use lucid_policy::managed_config::{managed_locks, managed_policy_now};
use lucid_relay_client::frames::{Access, HostFrame};
use lucid_relay_client::manager::{CollabManager, ShareStatus, StartError};
use lucid_relay_client::relay_policy::{
    RelayPolicy, RelayTarget, authorize_relay_connect, authorize_relay_host, is_relay_ws_url,
};
use lucid_settings::change::Object;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::sleep;

use super::app::{App, Desk, Inner};
use super::{
    Served, as_kind, configured_relay, display_name, managed_sections, serving_base, text,
    utf16_prefix,
};
use crate::engine::EngineState;
use crate::internal::InternalCalls;
use crate::local::{Asked, Asker, Local, Outcome, body_json, js_string};
use crate::owners::OwnerTable;
use crate::settings::SettingsGroup;
use crate::settings_link::SettingsLink;
use crate::voice::Voice;

const GROUP: &str = "share-host";
/// Between two turns of the thread while a share runs, and without one.
const SHARING: Duration = Duration::from_millis(100);
const IDLE: Duration = Duration::from_secs(1);
/// For the thread to answer; a start asks the TypeScript engine on the way.
const ANSWER: Duration = Duration::from_mins(1);
/// How often the engine is told again how the share stands, for one that started anew.
const TELL_AGAIN: Duration = Duration::from_secs(5);
/// Between two looks at whether this device still serves the relay a share runs on.
const LOOK: Duration = Duration::from_secs(2);
/// The largest answer with taps: one tap larger than their usual bound comes alone.
const TAPS_MAX: usize = 32 * 1024 * 1024;
/// What the renderer may report of a direct share (`collab/collab_audit.ts`).
const AUDITED: [&str; 4] = [
    "share_started",
    "share_stopped",
    "guest_joined",
    "guest_left",
];

/// What the group asks of the thread.
pub(super) enum Cmd {
    /// The socket has something.
    Wake,
    Start {
        edit: bool,
        favorites: Vec<String>,
        done: SyncSender<Result<Value, String>>,
    },
    Stop(SyncSender<()>),
    Status(SyncSender<Value>),
    /// `true` when it was broadcast.
    Preview(Value, SyncSender<bool>),
    /// `true` when a token is kept now.
    Token(String, i64, SyncSender<bool>),
    /// A direct share started.
    ClearEnded,
    /// Taps of the share with this number.
    Taps(u64, Vec<Value>),
    /// What this device serves, looked up for the share with this number; `None` without an answer.
    Serving(u64, Option<Served>),
}

/// How the share stands, as the TypeScript engine is told, with the number of the share.
type Stands = (u64, Value);

/// The group `share-host`.
#[derive(Debug)]
pub struct ShareHost {
    link: SettingsLink,
    settings: Arc<SettingsGroup>,
    calls: InternalCalls,
    voice: Arc<Voice>,
    owners: watch::Receiver<OwnerTable>,
    asker: Arc<Asker>,
    desk: Arc<Desk>,
    /// Started at the first request that needs it.
    thread: OnceLock<Sender<Cmd>>,
}

impl ShareHost {
    /// Nothing shared.
    #[must_use]
    pub fn new(
        link: SettingsLink,
        settings: Arc<SettingsGroup>,
        calls: InternalCalls,
        voice: Arc<Voice>,
        owners: watch::Receiver<OwnerTable>,
    ) -> Self {
        Self {
            link,
            settings,
            calls,
            voice,
            owners,
            asker: Arc::default(),
            desk: Arc::default(),
            thread: OnceLock::new(),
        }
    }

    fn thread(&self) -> &Sender<Cmd> {
        self.thread.get_or_init(|| {
            let (ask, asked) = channel();
            let (stands, told) = watch::channel((0, Value::Null));
            let runtime = Handle::current();
            runtime.spawn(tell(self.calls.clone(), told.clone()));
            runtime.spawn(fetch(self.calls.clone(), told, ask.clone()));
            let thread = Thread {
                calls: self.calls.clone(),
                settings: Arc::clone(&self.settings),
                asker: Arc::clone(&self.asker),
                desk: Arc::clone(&self.desk),
                owners: self.owners.clone(),
                ask: ask.clone(),
                stands,
                runtime,
            };
            let spawned = std::thread::Builder::new()
                .name("share host".to_owned())
                .spawn(move || thread.run(&asked));
            if let Err(e) = spawned {
                crate::log::log(format_args!("share: no thread: {e}"));
            }
            ask
        })
    }

    /// What the thread answers; `None` when it does not.
    fn ask<T>(&self, ask: impl FnOnce(SyncSender<T>) -> Cmd) -> Option<T> {
        let (done, answered) = sync_channel(1);
        self.thread().send(ask(done)).ok()?;
        answered.recv_timeout(ANSWER).ok()
    }

    /// While guests may drive, dictation has to be ready for them.
    fn follow_voice(&self) {
        if !crate::voice::owned(&self.owners.borrow()) {
            return;
        }
        let desk = Arc::clone(&self.desk);
        self.voice.follow_share(move || {
            let on = desk.editing.load(Ordering::Relaxed);
            std::future::ready(Some(on))
        });
    }

    fn start(&self, body: &Value) -> Outcome {
        let edit = body["allowEdit"] == true;
        let favorites = (body["favModels"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .filter(|model| !model.is_empty())
            .map(str::to_owned)
            .collect();
        let started = self.ask(|done| Cmd::Start {
            edit,
            favorites,
            done,
        });
        self.follow_voice();
        match started {
            Some(Ok(status)) => Outcome::data(&status),
            Some(Err(why)) => failed(&why),
            None => failed("could not start the share"),
        }
    }

    fn values(&self) -> Result<Object, Outcome> {
        self.settings.stored().map_err(|e| Outcome::failed(&e))
    }

    /// `relay` of `GET` and `POST /api/collab/relay`.
    fn relay(&self) -> Outcome {
        match self.values() {
            Ok(values) => {
                let relay = configured_relay(&values).map(|r| {
                    json!({ "wsBase": r.ws_base, "httpBase": r.http_base, "label": r.label, "source": r.source })
                });
                Outcome::data(&json!({ "relay": relay }))
            }
            Err(broke) => broke,
        }
    }

    fn save(&self, edit: impl FnOnce(&mut Object) + Send + 'static) -> Result<(), Outcome> {
        Handle::current()
            .block_on(self.link.change(edit))
            .map_err(|e| Outcome::failed(&e))
    }

    fn set_relay(&self, body: &Value) -> Outcome {
        let url = body["url"].as_str().map(|u| u.trim().to_owned());
        if url
            .as_ref()
            .is_some_and(|u| !u.is_empty() && !is_relay_ws_url(u))
        {
            return failed("a relay address starts with ws:// or wss://");
        }
        let _ = self.thread().send(Cmd::ClearEnded);
        let public = body["publicOptIn"].as_bool();
        let saved = self.save(move |settings| {
            if let Some(url) = url {
                settings.insert("collabRelayUrl".to_owned(), url.into());
            }
            if let Some(public) = public {
                settings.insert("collabPublicRelayOptIn".to_owned(), public.into());
            }
        });
        saved.map_or_else(|broke| broke, |()| self.relay())
    }

    /// `collabP2PConfig()`.
    fn direct(&self) -> Result<(Value, Object), Outcome> {
        let values = self.values()?;
        let urls: Vec<&str> = (values.get("collabIceUrls").and_then(Value::as_array))
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .collect();
        let prefer = values.get("collabPreferDirectP2P");
        let prefer = prefer.and_then(Value::as_bool) == Some(true);
        let mut config = json!({ "preferDirect": prefer, "iceUrls": urls });
        for (key, setting) in [
            ("turnUsername", "collabTurnUsername"),
            ("turnCredential", "collabTurnCredential"),
        ] {
            let value = text(&values, setting);
            if !value.is_empty() {
                config[key] = value.into();
            }
        }
        Ok((config, values))
    }

    fn set_direct(&self, body: &Value) -> Outcome {
        let prefer = body["preferDirect"].as_bool();
        let urls: Option<Vec<String>> = body["iceUrls"].as_array().map(|urls| {
            urls.iter()
                .map(|url| js_string(Some(url)).trim().to_owned())
                .filter(|url| !url.is_empty())
                .collect()
        });
        let user = body["turnUsername"].as_str().map(|v| v.trim().to_owned());
        let secret = body["turnCredential"].as_str().map(|v| v.trim().to_owned());
        let saved = self.save(move |settings| {
            if let Some(prefer) = prefer {
                settings.insert("collabPreferDirectP2P".to_owned(), prefer.into());
            }
            if let Some(urls) = urls {
                let before = settings.get("collabIceUrls").and_then(Value::as_array);
                // The credential was entered for the TURN servers of that time: a new one gets it only when it comes
                // along.
                let moved = urls.iter().any(|url| {
                    let scheme = url.split(':').next().unwrap_or_default();
                    (scheme.eq_ignore_ascii_case("turn") || scheme.eq_ignore_ascii_case("turns"))
                        && !before.is_some_and(|before| before.iter().any(|old| *old == **url))
                });
                if moved && secret.as_deref().is_none_or(str::is_empty) {
                    settings.remove("collabTurnCredential");
                    settings.insert("collabTurnCredentialRef".to_owned(), "".into());
                }
                settings.insert("collabIceUrls".to_owned(), urls.into());
            }
            if let Some(user) = user {
                settings.insert("collabTurnUsername".to_owned(), user.into());
            }
            if let Some(secret) = secret {
                settings.insert("collabTurnCredential".to_owned(), secret.into());
            }
        });
        match saved.and_then(|()| self.direct()) {
            Ok((config, _)) => Outcome::data(&json!({ "config": config })),
            Err(broke) => broke,
        }
    }

    /// The renderer's report of its direct share. Only the closed set of actions reaches the audit.
    fn audit(&self, body: &Value) -> Outcome {
        let action = body["action"].as_str().filter(|a| AUDITED.contains(a));
        let Some(action) = action else {
            return Outcome::json(&json!({ "ok": false }));
        };
        let meta = if body["meta"].is_object() {
            body["meta"].clone()
        } else {
            json!({})
        };
        let recorded = Handle::current().block_on(self.calls.share_audit(action, &meta));
        if let Err(e) = &recorded {
            crate::log::log(format_args!("share: the audit of {action} failed: {e}"));
        } else if action == "share_started" {
            let _ = self.thread().send(Cmd::ClearEnded);
        }
        Outcome::json(&json!({ "ok": recorded.is_ok() }))
    }
}

/// `{ ok: false, error }` of `json()`.
fn failed(error: &str) -> Outcome {
    Outcome::json(&json!({ "ok": false, "error": error }))
}

/// `{ ok }`, with the reason of a refusal.
fn verdict(refused: Result<(), String>) -> Outcome {
    match refused {
        Ok(()) => Outcome::json(&json!({ "ok": true })),
        Err(why) => failed(&why),
    }
}

impl Local for ShareHost {
    fn group(&self) -> &'static str {
        GROUP
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn writes(&self) -> Option<&'static str> {
        Some("settings")
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        // These read no body.
        match (asked.method, asked.path) {
            (_, "/api/collab/status") => {
                return self.ask(Cmd::Status).map_or_else(
                    || Outcome::failed(&"the share does not answer"),
                    |status| Outcome::data(&status),
                );
            }
            // Consume-on-read.
            (_, "/api/collab/guest-inbox") => return Outcome::data(&self.desk.inbox().take()),
            ("POST", "/api/collab/stop") => {
                let stopped = self.ask(Cmd::Stop);
                self.follow_voice();
                return match stopped {
                    Some(()) => Outcome::data(&idle()),
                    None => Outcome::failed(&"the share does not answer"),
                };
            }
            ("GET", "/api/collab/relay") => return self.relay(),
            ("GET", "/api/collab/p2p") => {
                let locked = managed_locks(managed_policy_now().policy.config()).collab;
                return match self.direct() {
                    Ok((config, values)) => Outcome::data(&json!({
                        "config": config,
                        "guestName": display_name(&values),
                        "managed": { "locked": locked },
                    })),
                    Err(broke) => broke,
                };
            }
            ("POST", "/api/collab/p2p")
                if managed_locks(managed_policy_now().policy.config()).collab =>
            {
                return failed("collaboration settings are locked by your organization");
            }
            _ => {}
        }
        let body = match body_json(body) {
            Ok(body) => body,
            Err(bad) => return bad,
        };
        match asked.path {
            "/api/collab/start" => self.start(&body),
            "/api/collab/token" => {
                let token = body["idToken"].as_str().unwrap_or_default().to_owned();
                let expires = number(&body["expiresAt"]);
                let present = self.ask(|done| Cmd::Token(token, expires, done));
                Outcome::data(&json!({ "present": present == Some(true) }))
            }
            "/api/collab/preview" => {
                let image = body["image"].as_str().unwrap_or_default();
                let mut sent = false;
                if image.starts_with("data:image/") {
                    let mut event = json!({ "type": "preview-snapshot", "image": image });
                    if let Some(label) = body["label"].as_str().filter(|l| !l.is_empty()) {
                        event["label"] = utf16_prefix(label, 120).into();
                    }
                    sent = self.ask(|done| Cmd::Preview(event, done)) == Some(true);
                }
                Outcome::data(&json!({ "sent": sent }))
            }
            "/api/collab/relay" => self.set_relay(&body),
            "/api/collab/p2p" => self.set_direct(&body),
            "/api/collab/authorize-connect" => {
                let endpoint = js_string(body.get("endpoint"));
                let endpoint = endpoint.trim();
                if endpoint.is_empty() {
                    return failed("no relay endpoint");
                }
                let policy = RelayPolicy::from_config(&managed_sections());
                verdict(authorize_relay_connect(endpoint, &policy))
            }
            "/api/collab/authorize-host" => {
                let ws_base = js_string(body.get("wsBase"));
                let ws_base = ws_base.trim();
                if ws_base.is_empty() {
                    return failed("no relay endpoint");
                }
                let serving = serving_base(&self.asker);
                let policy = App::hosting_policy();
                verdict(authorize_relay_host(ws_base, serving.as_deref(), &policy))
            }
            "/api/collab/audit" => self.audit(&body),
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}

/// `Number(value)` of a time in milliseconds; 0, which is past, for what is none.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "a time in milliseconds"
)]
fn number(value: &Value) -> i64 {
    let number = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok());
    number.filter(|n: &f64| n.is_finite()).unwrap_or(0.0) as i64
}

/// The status without a share.
fn idle() -> Value {
    json!({ "active": false, "participantCount": 0, "participants": [] })
}

/// What the audit keeps of a share.
pub(super) fn audited(share: &ShareStatus) -> Value {
    json!({
        "transport": "relay",
        "access": if share.access == Access::Edit { "edit" } else { "view" },
        "roomId": share.room_id,
        "relaySource": share.relay_source,
    })
}

/// `collabManager.status()`.
fn status_json(share: Option<ShareStatus>) -> Value {
    let Some(share) = share else {
        return idle();
    };
    let count = share.participants.len();
    let frame = HostFrame::State {
        participants: share.participants,
        model: String::new(),
        context_pct: None,
        posture: None,
    };
    let roster = as_kind("state", frame, &["participants"]);
    json!({
        "active": true,
        "roomId": share.room_id,
        "fullLink": share.links.full_link,
        "viewLink": share.links.view_link,
        "browserLink": share.links.browser_link,
        "browserViewLink": share.links.browser_view_link,
        "relayLabel": share.relay_label,
        "relaySource": share.relay_source,
        "startedAt": crate::local::number(share.started_at),
        "allowEdit": share.access == Access::Edit,
        "participantCount": count,
        "participants": roster["participants"],
    })
}

fn relay_json(relay: &RelayTarget) -> Value {
    let mut json = json!({
        "wsBase": relay.ws_base,
        "httpBase": relay.http_base,
        "label": relay.label,
        "source": relay.source,
        "gated": relay.gated,
    });
    if let Some(pwa) = &relay.pwa_base {
        json["pwaBase"] = pwa.as_str().into();
    }
    json
}

/// Tells the TypeScript engine how the share stands, at each change and again while one runs.
async fn tell(calls: InternalCalls, mut stands: watch::Receiver<Stands>) {
    let mut engine = calls.engine_states();
    loop {
        let (_, state) = stands.borrow_and_update().clone();
        let mut active = false;
        if !state.is_null() {
            active = state["active"] == true;
            if let Err(e) = calls.share_ask("state", &state, TAPS_MAX).await {
                crate::log::log(format_args!("share: the engine was not told: {e}"));
                // It is told again.
                active = true;
            }
        }
        let again = async {
            if active {
                sleep(TELL_AGAIN).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        // An engine that came back knows nothing of the share: it is told at once.
        let back = async {
            while engine.changed().await.is_ok() {
                if matches!(*engine.borrow(), EngineState::Up(_)) {
                    return;
                }
            }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            changed = stands.changed() => if changed.is_err() { return },
            () = again => {}
            () = back => {}
        }
    }
}

/// Fetches the taps of the running share from the TypeScript engine, one question at a time.
async fn fetch(calls: InternalCalls, mut stands: watch::Receiver<Stands>, to: Sender<Cmd>) {
    loop {
        let running = stands.wait_for(|(_, state)| state["active"] == true).await;
        let Ok(share) = running.map(|stands| stands.0) else {
            return;
        };
        match calls.share_ask("taps", &json!({}), TAPS_MAX).await {
            Ok(Some(mut answer)) => {
                let Value::Array(taps) = answer["taps"].take() else {
                    continue;
                };
                if !taps.is_empty() && to.send(Cmd::Taps(share, taps)).is_err() {
                    return;
                }
            }
            Ok(None) => sleep(IDLE).await,
            Err(e) => {
                crate::log::log(format_args!("share: no taps: {e}"));
                sleep(IDLE).await;
            }
        }
    }
}

/// What the thread starts with.
struct Thread {
    calls: InternalCalls,
    settings: Arc<SettingsGroup>,
    asker: Arc<Asker>,
    desk: Arc<Desk>,
    owners: watch::Receiver<OwnerTable>,
    ask: Sender<Cmd>,
    stands: watch::Sender<Stands>,
    runtime: Handle,
}

impl Thread {
    fn run(self, asked: &Receiver<Cmd>) {
        // The engine is asked from this thread.
        let runtime = self.runtime.clone();
        let _entered = runtime.enter();
        let app = Rc::new(Inner::new(
            self.calls,
            self.runtime,
            self.settings,
            self.asker,
            self.desk,
            self.ask,
        ));
        let manager = CollabManager::new(Rc::new(App(Rc::clone(&app))));
        let mut wait = IDLE;
        let mut looked = Instant::now();
        loop {
            let cmd = match asked.recv_timeout(wait) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // All that waits is done before the socket is read again: a stop is not held up by what a relay sends.
            for cmd in cmd.into_iter().chain(asked.try_iter()) {
                handle(&app, &manager, &self.stands, cmd);
            }
            app.bell.answer();
            manager.pump();
            // The group went to the other engine: what this one hosts ends.
            if manager.is_active() && !self.owners.borrow().is_ours(GROUP) {
                stop(&app, &manager);
            }
            if manager.is_active() && looked.elapsed() >= LOOK && app.look() {
                looked = Instant::now();
            }
            publish(&app, &manager, &self.stands);
            wait = if manager.is_active() { SHARING } else { IDLE };
        }
    }
}

/// The state the engine is told: of a share, or of none.
fn state_of(share: Option<&ShareStatus>, watched: &[String]) -> Value {
    let count = |access| {
        share.map_or(0, |s| {
            s.participants
                .iter()
                .filter(|p| p.role == lucid_relay_client::frames::PeerRole::Guest)
                .filter(|p| p.access == access)
                .count()
        })
    };
    json!({
        "active": share.is_some(),
        "allowEdit": share.is_some_and(|s| s.access == Access::Edit),
        "view": count(Access::View),
        "edit": count(Access::Edit),
        "promptWaiting": false,
        "watched": watched,
    })
}

/// Says how the share stands, when that changed.
fn publish(app: &Inner, manager: &CollabManager, stands: &watch::Sender<Stands>) {
    let status = manager.status();
    let edit = status.as_ref().is_some_and(|s| s.access == Access::Edit);
    app.desk.editing.store(edit, Ordering::Relaxed);
    let mut state = state_of(status.as_ref(), &manager.watched_lanes());
    state["promptWaiting"] = app.desk.inbox().prompt.is_some().into();
    let now = (app.shares.get(), state);
    // Before the first share there is nothing to say.
    if *stands.borrow() != now && !(status.is_none() && stands.borrow().1.is_null()) {
        stands.send_replace(now);
    }
}

/// `/api/collab/stop`.
fn stop(app: &Inner, manager: &CollabManager) {
    let before = manager.status();
    app.ended.borrow_mut().take();
    app.shares.set(app.shares.get() + 1);
    app.desk.inbox().clear();
    manager.stop("host ended the session");
    if let Some(share) = before {
        app.audit("share_stopped", &audited(&share));
    }
}

/// Tells the engine how the share stands before a request is answered: it taps nothing for a share it does not know
/// of.
fn tell_now(app: &Inner, manager: &CollabManager, stands: &watch::Sender<Stands>) {
    publish(app, manager, stands);
    let state = stands.borrow().1.clone();
    if !state.is_null() {
        app.engine("state", &state, TAPS_MAX);
    }
}

/// `/api/collab/start`.
fn start(
    app: &Inner,
    manager: &CollabManager,
    stands: &watch::Sender<Stands>,
    access: Access,
) -> Result<Value, String> {
    app.desk.inbox().clear();
    app.ended.borrow_mut().take();
    let before = manager.status();
    // The engine lets go of the share that is about to be replaced: the question it holds open for taps ends, and takes
    // nothing of the next share.
    if before.is_some() && manager.authorized_relay().is_ok() {
        app.shares.set(app.shares.get() + 1);
        let none = state_of(None, &[]);
        stands.send_replace((app.shares.get(), none.clone()));
        app.engine("state", &none, TAPS_MAX);
    }
    let started = manager.start(access);
    // A start replaces a running share, and ends it even when it then fails.
    let now = manager.status();
    if let Some(old) = before
        && now.as_ref().is_none_or(|now| now.room_id != old.room_id)
    {
        app.audit("share_stopped", &audited(&old));
    }
    if now.is_some() || started.is_ok() {
        app.shares.set(app.shares.get() + 1);
    }
    match started {
        Ok(share) => {
            *app.embedded.borrow_mut() = (share.relay_source == "embedded")
                .then(|| serving_base(&app.asker).unwrap_or_default());
            (*app.room.borrow_mut()).clone_from(&share.room_id);
            app.audit("share_started", &audited(&share));
            tell_now(app, manager, stands);
            Ok(status_json(Some(share)))
        }
        Err(StartError::Refused(why)) => Err(why),
        Err(e) => {
            crate::log::log(format_args!("share: not started: {e}"));
            Err("could not start the share".to_owned())
        }
    }
}

fn handle(app: &Inner, manager: &CollabManager, stands: &watch::Sender<Stands>, cmd: Cmd) {
    match cmd {
        Cmd::Wake => {}
        Cmd::Start {
            edit,
            favorites,
            done,
        } => {
            *app.favorites.borrow_mut() = favorites;
            let access = if edit { Access::Edit } else { Access::View };
            let started = start(app, manager, stands, access);
            if unheard(&done, started) {
                stop(app, manager);
                tell_now(app, manager, stands);
            }
        }
        Cmd::Stop(done) => {
            stop(app, manager);
            tell_now(app, manager, stands);
            let _ = done.send(());
        }
        Cmd::Status(done) => {
            let (relay, refused) = match manager.authorized_relay() {
                Ok(relay) => (relay_json(relay.target()), None),
                Err(StartError::Refused(why)) => (Value::Null, Some(why)),
                Err(_) => (Value::Null, None),
            };
            let share = manager.status();
            let idle = share.is_none();
            let mut status = status_json(share);
            status["relay"] = relay;
            if let Some(refused) = refused {
                status["relayRefused"] = refused.into();
            }
            if let Some(ended) = app.ended.borrow().as_ref().filter(|_| idle) {
                status["shareEnded"] = ended.as_str().into();
            }
            let _ = done.send(status);
        }
        Cmd::Preview(event, done) => {
            let active = manager.is_active();
            if active {
                manager.tap_event(&event, None);
            }
            let _ = done.send(active);
        }
        Cmd::Token(token, expires, done) => {
            let mut cache = app.token.borrow_mut();
            if token.is_empty() {
                cache.clear();
            } else {
                cache.set(&token, expires);
            }
            let _ = done.send(cache.present());
        }
        Cmd::ClearEnded => {
            app.ended.borrow_mut().take();
        }
        Cmd::Serving(share, served) => {
            app.looking.set(false);
            let own = app.embedded.borrow().clone();
            // Only a definite answer ends a share: an engine that is silent may still serve it.
            if share == app.shares.get()
                && let (Some(own), Some(served)) = (own, served)
                && !matches!(&served, Served::At(at) if *at == own)
            {
                manager.relay_gone("this device no longer serves the relay of the share");
            }
        }
        Cmd::Taps(share, taps) => {
            if share != app.shares.get() {
                return;
            }
            for tap in &taps {
                match tap["kind"].as_str() {
                    Some("event") => manager.tap_event(&tap["event"], tap["lane"].as_str()),
                    Some("turn") => {
                        let text = tap["text"].as_str().unwrap_or_default();
                        manager.tap_user_turn(text, tap["from"].as_str());
                    }
                    Some("options") => manager.refresh_options(),
                    _ => {}
                }
            }
        }
    }
}

/// Answers a start. True when a share came up that nobody waits for any more: the window was told it failed, so it ends.
fn unheard(done: &SyncSender<Result<Value, String>>, started: Result<Value, String>) -> bool {
    let up = started.is_ok();
    done.send(started).is_err() && up
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_nobody_waits_for_is_to_be_stopped() {
        let (done, answered) = sync_channel(1);
        assert!(!unheard(&done, Ok(Value::Null)));
        drop(answered);
        assert!(unheard(&done, Ok(Value::Null)));
        assert!(!unheard(&done, Err("no".to_owned())));
    }
}
