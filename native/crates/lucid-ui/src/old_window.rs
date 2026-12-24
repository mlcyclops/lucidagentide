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
use crate::areas::{AreaCtx, AreaId, ShellEvent};

/// The preference that turns the old window on; it holds from the next start.
pub const SETTING: &str = "lucid.old-window";
/// How long the window has to say what would be lost, before it closes without an answer.
const LAST_WORDS: f64 = 0.7;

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

impl OldWindows {
    /// Offers the old window in the window behind `ctx`.
    pub fn install(self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(id(), self));
    }

    fn of(ctx: &Context) -> Option<Self> {
        ctx.data(|d| d.get_temp(id()))
    }
}

/// Which areas this build does not have, or `None` while the app does not offer the old window.
pub(crate) fn offered(ctx: &Context) -> Option<&'static [AreaId]> {
    OldWindows::of(ctx).map(|o| o.without)
}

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
    Some(Place::new(area.title(), at))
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

/// Opens `place`, or shows the toast `say` when the old window is off.
pub fn open_or(ctx: &AreaCtx<'_>, place: Place, say: impl FnOnce() -> ToastOpts) {
    if ctx.old_window() {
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

/// A button to `place`; nothing while the old window is off.
pub fn button_to(ui: &mut Ui, ctx: &AreaCtx<'_>, label: &str, place: Place) -> bool {
    let shown = ctx.old_window();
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
pub(crate) struct OldPage {
    view: View,
    pub(crate) place: Place,
    loaded: bool,
    failed: Option<String>,
    leaving: Leaving,
    answers: Answers,
    /// What the bar says beside the title, and until when. A toast would lie over the page, and hide it.
    notice: Option<(String, f64)>,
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

    /// Asks the page what would be lost, and closes it when nothing would.
    pub(crate) fn leave(&mut self, now: f64) {
        self.view.blur();
        if self.failed.is_some() || !self.loaded {
            self.leaving = Leaving::Asked { until: now };
            return;
        }
        self.view
            .tell(Map::from_iter([("leave".to_owned(), true.into())]));
        self.leaving = Leaving::Asked {
            until: now + LAST_WORDS,
        };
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
                Event::Failed(why) => self.failed = Some(why),
                Event::Closed => wishes.push(Wish::Closed),
                Event::Message(m) => wishes.extend(self.message(ui, ctx, &host, m, now)),
                _ => {}
            }
        }
        for (call, value) in std::mem::take(&mut *lock(&self.answers)) {
            self.view.tell(answer(call, &value));
        }
        if let Leaving::Asked { until } = self.leaving {
            if until <= now {
                wishes.push(Wish::Closed);
            } else {
                let left = Duration::from_secs_f64((until - now).clamp(0.0, LAST_WORDS));
                ui.request_repaint_after(left);
            }
        }
        // A press outside the page takes the keyboard back; the page gets it with a press into it.
        if ui.input(|i| i.pointer.any_pressed()) {
            self.view.blur();
        }
        if let Some(why) = &self.failed {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(24.0)), |ui| {
                ui.heading("This page could not be shown");
                ui.label(why);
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
            "leave" if matches!(self.leaving, Leaving::Asked { .. }) => {
                let said = m.fields.remove("leave").unwrap_or_default();
                let what = said["lost"].as_str().unwrap_or_default().trim().to_owned();
                let kept = Kept::of(&said);
                if what.is_empty() {
                    keep(ctx, kept);
                    return Some(Wish::Closed);
                }
                self.leaving = Leaving::Lose { what, kept };
                None
            }
            _ => None,
        }
    }

    /// The question before something is lost. The page is hidden while it is asked.
    /// Whether it is asked.
    fn question(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, rect: Rect, now: f64) -> bool {
        let Leaving::Lose { what, kept } = &self.leaving else {
            return false;
        };
        let (what, kept) = (what.clone(), kept.clone());
        let title = format!("Close {}?", self.place.title);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(24.0)), |ui| {
            ui.heading(title);
            ui.label(format!("{what} Closing now loses it."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Close anyway").clicked() {
                    keep(ctx, kept);
                    // Its requests end before the view does.
                    self.view
                        .tell(Map::from_iter([("end".to_owned(), true.into())]));
                    self.leaving = Leaving::Asked { until: now + 0.2 };
                    ui.request_repaint();
                }
                if ui.button("Stay").clicked() {
                    self.leaving = Leaving::No;
                    ui.request_repaint();
                }
            });
        });
        true
    }
}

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
