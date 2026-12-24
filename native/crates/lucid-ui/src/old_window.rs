// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What is not ported opens in the old window (ADR-R010): `desktop/renderer` as one web view over this window, at one
//! place, with a bar above it that leads back. The app installs [`OldWindows`] when the setting is on; without it
//! nothing here is offered and every entry says what it said before.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Context, EmbeddedView, Id, Rect, Sense, Ui, vec2};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use lucid_webview::message::LucidMessage;
use lucid_webview::views::{Event, Source, View, ViewId, Views};
use lucid_webview::window::answer;
use serde_json::{Map, Value, json};

use crate::areas::chat::parts::send_to_chat::SendToChat;
use crate::areas::{AreaCtx, AreaId, Relaunch, ShellEvent};

/// The preference that turns the old window on or off; it holds from the next start.
pub const SETTING: &str = "lucid.old-window";
/// Whether the old window is on while neither `LUCID_OLD_WINDOW` nor the setting says. The start and the Developer card
/// both read it here.
pub const DEFAULT_ON: bool = false;
/// How long the page has to say what would be lost, before the user is asked instead.
const LAST_WORDS: f64 = 0.7;
/// How long the page's requests get to end before its view does.
const END: f64 = 0.2;

/// Whether the old window is on: `LUCID_OLD_WINDOW` first (`1` or `0`), then the setting, then [`DEFAULT_ON`].
#[must_use]
pub fn is_on(variable: Option<&str>, setting: Option<&str>) -> bool {
    let said = |v: Option<&str>| match v.map(str::trim) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    };
    said(variable)
        .or_else(|| said(setting))
        .unwrap_or(DEFAULT_ON)
}

/// How long the bar says that a file was saved.
const NOTICE: f64 = 8.0;

/// Hands the app's answer to a call back to the page.
pub type Reply = Box<dyn FnOnce(Value) + Send>;
/// Answers one of the page's calls: its name, its argument, and where the answer goes.
pub type Answer = Arc<dyn Fn(&str, Value, Reply) + Send + Sync>;
/// The old window at a place, or `None` while there is no engine.
pub type Open = Arc<dyn Fn(&str) -> Option<Source> + Send + Sync>;

/// What the app gives for it.
#[derive(Clone)]
pub struct OldWindows {
    /// The queue to the web views.
    pub views: Views,
    /// Makes the old window at a place.
    pub open: Open,
    /// Answers the page's calls.
    pub answer: Answer,
    /// Areas this build does not have, so Search does not list them.
    pub without: &'static [AreaId],
}

impl fmt::Debug for OldWindows {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OldWindows").finish_non_exhaustive()
    }
}

fn id() -> Id {
    Id::unique("lucid-old-windows")
}

/// Why the old window cannot start on this machine.
#[derive(Clone)]
struct Cannot(Arc<str>);

impl OldWindows {
    /// Offers the old window in the window behind `ctx`.
    pub fn install(self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(id(), self));
    }

    fn of(ctx: &Context) -> Option<Self> {
        ctx.data(|d| d.get_temp(id()))
    }
}

/// The old window is switched on and cannot start here: nothing offers it for the rest of this run, every entry says
/// what it says without it, and the Developer card says `why`.
pub fn cannot_start(ctx: &Context, why: &str) {
    ctx.data_mut(|d| {
        d.remove::<OldWindows>(id());
        d.insert_temp(id(), Cannot(why.into()));
    });
}

/// Why the old window cannot start here, when it is switched on and cannot.
pub(crate) fn why_not(ctx: &Context) -> Option<Arc<str>> {
    ctx.data(|d| d.get_temp::<Cannot>(id())).map(|c| c.0)
}

/// Which areas this build does not have, or `None` while the app does not offer the old window.
pub(crate) fn offered(ctx: &Context) -> Option<&'static [AreaId]> {
    OldWindows::of(ctx).map(|o| o.without)
}

/// Places that stay closed while the old window is on, so their entries say what they say without it. A sign-in
/// started in the store or in "Sign in and share" comes back through a `lucid://` link, and nothing hands that link
/// to the page. The tour and the mascot's card would show and set the old app, not this one.
const CLOSED: &[&str] = &["plugins", "share", "tour", "settings/miniLucid"];

/// A place of the old window (`desktop/renderer/companion.ts`) and what the bar above it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The bar's title.
    pub title: String,
    /// The name of the place.
    pub at: String,
}

impl Place {
    /// A place.
    pub fn new(title: impl Into<String>, at: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            at: at.into(),
        }
    }

    /// The card `sec` of the old Settings.
    pub fn setting(title: &str, sec: &str) -> Self {
        Self::new(format!("Settings: {title}"), format!("settings/{sec}"))
    }

    /// Whether the old window shows this place.
    pub(crate) fn opens(&self) -> bool {
        !CLOSED.contains(&self.at.as_str())
    }
}

/// Where the area opens that is not ported.
pub fn of_area(area: AreaId) -> Option<Place> {
    let at = match area {
        AreaId::Creator => "creator",
        AreaId::Design => "design",
        AreaId::Kgw => "world",
        AreaId::Viz => "viz",
        AreaId::Orbit => "orbit",
        AreaId::Onboarding => "tour",
        AreaId::Mascot => "settings/miniLucid",
        _ => return None,
    };
    Some(Place::new(area.title(), at)).filter(Place::opens)
}

/// Entries of the old rail and menus that have no area here: title, place, and words Search finds them by.
pub const MORE: &[(&str, &str, &str)] = &[
    ("Meetings", "meetings", "hub/decisions/action items"),
    ("Trainer", "trainer", "coverage/drill/lessons"),
    (
        "Engineering Reports",
        "reports",
        "brief/podcast/after action",
    ),
    ("Agent Builder", "agentBuilder", "canvas/workflow/nodes"),
    ("Games and guides", "games", "arcade/trivia/provider guides"),
    (
        "Plugin store",
        "plugins",
        "worlds/marketplace/purchases/sign in",
    ),
    ("Share session (live)", "share", "invite/relay/guest"),
    ("Role KG Packs", "kgpacks", "marketplace/knowledge"),
    ("System resources", "resources", "gpu/cpu/memory"),
];

/// Opens `place`, or shows the toast `say` when the old window is off or the place stays closed.
pub fn open_or(ctx: &AreaCtx<'_>, place: Place, say: impl FnOnce() -> ToastOpts) {
    if ctx.old_window() && place.opens() {
        ctx.raise(ShellEvent::of(place));
    } else {
        ctx.toast(say());
    }
}

/// The toast about something this version does not have.
pub fn missing(what: &str) -> ToastOpts {
    ToastOpts::new(
        format!("{what} is not in this version yet"),
        "The Rust app does not have it so far. Use the Electron app for it.",
    )
    .tone(ToastTone::Info)
}

/// A button to `place`; nothing while the old window is off or the place stays closed.
pub fn button_to(ui: &mut Ui, ctx: &AreaCtx<'_>, label: &str, place: Place) -> bool {
    let shown = ctx.old_window() && place.opens();
    if shown && ui.button(label).clicked() {
        ctx.raise(ShellEvent::of(place));
    }
    shown
}

/// What the bar or the page asks of the window this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wish {
    /// The page is gone or may go.
    Closed,
    Minimize,
    Maximize,
}

#[derive(Debug)]
enum Leaving {
    No,
    /// The page was asked what would be lost; it has until then.
    Asked {
        until: f64,
    },
    /// It did not answer in time. The user decides, and an answer that still comes counts.
    Silent,
    /// It closes then, whatever the page says.
    Ending {
        until: f64,
    },
    /// It named something; the user decides.
    Lose {
        what: String,
        kept: Kept,
    },
}

/// What the page had not sent: it goes on in the conversation here, also when the user closes it over what is lost.
#[derive(Debug, Clone, Default)]
struct Kept {
    /// The text of its message box.
    draft: String,
    unsent: Unsent,
}

/// A picture of a prompt: its data URL and its name.
pub(crate) type Picture = (String, Option<String>);

/// What the page had not sent beyond the text of its message box. Raised once when the window closes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unsent {
    /// The pictures on its message box.
    pub(crate) pictures: Vec<Picture>,
    /// The ids of the files on its message box. The engine holds the files.
    pub(crate) files: Vec<String>,
    /// The prompts that waited behind a running turn, oldest first.
    pub(crate) staged: Vec<UnsentPrompt>,
}

/// A prompt that waited behind a running turn, with its pictures and its files as the engine described them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UnsentPrompt {
    pub(crate) text: String,
    pub(crate) pictures: Vec<Picture>,
    pub(crate) files: Vec<Value>,
}

/// The old window has closed: the conversation looks at the session again.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Returned;

impl Kept {
    /// Reads the page's answer to `leave` (`Leaving` in `desktop/renderer/companion.ts`).
    fn of(said: &Value) -> Self {
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let pictures = |v: &Value| {
            let picture = |p: &Value| {
                let name = p["name"].as_str().map(str::to_owned);
                Some((p["dataUrl"].as_str()?.to_owned(), name))
            };
            list(v).iter().filter_map(picture).collect()
        };
        let prompt = |p: &Value| UnsentPrompt {
            text: p["text"].as_str().unwrap_or_default().to_owned(),
            pictures: pictures(&p["pictures"]),
            files: list(&p["files"]),
        };
        let id = |f: &Value| f.as_str().map(str::to_owned);
        Self {
            draft: said["draft"].as_str().unwrap_or_default().trim().to_owned(),
            unsent: Unsent {
                pictures: pictures(&said["pictures"]),
                files: list(&said["files"]).iter().filter_map(id).collect(),
                staged: list(&said["staged"]).iter().map(prompt).collect(),
            },
        }
    }
}

type Answers = Arc<Mutex<Vec<(u64, Value)>>>;

/// The open old window.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four facts about one page that do not depend on each other"
)]
pub(crate) struct OldPage {
    view: View,
    pub(crate) place: Place,
    loaded: bool,
    failed: Option<String>,
    leaving: Leaving,
    answers: Answers,
    /// What the bar says beside the title, and until when. A toast would lie over the page, and hide it.
    notice: Option<(String, f64)>,
    /// The question has just come up: the keyboard goes to Stay.
    to_stay: bool,
    /// The page gave the keyboard back (F6): it goes to the bar.
    to_bar: bool,
    /// The page asked for a restart of LUCID: the app restarts once the page has closed.
    relaunch: bool,
}

impl OldPage {
    /// Opens `place`; `None` while there is no engine or the old window is off.
    pub(crate) fn open(ctx: &Context, place: Place) -> Option<Self> {
        let host = OldWindows::of(ctx)?;
        let view = host.views.open((host.open)(&place.at)?);
        // It is drawn from the next frame on; without this the host closes it after this one.
        host.views.keep();
        Some(Self {
            view,
            place,
            loaded: false,
            failed: None,
            leaving: Leaving::No,
            answers: Answers::default(),
            notice: None,
            to_stay: false,
            to_bar: false,
            relaunch: false,
        })
    }

    /// What the bar says beside the title.
    pub(crate) fn notice(&self, now: f64) -> Option<&str> {
        let (text, until) = self.notice.as_ref()?;
        (now < *until).then_some(text)
    }

    /// Shows another place in the window that is already open.
    pub(crate) fn go(&mut self, place: Place) {
        self.view
            .tell(Map::from_iter([("open".to_owned(), json!(place.at))]));
        self.place = place;
        self.leaving = Leaving::No;
    }

    /// Whether the page handed the keyboard to the bar since the last call.
    pub(crate) fn takes_bar(&mut self) -> bool {
        std::mem::take(&mut self.to_bar)
    }

    /// Whether the user is being asked about closing.
    pub(crate) fn asks(&self) -> bool {
        matches!(self.leaving, Leaving::Silent | Leaving::Lose { .. })
    }

    /// The answer Stay: the page shows again.
    pub(crate) fn stay(&mut self) {
        self.leaving = Leaving::No;
        self.relaunch = false;
    }

    /// Asks the page what would be lost, and closes it when nothing would. While the user is asked already, the
    /// question stays.
    pub(crate) fn leave(&mut self, now: f64) {
        self.view.blur();
        if self.asks() || matches!(self.leaving, Leaving::Ending { .. }) {
            return;
        }
        if self.failed.is_some() || !self.loaded {
            self.leaving = Leaving::Ending { until: now };
            return;
        }
        self.view
            .tell(Map::from_iter([("leave".to_owned(), true.into())]));
        self.leaving = Leaving::Asked {
            until: now + LAST_WORDS,
        };
    }

    /// Ends the page's requests, then its view.
    fn end(&mut self, now: f64) {
        self.view
            .tell(Map::from_iter([("end".to_owned(), true.into())]));
        self.leaving = Leaving::Ending { until: now + END };
    }

    /// Reads what the page said and draws it into `rect`, under a question when leaving would lose something.
    pub(crate) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, rect: Rect) -> Vec<Wish> {
        let mut wishes = Vec::new();
        let Some(host) = OldWindows::of(ui.ctx()) else {
            return vec![Wish::Closed];
        };
        host.views.keep();
        let now = ui.input(|i| i.time);
        for event in self.view.events() {
            match event {
                Event::Loaded => self.loaded = true,
                // A view that never started will not start for the next entry either.
                Event::Failed(why) if !self.loaded => {
                    cannot_start(ui.ctx(), &why);
                    ctx.toast(
                        ToastOpts::new("Pages of the earlier app cannot be shown here", why)
                            .tone(ToastTone::Info),
                    );
                    wishes.push(Wish::Closed);
                }
                Event::Failed(why) => self.failed = Some(why),
                Event::Closed => wishes.push(Wish::Closed),
                Event::Message(m) => wishes.extend(self.message(ui, ctx, &host, m, now)),
                _ => {}
            }
        }
        for (call, value) in std::mem::take(&mut *lock(&self.answers)) {
            self.view.tell(answer(call, &value));
        }
        match self.leaving {
            Leaving::Asked { until } if until <= now => {
                self.leaving = Leaving::Silent;
                self.to_stay = true;
            }
            Leaving::Ending { until } if until <= now => {
                wishes.push(Wish::Closed);
                if self.relaunch {
                    let _ticket = ctx.relaunch(Relaunch::App);
                }
            }
            Leaving::Asked { until } | Leaving::Ending { until } => {
                let left = Duration::from_secs_f64((until - now).clamp(0.0, LAST_WORDS));
                ui.request_repaint_after(left);
            }
            _ => {}
        }
        // A press outside the page takes the keyboard back; the page gets it with a press into it.
        if ui.input(|i| i.pointer.any_pressed()) {
            self.view.blur();
        }
        if let Some(why) = &self.failed {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(24.0)), |ui| {
                ui.heading("This page stopped working");
                ui.label(why);
                ui.label(
                    "Back to LUCID returns to the conversation. Open the page again from there.",
                );
            });
            return wishes;
        }
        if self.question(ui, ctx, rect, now) {
            return wishes;
        }
        if !self.loaded {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.centered_and_justified(egui::Ui::spinner);
            });
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.add(
                EmbeddedView::new(place_of(self.view.id()))
                    .above()
                    .size(rect.size()),
            );
        });
        wishes
    }

    fn message(
        &mut self,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
        host: &OldWindows,
        mut m: LucidMessage,
        now: f64,
    ) -> Option<Wish> {
        match m.kind.as_str() {
            // F6 in the page: the keyboard goes to the bar, where Enter leads back.
            "window" if m.fields.get("window").and_then(Value::as_str) == Some("bar") => {
                self.view.blur();
                self.to_bar = true;
                ui.request_repaint();
                None
            }
            // The page's buttons that restart LUCID: this app is the one that restarts, after the page had its say.
            "window" if m.fields.get("window").and_then(Value::as_str) == Some("relaunch") => {
                self.relaunch = true;
                self.leave(now);
                None
            }
            "window" => match m.fields.get("window")?.as_str()? {
                "minimize" => Some(Wish::Minimize),
                "maximize" => Some(Wish::Maximize),
                "close" => {
                    self.leave(now);
                    None
                }
                _ => None,
            },
            "call" => {
                let call = m.fields.get("call")?.as_u64()?;
                let arg = m.fields.remove("arg").unwrap_or_default();
                let name = m.fields.get("name")?.as_str()?;
                let (answers, wake) = (Arc::clone(&self.answers), ui.ctx().clone());
                let reply = Box::new(move |value| {
                    lock(&answers).push((call, value));
                    wake.request_repaint();
                });
                (host.answer)(name, arg, reply);
                None
            }
            "copied" => {
                ui.copy_text(m.fields.get("text")?.as_str()?.to_owned());
                None
            }
            "outside" => {
                // Checked again where it leaves the app.
                let _ = ctx.open_external(m.fields.get("url")?.as_str()?);
                None
            }
            "downloaded" => {
                let path = m.fields.get("path")?.as_str()?;
                let ok = m.fields.get("ok") == Some(&Value::Bool(true));
                let what = if ok { "Saved" } else { "Not saved" };
                self.notice = Some((format!("{what}: {path}"), now + NOTICE));
                ui.request_repaint_after(Duration::from_secs_f64(NOTICE));
                None
            }
            "leave" if matches!(self.leaving, Leaving::Asked { .. } | Leaving::Silent) => {
                let said = m.fields.remove("leave").unwrap_or_default();
                let what = said["lost"].as_str().unwrap_or_default().trim().to_owned();
                let kept = Kept::of(&said);
                if what.is_empty() {
                    keep(ctx, kept);
                    self.end(now);
                    return None;
                }
                self.to_stay = !self.asks();
                self.leaving = Leaving::Lose { what, kept };
                None
            }
            _ => None,
        }
    }

    /// The question before something is lost, or about a page that does not answer. The page is hidden while it is
    /// asked. Whether it is asked.
    fn question(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, rect: Rect, now: f64) -> bool {
        let (text, close, kept) = match &self.leaving {
            Leaving::Lose { what, kept } => (
                format!("{what} Closing now loses it."),
                "Close anyway",
                kept.clone(),
            ),
            Leaving::Silent => (SILENT.to_owned(), "Close", Kept::default()),
            _ => return false,
        };
        let title = format!("Close {}?", self.place.title);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(24.0)), |ui| {
            ui.heading(title);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(close).clicked() {
                    keep(ctx, kept);
                    self.end(now);
                    ui.request_repaint();
                }
                let stay = ui.button("Stay");
                if std::mem::take(&mut self.to_stay) {
                    stay.request_focus();
                }
                if stay.clicked() {
                    self.stay();
                    ui.request_repaint();
                }
            });
        });
        true
    }
}

/// What the user is asked when the page did not say in time what would be lost.
const SILENT: &str = "The page is not answering. Close it and lose what you typed there?";

/// What the page had not sent goes on in the conversation here.
fn keep(ctx: &AreaCtx<'_>, kept: Kept) {
    if !kept.draft.is_empty() {
        ctx.raise(ShellEvent::of(SendToChat(kept.draft)));
    }
    if kept.unsent != Unsent::default() {
        ctx.raise(ShellEvent::of(kept.unsent));
    }
}

/// The name of the place the window reserves for `view` ([`egui::EmbeddedView`]).
pub fn place_of(view: ViewId) -> Id {
    Id::unique(("lucid-web-view", view))
}

/// Room for the view under a bar `high` points tall.
pub(crate) fn split(ui: &mut Ui, high: f32) -> (Rect, Rect) {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    (bar, ui.available_rect_before_wrap())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::{NoEngine, Requests};

    #[test]
    fn a_place_that_stays_closed_says_what_it_said_without_the_old_window() {
        let requests = Requests::default();
        requests.set_old_window(Some(&[]));
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &NoEngine);
        for at in CLOSED {
            open_or(&ctx, Place::new("There", *at), || missing("It"));
        }
        assert_eq!(requests.take_toasts().len(), CLOSED.len());
        assert!(requests.take_events().is_empty(), "none of them opens");
        open_or(&ctx, Place::new("Trainer", "trainer"), || missing("It"));
        assert_eq!(requests.take_events().len(), 1);
        assert_eq!(requests.take_toasts().len(), 0);
        // Sign-in cannot come back to the store or to sharing; the tour and the mascot are those of the old app.
        assert_eq!(CLOSED, ["plugins", "share", "tour", "settings/miniLucid"]);
        assert_eq!(of_area(AreaId::Onboarding), None);
        assert_eq!(of_area(AreaId::Mascot), None);
        assert!(of_area(AreaId::Kgw).is_some());
    }

    #[test]
    fn the_variable_decides_before_the_setting_and_the_setting_before_the_default() {
        for setting in [None, Some("1"), Some("0")] {
            assert!(is_on(Some("1"), setting));
            assert!(!is_on(Some("0"), setting));
        }
        assert!(is_on(None, Some("1")));
        assert!(!is_on(None, Some("0")));
        assert_eq!(is_on(None, None), DEFAULT_ON);
        assert_eq!(is_on(Some(""), Some("on")), DEFAULT_ON);
    }
}
