// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two screens the window shows before the shell: the splash while the engine starts
//! (`desktop/splash.ts`) and the honest failure when it cannot (`showErrorBox` of
//! `desktop/main.ts`, shown in the window instead of a modal).

use eframe::egui::{self, Align, Layout, RichText};

/// What the user chose on the failure screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureChoice {
    /// Start the engine again.
    Retry,
    /// Close the app.
    Quit,
}

/// The splash: the product name and what is happening, with what the start waits for.
pub(crate) fn splash(ui: &mut egui::Ui, product: &str, waits: Option<&str>) {
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 60.0).max(0.0));
        ui.heading(RichText::new(format!("Starting {product}")).strong());
        ui.add_space(12.0);
        ui.label("Starting the engine…");
        ui.add_space(12.0);
        ui.spinner();
        if let Some(why) = waits {
            ui.add_space(12.0);
            let width = ui.available_width().min(640.0);
            ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
                ui.label(format!("It waits: {why}."));
            });
        }
    });
}

/// The failure: the title, the reason as the engine gave it, and a button per offered choice
/// (no Retry when there is no engine to start again: the launch itself was impossible).
/// `back` is how to return to the version before, when this one was just installed.
pub(crate) fn failure(
    ui: &mut egui::Ui,
    reason: &str,
    back: Option<&str>,
    offered: &[FailureChoice],
) -> Option<FailureChoice> {
    let mut choice = None;
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 140.0).max(0.0));
        ui.heading(RichText::new("The LUCID engine did not start").strong());
        ui.add_space(12.0);
        ui.set_max_width(640.0);
        ui.label(reason);
        if let Some(back) = back {
            ui.add_space(12.0);
            ui.label(RichText::new(back).strong());
        }
        ui.add_space(16.0);
        for &c in offered {
            let label = match c {
                FailureChoice::Retry => "Try again",
                FailureChoice::Quit => "Quit",
            };
            if ui.button(label).clicked() {
                choice = Some(c);
            }
        }
    });
    choice
}

/// Where kittest evidence PNGs go (`docs/parity/evidence`).
#[cfg(test)]
pub(crate) const EVIDENCE: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

#[cfg(test)]
mod tests {
    use eframe::egui::Vec2;
    use egui_kittest::kittest::Queryable as _;
    use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};

    use super::*;

    const SIZE: Vec2 = Vec2::new(1320.0, 860.0);

    #[test]
    fn splash_says_the_engine_is_starting() {
        let mut h = Harness::builder()
            .with_size(SIZE)
            .with_step_dt(0.0)
            .build_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| splash(ui, "LucidAgentIDE", None));
            });
        h.step();
        let _ = h.get_by_label("Starting the engine…");
        h.snapshot_options(
            "ENGINE-splash",
            &SnapshotOptions::new().output_path(EVIDENCE),
        );
    }

    /// A long folder name takes more lines and stays in the smallest window.
    #[test]
    fn what_the_splash_waits_for_fits() {
        let size = Vec2::from(lucid_ui::shell::MIN_SIZE);
        let why = format!("another LUCID uses /home/{}", "a long name/".repeat(20));
        let mut h = Harness::builder().with_size(size).build_ui(move |ui| {
            egui::CentralPanel::default().show(ui, |ui| splash(ui, "LucidAgentIDE", Some(&why)));
        });
        h.run_steps(2);
        let shown = h.get_by_label_contains("It waits: another LUCID").rect();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        assert!(screen.contains_rect(shown), "{shown:?}");
        assert!(shown.width() <= 640.0 && shown.height() > 20.0, "{shown:?}");
        assert!(
            (shown.center().x - screen.center().x).abs() < 20.0,
            "{shown:?}"
        );
    }

    /// With what the start waits for, in both themes, and in the light one without it.
    #[test]
    fn stills_of_a_splash_that_waits() {
        const WHY: &str = "another LUCID on port 5319 uses the data folder /home/user/.config/LucidAgentIDE; close it to go on here";
        let mut results = SnapshotResults::new();
        for (theme, waits, name) in [
            (egui::Theme::Dark, Some(WHY), "ENGINE-splash-waits-dark"),
            (egui::Theme::Light, Some(WHY), "ENGINE-splash-waits-light"),
            (egui::Theme::Light, None, "ENGINE-splash-light"),
        ] {
            let mut h = Harness::builder()
                .with_size(SIZE)
                .with_step_dt(0.0)
                .build_ui(move |ui| {
                    ui.ctx().set_theme(theme);
                    egui::CentralPanel::default().show(ui, |ui| splash(ui, "LucidAgentIDE", waits));
                });
            h.run_steps(2);
            let shown = h.query_by_label_contains("It waits: another LUCID on port 5319");
            assert_eq!(shown.is_some(), waits.is_some(), "{name}");
            h.snapshot_options(name, &SnapshotOptions::new().output_path(EVIDENCE));
            results.extend_harness(&mut h);
        }
    }

    #[test]
    fn failure_shows_the_reason_and_offers_retry_and_quit() {
        const WHY: &str = "The engine could not be started, or was killed.\nLast engine output: [engine] dev-server spawn failed: No such file or directory (os error 2)\nPort: 5319\nEngine log: /home/user/.config/LucidAgentIDE/engine.log";
        let mut h = Harness::builder().with_size(SIZE).build_ui_state(
            |ui, choice: &mut Option<FailureChoice>| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let both = [FailureChoice::Retry, FailureChoice::Quit];
                    if let Some(c) = failure(ui, WHY, None, &both) {
                        *choice = Some(c);
                    }
                });
            },
            None,
        );
        h.run();
        let _ = h.get_by_label("The LUCID engine did not start");
        h.snapshot_options(
            "ENGINE-failure",
            &SnapshotOptions::new().output_path(EVIDENCE),
        );
        h.get_by_label("Try again").click();
        h.run();
        assert_eq!(*h.state(), Some(FailureChoice::Retry));
        h.get_by_label("Quit").click();
        h.run();
        assert_eq!(*h.state(), Some(FailureChoice::Quit));
    }

    /// The way back from a version that does not start, in the smallest window.
    #[test]
    fn the_way_back_fits_under_the_reason() {
        const WHY: &str = "The engine could not be started, or was killed.\nLast engine output: [engine] dev-server spawn failed\nPort: 5319\nEngine log: /home/user/.config/LucidAgentIDE/engine.log";
        const BACK: &str = "LUCID 2.9.0 was installed over 2.8.4 and did not start. To go back, close this window, start /home/user/Apps/LucidAgent-x86_64.AppImage.previous (the version before), or download 2.8.4 again from https://github.com/mlcyclops/lucidagentide/releases/tag/v2.8.4. Your data is kept.";
        let size = Vec2::from(lucid_ui::shell::MIN_SIZE);
        let mut results = SnapshotResults::new();
        for (theme, name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
            for (back, when) in [(None, "before"), (Some(BACK), "after")] {
                let mut h = Harness::builder().with_size(size).build_ui(move |ui| {
                    ui.ctx().set_theme(theme);
                    let both = [FailureChoice::Retry, FailureChoice::Quit];
                    egui::CentralPanel::default().show(ui, |ui| failure(ui, WHY, back, &both));
                });
                h.run();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let quit = h.get_by_label("Quit").rect();
                assert!(screen.contains_rect(quit), "{quit:?}");
                h.snapshot_options(
                    format!("SHELL-160-way-back-{name}-{when}"),
                    &SnapshotOptions::new().output_path(EVIDENCE),
                );
                results.extend_harness(&mut h);
            }
        }
    }
}
