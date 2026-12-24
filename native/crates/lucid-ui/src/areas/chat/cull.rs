// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Leaves out what stands far from the window: egui lays out everything in a scroll area, so a long
//! conversation would cost its whole length in every frame. An entry that was drawn once is known by
//! its height; while it is out of reach it is that much empty space, plus its words for a screen
//! reader.
//!
//! Drawn in any case (the caller sees to the last turn: it grows, and its timers run): what a text selection spans, the
//! entry that holds the keyboard focus, and one window's height above and below what is seen, so
//! that Tab and a short scroll find their target.

use std::ops::RangeInclusive;

use egui::text_selection::LabelSelectionState;
use egui::{Id, Rect, Role, Sense, Ui, UiBuilder, WidgetInfo, vec2};

/// The heights of a thread's entries and what may not be left out.
#[derive(Debug, Default)]
pub(super) struct Cull {
    /// What the heights were measured at: the width and the pixels per point.
    at: (f32, f32),
    heights: Vec<Option<f32>>,
    /// The entries near the window in the last frame.
    near: Option<RangeInclusive<usize>>,
    /// The entries a text selection may span. egui drops a selection when one of its ends is not
    /// drawn, and copies only what is.
    selected: Option<RangeInclusive<usize>>,
    /// The entry with the keyboard focus, and the widget in it. egui takes the focus from what is not
    /// drawn.
    focused: Option<(usize, Id)>,
    /// How many entries the last frame drew.
    drawn: usize,
}

fn join(a: &RangeInclusive<usize>, b: &RangeInclusive<usize>) -> RangeInclusive<usize> {
    *a.start().min(b.start())..=*a.end().max(b.end())
}

/// Where the widget with the keyboard focus was last drawn.
fn focused_at(ui: &Ui) -> Option<Rect> {
    let id = ui.memory(egui::Memory::focused)?;
    ui.ctx().read_response(id).map(|r| r.rect)
}

impl Cull {
    /// Starts a frame of `count` entries drawn `width` wide.
    pub(super) fn begin(&mut self, ui: &Ui, count: usize, width: f32) {
        let at = (width, ui.ctx().pixels_per_point());
        if self.at != at || self.heights.len() > count {
            self.at = at;
            self.heights.clear();
        }
        self.heights.resize(count, None);
        let selecting = ui
            .ctx()
            .plugin::<LabelSelectionState>()
            .lock()
            .has_selection();
        self.selected = match (&self.selected, self.near.take()) {
            _ if !selecting => None,
            (Some(s), Some(near)) => Some(join(s, &near)),
            (None, near) => near,
            (s, None) => s.clone(),
        };
        let now = ui.memory(egui::Memory::focused);
        self.focused = self.focused.filter(|(_, id)| now == Some(*id));
        self.drawn = 0;
    }

    fn place(&self, ui: &Ui, h: f32) -> Rect {
        Rect::from_min_size(ui.cursor().min, vec2(self.at.0, h))
    }

    /// The window and one window's height above and below it.
    fn reach(ui: &Ui) -> Rect {
        let clip = ui.clip_rect();
        clip.expand2(vec2(0.0, clip.height()))
    }

    /// Keeps the place of entry `i` and is true when the entry stands out of reach. `words` is what a
    /// screen reader finds there.
    pub(super) fn skip(
        &mut self,
        ui: &mut Ui,
        (i, id): (usize, Id),
        words: impl Fn() -> String,
    ) -> bool {
        let Some(h) = self.heights.get(i).copied().flatten() else {
            return false;
        };
        let held = self.selected.as_ref().is_some_and(|r| r.contains(&i))
            || self.focused.is_some_and(|f| f.0 == i);
        let place = self.place(ui, h);
        if held || Self::reach(ui).intersects(place) {
            return false;
        }
        // What follows keeps its ids, whether or not this entry is drawn.
        ui.skip_ahead_auto_ids(1);
        ui.interact(place, id.with("away"), Sense::hover())
            .widget_info(|| WidgetInfo::labeled(Role::Label, true, words()));
        ui.add_space(h);
        true
    }

    /// Draws entry `i` with `add`, under ids that come from `id` alone, and remembers its height.
    pub(super) fn draw<R>(
        &mut self,
        ui: &mut Ui,
        (i, id): (usize, Id),
        add: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        let top = ui.cursor().top();
        let start = self.place(ui, 0.0);
        let focus = ui.memory(egui::Memory::focused);
        let before = focused_at(ui);
        let out = ui
            .scope_builder(UiBuilder::new().scope_id(id.with("entry")), add)
            .inner;
        let h = ui.cursor().top() - top;
        if let Some(known) = self.heights.get_mut(i) {
            *known = Some(h);
        }
        self.drawn += 1;
        let place = start.with_max_y(top + h);
        if Self::reach(ui).intersects(place) {
            self.near = Some(self.near.as_ref().map_or(i..=i, |r| join(r, &(i..=i))));
        }
        if let (Some(id), Some(now)) = (focus, focused_at(ui)) {
            // Until this frame draws the widget, egui tells where it was in the last one, and another entry
            // may stand there by now.
            let fresh = before != Some(now);
            if place.contains(now.center()) && (fresh || self.focused.is_none()) {
                self.focused = Some((i, id));
            }
        }
        out
    }

    /// How many entries the last frame drew.
    pub(super) fn drawn(&self) -> usize {
        self.drawn
    }
}
