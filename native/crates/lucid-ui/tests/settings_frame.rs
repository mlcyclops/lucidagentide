// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Settings frame: header, category nav, search and the card frame, in both layouts, Lucid
//! Dark and Lucid Light, wide and narrow. Snapshot evidence plus the kit's box audit of each
//! frame, and the behaviors of `desktop/renderer/app.ts` `initSettingsChrome` driven with input.

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui::areas::settings::drawn_cards;
use lucid_ui::areas::settings::nav::SettingsLayout;
use lucid_ui::areas::{Area, AreaCtx, NoEngine, Requests};
use lucid_ui_kit::audit::{audit_harness, report_card};
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};

/// The window layout's width (`min(1100px, 94vw)`); the height is the default 860 px app window,
/// of which the area takes `min(760, 860 - 100)`.
const WIDE: Vec2 = Vec2::new(1100.0, 860.0);
/// The panel layout's width (`min(560px, 92vw)`) at the 600 px minimum window height.
const NARROW: Vec2 = Vec2::new(560.0, 600.0);

struct St {
    area: SettingsArea,
    palette: &'static Palette,
    requests: Requests,
}

fn harness(
    palette: &'static Palette,
    size: Vec2,
    setup: impl FnOnce(&mut SettingsArea),
) -> Harness<'static, St> {
    let mut area = SettingsArea::default();
    setup(&mut area);
    let st = St {
        area,
        palette,
        requests: Requests::default(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, st: &mut St| {
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            lucid_ui_kit::theme::apply(ui.ctx(), st.palette);
            let ctx = AreaCtx::new(st.palette, &st.requests, &NoEngine);
            st.area.ui(ui, &ctx);
        },
        st,
    );
    h.run();
    h
}

fn audit(h: &Harness<'_, St>, name: &str) {
    for (n, rect, collapsed) in drawn_cards(&h.ctx) {
        report_card(&h.ctx, &n, rect, "set-cat", collapsed);
    }
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

fn evidence(
    name: &str,
    palette: &'static Palette,
    size: Vec2,
    setup: impl FnOnce(&mut SettingsArea),
) {
    let mut h = harness(palette, size, setup);
    audit(&h, name);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

/// Appearance with the "Settings window" card expanded, without the deep link's scroll (a
/// scrolled-off header still has an accessibility box, which the audit would count).
fn layout_card_open(a: &mut SettingsArea) {
    a.show_category("appearance");
    a.toggle("settingsLayout");
}

#[test]
fn window_dark_wide() {
    evidence(
        "SETTINGS-frame-window-lucid-dark-wide-after",
        lucid_dark(),
        WIDE,
        layout_card_open,
    );
}

#[test]
fn window_light_wide() {
    evidence(
        "SETTINGS-frame-window-lucid-light-wide-after",
        lucid_light(),
        WIDE,
        layout_card_open,
    );
}

#[test]
fn window_dark_narrow() {
    evidence(
        "SETTINGS-frame-window-lucid-dark-narrow-after",
        lucid_dark(),
        NARROW,
        |_| {},
    );
}

#[test]
fn panel_dark_narrow() {
    evidence(
        "SETTINGS-frame-panel-lucid-dark-narrow-after",
        lucid_dark(),
        NARROW,
        |a| {
            a.set_layout(SettingsLayout::Panel);
            a.show_category("models");
        },
    );
}

#[test]
fn panel_light_narrow() {
    evidence(
        "SETTINGS-frame-panel-lucid-light-narrow-after",
        lucid_light(),
        NARROW,
        |a| {
            a.set_layout(SettingsLayout::Panel);
            layout_card_open(a);
        },
    );
}

#[test]
fn panel_light_wide() {
    evidence(
        "SETTINGS-frame-panel-lucid-light-wide-after",
        lucid_light(),
        WIDE,
        |a| {
            a.set_layout(SettingsLayout::Panel);
        },
    );
}

#[test]
fn every_category_passes_the_box_audit_in_both_layouts() {
    for layout in [SettingsLayout::Window, SettingsLayout::Panel] {
        for c in lucid_ui::areas::settings::nav::SETTINGS_CATEGORIES {
            let h = harness(lucid_dark(), NARROW, |a| {
                a.set_layout(layout);
                a.show_category(c.id);
            });
            audit(&h, &format!("{layout:?} {}", c.id));
        }
    }
}

#[test]
fn clicking_a_category_shows_it() {
    let mut h = harness(lucid_dark(), WIDE, |_| {});
    assert_eq!(h.state().area.category(), "overview");
    h.get_by_role_and_label(Role::Button, "Security & secrets")
        .click();
    h.run();
    assert_eq!(h.state().area.category(), "security");
    assert!(
        h.query_by_label("Network Whitelist").is_some(),
        "its cards show"
    );
    assert!(
        h.query_by_label("What's connected").is_none(),
        "other categories hide"
    );
}

#[test]
fn card_header_toggles_its_body() {
    let mut h = harness(lucid_dark(), WIDE, |a| a.show_category("appearance"));
    assert!(
        !h.state().area.is_open("settingsLayout"),
        "cards start collapsed"
    );
    h.get_by_label("Settings window").click();
    h.run();
    assert!(h.state().area.is_open("settingsLayout"));
    assert!(
        h.query_by_role_and_label(Role::RadioButton, "Side panel")
            .is_some()
    );
    h.get_by_label("Settings window").click();
    h.run();
    assert!(!h.state().area.is_open("settingsLayout"));
}

#[test]
fn search_lists_hits_and_enter_jumps_to_the_first() {
    let mut h = harness(lucid_dark(), WIDE, |_| {});
    h.get_by_label("Search settings").click();
    h.run();
    h.get_by_label("Search settings").type_text("vault");
    h.run();
    // Title matches first: "Vault destinations (Enterprise)" before "Credential vault".
    assert!(
        h.query_by_label_contains("Vault destinations (Enterprise)  \u{b7}")
            .is_some()
    );
    assert!(
        h.query_by_label_contains("Credential vault  \u{b7}")
            .is_some()
    );
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    let a = &h.state().area;
    assert_eq!(a.query(), "", "Enter clears the box");
    assert_eq!(a.category(), "security");
    assert!(a.is_open("vaultDest"), "the first hit opens");
}

#[test]
fn tab_goes_from_the_search_to_the_next_button() {
    let mut h = harness(lucid_dark(), WIDE, |_| {});
    h.get_by_label("Search settings").focus();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(
        h.get_by_label("Show settings as a side panel")
            .accesskit_node()
            .is_focused()
    );
}

#[test]
fn search_with_no_match_says_so() {
    let mut h = harness(lucid_dark(), WIDE, |_| {});
    h.get_by_label("Search settings").click();
    h.run();
    h.get_by_label("Search settings").type_text("zzzz");
    h.run();
    assert!(h.query_by_label_contains("No setting matches").is_some());
}

#[test]
fn clicking_a_search_hit_opens_that_card() {
    let mut h = harness(lucid_dark(), WIDE, |_| {});
    h.get_by_label("Search settings").click();
    h.run();
    h.get_by_label("Search settings").type_text("theme");
    h.run();
    h.get_by_label_contains("Theme").click();
    h.run();
    let a = &h.state().area;
    assert_eq!(
        (a.category(), a.is_open("theme"), a.query()),
        ("appearance", true, "")
    );
}

#[test]
fn deep_links_resolve_and_unknown_lands_on_overview() {
    let mut a = SettingsArea::default();
    a.open_to("whitelist");
    assert_eq!(a.category(), "security");
    assert!(a.is_open("whitelist"));
    a.open_to("voice");
    assert_eq!(a.category(), "voice");
    a.open_to("no-such-card");
    assert_eq!(a.category(), "overview");
}

#[test]
fn layout_button_and_card_switch_the_layout() {
    let mut h = harness(lucid_dark(), WIDE, |a| a.open_to("settingsLayout"));
    assert_eq!(h.state().area.layout(), SettingsLayout::Window);
    h.get_by_role_and_label(Role::Button, "Show settings as a side panel")
        .click();
    h.run();
    assert_eq!(h.state().area.layout(), SettingsLayout::Panel);
    h.get_by_role_and_label(Role::RadioButton, "Window").click();
    h.run();
    assert_eq!(h.state().area.layout(), SettingsLayout::Window);
}

#[test]
fn in_the_shell_esc_clears_the_search_before_closing() {
    use lucid_ui::areas::AreaId;
    use lucid_ui::shell::Shell;
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), Shell::new(Box::new(NoEngine)));
    h.run();
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run();
    h.get_by_label("Search settings").click();
    h.run();
    h.get_by_label("Search settings").type_text("vault");
    h.run();
    assert!(
        h.query_by_label_contains("Credential vault  \u{b7}")
            .is_some()
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(
        h.state().nav().overlay(),
        Some(AreaId::Settings),
        "first Esc only clears"
    );
    assert!(
        h.query_by_label_contains("Credential vault  \u{b7}")
            .is_none(),
        "search is cleared"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().nav().overlay(), None, "second Esc closes");
}

#[test]
fn in_the_shell_esc_outside_the_search_box_closes_even_with_text() {
    use lucid_ui::areas::AreaId;
    use lucid_ui::shell::Shell;
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), Shell::new(Box::new(NoEngine)));
    h.run();
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run();
    h.get_by_label("Search settings").click();
    h.run();
    h.get_by_label("Search settings").type_text("vault");
    h.run();
    // Focus leaves the box (a search hit takes it), as Tab would.
    h.get_by_label_contains("Credential vault  \u{b7}").focus();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(
        h.state().nav().overlay(),
        None,
        "app.ts:8220 clears only from the box"
    );
    assert_eq!(h.state().nav().main(), AreaId::Chat);
}

#[test]
fn models_category_ends_with_the_key_custody_note() {
    let h = harness(lucid_dark(), WIDE, |a| a.show_category("models"));
    assert!(
        h.query_by_label_contains("Keys are stored on this machine")
            .is_some()
    );
    let h = harness(lucid_dark(), WIDE, |a| a.show_category("voice"));
    assert!(
        h.query_by_label_contains("Keys are stored on this machine")
            .is_none()
    );
}

#[test]
fn opening_focuses_the_active_category() {
    let h = harness(lucid_dark(), WIDE, |a| a.show_category("appearance"));
    let focused = h.get_by_role_and_label(Role::Button, "Appearance");
    assert!(focused.is_focused(), "the active nav item has focus");
}
