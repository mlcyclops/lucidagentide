// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The app updates itself: when to check, what the card says and when to install (`desktop/update_loop.ts`,
//! ADR-0741, ADR-0574). The check, the download and the install are `lucid-updater`'s; the card is `lucid-ui`'s.
//! `docs/parity/updates.md` lists what differs from the old app.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_base::version::APP_VERSION;
use lucid_features::update_lanes::{
    Action, Decision, LaneDeps, Prompt, UpdateCheck, decide_install, parse_update_check,
    update_prompt,
};
use lucid_policy::managed_config::{UpdatePolicy, update_policy};
use lucid_shell::engine::supervisor::append_log;
use lucid_ui::areas::EngineCall;
use lucid_ui::areas::jobs::about::{UpdatePhase, UpdateState};
use lucid_ui::engine::ApiEngine;
use lucid_updater::{
    Downloaded, Error, InstallKind, Note, Plan, Release, Source, StagedAppImage, Step, Updates,
    kept_file, msi_installed, nsis_command, plan, remove_others, running_appimage,
};
use lucid_workspace::update_progress::{self, UpdateProgress, Weights};
use lucid_workspace::update_schedule::{
    CheckTrigger, PromptChoice, UpdateSchedule, compare_versions,
};
use serde_json::{Value, json};

use crate::boot::{Launch, lock, platform};
use crate::packaged;

/// How often the timer asks the schedule whether 4 hours have passed.
const TICK_MS: i64 = 15 * 60_000;
/// How long the loop sleeps between looks at the wall clock.
const NAP: Duration = Duration::from_secs(60);
/// A nap that took this much wall time was the computer's sleep.
const SLEPT_MS: i64 = 3 * 60_000;
/// Failed background checks retried at the next tick before the 4 hour wait starts again.
const RETRIES: u8 = 3;
/// Checking the hash and the signature weighs this share of the download's bytes on the bar.
const VERIFY_SHARE: f64 = 0.1;
/// How long after the start the agents still on the previous version are named; the engine has reattached them
/// by then.
const OLD_LANES_AFTER: Duration = Duration::from_secs(15);
/// The longest the engine may take to sort the agents, and to stop some.
const CHECK_LIMIT: Duration = Duration::from_secs(5);
const STOP_LIMIT: Duration = Duration::from_secs(20);

const DOWNLOAD_PAGE: &str = "Open download page";
const LATER: &str = "Later";
const WAITS: &str = "Update waits";

/// What the window tells the loop.
enum Msg {
    /// The engine answers; said once.
    EngineUp,
    /// The person asked in About.
    Check,
    /// The version of the card a button was pressed on, and the button's index.
    Choice(String, usize),
    /// The close question was answered "Stay", so nothing installs now.
    Stayed,
    /// A check ended.
    Found(Box<Result<(Updates, Release), Error>>),
    Progress(u64, u64),
    /// A download ended, for this version.
    Downloaded(String, Result<Downloaded, Error>),
    OldLanes,
}

/// What the loop tells the window.
pub(crate) enum Told {
    /// Paint or (`None`) hide the card.
    Card(Option<UpdateState>),
    /// The answer to a check by hand that offers nothing.
    Notice(String),
    /// A title and a text that stay until dismissed.
    Warn(String, String),
    /// Open this web address.
    Open(String),
    /// Close the window, then install.
    Install(Installing),
}

/// An install the person chose, run after the window closed and the engine stopped.
pub(crate) struct Installing {
    how: How,
    note: Note,
    updates: PathBuf,
}

enum How {
    /// The checked Setup; the handle keeps it from being changed until it started.
    Setup(Box<Command>, File),
    AppImage(StagedAppImage),
}

impl Installing {
    /// Installs and starts the app again. After a failure the old version starts, and says why.
    pub(crate) fn run(self) {
        let Self {
            how,
            mut note,
            updates,
        } = self;
        // The window is gone, so what else goes wrong is said in engine.log.
        let log = |what: String| append_log(&updates.with_file_name("engine.log"), "update", &what);
        let write = |note: &Note| {
            if let Err(e) = note.write(&updates) {
                log(format!("The note of the update was not written: {e}\n"));
            }
        };
        // Without the note there is no way back to tell of; the install still goes ahead.
        write(&note);
        let done = match how {
            How::Setup(mut command, held) => {
                let started = command.spawn().map(drop).map_err(|e| {
                    let old = std::env::current_exe().unwrap_or_default();
                    (format!("The Setup could not be started ({e})."), old)
                });
                drop(held);
                started
            }
            How::AppImage(staged) => staged.replace_and_start(),
        };
        if let Err((why, old)) = done {
            log(format!("{why}\n"));
            note.step = Step::Failed(why);
            write(&note);
            if let Err(e) = Command::new(&old).spawn() {
                log(format!("{} did not start: {e}\n", old.display()));
            }
        }
    }
}

/// Where this install gets and keeps updates.
#[derive(Debug, Clone)]
struct Site {
    source: Source,
    running: String,
    platform: &'static str,
    kind: InstallKind,
    exe: PathBuf,
    /// The `AppImage` that runs, in an `AppImage`.
    appimage: Option<PathBuf>,
    updates: PathBuf,
}

impl Site {
    /// What this install does with a new version. On Windows it reads the registry and checks the app's signature,
    /// which may ask the network: not for the window's thread.
    fn plan(&self) -> Plan {
        plan(
            self.kind,
            &self.exe,
            self.appimage.as_deref(),
            msi_installed,
        )
    }
}

/// The feed the policy allows; `None` checks nothing.
fn source(policy: UpdatePolicy) -> Option<Source> {
    match policy {
        UpdatePolicy::Github => Some(Source::Github),
        UpdatePolicy::Feed { feed_url } => Source::mirror(&feed_url),
        UpdatePolicy::Managed => None,
    }
}

/// Where the updater's files are kept.
fn updates_dir(user_data: &Path) -> PathBuf {
    user_data.join("updates")
}

/// The site of `launch`, whose environment is `var`: `None` for a source checkout, a preview (on whatever port)
/// and a managed install, which check nothing.
fn site(
    launch: &Launch,
    var: impl Fn(&str) -> Option<OsString>,
    policy: impl FnOnce() -> UpdatePolicy,
) -> Option<Site> {
    let package = launch.package.as_ref()?;
    if package.channel == packaged::Channel::Preview {
        return None;
    }
    let path = |name| var(name).map(PathBuf::from);
    Some(Site {
        source: source(policy())?,
        running: APP_VERSION.to_owned(),
        platform: platform(),
        kind: InstallKind::read(&package.resources),
        exe: launch.host_exe.clone(),
        appimage: running_appimage(
            &launch.host_exe,
            path("APPIMAGE"),
            path("APPDIR").as_deref(),
        ),
        updates: updates_dir(&launch.user_data),
    })
}

/// What the start-failure screen adds when the version that fails was just installed. Notes that this version
/// started, so that the one before knows the user went back to it.
pub(crate) fn way_back(user_data: &Path) -> Option<String> {
    let updates = updates_dir(user_data);
    let mut note = Note::read(&updates)?;
    if note.to != APP_VERSION {
        return None;
    }
    note.step = Step::Started;
    // Unwritten, going back is taken for an update that did not install.
    let _ = note.write(&updates);
    let page = source(update_policy())
        .unwrap_or(Source::Github)
        .download_page(&note.from);
    Some(way_back_words(&note, &page))
}

fn way_back_words(note: &Note, page: &str) -> String {
    let kept = match &note.kept {
        Some(file) if file.is_file() => format!(
            "close this window, start {} (the version before), or",
            file.display()
        ),
        _ => "close this window, then".to_owned(),
    };
    format!(
        "LUCID {} was installed over {} and did not start. To go back, {kept} download {} again from {page}. Your data is kept.",
        note.to, note.from, note.from
    )
}

/// The window's side of the loop.
pub(crate) struct Handle {
    to: Sender<Msg>,
    told: Receiver<Told>,
    engine: Arc<OnceLock<ApiEngine>>,
}

impl Handle {
    /// The loop of this launch, on a thread of its own; `None` when this install checks nothing. `wake` asks
    /// the window for a frame.
    pub(crate) fn start(launch: &Launch, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let site = site(launch, |name| std::env::var_os(name), update_policy)?;
        let engine = Arc::<OnceLock<ApiEngine>>::default();
        let (to, inbox) = mpsc::channel();
        let (tell, told) = mpsc::channel();
        let lanes = EngineLanes(Arc::clone(&engine));
        let back = to.clone();
        std::thread::spawn(move || {
            let plan = site.plan();
            Loop::new(
                (site, plan),
                lanes,
                tell,
                back,
                Box::new(wake),
                Box::new(wall_ms),
            )
            .run(&inbox);
        });
        Some(Self { to, told, engine })
    }

    /// The engine answers: the first check starts. Later calls do nothing.
    pub(crate) fn engine_up(&self, engine: &ApiEngine) {
        if self.engine.set(engine.clone()).is_ok() {
            self.send(Msg::EngineUp);
        }
    }

    pub(crate) fn check(&self) {
        self.send(Msg::Check);
    }

    /// A press on button `index` of the card of `version`.
    pub(crate) fn choice(&self, version: String, index: usize) {
        self.send(Msg::Choice(version, index));
    }

    pub(crate) fn stayed(&self) {
        self.send(Msg::Stayed);
    }

    pub(crate) fn told(&self) -> Option<Told> {
        self.told.try_recv().ok()
    }

    fn send(&self, msg: Msg) {
        // The loop outlives the window; a panic there leaves the app running without updates.
        let _ = self.to.send(msg);
    }
}

fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// The fleet routes of the running engine.
struct EngineLanes(Arc<OnceLock<ApiEngine>>);

impl EngineLanes {
    /// The `data` of an `ok` reply.
    fn ask(&self, call: EngineCall, limit: Duration) -> Option<Value> {
        let body = self.0.get()?.ask_while(call, limit, &mut || ()).ok()?;
        let mut reply: Value = serde_json::from_str(&body).ok()?;
        (reply.get("ok") == Some(&Value::Bool(true))).then(|| reply["data"].take())
    }

    /// commit-install with `body`.
    fn set_commit(&self, body: &Value) -> Option<Value> {
        let call = EngineCall::post("/api/fleet/commit-install", body.to_string());
        self.ask(call, CHECK_LIMIT)
    }
}

impl Lanes for EngineLanes {
    fn status(&mut self) -> Option<Value> {
        self.ask(EngineCall::get("/api/fleet/status"), CHECK_LIMIT)
    }
}

impl LaneDeps for EngineLanes {
    fn check(&mut self) -> Option<UpdateCheck> {
        let data = self.ask(EngineCall::get("/api/fleet/update-check"), CHECK_LIMIT)?;
        parse_update_check(&data)
    }

    fn stop(&mut self, ids: &[String]) {
        let body = json!({ "laneIds": ids }).to_string();
        // Whatever it answers, the lanes are read again before anything installs.
        let _ = self.ask(
            EngineCall::post("/api/fleet/stop-for-update", body),
            STOP_LIMIT,
        );
    }

    fn commit(&mut self) -> Option<u64> {
        self.set_commit(&json!({ "on": true }))?
            .get("pending")?
            .as_u64()
    }

    fn release(&mut self) {
        self.set_commit(&json!({ "on": false }));
    }
}

/// [`LaneDeps`] and the fleet's status, for the reminder after an update.
trait Lanes: LaneDeps {
    fn status(&mut self) -> Option<Value>;
}

/// The reminder that agents kept running through an update (`showPreviousVersionLanes`).
fn previous_version(status: &Value) -> Option<(String, String)> {
    let old: Vec<&str> = status
        .get("lanes")?
        .as_array()?
        .iter()
        .filter(|l| l["heldRuntime"] == "previous" && l["status"] != "stopped")
        .filter_map(|l| l["name"].as_str())
        .collect();
    let n = old.len();
    if n == 0 {
        return None;
    }
    let (runs, them) = if n == 1 {
        ("agent runs", "it")
    } else {
        ("agents run", "them")
    };
    let mut shown = old
        .iter()
        .take(4)
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ");
    if n > 4 {
        shown = format!("{shown} and {} more", n - 4);
    }
    Some((
        format!("{n} {runs} the previous version"),
        format!(
            "{shown} kept running through the update. Stop and respawn {them} when idle to use this version."
        ),
    ))
}

/// A download under way.
struct Loading {
    version: String,
    /// The card shows it: the person asked (ADR-0741).
    shown: bool,
    progress: Option<UpdateProgress>,
    last: UpdateState,
}

/// What the card on screen asks.
enum Offer {
    ByHand(String),
    Install(Prompt, Downloaded),
}

/// The card that waits for a choice.
struct Open {
    card: UpdateState,
    offer: Offer,
}

#[derive(Default)]
enum Asking {
    #[default]
    Nothing,
    Card(Box<Open>),
    /// The install was chosen and the window is closing.
    Closing,
}

struct Loop<L> {
    site: Site,
    plan: Plan,
    /// The version the user went back from: offered only to who asks.
    left: Option<String>,
    lanes: L,
    tell: Sender<Told>,
    back: Sender<Msg>,
    wake: Box<dyn Fn()>,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    schedule: UpdateSchedule,
    /// A person asked and has no answer yet: prompt during a snooze, take focus.
    manual: bool,
    /// Background checks in a row that did not reach the feed.
    failures: u8,
    checking: bool,
    loading: Option<Loading>,
    asking: Asking,
}

impl<L: Lanes> Loop<L> {
    fn new(
        (site, plan): (Site, Plan),
        lanes: L,
        tell: Sender<Told>,
        back: Sender<Msg>,
        wake: Box<dyn Fn()>,
        now: Box<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        let now: Arc<dyn Fn() -> i64 + Send + Sync> = now.into();
        let clock = Arc::clone(&now);
        Self {
            site,
            plan,
            left: None,
            lanes,
            tell,
            back,
            wake,
            now,
            schedule: UpdateSchedule::new(move || clock()),
            manual: false,
            failures: 0,
            checking: false,
            loading: None,
            asking: Asking::Nothing,
        }
    }

    /// Serves `inbox` until the window's side is gone, and looks at the clock between.
    fn run(mut self, inbox: &Receiver<Msg>) {
        let (mut woke, mut ticked) = ((self.now)(), (self.now)());
        let mut up = false;
        loop {
            match inbox.recv_timeout(NAP) {
                Ok(msg) => {
                    up |= matches!(msg, Msg::EngineUp);
                    self.on(msg);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = (self.now)();
            if up && now - woke > SLEPT_MS {
                self.check(CheckTrigger::Resume);
            } else if up && now - ticked >= TICK_MS {
                ticked = now;
                self.check(CheckTrigger::Timer);
            }
            woke = now;
        }
    }

    fn say(&self, told: Told) {
        // The window is gone when nobody takes it.
        let _ = self.tell.send(told);
        (self.wake)();
    }

    fn on(&mut self, msg: Msg) {
        match msg {
            Msg::EngineUp => self.started(),
            Msg::Check => self.check(CheckTrigger::Manual),
            Msg::Choice(version, i) => self.chosen(&version, i),
            Msg::Stayed => {
                if matches!(self.asking, Asking::Closing) {
                    self.lanes.release();
                    self.close_prompt(PromptChoice::Later);
                }
            }
            Msg::Found(found) => self.found(*found),
            Msg::Progress(done, total) => self.progress(done, total),
            Msg::Downloaded(version, got) => self.downloaded(&version, got),
            Msg::OldLanes => {
                if let Some((title, text)) = self.lanes.status().as_ref().and_then(previous_version)
                {
                    self.say(Told::Warn(title, text));
                }
            }
        }
    }

    /// The first good start: what the last install left is settled, then the first check.
    fn started(&mut self) {
        if let Plan::Appimage { file } = &self.plan {
            StagedAppImage::remove_old(file);
        }
        if let Some(note) = Note::read(&self.site.updates) {
            if note.to == self.site.running {
                Note::done(&self.site.updates);
            } else if note.from == self.site.running {
                self.not_updated(note);
            } else {
                Note::forget(&self.site.updates);
            }
        }
        self.check(CheckTrigger::Launch);
        let back = self.back.clone();
        std::thread::spawn(move || {
            std::thread::sleep(OLD_LANES_AFTER);
            let _ = back.send(Msg::OldLanes);
        });
    }

    /// The version an install was to replace runs: it failed, or the user went back.
    fn not_updated(&mut self, mut note: Note) {
        let kept_runs =
            matches!(&self.plan, Plan::Appimage { file } if note.kept.as_ref() == Some(file));
        match &note.step {
            Step::WentBack => {}
            Step::Installing if !kept_runs => return self.not_installed(&note, ""),
            Step::Failed(why) => return self.not_installed(&note, &format!("{why} ")),
            _ => {
                self.say(Told::Warn(
                    format!("You went back to LUCID {}", note.from),
                    format!(
                        "LUCID {} is not offered again by itself. To get it, choose \"Check for updates\" in About. A newer version is offered as always.",
                        note.to
                    ),
                ));
                note.step = Step::WentBack;
                // Unwritten, it is said again at the next start.
                let _ = note.write(&self.site.updates);
            }
        }
        self.left = Some(note.to);
    }

    fn not_installed(&self, note: &Note, why: &str) {
        let page = self.site.source.download_page(&note.to);
        self.say(Told::Warn(
            "The update did not install".to_owned(),
            format!(
                "{why}You still run LUCID {}. Try again when it is offered, or download {} from {page} and install it.",
                note.from, note.to
            ),
        ));
        Note::forget(&self.site.updates);
    }

    fn check(&mut self, trigger: CheckTrigger) {
        let manual = trigger == CheckTrigger::Manual;
        if matches!(self.asking, Asking::Closing) {
            return;
        }
        if manual {
            // The person asked while a card is up or a download runs: answer with that.
            if let Asking::Card(open) = &mut self.asking {
                open.card.manual = true;
                let card = open.card.clone();
                self.say(Told::Card(Some(card)));
                return;
            }
            self.manual = true;
            if let Some(loading) = &mut self.loading {
                loading.shown = true;
                let card = loading.last.clone();
                self.say(Told::Card(Some(card)));
                return;
            }
        }
        if self.checking || self.loading.is_some() || !self.schedule.should_check(trigger) {
            return;
        }
        self.checking = true;
        let (site, back) = (self.site.clone(), self.back.clone());
        std::thread::spawn(move || {
            let found = Updates::new(site.source).and_then(|client| {
                let release = client.latest(site.platform, &site.running)?;
                Ok((client, release))
            });
            let _ = back.send(Msg::Found(Box::new(found)));
        });
    }

    fn found(&mut self, found: Result<(Updates, Release), Error>) {
        self.checking = false;
        // Only a check that reached the feed starts the 4 hour wait; a failed one is retried at the next tick.
        let reached = found.is_ok();
        self.failures += u8::from(!reached);
        if reached || self.failures >= RETRIES {
            self.failures = 0;
            self.schedule.note_checked();
        }
        let (client, release) = match found {
            Ok(found) => found,
            Err(error) => {
                if std::mem::take(&mut self.manual) {
                    self.say(Told::Notice(error.to_string()));
                }
                return;
            }
        };
        let newer = compare_versions(&release.version, &self.site.running) > 0;
        if !newer || !self.manual && self.left.as_deref() == Some(&release.version) {
            // A card for a version the feed no longer names goes.
            if matches!(&self.asking, Asking::Card(open) if open.card.version != release.version) {
                self.say(Told::Card(None));
                self.close_prompt(PromptChoice::Dismiss);
            }
            if std::mem::take(&mut self.manual) {
                self.say(Told::Notice(format!(
                    "LUCID {} is the latest version.",
                    self.site.running
                )));
            }
            return;
        }
        match &self.plan {
            Plan::ByHand(how) => {
                let how = how.clone();
                self.offer_by_hand(release.version, how);
            }
            _ => match release.asset(self.site.kind) {
                Ok(asset) => self.load(client, asset, release.version),
                Err(error) => {
                    if std::mem::take(&mut self.manual) {
                        self.say(Told::Notice(error.to_string()));
                    }
                }
            },
        }
    }

    fn load(&mut self, client: Updates, asset: lucid_updater::Asset, version: String) {
        self.schedule.download_started();
        let mut last = UpdateState::new(UpdatePhase::Download, version.clone(), 0.0);
        // A card that asks stays; the newer download renames it when it is in.
        let shown = self.manual && !matches!(self.asking, Asking::Card(_));
        last.manual = shown;
        self.loading = Some(Loading {
            version: version.clone(),
            shown,
            progress: None,
            last,
        });
        let (site, back) = (self.site.clone(), self.back.clone());
        std::thread::spawn(move || {
            let mut said = std::time::Instant::now();
            let got = client.download(&asset, &site.updates, &mut |done, total| {
                // Ten times a second is enough for a bar; the last one starts "Verify".
                if done >= total || said.elapsed() >= Duration::from_millis(100) {
                    said = std::time::Instant::now();
                    let _ = back.send(Msg::Progress(done, total));
                }
            });
            let _ = back.send(Msg::Downloaded(version, got));
        });
    }

    fn progress(&mut self, done: u64, total: u64) {
        let now = wall_f64((self.now)());
        let Some(loading) = &mut self.loading else {
            return;
        };
        let (done, total) = (bytes_f64(done), bytes_f64(total));
        let verify = total * VERIFY_SHARE;
        let progress = loading.progress.get_or_insert_with(|| {
            let weights = Weights {
                download: total,
                verify,
                ready: 0.0,
            };
            UpdateProgress::new(weights, now)
        });
        // ponytail: no CPU load is read, so the estimate never takes the slower rate a busy machine would.
        let view = if done < total {
            progress.report(
                update_progress::UpdatePhase::Download,
                done,
                total,
                now,
                0.0,
            )
        } else {
            progress.report(update_progress::UpdatePhase::Verify, 0.0, verify, now, 0.0)
        };
        let phase = if done < total {
            UpdatePhase::Download
        } else {
            UpdatePhase::Verify
        };
        let mut card = UpdateState::new(phase, loading.version.clone(), view.fraction);
        card.eta = view.eta;
        card.manual = loading.shown;
        loading.last = card.clone();
        if loading.shown {
            self.say(Told::Card(Some(card)));
        }
    }

    fn downloaded(&mut self, version: &str, got: Result<Downloaded, Error>) {
        let shown = self.loading.take().is_some_and(|l| l.shown);
        self.schedule.download_ended();
        // A signature that is not this app's publisher's is as bad as a wrong hash.
        let got = got.map_err(|e| e.to_string()).and_then(|file| {
            if let Plan::Nsis { publisher } = &self.plan {
                nsis_command(&file.path, publisher)?;
            }
            Ok(file)
        });
        match got {
            Ok(file) => self.offer(version, file),
            Err(why) => {
                // A failed download by hand never lets a later one prompt through the snooze.
                self.manual = false;
                if shown {
                    self.say(Told::Card(None));
                    self.say(Told::Notice(format!(
                        "The download of LUCID {version} failed. {why}"
                    )));
                }
            }
        }
    }

    /// Whether the version the feed names may open or rename the card now, and whether a person asked. It counts
    /// also when an earlier check found a newer one: that one was withdrawn.
    fn may_offer(&mut self) -> Option<bool> {
        let manual = std::mem::take(&mut self.manual);
        // The card that is up takes the new name whatever the snooze says.
        if matches!(self.asking, Asking::Card(_)) || self.schedule.can_prompt(manual) {
            Some(manual)
        } else {
            None
        }
    }

    fn offer(&mut self, version: &str, file: Downloaded) {
        let may = self.may_offer();
        // The card that is up gives way to this version, so nothing offers the other downloads any more.
        if !matches!(self.asking, Asking::Closing) {
            remove_others(&self.site.updates, &[version, &self.site.running]);
        }
        let Some(manual) = may else {
            self.hide_progress();
            return;
        };
        // A fleet that cannot be read is never "no lanes": the update waits.
        let prompt = update_prompt(version, self.lanes.check().as_ref());
        let mut card = UpdateState::new(UpdatePhase::Ready, version, 1.0);
        card.detail = Some(prompt.detail.clone());
        card.choices = prompt.choices.iter().map(|c| c.label.clone()).collect();
        card.manual = manual;
        self.show(card, Offer::Install(prompt, file));
    }

    fn offer_by_hand(&mut self, version: String, how: String) {
        let Some(manual) = self.may_offer() else {
            return;
        };
        let page = self.site.source.download_page(&version);
        let mut card = UpdateState::new(UpdatePhase::Available, version, 0.0);
        card.detail = Some(how);
        card.choices = vec![DOWNLOAD_PAGE.to_owned(), LATER.to_owned()];
        card.manual = manual;
        self.show(card, Offer::ByHand(page));
    }

    /// Takes a progress card away when nothing is to be asked. A card that asks stays.
    fn hide_progress(&self) {
        if !matches!(self.asking, Asking::Card(_)) {
            self.say(Told::Card(None));
        }
    }

    fn show(&mut self, card: UpdateState, offer: Offer) {
        // The window clears the card when a button is pressed, so the same card again changes nothing.
        if let Asking::Card(open) = &self.asking
            && open.card.version == card.version
        {
            return;
        }
        self.schedule.prompt_opened();
        self.say(Told::Card(Some(card.clone())));
        self.asking = Asking::Card(Box::new(Open { card, offer }));
    }

    fn close_prompt(&mut self, choice: PromptChoice) {
        self.asking = Asking::Nothing;
        self.schedule.prompt_closed(choice);
    }

    fn chosen(&mut self, version: &str, index: usize) {
        let open = match std::mem::take(&mut self.asking) {
            // A press on a card that was replaced on its way here is for buttons that are gone.
            Asking::Card(open) if open.card.version == version => open,
            other => {
                self.asking = other;
                return;
            }
        };
        self.say(Told::Card(None));
        match open.offer {
            Offer::ByHand(page) => {
                if index == 0 {
                    self.say(Told::Open(page));
                }
                // Either way it is not asked again for a day; About asks at once.
                self.close_prompt(PromptChoice::Later);
            }
            Offer::Install(prompt, file) => {
                let action = prompt
                    .choices
                    .get(index)
                    .map_or(Action::Later, |c| c.action);
                match decide_install(action, &prompt.stop, &mut self.lanes) {
                    Decision::Install => match self.prepare(&open.card.version, &file) {
                        Ok(installing) => {
                            self.asking = Asking::Closing;
                            self.say(Told::Install(installing));
                        }
                        Err(why) => {
                            self.lanes.release();
                            self.say(Told::Warn(WAITS.to_owned(), why));
                            self.close_prompt(PromptChoice::Dismiss);
                        }
                    },
                    Decision::Waits(why) => {
                        self.say(Told::Warn(WAITS.to_owned(), why));
                        self.close_prompt(PromptChoice::Dismiss);
                    }
                    _ => self.close_prompt(PromptChoice::Later),
                }
            }
        }
    }

    /// Everything of an install that can fail while the window is still there to say so.
    fn prepare(&self, version: &str, file: &Downloaded) -> Result<Installing, String> {
        // Asked again: an MSI may have been installed, or the folder closed, since the app started.
        if let Plan::ByHand(why) = self.site.plan() {
            return Err(why);
        }
        let (how, kept) = match &self.plan {
            Plan::Nsis { publisher } => {
                let held = file.open_checked().map_err(|e| e.to_string())?;
                let command = nsis_command(&file.path, publisher)?;
                let kept = kept_file(&self.site.updates, &self.site.running);
                (How::Setup(Box::new(command), held), kept)
            }
            Plan::Appimage { file: target } => {
                let staged = StagedAppImage::new(file, target).map_err(|e| e.to_string())?;
                let kept = Some(staged.kept().to_owned());
                (How::AppImage(staged), kept)
            }
            _ => return Err("This install does not replace itself.".to_owned()),
        };
        Ok(Installing {
            how,
            note: Note::new(&self.site.running, version, kept),
            updates: self.site.updates.clone(),
        })
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the bar needs no more than an f64 holds"
)]
fn bytes_f64(n: u64) -> f64 {
    n as f64
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a time in ms is exact in an f64"
)]
fn wall_f64(ms: i64) -> f64 {
    ms as f64
}

/// The pending install, taken by `main` once the window is gone.
pub(crate) type Pending = Arc<Mutex<Option<Installing>>>;

/// The install that waits, if the person chose one.
pub(crate) fn take(pending: &Pending) -> Option<Installing> {
    lock(pending).take()
}

#[cfg(test)]
mod package_run;
#[cfg(test)]
mod tests;
