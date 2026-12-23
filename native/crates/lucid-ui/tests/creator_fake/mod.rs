// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A scripted engine and a harness for the Creator Studio tests. The registry fixtures in
//! `src/areas/creator/fixtures` were written by `desktop/creator_registry.ts` and
//! `desktop/creator_probe.ts`.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::creator::CreatorArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
};
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

pub(crate) const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
pub(crate) const NARROW: Vec2 = Vec2::new(940.0, 600.0);
/// Tall enough that the whole studio is on screen (no scrolling in kittest).
pub(crate) const TALL: Vec2 = Vec2::new(1100.0, 4200.0);

pub(crate) const UNLOCKED: &str =
    include_str!("../../src/areas/creator/fixtures/registry_unlocked.json");
pub(crate) const LOCKED: &str =
    include_str!("../../src/areas/creator/fixtures/registry_locked.json");

pub(crate) const REGISTRY: &str = "GET /api/creator/registry";

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Script {
    /// Replies by `METHOD path`; the last one of a queue repeats.
    routes: BTreeMap<String, VecDeque<Result<String, String>>>,
    /// Routes whose replies wait for [`Fake::release`].
    held_routes: Vec<String>,
    held: Vec<(String, EngineReply)>,
    calls: Vec<(String, Option<String>)>,
}

#[derive(Clone, Default)]
pub(crate) struct Fake {
    script: Arc<Mutex<Script>>,
}

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Fake {
    /// An engine that answers the registry read with `registry` and has run no job.
    pub(crate) fn with_registry(registry: &str) -> Self {
        let fake = Self::default();
        fake.on(REGISTRY, registry);
        fake.on(
            "GET /api/creator/jobs",
            r#"{"ok":true,"data":{"jobs":[],"stats":{"total":0,"active":0,"done":0,"failed":0,"refused":0}}}"#,
        );
        fake
    }

    /// Sets the reply of `route` (`"POST /api/creator/probe"`).
    pub(crate) fn on(&self, route: &str, body: &str) {
        lock(&self.script)
            .routes
            .insert(route.to_owned(), VecDeque::from([Ok(body.to_owned())]));
    }

    /// Answers of `route`, in order; the last repeats.
    pub(crate) fn on_each(&self, route: &str, bodies: &[&str]) {
        let queue = bodies.iter().map(|b| Ok((*b).to_owned())).collect();
        lock(&self.script).routes.insert(route.to_owned(), queue);
    }

    /// Makes `route` fail as if the engine could not be reached.
    pub(crate) fn fail(&self, route: &str, why: &str) {
        lock(&self.script)
            .routes
            .insert(route.to_owned(), VecDeque::from([Err(why.to_owned())]));
    }

    /// Keeps the replies of `route` until [`Fake::release`].
    pub(crate) fn hold(&self, route: &str) {
        lock(&self.script).held_routes.push(route.to_owned());
    }

    /// Answers the held call number `index` (oldest is 0) with `body`.
    pub(crate) fn release(&self, index: usize, body: &str) {
        let (_, reply) = lock(&self.script).held.remove(index);
        reply(Ok(body.to_owned()));
    }

    /// Every `METHOD path` called, with its body.
    pub(crate) fn calls(&self) -> Vec<(String, Option<String>)> {
        lock(&self.script).calls.clone()
    }

    /// The bodies sent to `route`, as JSON.
    pub(crate) fn bodies(&self, route: &str) -> Vec<Value> {
        self.calls()
            .iter()
            .filter(|c| c.0 == route)
            .map(|c| serde_json::from_str(c.1.as_deref().unwrap_or("null")).expect("json body"))
            .collect()
    }

    pub(crate) fn count(&self, route: &str) -> usize {
        self.calls().iter().filter(|c| c.0 == route).count()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let method = match call.method {
            Method::Get => "GET",
            Method::Post => "POST",
            _ => "OTHER",
        };
        let route = format!("{method} {}", call.path);
        let mut s = lock(&self.script);
        s.calls.push((route.clone(), call.body));
        if s.held_routes.contains(&route) {
            s.held.push((route, reply));
            return;
        }
        let answer = match s.routes.get_mut(&route) {
            Some(q) if q.len() > 1 => q.pop_front().expect("queued"),
            Some(q) => q.front().cloned().expect("queued"),
            // Not scripted: the route the engine refuses in a standard build.
            None => Ok(r#"{"ok":false,"error":"not scripted"}"#.to_owned()),
        };
        drop(s);
        reply(answer.map_err(EngineError::Failed));
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The fixture `body` with its `data` changed by `edit`.
pub(crate) fn edited(body: &str, edit: impl FnOnce(&mut Value)) -> String {
    let mut v: Value = serde_json::from_str(body).expect("fixture");
    edit(&mut v["data"]);
    v.to_string()
}

/// Which build answers `GET /api/build-info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Build {
    Creator,
    Standard,
}

pub(crate) fn build_info(build: Build) -> String {
    let creator = build == Build::Creator;
    json!({ "ok": true, "data": { "creatorBuild": creator, "features": {} } }).to_string()
}

pub(crate) struct Studio {
    pub(crate) area: CreatorArea,
    pub(crate) requests: Requests,
    pub(crate) engine: Fake,
    pub(crate) palette: &'static Palette,
    pub(crate) toasts: Vec<ToastOpts>,
    /// The overlay is open.
    pub(crate) open: bool,
}

pub(crate) type App = Harness<'static, Studio>;

/// The area alone, as the overlay draws it, after one settled run.
pub(crate) fn studio_sized(area: CreatorArea, engine: &Fake, size: Vec2) -> App {
    let state = Studio {
        area,
        requests: Requests::default(),
        engine: engine.clone(),
        palette: theme::palette("lucid-dark").expect("theme"),
        toasts: Vec::new(),
        open: true,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut Studio| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            s.area.background(&ctx);
            if s.open {
                s.area.ui(ui, &ctx);
            }
            s.toasts.extend(s.requests.take_toasts());
        },
        state,
    );
    h.run();
    h
}

pub(crate) fn studio(engine: &Fake) -> App {
    studio_sized(CreatorArea::default(), engine, TALL)
}

pub(crate) fn count(h: &App, label: &str) -> usize {
    h.query_all_by_label(label).count()
}

pub(crate) fn has(h: &App, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Puts the pointer on the first node labelled `label` and waits out the tooltip delay.
pub(crate) fn hover(h: &mut App, label: &str) {
    h.get_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no node {label}"))
        .hover();
    h.run_steps(8);
}

pub(crate) fn toasts(h: &App) -> Vec<(String, String, ToastTone)> {
    h.state()
        .toasts
        .iter()
        .map(|t| (t.title.clone(), t.desc.clone(), t.tone))
        .collect()
}
