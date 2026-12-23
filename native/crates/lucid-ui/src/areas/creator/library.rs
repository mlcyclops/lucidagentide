// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The local audio library (`creator_studio.ts` `creatorLibraryHtml`, and `app.ts`
//! `openTrackAddPrompt` and `openTrackReviewPrompt`): tracks with their rating, tags, notes and remix
//! lineage. The engine owns the files; playback is not ported yet.

use std::collections::HashMap;

use egui::{
    Button, Color32, Frame, Label, Mesh, Response, RichText, Role, Sense, Shape, Stroke, Ui,
    WidgetInfo, vec2,
};
use lucid_api::creator::{CreatorLibraryOp, CreatorLibraryOpKind, CreatorStudioView, TrackView};
use lucid_ui_kit::widgets::{button, tooltip};

use super::Action;
use super::integrations::{Fill, chip, color};
use super::prompt::{Field, Kind, Prompt};
use crate::areas::AreaCtx;

const EMPTY: &str = "No tracks yet. Add a song you generated anywhere - Suno, ElevenLabs, a local \
                     model - and it becomes reviewable here with its prompt, tags, rating, notes, \
                     and remix lineage stored on this machine.";
/// Tags shown on a row.
const TAGS: usize = 6;
/// Longest lineage walked: a broken chain may loop.
const MAX_DEPTH: usize = 20;

/// A press in the library.
#[derive(Debug)]
pub(super) enum Press {
    Add,
    /// Add a track that keeps this one as its parent.
    Link(String, CreatorLibraryOpKind),
    Review(String),
    Rate(String, u8),
    Remove(String),
}

/// `fmtBytes`: megabytes, or gigabytes from 1024 MB, to one decimal under ten.
pub(super) fn size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 MB".into();
    }
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "shown to one decimal"
    )]
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{} GB", (mb / 1024.0 * 10.0).round() / 10.0)
    } else if mb >= 10.0 {
        format!("{} MB", mb.round())
    } else {
        format!("{} MB", (mb * 10.0).round() / 10.0)
    }
}

/// How many versions lead to each track, itself included.
fn depths(tracks: &[TrackView]) -> HashMap<&str, usize> {
    let by_id: HashMap<&str, &TrackView> = tracks.iter().map(|t| (t.id.as_str(), t)).collect();
    tracks
        .iter()
        .map(|t| {
            let mut depth = 1;
            let mut at = t;
            for _ in 0..MAX_DEPTH {
                let parent = at.parent_id.as_deref().and_then(|id| by_id.get(id));
                let Some(parent) = parent else { break };
                at = parent;
                depth += 1;
            }
            (t.id.as_str(), depth)
        })
        .collect()
}

/// A button of one row, named with the track for screen readers.
fn action_button(ui: &mut Ui, text: RichText, label: &str) -> bool {
    let resp = ui.add(Button::new(text).min_size(vec2(0.0, 28.0)));
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    resp.clicked()
}

/// One star, painted: the bundled fonts have no outline star. `filled` is at or under the rating.
fn star(ui: &mut Ui, color: Color32, filled: Fill) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 24.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let center = rect.center();
        // Five outer and five inner points, from the top, clockwise.
        let points: Vec<_> = (0..10_u8)
            .map(|i| {
                let angle = std::f32::consts::TAU * f32::from(i) / 10.0;
                let radius = if i % 2 == 0 { 8.0 } else { 3.5 };
                center + radius * vec2(angle.sin(), -angle.cos())
            })
            .collect();
        if filled == Fill::Tinted {
            // A star is not convex, but every edge is seen from its center: a fan fills it.
            let mut mesh = Mesh::default();
            mesh.colored_vertex(center, color);
            for p in &points {
                mesh.colored_vertex(*p, color);
            }
            for i in 0..10_u32 {
                mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 10);
            }
            ui.painter().add(mesh);
        }
        ui.painter()
            .add(Shape::closed_line(points, Stroke::new(1.2, color)));
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_stroke(
                rect,
                4.0,
                ui.visuals().widgets.hovered.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
    resp
}

fn stars(ui: &mut Ui, ctx: &AreaCtx<'_>, t: &TrackView) -> Option<Press> {
    let rating = t.rating.unwrap_or(0.0);
    let mut press = None;
    for n in 1..=5_u8 {
        let on = f64::from(n) <= rating;
        let (fill, token) = if on {
            (Fill::Tinted, "amber-txt")
        } else {
            (Fill::Outline, "txt-3")
        };
        let tone = color(ui, ctx, token);
        let resp = star(ui, tone, fill);
        let label = format!("Rate {n} of 5: {}", t.title);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &label));
        if resp.clicked() {
            press = Some(Press::Rate(t.id.clone(), n));
        }
        tooltip(resp, &format!("Rate {n} of 5"));
    }
    press
}

fn row(ui: &mut Ui, ctx: &AreaCtx<'_>, t: &TrackView, depth: usize) -> Option<Press> {
    let mut press = None;
    Frame::group(ui.style()).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // The stars and the row's buttons are both controls: keep them apart on a bare track.
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add(
            Label::new(RichText::new(&t.title).strong())
                .truncate()
                .show_tooltip_when_elided(true),
        );
        ui.horizontal_wrapped(|ui| {
            let weak = color(ui, ctx, "txt-3");
            chip(ui, &t.origin, weak, Fill::Outline);
            if t.kind != "original" {
                chip(ui, &t.kind, color(ui, ctx, "blue-txt"), Fill::Tinted);
            }
            if depth > 1 {
                tooltip(
                    chip(ui, &format!("v{depth}"), weak, Fill::Outline),
                    &format!("Lineage|{depth} versions in this chain, oldest first"),
                );
            }
            ui.label(RichText::new(size(t.bytes)).weak());
        });
        ui.horizontal_wrapped(|ui| {
            press = stars(ui, ctx, t).or(press.take());
            for tag in t.tags.iter().take(TAGS) {
                chip(ui, tag, color(ui, ctx, "txt-2"), Fill::Outline);
            }
        });
        if !t.prompt.is_empty() {
            ui.add(Label::new(RichText::new(&t.prompt).weak()).wrap());
        }
        if !t.review.is_empty() {
            ui.add(Label::new(RichText::new(&t.review).italics()).wrap());
        }
        ui.horizontal_wrapped(|ui| {
            let id = || t.id.clone();
            if action_button(ui, "Review".into(), &format!("Review {}", t.title)) {
                press = Some(Press::Review(id()));
            }
            if action_button(ui, "Remix".into(), &format!("Remix {}", t.title)) {
                press = Some(Press::Link(id(), CreatorLibraryOpKind::Remix));
            }
            if action_button(ui, "Re-prompt".into(), &format!("Re-prompt {}", t.title)) {
                press = Some(Press::Link(id(), CreatorLibraryOpKind::Reprompt));
            }
            let remove = RichText::new("Remove").color(color(ui, ctx, "red-txt"));
            if action_button(ui, remove, &format!("Remove {}", t.title)) {
                press = Some(Press::Remove(id()));
            }
        });
    });
    press
}

/// Draws the totals, "Add audio" and the tracks.
pub(super) fn show(ui: &mut Ui, ctx: &AreaCtx<'_>, view: &CreatorStudioView) -> Option<Action> {
    let mut press = None;
    ui.add_space(10.0);
    ui.label(RichText::new("Library").strong().weak());
    let stats = &view.stats;
    ui.horizontal_wrapped(|ui| {
        let weak = color(ui, ctx, "txt-3");
        for text in [
            format!("{} tracks", stats.tracks),
            format!("{} remixes", stats.remixes),
            format!("{} reviewed", stats.reviewed),
            size(stats.bytes),
        ] {
            chip(ui, &text, weak, Fill::Outline);
        }
    });
    if button(ui, "Add audio").clicked() {
        press = Some(Press::Add);
    }
    if view.tracks.is_empty() {
        ui.add(Label::new(EMPTY).wrap());
    }
    let depths = depths(&view.tracks);
    for t in &view.tracks {
        let depth = depths.get(t.id.as_str()).copied().unwrap_or(1);
        press = ui
            .push_id(&t.id, |ui| row(ui, ctx, t, depth))
            .inner
            .or(press);
    }
    press.map(Action::Library)
}

/// The "add audio" dialog; with `link`, a new version of that track.
pub(super) fn add_dialog(link: Option<(Option<&TrackView>, CreatorLibraryOpKind)>) -> Prompt {
    let (title, note, parent, suffix) = match link {
        None => (
            "Add audio to the library",
            "Point at an audio file on this machine (mp3, wav, flac, ogg, opus, m4a, aac). It is \
             copied into the Creator library with the prompt and tags you give it."
                .to_owned(),
            None,
            "",
        ),
        Some((parent, kind)) => {
            let (title, suffix) = if kind == CreatorLibraryOpKind::Remix {
                ("Add a remix", "remix")
            } else {
                ("Add a re-prompt", "reprompt")
            };
            let name = parent.map_or("the parent track", |p| p.title.as_str());
            let note = format!(
                "Point at the new render. It keeps {name} as its parent, so the whole chain stays \
                 reviewable."
            );
            (title, note, parent, suffix)
        }
    };
    let text = |name, label, value: String, placeholder| {
        Field::new(name, label, Kind::Text, value, placeholder)
    };
    Prompt::new(
        title.to_owned(),
        note,
        vec![
            text(
                "sourcePath",
                "File path",
                String::new(),
                "the full path to the audio file",
            ),
            text(
                "title",
                "Title",
                parent.map_or_else(String::new, |p| format!("{} ({suffix})", p.title)),
                "",
            ),
            text(
                "origin",
                "Made with",
                parent.map_or_else(|| "suno".to_owned(), |p| p.origin.clone()),
                "suno, elevenlabs, dots-tts, comfyui, local",
            ),
            Field::new(
                "prompt",
                "Prompt",
                Kind::TextArea,
                parent.map_or("", |p| p.prompt.as_str()),
                "",
            ),
            text(
                "tags",
                "Tags",
                parent.map_or_else(String::new, |p| p.tags.join(", ")),
                "synthwave, demo",
            ),
        ],
    )
}

/// The review dialog of `track`.
pub(super) fn review_dialog(track: Option<&TrackView>) -> Prompt {
    Prompt::new(
        "Review this track".to_owned(),
        "Notes stay on this machine beside the track, so the next revision starts from what you \
         actually heard."
            .to_owned(),
        vec![
            Field::new(
                "review",
                "Notes",
                Kind::TextArea,
                track.map_or("", |t| t.review.as_str()),
                "",
            ),
            Field::new(
                "prompt",
                "Prompt",
                Kind::TextArea,
                track.map_or("", |t| t.prompt.as_str()),
                "",
            ),
            Field::new(
                "tags",
                "Tags",
                Kind::Text,
                track.map_or_else(String::new, |t| t.tags.join(", ")),
                "",
            ),
        ],
    )
}

fn tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The import of what was typed; `None` without a file path, as Electron does nothing then.
pub(super) fn add_op(
    link: Option<(&str, CreatorLibraryOpKind)>,
    typed: &Prompt,
) -> Option<CreatorLibraryOp> {
    let path = typed.value("sourcePath");
    if path.is_empty() {
        return None;
    }
    let mut op = CreatorLibraryOp::new(link.map_or(CreatorLibraryOpKind::Add, |l| l.1));
    op.id = link.map(|l| l.0.to_owned());
    op.source_path = Some(path.to_owned());
    op.title = Some(typed.value("title").to_owned());
    op.origin = Some(typed.value("origin").to_owned());
    op.prompt = Some(typed.value("prompt").to_owned());
    op.tags = Some(tags(typed.value("tags")));
    Some(op)
}

/// The edit of a review.
pub(super) fn review_op(id: &str, typed: &Prompt) -> CreatorLibraryOp {
    let mut op = CreatorLibraryOp::new(CreatorLibraryOpKind::Update);
    op.id = Some(id.to_owned());
    op.review = Some(typed.value("review").to_owned());
    op.prompt = Some(typed.value("prompt").to_owned());
    op.tags = Some(tags(typed.value("tags")));
    op
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn sizes_read_as_fmt_bytes() {
        for (bytes, want) in [
            (0, "0 MB"),
            (512_000, "0.5 MB"),
            (3_355_443, "3.2 MB"),
            (10_485_760, "10 MB"),
            (1_610_612_736, "1.5 GB"),
        ] {
            assert_eq!(size(bytes), want, "{bytes}");
        }
    }
}
