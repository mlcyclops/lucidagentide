// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Feature areas of the UI, one module per area of `desktop/renderer/`.
//!
//! This file is the one contract area units code against: [`AreaId`] names every area, [`Area`]
//! is what an area draws, and [`AreaCtx`] is what the shell hands it each frame. An area unit
//! owns `areas/<module>/` and replaces that module's `area()` constructor; it never edits this
//! file. There is no plugin system and no dynamic registration: [`create`] is a plain match.
//!
//! `ide` is declared by its own branch (PR #931), which adds `pub mod ide;` here. Until then
//! [`create`] shows [`NotPorted`] for [`AreaId::Ide`].

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::path::PathBuf;

use egui::{Rect, RichText, Ui};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::ToastOpts;

pub mod ask_lucid;
pub mod chat;
pub mod creator;
pub mod design;
pub mod fleet;
pub mod jobs;
pub mod kgw;
pub mod knowledge_flat;
pub mod mascot;
pub mod onboarding;
pub mod orbit;
pub mod preview;
pub mod providers;
pub mod remote;
pub mod repo_git;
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
    /// Remote agents, collaboration and meetings.
    Remote,
    /// Preview browser; hosts a `lucid-webview` embedded view (ADR-R002).
    Preview,
    /// The IDE editor (ADR-R003, PR #931).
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
    pub const ALL: [Self; 21] = [
        Self::Chat,
        Self::Fleet,
        Self::Orbit,
        Self::AskLucid,
        Self::KnowledgeFlat,
        Self::Kgw,
        Self::Viz,
        Self::Remote,
        Self::Preview,
        Self::Ide,
        Self::RepoGit,
        Self::Jobs,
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
            Self::Preview => "preview",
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
            Self::Preview => "Preview",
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
            Self::Providers => "spark",
            Self::Vault => "lock",
            Self::Fleet => "bolt",
            Self::AskLucid => "sparkle",
            Self::Jobs => "clock",
            Self::SkillsPlugins => "plugins",
            Self::KnowledgeFlat => "graph",
            Self::RepoGit => "git",
            Self::Remote => "link",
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

/// What a feature area draws. One instance per area lives for the life of the window.
pub trait Area: fmt::Debug {
    /// Which area this is.
    fn id(&self) -> AreaId;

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

    /// Title bar chip slot: one compact chip right of the LUCID mark (`#tbAskLucid`). The shell
    /// calls it for every area each frame, in [`AreaId::ALL`] order; the default draws nothing.
    fn titlebar_chip_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Metrics rail slot: one tile in the right inspector (the Jobs tile). The shell calls it
    /// for every area each frame, in [`AreaId::ALL`] order; the default draws nothing.
    fn metrics_ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}

    /// Asked every frame for every area, drawn or not: true asks the shell to float this area
    /// (a dialog shown whatever area is active, as the vault's agent credential request). The
    /// shell floats the first area that asks while nothing is floated.
    fn wants_float(&mut self, _ctx: &AreaCtx<'_>) -> bool {
        false
    }

    /// Observes a [`ShellEvent`]. Every area gets every event, drawn or not, at the start of
    /// the frame after it was raised.
    fn on_event(&mut self, _event: &ShellEvent, _ctx: &AreaCtx<'_>) {}
}

/// Something that happened to the window, sent to every area ([`Area::on_event`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShellEvent {
    /// A workspace folder was opened.
    WorkspaceOpened(PathBuf),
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
        AreaId::Remote => remote::area(),
        AreaId::Preview => preview::area(),
        AreaId::Ide => Box::new(NotPorted::new(AreaId::Ide)),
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
        }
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
    /// in the same frame as an engine restart wins, since it restarts the engine too.
    pub fn relaunch(&self, what: Relaunch) {
        if self.requests.relaunch.get() != Some(Relaunch::App) {
            self.requests.relaunch.set(Some(what));
        }
    }

    /// The active palette, for token colors (`palette().color("accent")`).
    pub fn palette(&self) -> &'static Palette {
        self.palette
    }

    /// Shows a toast after this frame.
    pub fn toast(&self, opts: ToastOpts) {
        self.requests.toasts.borrow_mut().push(opts);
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
    open: Cell<Option<AreaId>>,
    external: RefCell<Vec<String>>,
    float: Cell<Option<AreaId>>,
    relaunch: Cell<Option<Relaunch>>,
    theme: RefCell<Option<String>>,
    events: RefCell<Vec<ShellEvent>>,
    next_ticket: Cell<u64>,
    dialogs: RefCell<Vec<(DialogTicket, FileDialog)>>,
    dialog_results: RefCell<BTreeMap<DialogTicket, FileDialogResult>>,
}

impl Requests {
    /// Takes every queued toast, oldest first.
    pub fn take_toasts(&self) -> Vec<ToastOpts> {
        self.toasts.take()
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

    /// Takes the relaunch asked for, if any.
    pub fn take_relaunch(&self) -> Option<Relaunch> {
        self.relaunch.take()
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

    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        ui.heading(self.id.title());
        not_ported_note(ui, self.id.title());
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
            "preview",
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
        ctx.relaunch(Relaunch::App);
        ctx.relaunch(Relaunch::Engine);
        assert_eq!(q.take_relaunch(), Some(Relaunch::App));
        assert_eq!(q.take_relaunch(), None);
        ctx.relaunch(Relaunch::Engine);
        assert_eq!(q.take_relaunch(), Some(Relaunch::Engine));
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
}
