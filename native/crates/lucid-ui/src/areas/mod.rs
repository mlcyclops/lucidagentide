// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Feature areas of the UI, one module per area of `desktop/renderer/`.
//!
//! This file is the one contract area units code against: [`AreaId`] names every area, [`Area`]
//! is what an area draws, and [`AreaCtx`] is what the shell hands it each frame. An area unit
//! owns `areas/<module>/` and replaces that module's `area()` constructor; it never edits this
//! file. There is no plugin system and no dynamic registration: [`create`] is a plain match.
//! A slice's own event is a type in its own file, see [`ShellEvent`]; a slice of the
//! conversation is one file under `chat/parts/`, see the "How to add a slice" note there.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::path::PathBuf;

use crate::old_window;
use egui::{Rect, RichText, Ui};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::ToastOpts;

use self::jobs::recovery::machine::Trigger;
use self::jobs::recovery::{Outcome, RunId, RunOpts};
use self::settings::security::net_status::{NetView, Readiness};

pub mod ask_lucid;
pub mod chat;
pub(crate) mod context_meter;
pub mod creator;
pub mod design;
pub mod fleet;
pub mod ide;
pub mod jobs;
pub mod kgw;
pub mod knowledge_flat;
pub(crate) mod lucid_art;
pub mod mascot;
pub mod meetings;
pub(crate) mod omp_lists;
pub mod onboarding;
pub mod orbit;
pub(crate) mod palette;
pub(crate) mod plain_sight;
pub mod preview;
pub mod providers;
pub mod remote;
pub mod repo_git;
pub mod reports;
pub(crate) mod seen;
pub mod settings;
pub mod shell;
pub mod skills_plugins;
pub mod vault;
pub mod viz;

/// Every feature area of the port plan (`docs/parity/plan.md`, wave U2 and U3 area modules).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed list of plan.md area modules"
)]
pub enum AreaId {
    /// Boot, overlays, first run and the parts of the chrome the shell unit ports.
    Shell,
    /// The conversation: transcript and composer.
    Chat,
    /// Settings, an overlay in the original (ADR-0615).
    Settings,
    /// Providers, models and MCP.
    Providers,
    /// The secret vault.
    Vault,
    /// Fleet lanes and agents.
    Fleet,
    /// Ask Lucid, the side conversation.
    AskLucid,
    /// Jobs, attention, updates and about.
    Jobs,
    /// Skills and plugins, an overlay in the original.
    SkillsPlugins,
    /// The flat knowledge graph views.
    KnowledgeFlat,
    /// Repository, git and sessions.
    RepoGit,
    /// Remote agents and collaboration.
    Remote,
    /// Engineering Reports, a dialog in the original.
    Reports,
    /// The Meetings panel.
    Meetings,
    /// Preview browser; hosts a `lucid-webview` embedded view (ADR-R002).
    Preview,
    /// The Agent Builder, a side panel; its code is `fleet/builder`.
    AgentBuilder,
    /// The Editor panel, read-only (ADR-R003).
    Ide,
    /// Tour, trivia and seasons.
    Onboarding,
    /// The LUCID mascot.
    Mascot,
    /// Fleet Orbit.
    Orbit,
    /// The design editor.
    Design,
    /// Creator Studio, an overlay in the original.
    Creator,
    /// Knowledge World (3D).
    Kgw,
    /// Agent Worlds and Visualize (3D).
    Viz,
}

impl AreaId {
    /// Every area, in rail order.
    pub const ALL: [Self; 24] = [
        Self::Chat,
        Self::Fleet,
        Self::Orbit,
        Self::AskLucid,
        Self::KnowledgeFlat,
        Self::Meetings,
        Self::Kgw,
        Self::Viz,
        Self::Remote,
        Self::Preview,
        Self::AgentBuilder,
        Self::Ide,
        Self::RepoGit,
        Self::Jobs,
        Self::Reports,
        Self::Design,
        Self::Mascot,
        Self::Onboarding,
        Self::Providers,
        Self::Vault,
        Self::SkillsPlugins,
        Self::Creator,
        Self::Settings,
        Self::Shell,
    ];

    /// The module name under `areas/`, as in plan.md.
    pub fn module(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Chat => "chat",
            Self::Settings => "settings",
            Self::Providers => "providers",
            Self::Vault => "vault",
            Self::Fleet => "fleet",
            Self::AskLucid => "ask_lucid",
            Self::Jobs => "jobs",
            Self::SkillsPlugins => "skills_plugins",
            Self::KnowledgeFlat => "knowledge_flat",
            Self::RepoGit => "repo_git",
            Self::Remote => "remote",
            Self::Reports => "reports",
            Self::Meetings => "meetings",
            Self::Preview => "preview",
            Self::AgentBuilder => "fleet/builder",
            Self::Ide => "ide",
            Self::Onboarding => "onboarding",
            Self::Mascot => "mascot",
            Self::Orbit => "orbit",
            Self::Design => "design",
            Self::Creator => "creator",
            Self::Kgw => "kgw",
            Self::Viz => "viz",
        }
    }

    /// One-line title, used on the rail and in headings.
    pub fn title(self) -> &'static str {
        match self {
            Self::Shell => "Shell",
            Self::Chat => "Conversation",
            Self::Settings => "Settings",
            Self::Providers => "Providers and models",
            Self::Vault => "Vault",
            Self::Fleet => "Fleet",
            Self::AskLucid => "Ask Lucid",
            Self::Jobs => "Jobs and updates",
            Self::SkillsPlugins => "Skills and plugins",
            Self::KnowledgeFlat => "Knowledge graph",
            Self::RepoGit => "Repository and sessions",
            Self::Remote => "Remote agents",
            Self::Reports => "Engineering Reports",
            Self::Meetings => "Meetings",
            Self::Preview => "Preview",
            Self::AgentBuilder => "Agent Builder",
            Self::Ide => "Editor",
            Self::Onboarding => "Tour",
            Self::Mascot => "Mascot",
            Self::Orbit => "Fleet Orbit",
            Self::Design => "Design editor",
            Self::Creator => "Creator Studio",
            Self::Kgw => "Knowledge World",
            Self::Viz => "Visualize",
        }
    }

    /// Glyph name in the kit's icon set (`lucid_ui_kit::widgets::icons`).
    pub fn icon(self) -> &'static str {
        match self {
            Self::Shell => "layout",
            Self::Chat => "chat",
            Self::Settings => "sliders",
            Self::Providers | Self::AgentBuilder => "spark",
            Self::Vault => "lock",
            Self::Fleet => "bolt",
            Self::AskLucid => "sparkle",
            Self::Jobs => "clock",
            Self::SkillsPlugins => "plugins",
            Self::KnowledgeFlat => "graph",
            Self::RepoGit => "git",
            Self::Remote => "link",
            Self::Reports => "report",
            Self::Meetings => "calendar",
            Self::Preview => "eye",
            Self::Ide => "terminal",
            Self::Onboarding => "info",
            Self::Mascot => "star",
            Self::Orbit => "share",
            Self::Design => "pen",
            Self::Creator => "volume",
            Self::Kgw => "grove",
            Self::Viz => "visualize",
        }
    }

    /// Opens over the main area with a scrim instead of replacing it, as the right-edge asides
    /// do in the original (`#settings`, `#skillsDir`, `#creatorStudio`, ADR-0615).
    pub fn is_overlay(self) -> bool {
        matches!(self, Self::Settings | Self::SkillsPlugins | Self::Creator)
    }

    /// Has a rail entry. The shell area is the chrome itself and has none.
    pub fn on_rail(self) -> bool {
        self != Self::Shell
    }
}

/// What the title bar's model badge says of full auto ([`Area::mode_mark`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModeMark {
    /// Nothing to say: the engine confirmed another mode, or there is none yet.
    #[default]
    Off,
    /// The engine confirmed full auto.
    Full,
    /// The mode could not be read.
    Unread,
    /// Full auto was the last confirmed mode, and it could not be read since.
    UnreadWasFull,
}

/// What a feature area draws. One instance per area lives for the life of the window.
pub trait Area: fmt::Debug {
    /// Which area this is.
    fn id(&self) -> AreaId;

    /// Work of this area that closing the window would lose. The default has none.
    fn at_risk(&self) -> Vec<crate::shell::AtRisk> {
        Vec::new()
    }

    /// One-line title; defaults to [`AreaId::title`].
    fn title(&self) -> &str {
        self.id().title()
    }

    /// Kit icon name; defaults to [`AreaId::icon`].
    fn icon(&self) -> &str {
        self.id().icon()
    }

    /// Draws the area into the main area (or into its overlay, see [`AreaId::is_overlay`]).
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>);

    /// Draws into the head of the side panel this area is in, right to left from its close button.
    /// The default draws nothing.
    fn head_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Runs once a frame whether or not the area is drawn, for work started here that must
    /// finish after the user has moved on. The default does nothing.
    fn background(&mut self, _ctx: &AreaCtx<'_>) {}

    /// Draws the composer slot under the main area. The shell calls it only for
    /// [`AreaId::Chat`]; the default shows the not-ported state.
    fn composer_ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        not_ported_note(ui, "The composer");
    }

    /// Floating slot: where this area floats over the window while it is floated (Ask Lucid
    /// docked right, docked bottom or floating, `ask_lucid_panel.ts`). `window` is the window
    /// rect below the title bar. `None` (the default) draws nothing and the shell drops the
    /// float. The shell asks every frame, so the area moves or resizes by answering differently.
    fn floating_rect(&mut self, _window: Rect, _ctx: &AreaCtx<'_>) -> Option<Rect> {
        None
    }

    /// Draws the floated area into the rect [`Area::floating_rect`] gave, over every other
    /// area and overlay. Returns true to close the float (its close button, Esc typed inside).
    fn floating_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) -> bool {
        false
    }

    /// What the shell tells assistive technology about [`Area::floating_ui`] when it draws a
    /// dialog, and whether that dialog blocks the window behind it. `None` (the default) for a
    /// float that is not a dialog.
    fn floating_dialog(&mut self) -> Option<FloatingDialog> {
        None
    }

    /// Asked every frame: what the model badge of the title bar says of full auto.
    fn mode_mark(&self) -> ModeMark {
        ModeMark::Off
    }

    /// Title bar chip slot: one compact chip right of the LUCID mark (`#tbAskLucid`). The shell
    /// calls it for every area each frame, in [`AreaId::ALL`] order; the default draws nothing.
    fn titlebar_chip_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Metrics rail slot: one tile in the right inspector (the Jobs tile). The shell calls it
    /// for every area each frame, in [`AreaId::ALL`] order; the default draws nothing.
    fn metrics_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Docks the area floats over the page (`.share-dock`), drawn every frame whatever area is
    /// open. `window` is the whole window. Returns where they are. The default draws nothing.
    fn docks_ui(&mut self, _ui: &mut Ui, _window: Rect, _ctx: &AreaCtx<'_>) -> Vec<Rect> {
        Vec::new()
    }

    /// Status bar slot, laid out from the right: what the area has minimized. The shell calls it
    /// for every area each frame, last [`AreaId::ALL`] entry first; the default draws nothing.
    fn status_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Asked every frame for every area, drawn or not: true asks the shell to float this area
    /// (a dialog shown whatever area is active, as the vault's agent credential request). The
    /// shell draws the first area that asks in its own dialog slot, above the float (Ask Lucid),
    /// while no other dialog is shown; the float shortcut never replaces it.
    fn wants_float(&mut self, _ctx: &AreaCtx<'_>) -> bool {
        false
    }

    /// Observes a [`ShellEvent`]. Every area gets every event, drawn or not, at the start of
    /// the frame after it was raised.
    fn on_event(&mut self, _event: &ShellEvent, _ctx: &AreaCtx<'_>) {}
}

/// A floated dialog ([`Area::floating_dialog`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatingDialog {
    /// Its accessible name: the heading it draws.
    pub title: String,
    /// Draws a backdrop, and nothing behind it takes input (`.modal-ov`).
    pub modal: bool,
}

/// A button of area `id` outside the rail was pressed: opens it, or closes it when it shows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PressArea(pub(crate) AreaId);

/// Something that happened to the window, sent to every area ([`Area::on_event`]).
///
/// # How to add an event
///
/// Do not add a variant. Declare the event as a `pub(crate)` type in the slice's own file (`pub`
/// when a test under `tests/` names it), in a module other areas can reach, and raise it with
/// [`ShellEvent::of`]; whoever cares reads it with [`ShellEvent::get`]. The Editor's "Send to
/// chat" is one (`chat/parts/send_to_chat.rs`). The type is `Debug + Eq + Send + Sync + 'static`,
/// so it holds no `f64`. An area matches the variants it handles and ends with `_ => {}`, so no
/// area needs an arm for anyone else's event; the price is that a variant an area should handle
/// is ignored without a compile error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShellEvent {
    /// The first-run role step is over (`promptForRole` in app.ts): this install had no role before. The
    /// right rail lands on the Agents then, unless a view was already chosen (`adoptFirstRunDefault`).
    FirstRoleChosen,
    /// A workspace folder was opened.
    WorkspaceOpened(PathBuf),
    /// Show a snippet in the Editor panel (`openIde`, "View in IDE" on a chat code block).
    OpenInIde {
        /// Panel title.
        title: String,
        /// The code.
        code: String,
        /// Fence language, empty when none.
        language: String,
    },
    /// The shell opened a surface that shares the right edge (Settings, the knowledge graph,
    /// Preview, ...), so the Editor panel closes.
    RightSurfaceOpened,
    /// A chat turn ended, however it ended (the `finally` of `renderChatTurn`, app.ts).
    TurnEnded,
    /// What the recovery supervisor needs from the conversation.
    Recovery(RecoveryEvent),
    /// Main was asked to load or start a session: Send waits for one of the next three.
    SessionSwitching,
    /// Main holds this session: the conversation shows it.
    SessionOpened {
        /// Session id.
        id: String,
    },
    /// Main holds a new, empty session.
    SessionReset,
    /// The switch was refused: nothing changed.
    SessionKept,
    /// Settings was asked to show a card or category (`openSettingsTo`, app.ts). Raise it with
    /// [`AreaCtx::open`] of [`AreaId::Settings`].
    SettingsTarget(&'static str),
    /// An event a slice declared in its own file ([`ShellEvent::of`]).
    Slice(SliceEvent),
}

impl ShellEvent {
    /// Wraps a slice's own event type, to raise it with [`AreaCtx::raise`].
    pub fn of<T: Any + fmt::Debug + Eq + Send + Sync>(event: T) -> Self {
        Self::Slice(SliceEvent(std::sync::Arc::new(event)))
    }

    /// The slice event of type `T` this is, if it is one.
    pub fn get<T: Any>(&self) -> Option<&T> {
        let Self::Slice(e) = self else {
            return None;
        };
        let any: &dyn Any = &*e.0;
        any.downcast_ref()
    }
}

/// The payload of [`ShellEvent::Slice`]: a value of a type its slice declares. Two are equal
/// when they hold equal values of the same type.
#[derive(Clone)]
pub struct SliceEvent(std::sync::Arc<dyn SlicePayload>);

trait SlicePayload: Any + fmt::Debug + Send + Sync {
    fn same(&self, other: &dyn Any) -> bool;
}

impl<T: Any + fmt::Debug + Eq + Send + Sync> SlicePayload for T {
    fn same(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<T>() == Some(self)
    }
}

impl fmt::Debug for SliceEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl PartialEq for SliceEvent {
    fn eq(&self, other: &Self) -> bool {
        let other: &dyn Any = &*other.0;
        (*self.0).same(other)
    }
}

impl Eq for SliceEvent {}

/// A step of the shell's recovery run that the conversation carries out.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecoveryEvent {
    /// Follow the running turn again; answer with [`AreaCtx::recovery_remedy`].
    Reattach(RunId),
    /// A run started. `holds_banner`: it serves the live turn view, so the manual Reconnect
    /// banner waits for it (`hooks.defers`).
    Started {
        /// Whether the banner is held until [`RecoveryEvent::Ended`].
        holds_banner: bool,
    },
    /// Reload the thread from the session; answer with [`AreaCtx::recovery_remedy`].
    Resync(RunId),
    /// The user pressed "Try again" on a give-up notice.
    Retry,
    /// The engine behind the window was replaced: live turn views are stale.
    EngineReplaced,
    /// No run is in flight any more.
    Ended,
}

/// What the conversation tells the recovery supervisor, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecoveryMsg {
    /// [`AreaCtx::recovery_trigger`].
    Trigger(Trigger, RunOpts),
    /// [`AreaCtx::recovery_moved_on`].
    MovedOn,
    /// [`AreaCtx::recovery_remedy`].
    Remedy(RunId, Outcome),
}

/// A native file dialog an area asks for ([`AreaCtx::file_dialog`]), as the Electron
/// `lucid:pickFolder`, `lucid:pickFile` and `lucid:saveTextFile` channels (desktop/main.ts:801-842).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileDialog {
    /// Choose or create a folder.
    PickFolder {
        /// Dialog title; empty takes "Choose or create a workspace folder".
        title: String,
        /// Folder the dialog starts in.
        default_path: Option<PathBuf>,
        /// Label of the accept button; empty takes the platform's.
        button_label: String,
    },
    /// Choose an existing file.
    PickFile {
        /// Dialog title; empty takes "Choose a file".
        title: String,
        /// File type filters; none shows all files.
        filters: Vec<FileFilter>,
    },
    /// Choose one or more existing files; answers [`FileDialogResult::PickedMany`].
    PickFiles {
        /// Dialog title; empty takes "Choose a file".
        title: String,
        /// File type filters; none shows all files.
        filters: Vec<FileFilter>,
    },
    /// Choose a path and write `text` there, owner-only (0600 where the OS honors it).
    SaveText {
        /// Dialog title; empty takes "Save file".
        title: String,
        /// Suggested file name (its base name only is used).
        default_name: String,
        /// File type filters.
        filters: Vec<FileFilter>,
        /// The text to write. Not shown by `Debug`.
        text: String,
    },
}

impl fmt::Debug for FileDialog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PickFolder { title, .. } => f
                .debug_struct("PickFolder")
                .field("title", title)
                .finish_non_exhaustive(),
            Self::PickFile { title, .. } => f
                .debug_struct("PickFile")
                .field("title", title)
                .finish_non_exhaustive(),
            Self::PickFiles { title, .. } => f
                .debug_struct("PickFiles")
                .field("title", title)
                .finish_non_exhaustive(),
            Self::SaveText { title, text, .. } => f
                .debug_struct("SaveText")
                .field("title", title)
                .field("text_len", &text.len())
                .finish_non_exhaustive(),
        }
    }
}

/// One file type filter of a [`FileDialog`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileFilter {
    /// What the user sees, e.g. "Lucid vault backup".
    pub name: String,
    /// Extensions without the dot.
    pub extensions: Vec<String>,
}

impl FileFilter {
    /// A filter named `name` over `extensions`.
    pub fn new(
        name: impl Into<String>,
        extensions: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            name: name.into(),
            extensions: extensions.into_iter().map(Into::into).collect(),
        }
    }
}

/// How a [`FileDialog`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileDialogResult {
    /// The chosen path (for [`FileDialog::SaveText`], the path written).
    Picked(PathBuf),
    /// The files chosen in [`FileDialog::PickFiles`].
    PickedMany(Vec<PathBuf>),
    /// The user cancelled.
    Cancelled,
    /// No dialog could be shown, or the save failed; a short message for the user.
    Failed(String),
}

/// Names one [`AreaCtx::file_dialog`] request, to collect its result later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DialogTicket(u64);

/// Runs native file dialogs for the shell. `lucid-app` supplies the real one; tests use
/// [`FakeDialogs`].
pub trait FileDialogs: fmt::Debug {
    /// Starts `dialog`; its result comes back from [`FileDialogs::poll`] under `ticket`.
    fn open(&mut self, ticket: DialogTicket, dialog: FileDialog);

    /// Takes the results of dialogs that ended since the last poll.
    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)>;
}

/// The dialogs of a window with none: every request fails at once.
#[derive(Debug, Default)]
pub struct NoDialogs {
    done: Vec<DialogTicket>,
}

impl FileDialogs for NoDialogs {
    fn open(&mut self, ticket: DialogTicket, _dialog: FileDialog) {
        self.done.push(ticket);
    }

    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)> {
        self.done
            .drain(..)
            .map(|t| {
                (
                    t,
                    FileDialogResult::Failed("file dialogs are not available".into()),
                )
            })
            .collect()
    }
}

/// A [`FileDialogs`] for tests: records each request and answers each with the next scripted
/// result ([`FileDialogResult::Cancelled`] when the script runs out).
#[derive(Debug, Default)]
pub struct FakeDialogs {
    /// Every dialog asked for, oldest first.
    pub asked: Vec<FileDialog>,
    /// Answers, front first.
    pub script: VecDeque<FileDialogResult>,
    done: Vec<(DialogTicket, FileDialogResult)>,
}

impl FileDialogs for FakeDialogs {
    fn open(&mut self, ticket: DialogTicket, dialog: FileDialog) {
        self.asked.push(dialog);
        let r = self
            .script
            .pop_front()
            .unwrap_or(FileDialogResult::Cancelled);
        self.done.push((ticket, r));
    }

    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)> {
        std::mem::take(&mut self.done)
    }
}

/// Creates the area for `id`. Each arm calls the area module's own constructor.
pub fn create(id: AreaId) -> Box<dyn Area> {
    match id {
        AreaId::Shell => shell::area(),
        AreaId::Chat => chat::area(),
        AreaId::Settings => settings::area(),
        AreaId::Providers => providers::area(),
        AreaId::Vault => vault::area(),
        AreaId::Fleet => fleet::area(),
        AreaId::AskLucid => ask_lucid::area(),
        AreaId::Jobs => jobs::area(),
        AreaId::SkillsPlugins => skills_plugins::area(),
        AreaId::KnowledgeFlat => knowledge_flat::area(),
        AreaId::RepoGit => repo_git::area(),
        AreaId::Reports => reports::area(),
        AreaId::Remote => remote::area(),
        AreaId::Meetings => meetings::area(),
        AreaId::Preview => preview::area(),
        AreaId::AgentBuilder => fleet::builder::area(),
        AreaId::Ide => ide::area(),
        AreaId::Onboarding => onboarding::area(),
        AreaId::Mascot => mascot::area(),
        AreaId::Orbit => orbit::area(),
        AreaId::Design => design::area(),
        AreaId::Creator => creator::area(),
        AreaId::Kgw => kgw::area(),
        AreaId::Viz => viz::area(),
    }
}

/// What the shell hands an area each frame: the theme, requests to the shell (toasts,
/// navigation) and the engine.
#[derive(Debug)]
pub struct AreaCtx<'a> {
    palette: &'static Palette,
    requests: &'a Requests,
    engine: &'a dyn Engine,
    prefs: &'a dyn UiPrefs,
    time: f64,
}

impl<'a> AreaCtx<'a> {
    /// A context over the given theme, request queue and engine (the shell builds one per frame;
    /// area tests build their own and read the [`Requests`] back).
    pub fn new(palette: &'static Palette, requests: &'a Requests, engine: &'a dyn Engine) -> Self {
        Self {
            palette,
            requests,
            engine,
            prefs: &NoPrefs,
            time: 0.0,
        }
    }

    /// Takes what areas told the recovery supervisor, for the shell.
    pub(crate) fn take_recovery(&self) -> Vec<RecoveryMsg> {
        self.requests.take_recovery()
    }

    /// The same context at egui time `time`, for work [`Area::background`] does without a `Ui`.
    #[must_use]
    pub fn with_time(self, time: f64) -> Self {
        Self { time, ..self }
    }

    /// This frame's egui time in seconds (`ui.input(|i| i.time)`).
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Asks the shell's recovery supervisor to look into a stuck turn (`superviseRecovery`).
    pub fn recovery_trigger(&self, trigger: Trigger, opts: RunOpts) {
        self.requests
            .recovery
            .borrow_mut()
            .push(RecoveryMsg::Trigger(trigger, opts));
    }

    /// Whether the startup recovery is restoring the previous session: nothing may then change
    /// the folder or delete a session.
    #[must_use]
    pub fn restoring(&self) -> bool {
        self.requests.restoring.get()
    }

    /// Starts or ends that hold (the startup recovery only).
    #[expect(clippy::fn_params_excessive_bools, reason = "a flag being set")]
    pub(crate) fn hold_restore(&self, on: bool) {
        self.requests.restoring.set(on);
    }

    /// Whether the conversation said a turn runs now.
    pub(crate) fn turn_running(&self) -> bool {
        self.requests.turn() == Some(true)
    }

    /// Tells the shell whether a turn runs in the conversation, drawn or not.
    #[expect(clippy::fn_params_excessive_bools, reason = "a flag being set")]
    pub(crate) fn turn_runs(&self, runs: bool) {
        self.requests.turn.set(Some(runs));
    }

    /// The turn a recovery run served is no longer the one on screen (`hooks.alive()` false).
    pub fn recovery_moved_on(&self) {
        self.requests
            .recovery
            .borrow_mut()
            .push(RecoveryMsg::MovedOn);
    }

    /// Answers [`RecoveryEvent::Reattach`] or [`RecoveryEvent::Resync`] of run `run`.
    pub fn recovery_remedy(&self, run: RunId, outcome: Outcome) {
        self.requests
            .recovery
            .borrow_mut()
            .push(RecoveryMsg::Remedy(run, outcome));
    }

    /// The network as the shell's monitor last saw it.
    pub fn net(&self) -> std::cell::Ref<'a, NetSnapshot> {
        self.requests.net.borrow()
    }

    pub(crate) fn set_net(&self, view: Option<&NetView>, ready: Readiness) {
        self.requests.set_net(view, ready);
    }

    /// The model chip's place on screen and its widget, once the title bar drew it.
    pub(crate) fn model_chip(&self) -> Option<(Rect, egui::Id)> {
        self.requests.model_chip.get()
    }

    pub(crate) fn set_login_dot(&self, dot: LoginDot) {
        self.requests.login.set(dot);
    }

    /// The same context over `prefs` (a context from [`AreaCtx::new`] keeps none: reads find
    /// nothing and writes fail with [`PrefsWriteError::NoStore`]).
    #[must_use]
    pub fn with_prefs(self, prefs: &'a dyn UiPrefs) -> Self {
        Self { prefs, ..self }
    }

    /// The UI preferences store: what the renderer keeps in `localStorage`.
    pub fn prefs(&self) -> &'a dyn UiPrefs {
        self.prefs
    }

    /// Floats `id` over the window after this frame (`askLucid().open()`, the `data-ask-lucid`
    /// buttons); its [`Area::floating_rect`] places it. The last request of a frame wins.
    pub fn float(&self, id: AreaId) {
        self.requests.float.set(Some(id));
    }

    /// Switches the window to the theme `id` (theme.ts `THEMES`) after this frame, as the title
    /// bar's theme menu does; an unknown id falls back to the default. The last request wins.
    pub fn set_theme(&self, id: &str) {
        *self.requests.theme.borrow_mut() = Some(id.to_owned());
    }

    /// Raises `event` for every area ([`Area::on_event`]) at the start of the next frame.
    pub fn raise(&self, event: ShellEvent) {
        self.requests.events.borrow_mut().push(event);
    }

    /// Asks for a native file dialog after this frame. Keep the ticket and call
    /// [`AreaCtx::dialog_result`] on later frames; the dialog runs while the window keeps drawing.
    pub fn file_dialog(&self, dialog: FileDialog) -> DialogTicket {
        let n = self.requests.next_ticket.get();
        self.requests.next_ticket.set(n + 1);
        let t = DialogTicket(n);
        self.requests.dialogs.borrow_mut().push((t, dialog));
        t
    }

    /// Takes the result of the dialog `ticket` names, once it ended. A result is handed out once.
    pub fn dialog_result(&self, ticket: DialogTicket) -> Option<FileDialogResult> {
        self.requests.dialog_results.borrow_mut().remove(&ticket)
    }

    /// Asks for a relaunch after this frame: the app (`lucid:relaunch`, desktop/main.ts:1573)
    /// or the engine only (`lucid:engineRestart`, desktop/main.ts:1543). An app relaunch asked
    /// in the same frame as an engine restart wins, since it restarts the engine too. Keep the
    /// ticket and call [`AreaCtx::relaunch_result`] on later frames to learn how it ended.
    pub fn relaunch(&self, what: Relaunch) -> RelaunchTicket {
        if self.requests.relaunch.get() != Some(Relaunch::App) {
            self.requests.relaunch.set(Some(what));
        }
        let n = self.requests.next_ticket.get();
        self.requests.next_ticket.set(n + 1);
        let t = RelaunchTicket(n);
        self.requests.relaunch_tickets.borrow_mut().push(t);
        t
    }

    /// Takes how the relaunch `ticket` names ended, once it did. Handed out once.
    pub fn relaunch_result(&self, ticket: RelaunchTicket) -> Option<RelaunchOutcome> {
        self.requests.relaunch_results.borrow_mut().remove(&ticket)
    }

    /// Whether what is not ported opens in the old window.
    pub fn old_window(&self) -> bool {
        self.requests.has_old_window()
    }

    /// Whether this build has the area `id` in the old window.
    pub(crate) fn in_old_window(&self, id: AreaId) -> bool {
        let without = self.requests.old_window.get();
        without.is_some_and(|w| !w.contains(&id))
    }

    /// The active palette, for token colors (`palette().color("accent")`).
    pub fn palette(&self) -> &'static Palette {
        self.palette
    }

    /// Shows a toast after this frame.
    pub fn toast(&self, opts: ToastOpts) {
        self.requests.toasts.borrow_mut().push(opts);
    }

    /// Dismisses the toasts shown under `key` ([`ToastOpts::key`]) after this frame.
    pub fn dismiss_toast(&self, key: &'static str) {
        self.requests.dismissed.borrow_mut().push(key);
    }

    /// Opens `id` after this frame, as a rail press on it would (an overlay area opens over the
    /// main area). The last request of a frame wins.
    pub fn open(&self, id: AreaId) {
        self.requests.open.set(Some(id));
    }

    /// Opens `url` in the user's browser after this frame, as `lucid:openExternal` does in the
    /// Electron app. Areas use this and never `egui::Context::open_url`, so the http(s)-only
    /// rule of `desktop/navigation_policy.ts` (`openExternalHttp`) holds in one place.
    ///
    /// # Errors
    /// [`ExternalUrlRefused`] when `url` is not `http://` or `https://` with a host, or carries
    /// userinfo, a control character or whitespace. Nothing is opened then.
    pub fn open_external(&self, url: &str) -> Result<(), ExternalUrlRefused> {
        if !is_external_http_url(url) {
            return Err(ExternalUrlRefused);
        }
        self.requests.external.borrow_mut().push(url.to_owned());
        Ok(())
    }

    /// The engine handle for async calls.
    pub fn engine(&self) -> &'a dyn Engine {
        self.engine
    }
}

/// What [`AreaCtx::relaunch`] restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the two Electron channels, lucid:relaunch and lucid:engineRestart"
)]
pub enum Relaunch {
    /// Quit and start the app again (`app.relaunch(); app.quit()`).
    App,
    /// Restart the engine and keep the window (`restartEngine`).
    Engine,
}

/// Names one [`AreaCtx::relaunch`] request, to collect its outcome later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelaunchTicket(u64);

/// How a relaunch ended (what the recovery code of `restartEngine` reports).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelaunchOutcome {
    /// The engine restarted and passed its health check.
    Healthy,
    /// The engine answered its health check, so it was left alone (`engine-healthy`).
    LeftRunning,
    /// Refused: the engine restarted too often in a short time.
    TooManyRestarts,
    /// Not possible in this build or state; a short message for the user.
    NotPossible(String),
    /// Tried and failed (the app could not start again, the engine did not come back); a short
    /// message for the user.
    Failed(String),
}

/// The UI preferences store: string values by key, what the renderer keeps in `localStorage`
/// (`lucid.model-favs`, `lucid.settings.layout`, `lucid.asklucid.dock.v1`; every key is listed
/// in PORTING.md). Values are whatever the area serializes; keys keep their renderer names.
pub trait UiPrefs: fmt::Debug {
    /// The value kept under `key` (`localStorage.getItem`).
    fn get(&self, key: &str) -> Option<String>;

    /// Keeps `value` under `key` (`localStorage.setItem`).
    ///
    /// # Errors
    /// [`PrefsWriteError`] when it could not be kept; what [`UiPrefs::get`] returns then is
    /// up to the store (the file store keeps the new value in memory).
    fn set(&self, key: &str, value: &str) -> Result<(), PrefsWriteError>;

    /// Drops `key` (`localStorage.removeItem`).
    ///
    /// # Errors
    /// As [`UiPrefs::set`].
    fn remove(&self, key: &str) -> Result<(), PrefsWriteError>;
}

/// A [`UiPrefs`] write that was not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrefsWriteError {
    /// The context has no store ([`AreaCtx::new`] without [`AreaCtx::with_prefs`]).
    NoStore,
    /// The store could not write; the text says why.
    Io(String),
}

impl fmt::Display for PrefsWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoStore => f.write_str("no preferences store"),
            Self::Io(why) => write!(f, "preferences not saved: {why}"),
        }
    }
}

impl std::error::Error for PrefsWriteError {}

/// The store of a context with none: nothing is found, nothing is kept.
#[derive(Debug, Clone, Copy)]
struct NoPrefs;

impl UiPrefs for NoPrefs {
    fn get(&self, _key: &str) -> Option<String> {
        None
    }

    fn set(&self, _key: &str, _value: &str) -> Result<(), PrefsWriteError> {
        Err(PrefsWriteError::NoStore)
    }

    fn remove(&self, _key: &str) -> Result<(), PrefsWriteError> {
        Err(PrefsWriteError::NoStore)
    }
}

/// A [`UiPrefs`] in memory: for tests, and for a window whose file store could not load.
#[derive(Debug, Default)]
pub struct MemPrefs {
    map: RefCell<BTreeMap<String, String>>,
}

impl MemPrefs {
    /// A store holding `entries`.
    pub fn from_entries(entries: BTreeMap<String, String>) -> Self {
        Self {
            map: RefCell::new(entries),
        }
    }

    /// Every entry, sorted by key.
    pub fn entries(&self) -> BTreeMap<String, String> {
        self.map.borrow().clone()
    }
}

impl UiPrefs for MemPrefs {
    fn get(&self, key: &str) -> Option<String> {
        self.map.borrow().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), PrefsWriteError> {
        self.map
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), PrefsWriteError> {
        self.map.borrow_mut().remove(key);
        Ok(())
    }
}

/// [`AreaCtx::open_external`] refused a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalUrlRefused;

impl std::fmt::Display for ExternalUrlRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("only http and https links with a host can be opened")
    }
}

impl std::error::Error for ExternalUrlRefused {}

/// Whether `url` may be handed to the OS browser: `http` or `https`, a non-empty host, no
/// userinfo, no whitespace, control character or backslash anywhere (`externalHttpUrl`).
fn is_external_http_url(url: &str) -> bool {
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once(':').map_or(authority, |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            authority
        }
    });
    !host.is_empty() && !authority.contains('@')
}

/// What areas asked of the shell during a frame, acted on when the frame ends.
#[derive(Debug, Default)]
pub struct Requests {
    toasts: RefCell<Vec<ToastOpts>>,
    dismissed: RefCell<Vec<&'static str>>,
    open: Cell<Option<AreaId>>,
    external: RefCell<Vec<String>>,
    float: Cell<Option<AreaId>>,
    relaunch: Cell<Option<Relaunch>>,
    relaunch_tickets: RefCell<Vec<RelaunchTicket>>,
    relaunch_results: RefCell<BTreeMap<RelaunchTicket, RelaunchOutcome>>,
    theme: RefCell<Option<String>>,
    events: RefCell<Vec<ShellEvent>>,
    next_ticket: Cell<u64>,
    dialogs: RefCell<Vec<(DialogTicket, FileDialog)>>,
    dialog_results: RefCell<BTreeMap<DialogTicket, FileDialogResult>>,
    recovery: RefCell<Vec<RecoveryMsg>>,
    /// The startup recovery is restoring the previous session.
    restoring: Cell<bool>,
    /// A turn runs in the conversation; `None` before the conversation said.
    turn: Cell<Option<bool>>,
    /// What is not ported opens in the old window ([`crate::old_window`]).
    /// `Some`: with the areas this build does not have.
    old_window: Cell<Option<&'static [AreaId]>>,
    /// What the shell's network monitor last saw.
    net: RefCell<NetSnapshot>,
    /// Where the title bar drew the model chip.
    model_chip: Cell<Option<(Rect, egui::Id)>>,
    /// A sign-in that used to work is gone: the chip's dot warns.
    login: Cell<LoginDot>,
}

/// The network as the shell's monitor last saw it, for the chat's stand-by card.
#[derive(Debug, Clone, Default)]
pub struct NetSnapshot {
    /// The engine's last view; `None` while the engine does not answer.
    pub view: Option<NetView>,
    /// The live model list landed.
    pub models_ready: bool,
}

/// Whether the model chip's dot warns about a lost sign-in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LoginDot {
    /// Nothing is lost.
    #[default]
    Fine,
    /// A lost sign-in waits for a new one.
    Lost,
}

impl Requests {
    /// Whether what is not ported opens in the old window.
    pub(crate) fn has_old_window(&self) -> bool {
        self.old_window.get().is_some()
    }

    /// Raises `event` for every area at the start of the next frame.
    pub(crate) fn raise(&self, event: ShellEvent) {
        self.events.borrow_mut().push(event);
    }

    /// Says whether the app offers the old window, and which areas this build does not have.
    pub(crate) fn set_old_window(&self, without: Option<&'static [AreaId]>) {
        self.old_window.set(without);
    }

    /// Takes every queued toast, oldest first.
    pub fn take_toasts(&self) -> Vec<ToastOpts> {
        self.toasts.take()
    }

    /// Whether a queued event or open request needs another frame to take effect.
    pub fn needs_frame(&self) -> bool {
        !self.events.borrow().is_empty() || self.open.get().is_some()
    }

    /// Whether a turn runs in the conversation, once it said ([`AreaCtx::turn_runs`]).
    pub(crate) fn turn(&self) -> Option<bool> {
        self.turn.get()
    }

    /// What the network monitor saw: the shell says so each frame, tests say their own.
    pub fn set_net(&self, view: Option<&NetView>, ready: Readiness) {
        let mut net = self.net.borrow_mut();
        net.models_ready = ready.models;
        // Called every frame: copy only a view that changed.
        if net.view.as_ref() != view {
            net.view = view.cloned();
        }
    }

    pub(crate) fn set_model_chip(&self, at: Rect, id: egui::Id) {
        self.model_chip.set(Some((at, id)));
    }

    pub(crate) fn login_dot(&self) -> LoginDot {
        self.login.get()
    }

    /// Takes the toast keys to dismiss.
    pub fn take_dismissed(&self) -> Vec<&'static str> {
        self.dismissed.take()
    }

    /// Takes the area to open, if one was asked for.
    pub fn take_open(&self) -> Option<AreaId> {
        self.open.take()
    }

    /// Takes the checked http(s) URLs to open in the user's browser, oldest first.
    pub fn take_external(&self) -> Vec<String> {
        self.external.take()
    }

    /// Takes the area to float, if one was asked for.
    pub fn take_float(&self) -> Option<AreaId> {
        self.float.take()
    }

    /// Takes the theme id asked for, if any.
    pub fn take_theme(&self) -> Option<String> {
        self.theme.take()
    }

    /// Takes what the conversation told the recovery supervisor, oldest first.
    pub fn take_recovery(&self) -> Vec<RecoveryMsg> {
        self.recovery.take()
    }

    /// Takes the events raised this frame, oldest first.
    pub fn take_events(&self) -> Vec<ShellEvent> {
        self.events.take()
    }

    /// Takes the file dialogs asked for, oldest first.
    pub fn take_dialogs(&self) -> Vec<(DialogTicket, FileDialog)> {
        self.dialogs.take()
    }

    /// Hands back the result of the dialog `ticket` names, for [`AreaCtx::dialog_result`].
    pub fn deliver_dialog(&self, ticket: DialogTicket, result: FileDialogResult) {
        self.dialog_results.borrow_mut().insert(ticket, result);
    }

    /// Takes the relaunch asked for, if any, with the tickets of every request it answers.
    pub fn take_relaunch(&self) -> Option<(Relaunch, Vec<RelaunchTicket>)> {
        self.relaunch
            .take()
            .map(|r| (r, self.relaunch_tickets.take()))
    }

    /// Hands `outcome` to every ticket in `tickets`, for [`AreaCtx::relaunch_result`].
    pub fn deliver_relaunch(&self, tickets: &[RelaunchTicket], outcome: &RelaunchOutcome) {
        let mut results = self.relaunch_results.borrow_mut();
        for t in tickets {
            results.insert(*t, outcome.clone());
        }
    }
}

/// HTTP method of an [`EngineCall`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `PUT`.
    Put,
    /// `DELETE`.
    Delete,
}

/// One call to the engine's local API. Its `Debug` shows the method, the path and the body
/// length only: a body can carry a credential (the vault area posts secret values).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineCall {
    /// Method.
    pub method: Method,
    /// Path, e.g. `/api/build-info`.
    pub path: String,
    /// JSON body, if any.
    pub body: Option<String>,
}

impl fmt::Debug for EngineCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineCall")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("body_len", &self.body.as_ref().map(String::len))
            .finish()
    }
}

impl EngineCall {
    /// A `GET` of `path`.
    pub fn get(path: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            path: path.into(),
            body: None,
        }
    }

    /// A `POST` of the JSON `body` to `path`.
    pub fn post(path: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            method: Method::Post,
            path: path.into(),
            body: Some(body.into()),
        }
    }
}

/// Why an engine call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineError {
    /// No engine is running (the Rust app does not start one yet).
    NotStarted,
    /// The engine answered with an error, or the call did not complete. The text is shown to
    /// the user: a short status message, never a raw response body or a credential.
    Failed(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotStarted => f.write_str("the engine is not running"),
            Self::Failed(why) => write!(f, "engine call failed: {why}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Called once with the response body of an [`EngineCall`], possibly from another thread.
pub type EngineReply = Box<dyn FnOnce(Result<String, EngineError>) + Send>;

/// A handle for async engine calls. `lucid-api` (PR #929) implements it later; the window uses
/// [`NoEngine`] until the engine start seam in `lucid-app` is wired.
pub trait Engine: fmt::Debug {
    /// Starts `call` and returns at once; `reply` runs when it completes, possibly before `call`
    /// returns ([`NoEngine`] does). An implementation that replies from another thread also
    /// requests an egui repaint. `reply` is `Send + 'static`, so an area lands the result through
    /// a channel or an `Arc<Mutex<_>>` it reads on a later frame.
    fn call(&self, call: EngineCall, reply: EngineReply);

    /// Whether an engine is running, for the status line.
    fn is_running(&self) -> bool;

    /// What the engine said beside its answers to changes that it saved (`savedNote`), each once. The shell shows them.
    fn take_notes(&self) -> Vec<String> {
        Vec::new()
    }

    /// The address a web view's frame loads `path_and_query` from, token and all, since a `src` cannot set a
    /// header. None when there is no engine to ask; only routes the engine opens to `?t=` answer it.
    fn src_url(&self, _path_and_query: &str) -> Option<String> {
        None
    }

    /// Starts a turn stream and returns at once (`streamChat` / `attachChat` with `readChat`,
    /// `desktop/renderer/bridge.ts`). The area polls the handle each frame; an implementation that
    /// delivers from another thread requests an egui repaint per event. The default, for engines
    /// that cannot stream, delivers a [`StreamCall::Lines`] body all at once through
    /// [`Engine::call`], and ends a turn stream at once with [`EngineError::NotStarted`].
    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        match call {
            StreamCall::Lines { path, body } => self.call(
                EngineCall::post(path, body),
                Box::new(move |r| {
                    sink.finish(r.map(|b| b.lines().for_each(|l| sink.line(l.to_owned()))));
                }),
            ),
            StreamCall::Send(_) | StreamCall::Attach { .. } => {
                sink.finish(Err(EngineError::NotStarted));
            }
        }
        stream
    }
}

/// A turn stream an area asks for ([`Engine::stream`]).
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum StreamCall {
    /// Send a prompt and stream its turn (`sendPrompt`, `POST /api/chat`).
    Send(lucid_api::SendPrompt),
    /// Adopt the running turn (`attachChat`): by `turn_id`, else by the last prompt this engine
    /// handle sent.
    Attach {
        /// The turn to adopt.
        turn_id: Option<String>,
    },
    /// `POST` the JSON `body` to `path` and read the NDJSON answer line by line, outside the chat
    /// turn (`askLucidStream`). Stopping it is dropping the [`EngineStream`]: only this read ends,
    /// and no chat turn is cancelled.
    Lines {
        /// The route.
        path: String,
        /// The JSON request body.
        body: String,
    },
}

/// As [`EngineCall`]'s: a [`StreamCall::Lines`] body can carry an invite link.
impl fmt::Debug for StreamCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send(prompt) => f.debug_tuple("Send").field(prompt).finish(),
            Self::Attach { turn_id } => f.debug_struct("Attach").field("turn_id", turn_id).finish(),
            Self::Lines { path, body } => f
                .debug_struct("Lines")
                .field("path", path)
                .field("body_len", &body.len())
                .finish(),
        }
    }
}

/// One thing an [`EngineStream`] delivered.
#[expect(
    clippy::large_enum_variant,
    reason = "nearly every item is an event, so boxing it would only add an allocation per token"
)]
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum StreamItem {
    /// A turn event, as `lucid_api` reads it off the stream.
    Event(lucid_api::ChatEvent),
    /// One line of a [`StreamCall::Lines`] answer, without its newline.
    Line(String),
    /// The stream ended: no event follows, delivered once. `Err` carries the user-facing line; the
    /// engine may still be running the turn, so it stays recoverable with [`StreamCall::Attach`],
    /// except after [`EngineError::NotStarted`], when nothing was sent.
    End(Result<(), EngineError>),
    /// The answer to an [`EngineStream::cancel`]: `Ok` once the turn is stopped, `Err` when the
    /// engine did not confirm it (`cancelChat` throws then). May come before or after
    /// [`StreamItem::End`].
    Stopped(Result<(), EngineError>),
}

/// What [`EngineStream::cancel`] runs; it answers through the sink with [`StreamSink::stopped`].
type CancelHook = std::sync::Arc<dyn Fn(StreamSink) + Send + Sync>;

#[derive(Default)]
struct StreamState {
    items: VecDeque<StreamItem>,
    ended: bool,
    cancel: Option<CancelHook>,
    cancelled: bool,
    detach: Option<Box<dyn FnOnce() + Send>>,
}

fn lock_stream(s: &std::sync::Mutex<StreamState>) -> std::sync::MutexGuard<'_, StreamState> {
    // Plain data; a panic elsewhere leaves it consistent.
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The area's end of a turn stream: [`EngineStream::poll`] each frame, [`EngineStream::cancel`]
/// for Stop. Dropping it ends the read (`detachChat`) but does not cancel the turn.
pub struct EngineStream(std::sync::Arc<std::sync::Mutex<StreamState>>);

impl fmt::Debug for EngineStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = lock_stream(&self.0);
        f.debug_struct("EngineStream")
            .field("queued", &s.items.len())
            .field("ended", &s.ended)
            .finish_non_exhaustive()
    }
}

impl Drop for EngineStream {
    fn drop(&mut self) {
        let f = {
            let mut s = lock_stream(&self.0);
            s.items.clear();
            s.detach.take()
        };
        if let Some(f) = f {
            f();
        }
    }
}

impl EngineStream {
    /// A new stream and the sink its engine feeds.
    pub fn new() -> (Self, StreamSink) {
        let s = std::sync::Arc::default();
        (Self(std::sync::Arc::clone(&s)), StreamSink(s))
    }

    /// Takes what arrived since the last poll, oldest first.
    pub fn poll(&self) -> Vec<StreamItem> {
        lock_stream(&self.0).items.drain(..).collect()
    }

    /// Stop the turn (`cancelChat`): ends the read and asks the engine to cancel it. The answer
    /// arrives as [`StreamItem::Stopped`]; after a failed one, call it again to retry.
    pub fn cancel(&self) {
        let f = {
            let mut s = lock_stream(&self.0);
            s.cancelled = true;
            if s.cancel.is_none() && s.ended {
                // The stream never had a turn.
                s.items.push_back(StreamItem::Stopped(Ok(())));
            }
            s.cancel.clone()
        };
        if let Some(f) = f {
            f(StreamSink(std::sync::Arc::clone(&self.0)));
        }
    }
}

/// The engine's end of an [`EngineStream`].
#[derive(Clone)]
pub struct StreamSink(std::sync::Arc<std::sync::Mutex<StreamState>>);

impl fmt::Debug for StreamSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StreamSink")
    }
}

impl StreamSink {
    /// Queues `event`; ignored once the stream ended.
    pub fn push(&self, event: lucid_api::ChatEvent) {
        let mut s = lock_stream(&self.0);
        if !s.ended {
            s.items.push_back(StreamItem::Event(event));
        }
    }

    /// Queues one line of a [`StreamCall::Lines`] answer; ignored once the stream ended.
    pub fn line(&self, line: String) {
        let mut s = lock_stream(&self.0);
        if !s.ended {
            s.items.push_back(StreamItem::Line(line));
        }
    }

    /// Ends the stream with `result`; only the first call counts.
    pub fn finish(&self, result: Result<(), EngineError>) {
        let mut s = lock_stream(&self.0);
        // The cancel hook stays: after a failed read the engine may still run the turn, and
        // `cancelChat` still stops it then.
        if !s.ended {
            s.ended = true;
            s.items.push_back(StreamItem::End(result));
        }
    }

    /// Answers an [`EngineStream::cancel`], also after the stream ended.
    pub fn stopped(&self, result: Result<(), EngineError>) {
        lock_stream(&self.0)
            .items
            .push_back(StreamItem::Stopped(result));
    }

    /// What every [`EngineStream::cancel`] runs, also after the stream ended. Runs at once when the
    /// area already cancelled. `f` gets the sink to answer through; holding its own clone would
    /// keep the stream alive forever.
    pub fn on_cancel(&self, f: impl Fn(Self) + Send + Sync + 'static) {
        let f: CancelHook = std::sync::Arc::new(f);
        let cancelled = {
            let mut s = lock_stream(&self.0);
            s.cancel = Some(std::sync::Arc::clone(&f));
            s.cancelled
        };
        if cancelled {
            f(self.clone());
        }
    }

    /// Sets what runs when the area drops its [`EngineStream`]: stop reading. Set it before the
    /// stream is handed out.
    pub fn on_detach(&self, f: impl FnOnce() + Send + 'static) {
        lock_stream(&self.0).detach = Some(Box::new(f));
    }
}

/// An [`Engine`] for tests that holds every call until the test releases it, so an area can be
/// checked while a call is in flight.
#[derive(Debug, Default)]
pub struct HeldEngine {
    held: std::sync::Mutex<Vec<(EngineCall, HeldReply)>>,
}

/// An [`EngineReply`] waiting in a [`HeldEngine`].
struct HeldReply(EngineReply);

impl fmt::Debug for HeldReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HeldReply")
    }
}

impl HeldEngine {
    /// The calls still held, oldest first.
    pub fn pending(&self) -> Vec<EngineCall> {
        self.lock().iter().map(|(c, _)| c.clone()).collect()
    }

    /// Answers the oldest held call with `result`; false when none is held.
    pub fn release(&self, result: Result<String, EngineError>) -> bool {
        let next = {
            let mut held = self.lock();
            (!held.is_empty()).then(|| held.remove(0))
        };
        next.map(|(_, HeldReply(reply))| reply(result)).is_some()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(EngineCall, HeldReply)>> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Engine for HeldEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.lock().push((call, HeldReply(reply)));
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The engine of a window with no engine: every call fails with [`EngineError::NotStarted`].
#[derive(Debug, Default, Clone, Copy)]
pub struct NoEngine;

impl Engine for NoEngine {
    fn call(&self, _call: EngineCall, reply: EngineReply) {
        reply(Err(EngineError::NotStarted));
    }

    fn is_running(&self) -> bool {
        false
    }
}

/// The honest placeholder of an area whose port has not landed.
#[derive(Debug)]
pub struct NotPorted {
    id: AreaId,
}

impl NotPorted {
    /// The placeholder for `id`.
    pub fn new(id: AreaId) -> Self {
        Self { id }
    }
}

impl Area for NotPorted {
    fn id(&self) -> AreaId {
        self.id
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        ui.heading(self.id.title());
        let open = format!("Open {}", self.id.title());
        let place = old_window::of_area(self.id);
        if place.is_none_or(|p| !old_window::button_to(ui, ctx, &open, p)) {
            not_ported_note(ui, self.id.title());
        }
    }
}

/// The one-line "not ported yet" message under `what`.
fn not_ported_note(ui: &mut Ui, what: &str) {
    lucid_ui_kit::widgets::one_line_label(
        ui,
        &format!("{what} is not ported to the Rust app yet. Use the Electron app for it."),
    );
    ui.label(RichText::new("Nothing here is wired to the engine.").weak());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_external_takes_http_and_https_with_a_host_only() {
        for ok in [
            "https://techlead187.com/docs?a=1#x",
            "HTTP://127.0.0.1:7811/",
            "https://[::1]:8443/cb",
        ] {
            assert!(is_external_http_url(ok), "{ok} should open");
        }
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "lucid://auth?code=1",
            "https://",
            "https:///path",
            "https://user:pw@example.com/",
            "https://example.com\\@evil.test/",
            "https://exa mple.com/",
            "https://example.com/a\\b",
            "https://example.com/\n",
            "//example.com",
            "",
        ] {
            assert!(!is_external_http_url(bad), "{bad:?} must be refused");
        }
    }
    use std::collections::HashSet;

    #[test]
    fn all_lists_each_area_once_and_create_matches() {
        let set: HashSet<_> = AreaId::ALL.iter().collect();
        assert_eq!(set.len(), AreaId::ALL.len());
        for id in AreaId::ALL {
            assert_eq!(create(id).id(), id, "{}", id.module());
        }
    }

    #[test]
    fn plan_module_names() {
        let mut got: Vec<_> = AreaId::ALL.iter().map(|a| a.module()).collect();
        got.sort_unstable();
        let mut want = vec![
            "shell",
            "chat",
            "settings",
            "providers",
            "vault",
            "fleet",
            "ask_lucid",
            "jobs",
            "skills_plugins",
            "knowledge_flat",
            "repo_git",
            "remote",
            "reports",
            "meetings",
            "preview",
            "fleet/builder",
            "ide",
            "onboarding",
            "mascot",
            "orbit",
            "design",
            "creator",
            "kgw",
            "viz",
        ];
        want.sort_unstable();
        assert_eq!(got, want);
    }

    #[test]
    fn titles_have_no_long_dashes() {
        for id in AreaId::ALL {
            assert!(!id.title().contains(['\u{2013}', '\u{2014}']), "{id:?}");
        }
    }

    #[test]
    fn no_engine_replies_not_started() {
        let got = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sink = std::sync::Arc::clone(&got);
        NoEngine.call(
            EngineCall::get("/api/build-info"),
            Box::new(move |r| *sink.lock().expect("lock") = Some(r)),
        );
        assert_eq!(
            *got.lock().expect("lock"),
            Some(Err(EngineError::NotStarted))
        );
    }

    #[test]
    fn slice_events_compare_by_type_and_value() {
        #[derive(Debug, PartialEq, Eq)]
        struct A(u8);
        #[derive(Debug, PartialEq, Eq)]
        struct B(u8);
        let e = ShellEvent::of(A(1));
        assert_eq!(e.get::<A>(), Some(&A(1)));
        assert_eq!(e.get::<B>(), None);
        assert_eq!(ShellEvent::TurnEnded.get::<A>(), None);
        assert_eq!(e, ShellEvent::of(A(1)));
        assert_ne!(e, ShellEvent::of(A(2)));
        assert_ne!(e, ShellEvent::of(B(1)));
        assert_eq!(format!("{e:?}"), "Slice(A(1))");
    }

    #[test]
    fn requests_drain_in_order_and_last_open_wins() {
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        ctx.toast(ToastOpts::new("a", ""));
        ctx.toast(ToastOpts::new("b", ""));
        ctx.open(AreaId::Vault);
        ctx.open(AreaId::Settings);
        let titles: Vec<_> = q.take_toasts().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["a", "b"]);
        assert!(q.take_toasts().is_empty(), "take empties the queue");
        assert_eq!(q.take_open(), Some(AreaId::Settings));
        assert_eq!(q.take_open(), None);
    }

    #[test]
    fn engine_call_debug_hides_the_body() {
        let c = EngineCall::post("/api/vault/set", r#"{"value":"SECRET-MARKER-42"}"#);
        let d = format!("{c:?}");
        assert!(!d.contains("SECRET-MARKER-42"), "{d}");
        assert!(
            d.contains("/api/vault/set") && d.contains("body_len"),
            "{d}"
        );
        let f = FileDialog::SaveText {
            title: String::new(),
            default_name: "a.lucidvault".into(),
            filters: Vec::new(),
            text: "SECRET-MARKER-42".into(),
        };
        assert!(!format!("{f:?}").contains("SECRET-MARKER-42"));
    }

    #[test]
    fn dialog_results_reach_the_ticket_once() {
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        let a = ctx.file_dialog(FileDialog::PickFile {
            title: String::new(),
            filters: Vec::new(),
        });
        let b = ctx.file_dialog(FileDialog::PickFile {
            title: String::new(),
            filters: Vec::new(),
        });
        assert_ne!(a, b);
        let mut fake = FakeDialogs::default();
        fake.script
            .push_back(FileDialogResult::Picked("/tmp/x".into()));
        for (t, d) in q.take_dialogs() {
            fake.open(t, d);
        }
        for (t, r) in fake.poll() {
            q.deliver_dialog(t, r);
        }
        assert_eq!(
            ctx.dialog_result(a),
            Some(FileDialogResult::Picked("/tmp/x".into()))
        );
        assert_eq!(ctx.dialog_result(a), None);
        assert_eq!(ctx.dialog_result(b), Some(FileDialogResult::Cancelled));
    }

    #[test]
    fn held_engine_replies_only_when_released() {
        let got = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sink = std::sync::Arc::clone(&got);
        let e = HeldEngine::default();
        e.call(
            EngineCall::get("/api/x"),
            Box::new(move |r| *sink.lock().expect("lock") = Some(r)),
        );
        assert_eq!(e.pending(), [EngineCall::get("/api/x")]);
        assert_eq!(*got.lock().expect("lock"), None, "in flight");
        assert!(e.release(Ok("{}".into())));
        assert_eq!(*got.lock().expect("lock"), Some(Ok("{}".into())));
        assert!(!e.release(Ok(String::new())));
    }

    #[test]
    fn last_theme_request_wins() {
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        ctx.set_theme("lucid-light");
        ctx.set_theme("nord");
        assert_eq!(q.take_theme().as_deref(), Some("nord"));
        assert_eq!(q.take_theme(), None);
    }

    #[test]
    fn app_relaunch_wins_over_engine_restart_in_one_frame() {
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        let a = ctx.relaunch(Relaunch::App);
        let b = ctx.relaunch(Relaunch::Engine);
        assert_eq!(q.take_relaunch(), Some((Relaunch::App, vec![a, b])));
        assert_eq!(q.take_relaunch(), None);
        let c = ctx.relaunch(Relaunch::Engine);
        assert_eq!(q.take_relaunch(), Some((Relaunch::Engine, vec![c])));
    }

    #[test]
    fn relaunch_outcome_reaches_each_ticket_once() {
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        let a = ctx.relaunch(Relaunch::Engine);
        let b = ctx.relaunch(Relaunch::Engine);
        assert_eq!(ctx.relaunch_result(a), None, "not ended yet");
        let (_, tickets) = q.take_relaunch().expect("asked");
        q.deliver_relaunch(&tickets, &RelaunchOutcome::TooManyRestarts);
        assert_eq!(
            ctx.relaunch_result(a),
            Some(RelaunchOutcome::TooManyRestarts)
        );
        assert_eq!(
            ctx.relaunch_result(b),
            Some(RelaunchOutcome::TooManyRestarts)
        );
        assert_eq!(ctx.relaunch_result(a), None, "handed out once");
    }

    #[test]
    fn prefs_default_to_none_and_mem_prefs_keep_values() {
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        assert_eq!(ctx.prefs().get("lucid.model-favs"), None);
        assert_eq!(ctx.prefs().set("k", "v"), Err(PrefsWriteError::NoStore));
        let mem = MemPrefs::default();
        let ctx = ctx.with_prefs(&mem);
        ctx.prefs()
            .set("lucid.settings.layout", "tabs")
            .expect("set");
        assert_eq!(mem.get("lucid.settings.layout").as_deref(), Some("tabs"));
        ctx.prefs().remove("lucid.settings.layout").expect("remove");
        assert_eq!(mem.get("lucid.settings.layout"), None);
    }

    #[test]
    fn stream_delivers_in_order_ends_once_and_answers_each_cancel() {
        let (s, sink) = EngineStream::new();
        sink.push(lucid_api::ChatEvent::Token("a".into()));
        sink.push(lucid_api::ChatEvent::Token("b".into()));
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let h = std::sync::Arc::clone(&hits);
        sink.on_cancel(move |sink| {
            let first = h.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
            sink.stopped(if first {
                Err(EngineError::Failed("HTTP 500".into()))
            } else {
                Ok(())
            });
        });
        sink.finish(Err(EngineError::Failed("dropped".into())));
        sink.finish(Ok(()));
        // Stop after a failed read still reaches the engine, and a failed Stop can be retried.
        s.cancel();
        s.cancel();
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
        sink.push(lucid_api::ChatEvent::Token("late".into()));
        assert_eq!(
            s.poll(),
            [
                StreamItem::Event(lucid_api::ChatEvent::Token("a".into())),
                StreamItem::Event(lucid_api::ChatEvent::Token("b".into())),
                StreamItem::End(Err(EngineError::Failed("dropped".into()))),
                StreamItem::Stopped(Err(EngineError::Failed("HTTP 500".into()))),
                StreamItem::Stopped(Ok(())),
            ]
        );
        assert_eq!(s.poll(), []);
        // A cancel hook set after the area cancelled runs at once.
        let (s2, sink2) = EngineStream::new();
        s2.cancel();
        let h = std::sync::Arc::clone(&hits);
        sink2.on_cancel(move |_| {
            h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn engines_without_streaming_end_the_stream_at_once() {
        let s = NoEngine.stream(StreamCall::Attach { turn_id: None });
        assert_eq!(s.poll(), [StreamItem::End(Err(EngineError::NotStarted))]);
        // No turn to stop, so Stop always succeeds.
        s.cancel();
        assert_eq!(s.poll(), [StreamItem::Stopped(Ok(()))]);
    }
}
