// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A question that just came up, changed or moved takes no answer yet.

use std::time::Duration;

use egui::{Context, Id, Key, Rect, Sense, Ui};

/// How long a card or dialog that just came up, changed or moved takes no input.
pub const SETTLE_SECS: f64 = 0.5;

/// How far answers may shift without counting as moved.
const STILL: f32 = 1.0;

#[derive(Clone, Copy)]
struct Place {
    shown: Id,
    /// The last frame it was asked about.
    frame: u64,
    /// The time of the frame after the one that drew it first. egui hides the first frame of a new dialog, so
    /// this is the frame that paints it; a card has been painted one frame before.
    since: Option<f64>,
    settled: bool,
}

/// The rule for one place where a question is answered: a press, Enter or Escape that can still be meant for
/// what stood there before does not count.
///
/// Make it with [`settling`], then draw the answers through it: [`Settling::answers`], or
/// `Dialog::settling`. Both watch where the answers are painted, scrolling included, so the caller names only
/// what is shown.
#[must_use = "draw the answers with `answers` or `Dialog::settling`"]
#[derive(Debug, Clone, Copy)]
pub struct Settling {
    /// `None` for a dialog under another one: the one on top watches the place.
    place: Option<Id>,
    held: bool,
}

impl Default for Settling {
    fn default() -> Self {
        Self::covered()
    }
}

impl Settling {
    /// For a dialog that stands under another one: it takes nothing.
    pub fn covered() -> Self {
        Self {
            place: None,
            held: true,
        }
    }

    /// Whether what is shown came up or changed so recently that no key counts yet.
    pub fn held(self) -> bool {
        self.held
    }

    /// Draws the answers with `add`. They are disabled while [`Self::held`], and take no press for
    /// [`SETTLE_SECS`] after they moved.
    pub fn answers<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
        let out = ui.add_enabled_ui(!self.held, add);
        self.painted(ui, out.response.rect);
        out.inner
    }

    /// The answers were painted at `rect`. When they moved, a cover takes the presses. Keys still count:
    /// they go to the answer with the focus, wherever it is.
    pub(super) fn painted(self, ui: &Ui, rect: Rect) {
        let Some(place) = self.place else { return };
        let ctx = ui.ctx();
        let key = place.with("lucid-settling-at");
        let frame = ctx.cumulative_frame_nr();
        let (mut at, mut moves, _) = ctx
            .data(|d| d.get_temp::<(Rect, u32, u64)>(key))
            .filter(|p| p.2 + 1 >= frame)
            .unwrap_or((rect, 0, frame));
        let far = |a: egui::Pos2, b: egui::Pos2| (a - b).abs().max_elem() > STILL;
        if far(at.min, rect.min) || far(at.max, rect.max) {
            at = rect;
            moves = moves.wrapping_add(1);
        }
        ctx.data_mut(|d| d.insert_temp(key, (at, moves, frame)));
        let place = place.with("moves");
        if hold(ctx, place, Id::unique(moves)) {
            // No Tab stop, and above the answers: the last widget drawn takes the press.
            ui.interact(rect, place, Sense::CLICK | Sense::DRAG);
        }
    }
}

/// The [`Settling`] of `place`, where `shown` stands now: the id of the card, or the step of a chain of
/// dialogs.
///
/// Call it once in every frame that draws the place, before reading a key. It holds for [`SETTLE_SECS`] after
/// `shown` changed or the place was empty, and then until a frame in which no press, Enter, Space or Escape
/// is held down, begins or ends. The time counts from the first paint, never from the input that brought it up.
/// It asks for the repaint that ends it.
pub fn settling(
    ctx: &Context,
    place: Id,
    shown: impl std::hash::Hash + std::fmt::Debug,
) -> Settling {
    Settling {
        place: Some(place),
        held: hold(ctx, place, Id::unique(shown)),
    }
}

fn hold(ctx: &Context, place: Id, shown: Id) -> bool {
    let key = place.with("lucid-settling");
    let frame = ctx.cumulative_frame_nr();
    let keys = [Key::Enter, Key::Space, Key::Escape];
    let (now, down, edge) = ctx.input(|i| {
        (
            i.time,
            i.pointer.any_down() || keys.iter().any(|k| i.key_down(*k)),
            i.pointer.any_pressed()
                || i.pointer.any_released()
                || keys.iter().any(|k| i.key_pressed(*k) || i.key_released(*k)),
        )
    });
    let mut at = ctx
        .data(|d| d.get_temp::<Place>(key))
        .filter(|p| p.shown == shown && p.frame + 1 >= frame)
        .unwrap_or(Place {
            shown,
            frame,
            since: None,
            settled: false,
        });
    if at.frame != frame && at.since.is_none() {
        at.since = Some(now);
    }
    at.frame = frame;
    // Input that waited while a slow frame was drawn arrives in the frame after it, so the time counts from
    // there.
    let left = at
        .since
        .map_or(SETTLE_SECS, |since| since + SETTLE_SECS - now);
    // egui counts a click in the frame that lets go, for a press it matched to what stood there before.
    at.settled |= left <= 0.0 && !down && !edge;
    ctx.data_mut(|d| d.insert_temp(key, at));
    if at.since.is_none() || (!at.settled && left <= 0.0 && !down) {
        ctx.request_repaint();
    } else if left > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(left));
    }
    !at.settled
}

#[cfg(test)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a press or a release, as egui's own events say it"
)]
mod tests {
    use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::{SETTLE_SECS, settling};
    use crate::parts::Dialog;

    #[derive(Default)]
    struct Deck {
        cards: Vec<&'static str>,
        answered: Vec<&'static str>,
        /// The button each was answered with.
        names: Vec<&'static str>,
        /// What a line above the answers takes.
        above: f32,
    }

    const AT: Pos2 = pos2(50.0, 20.0);

    fn deck() -> Harness<'static, Deck> {
        let mut h = Harness::builder()
            .with_size(vec2(200.0, 100.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, d: &mut Deck| {
                    let Some(card) = d.cards.first().copied() else {
                        return;
                    };
                    let rule = settling(ui.ctx(), Id::unique("deck"), card);
                    let esc = !rule.held() && ui.input(|i| i.key_pressed(Key::Escape));
                    ui.add_space(d.above);
                    rule.answers(ui, |ui| {
                        for name in ["Yes", "No"] {
                            let r = ui.add_sized([100.0, 40.0], egui::Button::new(name));
                            if r.clicked() || (esc && name == "Yes") {
                                d.answered.push(d.cards.remove(0));
                                d.names.push(name);
                            }
                        }
                    });
                },
                Deck {
                    cards: vec!["a", "b", "c"],
                    ..Deck::default()
                },
            );
        h.run_steps(40);
        h
    }

    fn button(h: &mut Harness<'_, Deck>, pressed: bool) {
        press(h, AT, pressed);
    }

    fn press(h: &mut Harness<'_, Deck>, pos: Pos2, pressed: bool) {
        h.input_mut().events.push(Event::PointerMoved(pos));
        h.input_mut().events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }

    fn click(h: &mut Harness<'_, Deck>) {
        for pressed in [true, false] {
            button(h, pressed);
            h.step();
        }
    }

    fn key(h: &mut Harness<'_, Deck>, key: Key, pressed: bool) {
        h.input_mut().events.push(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
    }

    #[test]
    fn answers_that_moved_take_no_press() {
        let mut h = deck();
        // Something comes up above them, or they are scrolled: "Yes" stands where "No" stood.
        h.state_mut().above = 43.0;
        h.step();
        let no = AT + vec2(0.0, 43.0);
        for _ in 0..2 {
            for pressed in [true, false] {
                press(&mut h, no, pressed);
                h.step();
            }
            h.run_steps(8);
        }
        assert_eq!(h.state().names, [""; 0]);
        h.run_steps(40);
        for pressed in [true, false] {
            press(&mut h, no, pressed);
            h.step();
        }
        assert_eq!(h.state().names, ["Yes"]);
    }

    #[test]
    fn a_key_counts_wherever_the_answer_with_the_focus_moved() {
        let mut h = deck();
        h.get_by_label("No").focus();
        h.run_steps(2);
        h.state_mut().above = 43.0;
        h.step();
        for pressed in [true, false] {
            key(&mut h, Key::Enter, pressed);
            h.step();
        }
        assert_eq!(h.state().names, ["No"]);
    }

    #[test]
    fn a_double_click_answers_one_card() {
        let mut h = deck();
        click(&mut h);
        h.run_steps(4);
        click(&mut h);
        h.run_steps(40);
        assert_eq!(h.state().answered, ["a"]);
        click(&mut h);
        assert_eq!(h.state().answered, ["a", "b"]);
    }

    #[test]
    fn a_press_that_began_too_early_does_not_count_when_it_ends() {
        let mut h = deck();
        click(&mut h);
        button(&mut h, true);
        h.run_steps(40);
        button(&mut h, false);
        h.run_steps(3);
        assert_eq!(h.state().answered, ["a"]);
        click(&mut h);
        assert_eq!(h.state().answered, ["a", "b"]);
    }

    #[test]
    fn a_held_key_answers_one_card() {
        let mut h = deck();
        for _ in 0..90 {
            key(&mut h, Key::Escape, true);
            h.step();
        }
        assert_eq!(h.state().answered, ["a"]);
        key(&mut h, Key::Escape, false);
        h.run_steps(3);
        key(&mut h, Key::Escape, true);
        h.step();
        assert_eq!(h.state().answered, ["a", "b"]);
    }

    #[test]
    fn input_that_waited_behind_a_slow_frame_does_not_count() {
        let mut h = deck();
        click(&mut h);
        let now = h.ctx.input(|i| i.time);
        h.step();
        h.input_mut().time = Some(now + 2.0);
        key(&mut h, Key::Escape, true);
        key(&mut h, Key::Escape, false);
        button(&mut h, true);
        button(&mut h, false);
        h.step();
        h.run_steps(3);
        assert_eq!(h.state().answered, ["a"]);
    }

    #[test]
    fn the_same_card_after_an_empty_place_settles_again() {
        let mut h = deck();
        let cards = std::mem::take(&mut h.state_mut().cards);
        h.run_steps(3);
        h.state_mut().cards = cards;
        h.step();
        click(&mut h);
        assert_eq!(h.state().answered, [""; 0]);
        // Nothing moves, and still the frame that ends the wait comes.
        assert!(h.ctx.has_requested_repaint());
        h.run_steps(40);
        click(&mut h);
        assert_eq!(h.state().answered, ["a"]);
    }

    /// An open question costs nothing at rest.
    #[test]
    fn a_settled_card_lets_the_window_rest() {
        let mut h = deck();
        h.run_steps(5);
        assert!(!h.ctx.has_requested_repaint());
        let out = h.output().viewport_output.values();
        let next = out.map(|v| v.repaint_delay).min();
        assert_eq!(next, Some(std::time::Duration::MAX));
    }

    #[test]
    fn the_time_counts_from_the_first_paint() {
        let mut h = deck();
        button(&mut h, true);
        h.run_steps(20);
        button(&mut h, false);
        h.step();
        assert_eq!(h.state().answered, ["a"]);
        // This frame paints the second card.
        h.step();
        let painted = h.ctx.input(|i| i.time);
        while !h.get_by_label("Yes").accesskit_node().is_disabled() {
            h.step();
        }
        while h.get_by_label("Yes").accesskit_node().is_disabled() {
            h.step();
        }
        let took = h.ctx.input(|i| i.time) - painted;
        assert!((SETTLE_SECS..SETTLE_SECS + 0.06).contains(&took), "{took}");
    }

    #[test]
    fn a_dialog_takes_nothing_that_waited_behind_its_first_paint() {
        let mut h = Harness::builder()
            .with_size(vec2(400.0, 300.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, answered: &mut u32| {
                    let held = settling(ui.ctx(), Id::unique("place"), "dialog");
                    let mut open = true;
                    let yes = Dialog::new(Id::unique("dialog"), "Question")
                        .settling(held)
                        .show(ui.ctx(), &mut open, |ui| ui.button("Yes").clicked());
                    *answered += u32::from(yes == Some(true) || !open);
                },
                0,
            );
        h.step();
        // The frame that painted it took two seconds; a click and Escape came meanwhile.
        let at = h.get_by_label("Yes").rect().center();
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + 2.0);
        for pressed in [true, false] {
            h.input_mut().events.push(Event::PointerMoved(at));
            h.input_mut().events.push(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            h.input_mut().events.push(Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        h.run_steps(5);
        assert_eq!(*h.state(), 0);
        h.run_steps(40);
        h.get_by_label("Yes").click();
        h.run_steps(3);
        assert_eq!(*h.state(), 1);
    }
}
