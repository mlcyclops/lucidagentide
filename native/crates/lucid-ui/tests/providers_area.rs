// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The providers area's tab row: each tab shows its screen, and the picker's "Add or manage
//! providers" footer brings the Provider Hub back, as it opens the hub in Electron.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::sync::{Arc, Mutex};

use lucid_ui::areas::providers::local_ui::PH_REKEY;
use lucid_ui::areas::providers::{ProvidersArea, Screen};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, NoEngine, Requests,
};
use lucid_ui_kit::theme;

fn harness() -> Harness<'static, ProvidersArea> {
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(
            |ui, area: &mut ProvidersArea| {
                let requests = Requests::default();
                let ctx = AreaCtx::new(theme::lucid_dark(), &requests, &NoEngine);
                area.ui(ui, &ctx);
            },
            ProvidersArea::new(),
        );
    h.run();
    h
}

#[test]
fn providers_area_opens_on_the_hub_and_tabs_switch() {
    let mut h = harness();
    assert_eq!(h.state().screen(), Screen::Hub);
    h.get_by_label("Models").click();
    h.run();
    assert_eq!(h.state().screen(), Screen::Models);
    h.get_by_label("Local providers").click();
    h.run();
    assert_eq!(h.state().screen(), Screen::Local);
    h.get_by_label("MCP").click();
    h.run();
    assert_eq!(h.state().screen(), Screen::Mcp);
    h.get_by_label("Providers").click();
    h.run();
    assert_eq!(h.state().screen(), Screen::Hub);
}

#[test]
fn providers_area_picker_footer_returns_to_the_hub() {
    let mut h = harness();
    h.get_by_label("Models").click();
    h.run();
    h.get_by_label("Add or manage providers").click();
    h.run();
    assert_eq!(h.state().screen(), Screen::Hub);
}

/// One local provider with no vault ref; the vault reply is held until the test lets it go.
#[derive(Clone, Default)]
struct SlowVault {
    posts: Arc<Mutex<Vec<String>>>,
    held: Arc<Mutex<Option<EngineReply>>>,
}

impl std::fmt::Debug for SlowVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SlowVault")
    }
}

impl Engine for SlowVault {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.method == Method::Post {
            self.posts.lock().expect("posts").push(call.path.clone());
        }
        match call.path.as_str() {
            "/api/vault/put" => *self.held.lock().expect("held") = Some(reply),
            "/api/local-providers" => reply(Ok(r#"{"ok":true,"data":{"saved":true,"providers":[{"id":"lp_a","name":"One","ompProvider":"one","baseUrl":"http://10.0.0.5/v1","authKind":"apikey","zone":"internal","enabled":true,"models":[{"id":"m"}]}]}}"#.into())),
            _ => reply(Err(EngineError::Failed("no".into()))),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn providers_area_finishes_a_key_save_after_leaving_the_tab() {
    let engine = SlowVault::default();
    let requests = Requests::default();
    let drawn = Arc::new(Mutex::new(true));
    let (e, shown) = (engine.clone(), Arc::clone(&drawn));
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(
            move |ui, area: &mut ProvidersArea| {
                let ctx = AreaCtx::new(theme::lucid_dark(), &requests, &e);
                area.background(&ctx);
                if *shown.lock().expect("shown") {
                    area.ui(ui, &ctx);
                }
            },
            ProvidersArea::new(),
        );
    h.run();
    h.get_by_label("Local providers").click();
    h.run();
    h.get_by_label("Key").click();
    h.run();
    h.get_by_label(PH_REKEY).click();
    h.run();
    h.get_by_label(PH_REKEY).type_text("tok-1");
    h.run();
    h.get_by_label("Save key").click();
    h.run();
    *drawn.lock().expect("shown") = false;
    let reply = engine
        .held
        .lock()
        .expect("held")
        .take()
        .expect("vault call");
    reply(Ok(r#"{"ok":true}"#.into()));
    // The fake answers inside the call and wakes no one, unlike the engine: the list read after the
    // store is one frame further on.
    h.run();
    h.step();
    assert_eq!(
        *engine.posts.lock().expect("posts"),
        ["/api/vault/put", "/api/local-providers"]
    );
}
