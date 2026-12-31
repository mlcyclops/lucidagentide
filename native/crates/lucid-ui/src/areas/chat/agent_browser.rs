// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pill at the top of the chat while the agent drives its browser window (app.ts
//! "agent-browser pill", `.browser-pill`). The app says what it shows with [`set_agent_browser`].
//! Unlike the renderer there is no poll of `/api/browser/status`: the app knows its own window.
//! And the pill does not float over the thread: it has a row of its own, so it covers nothing,
//! and the thread's scroll offset follows the row, so a reader keeps their place.
//!
//! Not a `ChatPart`: its Stop asks every part, so the area draws the pill itself, outside the
//! parts' hooks.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use egui::emath::Numeric as _;
use egui::style::ScrollAnimation;
use egui::{
    Align, Context, Id, Label, Layout, Painter, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, pos2, vec2,
};
use lucid_ui_kit::look::{look, reduced_motion};
use lucid_ui_kit::paint::{alpha, box_shadows, mix, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::SMALL;
use lucid_ui_kit::widgets::tip_text::tip_esc;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, keep_clear, tooltip};

use super::ChatArea;
use crate::areas::{AreaCtx, EngineCall};
use crate::shell::signals;

/// `max-width: min(560px, 86%)`.
const WIDEST: f32 = 560.0;
const SHARE: f32 = 0.86;
/// `top: 10px`; the same stays free under the pill.
const TOP: f32 = 10.0;
const HEIGHT: f32 = 36.0;
const ROW: f32 = TOP + HEIGHT + TOP;
const GAP: f32 = 8.0;
const PAD_LEFT: f32 = 12.0;
const PAD_RIGHT: f32 = 8.0;
const ICON: f32 = 14.0;
/// Room under which the label is left out: a few letters of it need this much.
const LABEL_MIN: f32 = 40.0;
/// Around the two glyph buttons of the stacked form, and around each one's glyph.
const STACK_PAD: f32 = 4.0;
const GLYPH_PAD: f32 = 5.0;
/// Characters of page text that reach the label.
const TEXT_MAX: usize = 200;
/// Characters of the address that reach the tooltip.
const ADDRESS_MAX: usize = 1_000;
/// The ring of a new screenshot (`bpSnap`), in seconds.
const PULSE: f64 = 0.6;
/// One breath of the border while a turn runs (`bpBreathe`), in seconds.
const BREATH: f64 = 3.6;
/// The breathing needs no more frames than this.
const BREATH_FRAME: Duration = Duration::from_millis(50);

/// The agent's browser window, as the pill shows it. Title and address come from the page:
/// untrusted text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentBrowser {
    /// The page's title.
    pub title: String,
    /// The page's address.
    pub url: String,
    /// Screenshots taken so far.
    pub shots: u32,
    /// What the page wanted to open and LUCID did not (a host, or a few words for it), until the
    /// next page.
    pub stopped: Option<String>,
}

/// What was set, and the words made from it.
#[derive(Debug)]
struct View {
    raw: AgentBrowser,
    label: String,
    tip: String,
}

impl View {
    fn new(raw: AgentBrowser) -> Self {
        let (label, tip) = if let Some(stopped) = &raw.stopped {
            let stopped = clean(stopped, TEXT_MAX);
            (
                format!("Agent browser - did not open {stopped}"),
                format!("The page wanted to open {stopped}. LUCID did not open it in this window."),
            )
        } else {
            let title = clean(&raw.title, TEXT_MAX);
            let address = clean(&raw.url, ADDRESS_MAX);
            let name = if !title.is_empty() {
                title
            } else if !address.is_empty() {
                address.chars().take(TEXT_MAX).collect()
            } else {
                "loading".to_owned()
            };
            (format!("Agent browser - {name}"), address)
        };
        // A `|` in page text must not split the tip into a title and a body.
        let tip = tip_esc(&tip);
        Self { raw, label, tip }
    }
}

/// Page text as one line: no control or bidi characters, one space for each run of white space,
/// at most `max` characters.
fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let (mut len, mut space) = (0, false);
    for c in text.chars() {
        if c.is_whitespace() {
            space = len > 0;
            continue;
        }
        let bidi = matches!(
            c,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        );
        if c.is_control() || bidi {
            continue;
        }
        if len + usize::from(space) >= max {
            break;
        }
        if space {
            out.push(' ');
            len += 1;
            space = false;
        }
        out.push(c);
        len += 1;
    }
    out
}

/// The ring a new screenshot throws.
#[derive(Debug, Clone, Copy, Default)]
enum Ring {
    #[default]
    None,
    /// A screenshot landed; it starts with the next frame that draws.
    Due,
    /// Running since this egui time.
    Since(f64),
}

#[derive(Debug, Clone, Default)]
struct State {
    view: Option<Arc<View>>,
    ring: Ring,
    /// The close call of "Close tab" is under way.
    closing: bool,
    /// The close call of "Stop agent" is under way.
    stopping: bool,
    /// A close call failed and nobody was told yet.
    failed: bool,
    /// What the row takes when the pill is drawn.
    row: f32,
    /// What it took off the thread the last time the conversation was drawn.
    taken: f32,
    /// What it took or gave back since, for the thread's scroll offset.
    shift: f32,
}

/// Which button made the close call.
#[derive(Debug, Clone, Copy)]
enum Press {
    Close,
    Stop,
}

impl State {
    fn under_way(&mut self, press: Press) -> &mut bool {
        match press {
            Press::Close => &mut self.closing,
            Press::Stop => &mut self.stopping,
        }
    }
}

fn edit<R>(ctx: &Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default(Id::unique("lucid-agent-browser"))))
}

/// There while a close that was asked for still waits for [`take_close_asked`].
fn close_asked() -> Id {
    Id::unique("lucid-agent-browser-close-asked")
}

/// Asks the app to close the agent's window, as a press on "Close tab" or "Stop agent" does, and
/// asks for a repaint. Any thread may call it.
pub fn ask_to_close(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(close_asked(), ()));
    ctx.request_repaint();
}

/// Whether a close was asked for since the last call ([`ask_to_close`]): true once per press, so
/// that the app closes its window itself, whatever the engine is busy with. Any thread may call
/// it. Hiding the pill forgets the press.
pub fn take_close_asked(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<()>(close_asked()))
        .is_some()
}

/// Says what the pill shows; `None` hides it. Any thread may call it; it asks for a repaint only
/// when something changed.
pub fn set_agent_browser(ctx: &Context, now: Option<AgentBrowser>) {
    if now.is_none() {
        take_close_asked(ctx);
    }
    let changed = edit(ctx, |s| {
        if s.view.as_ref().map(|v| &v.raw) == now.as_ref() {
            return false;
        }
        match (&s.view, &now) {
            (_, None) => s.ring = Ring::None,
            (Some(old), Some(new)) if new.shots > old.raw.shots => s.ring = Ring::Due,
            _ => {}
        }
        s.view = now.map(|raw| Arc::new(View::new(raw)));
        true
    });
    if changed {
        ctx.request_repaint();
    }
}

/// What the pill's row takes off the top of the conversation column: nothing while it is hidden.
pub(super) fn row_height(ctx: &Context) -> f32 {
    edit(ctx, |s| s.view.as_ref().map_or(0.0, |_| s.row.max(ROW)))
}

/// Tells the app ([`ask_to_close`]) and asks the engine with `POST /api/browser/close`; a
/// failure is told on the next frame that draws the conversation.
fn close_window(egui: &Context, ctx: &AreaCtx<'_>, press: Press) {
    edit(egui, |s| *s.under_way(press) = true);
    ask_to_close(egui);
    let egui = egui.clone();
    ctx.engine().call(
        EngineCall::post("/api/browser/close", "{}"),
        Box::new(move |r| {
            edit(&egui, |s| {
                *s.under_way(press) = false;
                s.failed |= r.is_err();
            });
            egui.request_repaint();
        }),
    );
}

/// The pill's body: a border that breathes slowly while a turn runs in the conversation and is
/// still otherwise, and the ring of the screenshot that landed at `ring`. Neither moves with
/// reduced motion.
fn paint_body(painter: &Painter, rect: Rect, ring: Ring, now: f64) {
    let egui = painter.ctx();
    let l = look(egui);
    let radius = HEIGHT / 2.0;
    let mut breath = 0.45;
    if !reduced_motion(egui) {
        let turn = signals::turn_runs(egui) == Some(true);
        if turn {
            let phase = f32::from_f64((now / BREATH).fract() * TAU);
            breath = 0.45 - 0.25 * phase.cos();
        }
        if let Ring::Since(at) = ring {
            // `ease-out`: the ring grows to 18px and fades.
            let left = 1.0 - f32::from_f64((now - at) / PULSE).clamp(0.0, 1.0);
            let grown = 1.0 - left * left;
            let ring = Stroke::new(18.0 * grown, alpha(l.accent, 0.75 * (1.0 - grown)));
            painter.rect_stroke(rect, radius, ring, StrokeKind::Outside);
            egui.request_repaint();
        } else if turn {
            egui.request_repaint_after(BREATH_FRAME);
        }
    }
    box_shadows(painter, rect, radius, l.shadow_md.iter());
    painter.rect_filled(rect, radius, l.bg_2);
    let border = Stroke::new(1.0, mix(l.accent, breath, l.line));
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
}

/// Draws the pill at the top of `column`: icon, label and both buttons; without the label where
/// not even a few letters fit; and in a column narrower than the two buttons, their icons one
/// over the other. Returns its height and the button that was pressed.
fn pill(ui: &mut Ui, column: Rect, view: &View, state: &State, now: f64) -> (f32, Option<Press>) {
    let egui = ui.ctx().clone();
    let l = look(&egui);
    let mut close = Button::new("Close tab").tip("Close the agent's browser window");
    let mut stop = Button::new("Stop agent")
        .kind(ButtonKind::Danger)
        .tip("Close the window and stop the agent's turn");
    // Without the label. The two pixels are the border.
    let bare = 2.0 + PAD_LEFT + ICON + 2.0 * GAP + close.measure(ui) + stop.measure(ui) + PAD_RIGHT;
    let stacked = bare > column.width();
    let room = (column.width() * SHARE).min(WIDEST) - bare - GAP;
    let label_w = (!stacked && room >= LABEL_MIN).then(|| {
        let text = SMALL.one_line(&egui, &view.label, l.txt, f32::INFINITY);
        text.size().x.ceil().min(room)
    });
    let size = if stacked {
        close = close.icon("close").glyph(Vec2::splat(GLYPH_PAD));
        stop = stop.icon("square").glyph(Vec2::splat(GLYPH_PAD));
        let side = close.measure(ui);
        vec2(side, 2.0 * side + GAP) + Vec2::splat(2.0 * STACK_PAD)
    } else {
        vec2(bare + label_w.map_or(0.0, |w| w + GAP), HEIGHT)
    };
    // A column something left short keeps the pill inside it, off what lies below.
    let top = (column.top() + TOP)
        .min(column.bottom() - size.y)
        .max(column.top());
    let left = (column.center().x - size.x / 2.0).round();
    let rect = Rect::from_min_size(pos2(left, top), size);
    keep_clear(&egui, rect);

    let painter = ui.painter_at(column);
    paint_body(&painter, rect, state.ring, now);

    let layout = if stacked {
        Layout::top_down(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut body = ui.new_child(
        UiBuilder::new()
            .id_salt("agent-browser")
            .max_rect(rect)
            .layout(layout),
    );
    body.spacing_mut().item_spacing = Vec2::splat(GAP);
    if stacked {
        body.add_space(STACK_PAD);
    } else {
        body.add_space(1.0 + PAD_LEFT);
        let (icon, resp) = body.allocate_exact_size(Vec2::splat(ICON), Sense::hover());
        paint_icon(&painter, icon, "eye", l.accent);
        if let Some(label_w) = label_w {
            let label = Label::new(SMALL.job(&egui, &view.label, l.txt, label_w))
                .truncate()
                .selectable(false)
                .show_tooltip_when_elided(false);
            let label = body.add_sized(vec2(label_w, SMALL.line_px()), label);
            tooltip(label, &view.tip);
        } else {
            // The words that did not fit: the address, or what was not opened.
            tooltip(resp, &view.tip);
        }
    }
    let close = body.add_enabled(!state.closing, close);
    let stop = body.add_enabled(!state.stopping, stop);
    let pressed = if stop.clicked() {
        Some(Press::Stop)
    } else {
        close.clicked().then_some(Press::Close)
    };
    (size.y, pressed)
}

/// Draws the pill in its row at the top of the conversation column and takes that row from `ui`:
/// what is laid out next starts under it. [`keep_place`] then moves the thread along.
pub(super) fn ui(chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
    let egui = ui.ctx().clone();
    let taken = row(chat, ui, ctx);
    edit(&egui, |s| {
        s.shift = taken - s.taken;
        s.taken = taken;
    });
}

/// Moves the thread's scroll offset by what the row took or gave back this frame, so what the
/// reader looks at stays where it is. Call inside the thread's `ScrollArea`, after its content.
pub(super) fn keep_place(ui: &Ui) {
    let shift = edit(ui.ctx(), |s| std::mem::take(&mut s.shift));
    if shift == 0.0 {
        return;
    }
    // The tenth of a point over lands a thread at its end exactly on the end, so that it goes on
    // following new text. A positive scroll delta moves the content down, against the offset.
    ui.scroll_with_delta_animation(vec2(0.0, -(shift + 0.1)), ScrollAnimation::none());
    // Lay the thread out again at the new offset before this frame shows.
    ui.ctx().request_discard("agent browser row");
}

/// Draws the row, if the pill shows. Returns the height it took from `ui`.
fn row(chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) -> f32 {
    let egui = ui.ctx().clone();
    let now = ui.input(|i| i.time);
    let still = reduced_motion(&egui);
    let state = edit(&egui, |s| {
        s.ring = match s.ring {
            Ring::Due if !still => Ring::Since(now),
            Ring::Since(at) if !still && now - at < PULSE => Ring::Since(at),
            _ => Ring::None,
        };
        let state = s.clone();
        s.failed = false;
        state
    });
    if state.failed {
        ctx.toast(
            ToastOpts::new(
                "The browser window did not close",
                "Close it with its own X.",
            )
            .tone(ToastTone::Danger),
        );
    }
    let Some(view) = &state.view else {
        return 0.0;
    };

    // The column reaches past the 26 by 8 the shell keeps free around an area.
    let column = ui
        .max_rect()
        .expand2(vec2(26.0, 8.0))
        .intersect(ui.clip_rect());
    let (height, pressed) = pill(ui, column, view, &state, now);
    if let Some(press) = pressed {
        close_window(&egui, ctx, press);
        if matches!(press, Press::Stop) && chat.busy() {
            chat.press_stop(ctx);
        }
    }
    let row = TOP + height + TOP;
    edit(&egui, |s| s.row = row);
    let taken = ui.available_height().clamp(0.0, row);
    ui.add_space(taken);
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repaint_is_asked_only_when_something_changed() {
        let ctx = Context::default();
        let asks = |now: Option<AgentBrowser>| {
            // A few frames take what was asked before (a new context asks more than once).
            for _ in 0..5 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
                // Nothing renders here.
                out.textures_delta.clear();
            }
            set_agent_browser(&ctx, now);
            ctx.has_requested_repaint()
        };
        let one = AgentBrowser::default();
        assert!(!asks(None), "hidden stays hidden");
        assert!(asks(Some(one.clone())));
        assert!(!asks(Some(one)));
        assert!(asks(None));
    }

    #[test]
    fn the_border_breathes_only_while_a_turn_runs() {
        let ctx = Context::default();
        let delay = |runs: Option<bool>| {
            if let Some(runs) = runs {
                signals::set_turn(&ctx, runs);
            }
            let mut last = Duration::ZERO;
            // A few frames take what was asked before.
            for _ in 0..5 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, HEIGHT));
                    paint_body(ui.painter(), rect, Ring::None, 1.0);
                });
                last = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
                out.textures_delta.clear();
            }
            last
        };
        assert_eq!(delay(None), Duration::MAX, "before the conversation said");
        assert!(delay(Some(true)) <= BREATH_FRAME);
        assert_eq!(delay(Some(false)), Duration::MAX);
    }

    #[test]
    fn page_text_is_one_bounded_line() {
        assert_eq!(
            clean(" a\r\n\tb\u{202e}c\u{2066}\u{200f}\u{7}  d \n", 200),
            "a bc d"
        );
        assert_eq!(clean(&"x".repeat(5_000), 200).len(), 200);
        assert_eq!(clean("ab cd", 3), "ab", "no space left at the cut");
        let piped = View::new(AgentBrowser {
            url: "https://a.example/?q=a|b".to_owned(),
            ..AgentBrowser::default()
        });
        assert_eq!(piped.tip, r"https://a.example/?q=a\|b");
        let empty = View::new(AgentBrowser::default());
        assert_eq!(empty.label, "Agent browser - loading");
    }
}
