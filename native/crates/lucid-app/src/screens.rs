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

/// The splash: the product name and what is happening.
pub(crate) fn splash(ui: &mut egui::Ui, product: &str) {
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 60.0).max(0.0));
        ui.heading(RichText::new(format!("Starting {product}")).strong());
        ui.add_space(12.0);
        ui.label("Starting the engine…");
        ui.add_space(12.0);
        ui.spinner();
    });
}

/// The failure: the title, the reason as the engine gave it, and a button per offered choice
/// (no Retry when there is no engine to start again: the launch itself was impossible).
pub(crate) fn failure(
    ui: &mut egui::Ui,
    reason: &str,
    offered: &[FailureChoice],
) -> Option<FailureChoice> {
    let mut choice = None;
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 140.0).max(0.0));
        ui.heading(RichText::new("The LUCID engine did not start").strong());
        ui.add_space(12.0);
        ui.set_max_width(640.0);
        ui.label(reason);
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
    use egui_kittest::{Harness, SnapshotOptions};

    use super::*;

    const SIZE: Vec2 = Vec2::new(1320.0, 860.0);

    #[test]
    fn splash_says_the_engine_is_starting() {
        let mut h = Harness::builder()
            .with_size(SIZE)
            .with_step_dt(0.0)
            .build_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| splash(ui, "LucidAgentIDE"));
            });
        h.step();
        let _ = h.get_by_label("Starting the engine…");
        h.snapshot_options(
            "ENGINE-splash",
            &SnapshotOptions::new().output_path(EVIDENCE),
        );
    }

    #[test]
    fn failure_shows_the_reason_and_offers_retry_and_quit() {
        const WHY: &str = "The engine could not be started, or was killed.\nLast engine output: [engine] dev-server spawn failed: No such file or directory (os error 2)\nPort: 5319\nEngine log: /home/user/.config/LucidAgentIDE/engine.log";
        let mut h = Harness::builder().with_size(SIZE).build_ui_state(
            |ui, choice: &mut Option<FailureChoice>| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(c) = failure(ui, WHY, &[FailureChoice::Retry, FailureChoice::Quit])
                    {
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
}
