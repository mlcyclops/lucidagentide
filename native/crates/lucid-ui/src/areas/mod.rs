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

use std::cell::RefCell;
use std::fmt;

use egui::{RichText, Ui};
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

/// What the shell hands an area each frame: the theme, toasts and the engine.
#[derive(Debug)]
pub struct AreaCtx<'a> {
    palette: &'static Palette,
    toasts: &'a ToastQueue,
    engine: &'a dyn Engine,
}

impl<'a> AreaCtx<'a> {
    /// A context over the given theme, toast queue and engine (the shell builds one per frame;
    /// area tests build their own).
    pub fn new(palette: &'static Palette, toasts: &'a ToastQueue, engine: &'a dyn Engine) -> Self {
        Self {
            palette,
            toasts,
            engine,
        }
    }

    /// The active palette, for token colors (`palette().color("accent")`).
    pub fn palette(&self) -> &'static Palette {
        self.palette
    }

    /// Shows a toast after this frame.
    pub fn toast(&self, opts: ToastOpts) {
        self.toasts.push(opts);
    }

    /// The engine handle for async calls.
    pub fn engine(&self) -> &'a dyn Engine {
        self.engine
    }
}

/// Toasts raised during a frame, shown by the shell when the frame ends.
#[derive(Debug, Default)]
pub struct ToastQueue(RefCell<Vec<ToastOpts>>);

impl ToastQueue {
    /// Queues a toast.
    pub fn push(&self, opts: ToastOpts) {
        self.0.borrow_mut().push(opts);
    }

    /// Takes every queued toast, oldest first.
    pub fn drain(&self) -> Vec<ToastOpts> {
        self.0.take()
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

/// One call to the engine's local API.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineCall {
    /// Method.
    pub method: Method,
    /// Path, e.g. `/api/build-info`.
    pub path: String,
    /// JSON body, if any.
    pub body: Option<String>,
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
    /// The engine answered with an error, or the call did not complete.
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
    /// Starts `call` and returns at once; `reply` runs when it completes. An implementation that
    /// replies from another thread also requests an egui repaint.
    fn call(&self, call: EngineCall, reply: EngineReply);

    /// Whether an engine is running, for the status line.
    fn is_running(&self) -> bool;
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
    fn toast_queue_drains_in_order() {
        let q = ToastQueue::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        ctx.toast(ToastOpts::new("a", ""));
        ctx.toast(ToastOpts::new("b", ""));
        let titles: Vec<_> = q.drain().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["a", "b"]);
        assert!(q.drain().is_empty(), "drain empties the queue");
    }
}
