// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Widget gallery in Lucid Dark and Lucid Light: snapshot evidence and a box audit of the same frame.

use egui::vec2;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::markdown::{parse, show};
use lucid_ui_kit::theme::{Palette, apply, lucid_dark, lucid_light};
use lucid_ui_kit::widgets::{button, icon_button, one_line_label, text_field};

const SAMPLE: &str = "## Transcript\n\nSome **bold**, `code` and math $\\alpha^2 + \\beta_1 \\le \\sqrt{x}$.\n\n| Model | Cost |\n| --- | --- |\n| local | $0 |\n\n```rust\nfn main() {}\n```\n";

fn gallery(palette: &'static Palette) -> Harness<'static, (String, String)> {
    let doc = parse(SAMPLE);
    let mut h = Harness::builder()
        .with_size(vec2(520.0, 560.0))
        .build_ui_state(
            move |ui, st: &mut (String, String)| {
                apply(ui.ctx(), palette);
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
                    ui.horizontal(|ui| {
                        button(ui, "Save");
                        button(ui, "Cancel");
                        icon_button(ui, "+", "New session|Start a fresh conversation");
                    });
                    ui.allocate_ui(vec2(280.0, 120.0), |ui| {
                    one_line_label(
                        ui,
                        "A rather long session title that is cut with an ellipsis, never wrapped",
                    );
                    text_field(ui, &mut st.0, "Name");
                    text_field(ui, &mut st.1, "Workspace");
                });
                    ui.separator();
                    show(ui, &doc);
                });
            },
            ("Alexander".to_owned(), "~/projects".to_owned()),
        );
    h.run();
    h
}

fn evidence(name: &str, palette: &'static Palette) {
    let mut h = gallery(palette);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn gallery_lucid_dark() {
    evidence("KIT-gallery-lucid-dark", lucid_dark());
}

#[test]
fn gallery_lucid_light() {
    evidence("KIT-gallery-lucid-light", lucid_light());
}
