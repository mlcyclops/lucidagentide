// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Text inputs: `.prov-key` and the search box `.cfg-search`.

use egui::{Rect, Response, Shape, Ui, Widget, layers::ShapeIdx, pos2};

use super::state_of;
use super::{Chosen, forced};
use crate::look::{Part, State, T, look, motion};
use crate::paint::paint_icon;
use crate::widgets::text_field::{Field, Kind};

/// Paints a field's box into `slot`, behind the text already drawn.
pub(crate) fn frame_field(ui: &Ui, slot: ShapeIdx, rect: Rect, resp: &Response, part: &Part) {
    let state = match state_of(resp, Chosen::No) {
        State::Pressed | State::Selected => State::Focus,
        s => s,
    };
    let p = ui.painter();
    let time = if forced(ui.ctx()).is_some() {
        0.0
    } else {
        motion(ui.ctx(), T)
    };
    let on = |s: State, tag: &str| {
        ui.ctx()
            .animate_bool_with_time(resp.id.with(tag), state == s, time)
    };
    let (hover, focus) = (
        on(State::Hover, "lucid-hover"),
        on(State::Focus, "lucid-focus"),
    );
    let shape = if state == State::Disabled {
        part.disabled.shape(p, rect, 1.0)
    } else {
        Shape::Vec(vec![
            part.rest.shape(p, rect, 1.0),
            if hover > 0.0 {
                part.hover.shape(p, rect, hover)
            } else {
                Shape::Noop
            },
            if focus > 0.0 {
                part.focus.shape(p, rect, focus)
            } else {
                Shape::Noop
            },
        ])
    };
    p.set(slot, shape);
}

/// `.prov-key`: a one-line text input with the clipboard menu.
#[derive(Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct TextInput<'a> {
    field: Field<'a>,
    part: Option<&'a Part>,
}

impl<'a> TextInput<'a> {
    /// An input for `value`. `name` is its accessible name (the visible label beside it).
    pub fn new(value: &'a mut String, name: &'a str) -> Self {
        Self {
            field: Field::new(value, name),
            part: None,
        }
    }

    /// Draws it as `part` instead, in that part's text size.
    pub fn part(mut self, part: &'a Part) -> Self {
        self.field.text = part.text;
        self.part = Some(part);
        self
    }

    /// Text shown while it is empty. Never the label.
    pub fn hint(mut self, text: &'a str) -> Self {
        self.field.placeholder = text;
        self
    }

    /// Mask it as a password; its menu then never enables Cut or Copy.
    pub fn secret(mut self) -> Self {
        self.field.kind = Kind::Secret;
        self
    }

    /// The mono font, for ids, paths and keys.
    pub fn mono(mut self) -> Self {
        self.field.mono = true;
        self
    }

    /// Its width; the room left in the row unless set.
    pub fn width(mut self, px: f32) -> Self {
        self.field.width = Some(px);
        self
    }
}

impl Widget for TextInput<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let part = self.part.unwrap_or(&look(ui.ctx()).input);
        self.field.show_boxed(ui, part, 0.0)
    }
}

/// `.cfg-search`: a search box with its magnifier.
#[derive(Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct SearchInput<'a> {
    field: Field<'a>,
}

impl<'a> SearchInput<'a> {
    /// A search box for `query`, named `name`, showing `hint` while empty.
    pub fn new(query: &'a mut String, name: &'a str, hint: &'a str) -> Self {
        let mut field = Field::new(query, name);
        field.placeholder = hint;
        Self { field }
    }

    /// Its width; the room left in the row unless set.
    pub fn width(mut self, px: f32) -> Self {
        self.field.width = Some(px);
        self
    }
}

impl Widget for SearchInput<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        const ICON: f32 = 15.0;
        let l = look(ui.ctx());
        let part = &l.search;
        let resp = self.field.show_boxed(ui, part, ICON + part.gap);
        let at = Rect::from_center_size(
            pos2(
                resp.rect.left() + part.margin().leftf() + ICON / 2.0,
                resp.rect.center().y,
            ),
            egui::Vec2::splat(ICON),
        );
        paint_icon(ui.painter(), at, "search", l.txt_4);
        resp
    }
}
