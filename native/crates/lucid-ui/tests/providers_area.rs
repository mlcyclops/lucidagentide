// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The providers area's tab row: each tab shows its screen, and the picker's "Add or manage
//! providers" footer brings the Provider Hub back, as it opens the hub in Electron.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::providers::{ProvidersArea, Screen};
use lucid_ui::areas::{Area, AreaCtx, NoEngine, Requests};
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
