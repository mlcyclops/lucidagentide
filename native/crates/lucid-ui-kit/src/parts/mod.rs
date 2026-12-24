// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The kit's parts, drawn from [`Look`](crate::look::Look): what `styles.css` calls `.btn-mini`, `.chip`,
//! `.popover` and so on. `PORTING.md` maps each CSS class to its part.
//!
//! Every part shows the six states of [`State`] from real input, keeps its label on one line and has an
//! accessible name.

mod button;
mod chip;
mod floating;
pub mod form;
mod icon_button;
mod input;
mod menu;
mod row;
mod segmented;
mod surface;
pub mod thread;
pub(crate) mod toast;

pub use button::{Button, ButtonKind};
pub use chip::{PillButton, Tone, badge, badge_icon, count_badge, fact, pill, stat_chip, tag};
pub use floating::{Dialog, Dock, Drawer, Scrim, dialog_actions, dialog_header, panel_header};
pub use icon_button::{IconButton, IconButtonKind};
pub(crate) use input::frame_field;
pub use input::{SearchInput, TextInput};
pub use menu::{context_menu, menu_item, menu_surface, tip};
pub use row::{ListRow, RowKind};
pub use segmented::{Tab, segmented, tab_strip};
pub use surface::{
    NoteTone, card, card_dashed, dashed, empty_state, note, section, section_sub, surface,
};

use egui::{Color32, Context, Painter, Rect, Response, Ui, UiBuilder};

use crate::look::{Face, Part, State, T, look, motion};

/// Draws a row of a list, with ids that follow `key` (the row's path, name or id) and never its place: the
/// keyboard focus and a held press stay with the row when others come, go or scroll out of view.
///
/// `Ui::push_id` does not do this. It mixes in how many children the parent has made so far, so a row above
/// that draws one child less moves the focus to the next row.
///
/// `key` must be unique among the rows drawn in the same `Ui` and in its unnamed children.
pub fn keyed<R>(
    ui: &mut Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let id = ui.scope_id().with(key);
    ui.scope_builder(UiBuilder::new().scope_id(id), add).inner
}

/// The press on a button that takes its row out of a list. The list closes up, so nothing may press the
/// button that moves into its place: the second and third click of a double click are not presses, and
/// the keyboard focus is let go, so a second Enter meets nothing.
pub fn clicked_once(r: &Response) -> bool {
    let pressed = r.clicked() && !r.double_clicked() && !r.triple_clicked();
    if pressed {
        r.surrender_focus();
    }
    pressed
}

#[cfg(feature = "kittest")]
fn forced_id() -> egui::Id {
    egui::Id::unique("lucid-ui-kit-forced-state")
}

/// Draws every part in `state` whatever the pointer does, until called with `None`: only one part can
/// be hovered or pressed at a time, and the gallery shows them all.
#[cfg(feature = "kittest")]
pub fn force_state(ctx: &Context, state: Option<State>) {
    ctx.data_mut(|d| d.insert_temp(forced_id(), state));
}

#[cfg(feature = "kittest")]
fn forced(ctx: &Context) -> Option<State> {
    ctx.data(|d| d.get_temp::<Option<State>>(forced_id()))
        .flatten()
}

#[cfg(not(feature = "kittest"))]
fn forced(_: &Context) -> Option<State> {
    None
}

/// Whether a part is the chosen one of its group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "yes or no")]
pub enum Chosen {
    /// It is.
    Yes,
    /// It is not.
    #[default]
    No,
}

impl From<bool> for Chosen {
    fn from(yes: bool) -> Self {
        if yes { Self::Yes } else { Self::No }
    }
}

/// The state `resp` puts a part in, with the gallery's forced state on top.
pub(crate) fn state_of(resp: &Response, chosen: Chosen) -> State {
    if let Some(s) = forced(&resp.ctx) {
        return s;
    }
    if !resp.enabled() {
        State::Disabled
    } else if resp.is_pointer_button_down_on() {
        State::Pressed
    } else if resp.has_focus() {
        State::Focus
    } else if resp.hovered() {
        State::Hover
    } else if chosen == Chosen::Yes {
        State::Selected
    } else {
        State::Rest
    }
}

/// What the content of a painted box needs: its color, and a painter at the box's opacity.
#[expect(missing_debug_implementations, reason = "holds a painter")]
#[non_exhaustive]
pub struct Painted {
    /// Text and icon color.
    pub text: Color32,
    /// Paints at the box's opacity.
    pub painter: Painter,
    /// The state it is in.
    pub state: State,
    /// How far the hover fade has come, 0 to 1.
    pub hover: f32,
}

/// Paints `part`'s box in `rect` for the state of `resp`, fading between rest and hover as the CSS
/// transitions do.
pub fn paint_part(ui: &Ui, rect: Rect, resp: &Response, part: &Part, chosen: Chosen) -> Painted {
    let state = state_of(resp, chosen);
    let chosen = if state == State::Selected {
        Chosen::Yes
    } else {
        chosen
    };
    let (base, over): (&Face, &Face) = match chosen {
        Chosen::Yes => (&part.selected, &part.selected_hover),
        Chosen::No => (&part.rest, &part.hover),
    };
    let mut painter = ui.painter().clone();
    let ctx = ui.ctx();
    let hover = ctx.animate_bool_with_time(
        resp.id.with("lucid-hover"),
        matches!(state, State::Hover | State::Pressed),
        if forced(ctx).is_some() {
            0.0
        } else {
            motion(ctx, T)
        },
    );
    let text = match state {
        State::Disabled => {
            // egui already dims what a disabled `Ui` paints; aim for the part's own opacity instead.
            let dimmed = if ui.is_enabled() {
                1.0
            } else {
                ui.visuals().disabled_alpha().max(0.01)
            };
            painter.set_opacity((painter.opacity() / dimmed * part.disabled.opacity).min(1.0));
            painter.add(part.disabled.shape(&painter, rect, 1.0));
            part.disabled.text
        }
        State::Pressed if chosen == Chosen::No => {
            part.pressed.paint(&painter, rect);
            part.pressed.text
        }
        State::Focus if chosen == Chosen::No => {
            part.focus.paint(&painter, rect);
            part.focus.text
        }
        _ => {
            if hover < 1.0 {
                base.paint(&painter, rect);
            }
            if hover > 0.0 {
                painter.add(over.shape(&painter, rect, hover));
            }
            if state == State::Focus {
                crate::paint::box_shadows(&painter, rect, base.radius, look(ctx).ring.iter());
            }
            crate::paint::mix(over.text, hover, base.text)
        }
    };
    Painted {
        text,
        painter,
        state,
        hover,
    }
}

/// Puts `face`'s box around `rect` into `slot`, behind what was drawn since the slot was taken.
pub fn set_face(ui: &Ui, slot: egui::layers::ShapeIdx, rect: Rect, face: &Face) {
    ui.painter().set(slot, face.shape(ui.painter(), rect, 1.0));
}

/// The square of side `size` centered in `rect`.
pub(crate) fn centered_square(rect: Rect, size: f32) -> Rect {
    Rect::from_center_size(rect.center(), egui::Vec2::splat(size))
}
