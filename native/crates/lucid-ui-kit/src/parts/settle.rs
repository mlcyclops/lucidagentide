// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A question that just came up takes no answer yet.

use std::time::Duration;

use egui::{Context, Id, Key};

/// How long a card or dialog that just came up takes no input.
pub const SETTLE_SECS: f64 = 0.5;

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

/// Whether what stands at `place` came up so recently that a press, Enter or Escape can still be meant for
/// what stood there before.
///
/// Call it once in every frame that draws the place, before reading a key, with what is `shown` there: the id
/// of the front card, or the step of a chain of dialogs. While it answers `true`, draw the content disabled
/// (`Ui::add_enabled_ui`, `Dialog::settling`) and act on no key. It answers `true` for [`SETTLE_SECS`] after
/// `shown` changed or the place was empty, and then until a frame in which no press, Enter, Space or Escape
/// is held down, begins or ends. The time counts from the first paint, never from the input that brought it up.
/// It asks for the repaint that ends it.
pub fn settling(ctx: &Context, place: Id, shown: impl std::hash::Hash + std::fmt::Debug) -> bool {
    let shown = Id::unique(shown);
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
    use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::{SETTLE_SECS, settling};
    use crate::parts::Dialog;

    #[derive(Default)]
    struct Deck {
        cards: Vec<&'static str>,
        answered: Vec<&'static str>,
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
                    let held = settling(ui.ctx(), Id::unique("deck"), card);
                    let esc = !held && ui.input(|i| i.key_pressed(Key::Escape));
                    ui.add_enabled_ui(!held, |ui| {
                        let at = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
                        if ui.put(at, egui::Button::new("Yes")).clicked() || esc {
                            d.answered.push(d.cards.remove(0));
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
        h.input_mut().events.push(Event::PointerMoved(AT));
        h.input_mut().events.push(Event::PointerButton {
            pos: AT,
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
