// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The snapshot strip on a lane card (`laneShotsStripHtml`, drawn in the preview chip's card by
//! `desktop/renderer/preview_chip.ts`): "From the agent", the count, the thumbs newest first.

use egui::{Button, Color32, Frame, Id, Margin, RichText, Ui, vec2};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::tooltip;

use super::lane_shots::{LaneShot, decoded_len, lane_shots};

// Deliberate: a thumb is a text button (title and size), not the TS 96x60 `<img>` tile.
// lucid-ui has no image decoder (no `image` crate; the kit's `egui_extras` is built without
// its image loaders), and `egui::ColorImage` needs decoded pixels. Upgrade path: a kit helper
// that decodes the base64 PNG/JPEG/WebP to a `ColorImage`, then `ui.ctx().load_texture` per
// shot keyed by `shot_hash`, drawn as an `egui::Image` button.
/// `.lane-shot` thumb width.
const THUMB_W: f32 = 120.0;

/// One thumb of the strip.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Thumb {
    /// Index into the shots passed in (`data-lane-shot`).
    pub(super) index: usize,
    /// One-line label: the title and the decoded size.
    pub(super) label: String,
    /// Accessible name (`aria-label`).
    pub(super) name: String,
    /// Hover text (`data-tip`).
    pub(super) tip: String,
}

/// The strip's words, or `None` when nothing is shown.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Strip {
    /// The group's accessible name.
    pub(super) group: String,
    /// "N preview snapshot(s)".
    pub(super) count: String,
    /// Newest first.
    pub(super) thumbs: Vec<Thumb>,
}

fn size_label(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// Deliberate: `HH:MM` in UTC. The TS prints local time; lucid-ui has no time zone source.
fn clock(at: i64) -> String {
    let min = at.div_euclid(60_000).rem_euclid(1440);
    format!("{:02}:{:02} UTC", min / 60, min % 60)
}

/// `laneShotsStripHtml` without the markup.
pub(super) fn strip(shots: &[LaneShot], lane_name: &str) -> Option<Strip> {
    let name = match lane_name.trim() {
        "" => "this agent",
        n => n,
    };
    let thumbs: Vec<Thumb> = shots
        .iter()
        .enumerate()
        .rev()
        // The store took only raster data URLs (`record_lane_shot`), so no per-frame recheck.
        .map(|(index, s)| {
            let title = if s.title.is_empty() {
                "Preview"
            } else {
                &s.title
            };
            Thumb {
                index,
                label: format!("{title} \u{b7} {}", size_label(decoded_len(&s.data_url))),
                name: format!("Open the preview: {title}, from {name}"),
                tip: format!(
                    "{title}|Taken at {} from {name}'s preview. The agent made this page, so treat it as untrusted. Click to open the preview.",
                    clock(s.at)
                ),
            }
        })
        .collect();
    if thumbs.is_empty() {
        return None;
    }
    let n = thumbs.len();
    Some(Strip {
        group: format!("Preview snapshots from {name}, made by the agent (untrusted)"),
        count: format!("{n} preview snapshot{}", if n == 1 { "" } else { "s" }),
        thumbs,
    })
}

fn open_id() -> Id {
    Id::unique("fleet-lane-shot-open")
}

/// Asks to open the preview of `lane_id` (`deps.open(id, ...)` in `preview_chip.ts`).
fn request_open(ctx: &egui::Context, lane_id: &str) {
    ctx.data_mut(|d| d.insert_temp(open_id(), lane_id.to_owned()));
}

/// Takes the lane whose preview a thumb press asked to open this frame.
pub(in crate::areas::fleet) fn take_open(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(open_id()))
}

/// Draws the strip for `lane_id` on its card, nothing when the lane has no pictures.
pub(in crate::areas::fleet) fn draw(ui: &mut Ui, p: &Palette, lane_id: &str, lane_name: &str) {
    let shots = lane_shots(lane_id);
    let Some(s) = strip(&shots, lane_name) else {
        return;
    };
    let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    let frame = Frame::new()
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            ui.horizontal(|ui| {
                // `.lane-shots-tag`: the untrusted tone, red text on a red-tinted chip.
                let red = col("red");
                Frame::new()
                    .fill(red.gamma_multiply(0.14))
                    .stroke(egui::Stroke::new(1.0, red.gamma_multiply(0.5)))
                    .corner_radius(4)
                    .inner_margin(Margin::symmetric(5, 1))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("From the agent")
                                .size(10.5)
                                .strong()
                                .color(red),
                        );
                    });
                ui.label(RichText::new(&s.count).size(10.5).color(col("txt-3")));
            });
            ui.horizontal_wrapped(|ui| {
                for t in &s.thumbs {
                    let b = ui.add_sized(
                        vec2(THUMB_W, 24.0),
                        Button::new(RichText::new(&t.label).size(11.0)).truncate(),
                    );
                    ui.ctx()
                        .accesskit_node_builder(b.id, |n| n.set_label(t.name.as_str()));
                    if tooltip(b, &t.tip).clicked() {
                        request_open(ui.ctx(), lane_id);
                    }
                }
            });
        });
    let id = frame.response.id;
    ui.ctx()
        .accesskit_node_builder(id, |n| n.set_label(s.group.as_str()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(n: i64, url: &str) -> LaneShot {
        LaneShot {
            lane_id: "a".into(),
            at: 1_700_000_000_000 + n * 60_000,
            data_url: url.into(),
            title: format!("page {n}.html"),
            path: String::new(),
        }
    }
    const OK: &str = "data:image/png;base64,AAAAAAAA";

    #[test]
    fn nothing_for_no_shots() {
        assert_eq!(strip(&[], "Builder"), None);
    }

    #[test]
    fn newest_first_indexed_and_labeled() {
        let s = strip(&[shot(1, OK), shot(2, OK), shot(3, OK)], "Builder").expect("strip");
        let order: Vec<usize> = s.thumbs.iter().map(|t| t.index).collect();
        assert_eq!(order, [2, 1, 0]);
        assert_eq!(s.count, "3 preview snapshots");
        assert!(s.group.contains("untrusted"));
        assert!(s.thumbs[0].tip.contains("untrusted"));
        assert_eq!(
            s.thumbs[0].name,
            "Open the preview: page 3.html, from Builder"
        );
        assert_eq!(s.thumbs[0].label, "page 3.html \u{b7} 6 B");
    }

    #[test]
    fn names_this_agent_when_unnamed() {
        let s = strip(&[shot(1, OK)], " ").expect("strip");
        assert_eq!(s.count, "1 preview snapshot");
        assert!(s.thumbs[0].name.ends_with("from this agent"));
    }

    #[test]
    fn a_thumb_press_names_its_lane() {
        use crate::areas::fleet::shots::lane_shots::record_lane_shot;
        use egui_kittest::kittest::Queryable;
        for lane in ["strip-open-a", "strip-open-b"] {
            record_lane_shot(LaneShot {
                lane_id: lane.into(),
                title: format!("{lane}.html"),
                ..shot(1, OK)
            });
        }
        let p = lucid_ui_kit::theme::palette("lucid-dark").expect("theme");
        let mut h = egui_kittest::Harness::builder().build_ui(|ui| {
            draw(ui, p, "strip-open-a", "A");
            draw(ui, p, "strip-open-b", "B");
        });
        h.run();
        h.get_by_label("Open the preview: strip-open-b.html, from B")
            .click();
        h.step();
        assert_eq!(take_open(&h.ctx).as_deref(), Some("strip-open-b"));
    }
}
