// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What egui paints beside a web page must not paint over it: the page is hidden while it does.

mod preview_fake;

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use lucid_ui::areas::AreaId;
use lucid_ui::areas::preview::Desktop;
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell};
use lucid_webview::geom::{Rect, visible_bounds};
use lucid_webview::views::Views;
use preview_fake::Fake;

fn open(size: Vec2) -> Harness<'static, Shell> {
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, shell: &mut Shell| shell.ui(ui),
        Shell::new(Box::new(Fake::default())),
    );
    Desktop {
        views: Some(Views::default()),
        show_in_folder: Arc::new(|_| true),
        open_file: Arc::new(|_| true),
    }
    .install(&h.ctx);
    let nav = h.state().nav().open(AreaId::Preview);
    h.state_mut().set_nav(nav);
    h.run_steps(4);
    let address = h.get_by_role_and_label(Role::TextInput, "Open a local file");
    address.focus();
    h.run_steps(2);
    h.event(egui::Event::Text("/tmp/page.html".to_owned()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(8);
    h
}

/// The page is on the screen: the host would not hide it.
fn assert_shown(h: &Harness<'_, Shell>, case: &str) {
    let rect = |r: egui::Rect| Rect {
        x: r.left(),
        y: r.top(),
        w: r.width(),
        h: r.height(),
    };
    let views = &h.output().platform_output.embedded_views;
    assert_eq!(views.len(), 1, "{case}: no page");
    for at in views {
        let over: Vec<Rect> = at.egui_paint_areas.iter().copied().map(rect).collect();
        assert!(
            visible_bounds(rect(at.visible), rect(at.visible), &over, 1.0).is_some(),
            "{case}: {:?} covered by {:?}",
            at.visible,
            at.egui_paint_areas
        );
    }
}

#[test]
fn a_dock_beside_the_page_does_not_hide_it() {
    for size in [
        Vec2::from(MIN_SIZE),
        Vec2::from(START_SIZE),
        Vec2::new(1920.0, 1080.0),
    ] {
        let mut h = open(size);
        assert_shown(&h, &format!("alone {size:?}"));
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
        h.run_steps(6);
        for place in ["Dock right", "Dock bottom"] {
            h.get_by_label(place).click();
            h.run_steps(8);
            // The pointer rests on the resize strip's side of the window, not over the page.
            h.remove_cursor();
            h.run_steps(8);
            assert_shown(&h, &format!("{place} {size:?}"));
            // He takes width from the window: the chat beside the page keeps a box one can type in.
            if place == "Dock right" {
                let composer = h
                    .get_by_role_and_label(Role::MultilineTextInput, "Message the agent")
                    .rect();
                // The smallest window holds three columns: less room, still a box.
                let least = if size.x < 1000.0 { 180.0 } else { 250.0 };
                assert!(composer.width() >= least, "{size:?}: {composer:?}");
            }
            // The sessions panel folds away or comes back.
            h.get_by_role_and_label(Role::Button, "LUCID").click();
            h.run_steps(8);
            assert_shown(&h, &format!("{place}, sessions toggled {size:?}"));
            let nav = h.state().nav().open(AreaId::Fleet).open(AreaId::Preview);
            h.state_mut().set_nav(nav);
            h.run_steps(8);
            assert_shown(&h, &format!("{place}, over Fleet {size:?}"));
        }
    }
}
