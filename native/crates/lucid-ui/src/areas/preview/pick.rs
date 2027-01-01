// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pick element (`preview_pick_ui.ts`, ADR-0786). The served page itself hovers and reports
//! (`preview_bridge.ts`), our frame around it draws the outline, and this is the rest: arming,
//! the keys, the note card above the page and what goes to the composer. Everything the page says
//! is untrusted and goes through [`super::pick_doc`].

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{
    Color32, ColorImage, CornerRadius, EventFilter, Frame, Id, Image, Key, Label, Margin,
    Modifiers, RichText, Stroke, TextEdit, TextureHandle, Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone, button, clipboard_menu, tooltip};
use serde_json::{Map, Value, json};

use super::Tab;
use super::doc::PICTURE_SAMPLING;
use super::pick_doc::{self, Picked};
use super::web::{For, WebPage};
use crate::areas::{AreaCtx, ShellEvent};

/// `START_MS`.
const START_S: f64 = 1.5;
/// How long a reload gets to finish (`LOAD_TIMEOUT_MS`).
const RELOAD_S: f64 = 9.0;
const NOTE_MAX: usize = 1000;
const HINT: &str = "Click an element to pick it, or use the arrow keys and Enter. Esc stops.";

/// One picked element, for the main composer: the context document, and the picture when there is
/// one. The names are LUCID's own.
#[derive(Clone, PartialEq, Eq)]
pub struct PickedElement {
    /// The name of the document.
    pub file_name: String,
    /// The element's selector, only as the chip's label.
    pub selector: String,
    /// The Markdown context document.
    pub document: Arc<[u8]>,
    /// The picture's name and PNG bytes.
    pub shot: Option<(String, Arc<[u8]>)>,
}

/// Without the page's text.
impl std::fmt::Debug for PickedElement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PickedElement({})", self.file_name)
    }
}

/// Where on the view the element shows, as our frame measured it (not the page).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Shown {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// The view's width in the same units.
    view: f64,
}

impl Shown {
    pub(super) fn of(v: &Value) -> Self {
        let n = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or_default();
        Self {
            x: n("x"),
            y: n("y"),
            w: n("w"),
            h: n("h"),
            view: n("vw"),
        }
    }
}

/// A photograph being cut to its element, off the window's thread.
type Cut = Arc<Mutex<Option<Result<(Vec<u8>, ColorImage), String>>>>;

/// A page asked to arm again after a reload. `id` comes once it has loaded.
#[derive(Debug)]
struct Rearm {
    id: Option<String>,
    until: Option<f64>,
}

/// The note card.
struct Card {
    picked: Picked,
    png: Option<Vec<u8>>,
    picture: Option<TextureHandle>,
    /// Why there is no picture.
    why: String,
    note: String,
    /// The note field has not taken the focus yet.
    fresh: bool,
}

impl std::fmt::Debug for Card {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Card")
    }
}

#[derive(Debug)]
enum State {
    Off,
    /// Asked the page; the id of the question and when to give up.
    Starting(Tab, String, f64),
    On(Tab),
}

/// See the module.
#[derive(Debug)]
pub(super) struct Pick {
    state: State,
    seq: u64,
    count: u32,
    /// The pick whose photograph is on its way.
    shooting: Option<(Picked, Shown)>,
    /// The pick whose photograph is being cut.
    cutting: Option<(Picked, Cut)>,
    card: Option<Card>,
    rearm: Option<Rearm>,
    /// The card closed, so the focus goes back to the Pick button.
    refocus: bool,
    /// The page stopped after a pick and is to hover again.
    resume: bool,
    /// The Pick button, which keeps the page's keys while it has the focus.
    button: Option<Id>,
}

impl Default for Pick {
    fn default() -> Self {
        Self {
            state: State::Off,
            seq: 0,
            count: 0,
            shooting: None,
            card: None,
            rearm: None,
            refocus: false,
            cutting: None,
            resume: false,
            button: None,
        }
    }
}

impl Pick {
    /// Pick mode is armed or being armed.
    pub(super) fn on(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    /// The tab being picked from.
    pub(super) fn tab(&self) -> Option<Tab> {
        match self.state {
            State::Off => None,
            State::Starting(tab, ..) | State::On(tab) => Some(tab),
        }
    }

    fn ask(&mut self, page: &WebPage, command: Value) -> String {
        self.seq += 1;
        let id = format!("pick-{}", self.seq);
        let mut m = Map::new();
        m.insert("id".into(), id.clone().into());
        m.insert("cmd".into(), command);
        page.view.post("inspect", m);
        id
    }

    /// Arms pick mode on the page of `tab`; `page` is `None` when that tab shows no web page.
    pub(super) fn start(&mut self, tab: Tab, page: Option<&WebPage>, now: f64, ctx: &AreaCtx<'_>) {
        if self.on() {
            return;
        }
        let Some(page) = page else {
            let toast = ToastOpts::new(
                "Nothing to pick from",
                "Open a local HTML file in the preview first.",
            );
            ctx.toast(toast.timeout(3200.0));
            return;
        };
        if !page.loaded {
            not_pickable(ctx);
            return;
        }
        let id = self.ask(page, json!({ "pick": "start" }));
        self.state = State::Starting(tab, id, now + START_S);
    }

    /// The tab picked from takes another load: pick mode stays, what was picked goes.
    pub(super) fn reloading(&mut self) {
        if matches!(self.state, State::On(_)) {
            self.card = None;
            self.shooting = None;
            self.cutting = None;
            self.rearm = Some(Rearm {
                id: None,
                until: None,
            });
        }
    }

    /// The page reloaded: it has forgotten that it was armed.
    pub(super) fn reloaded(&mut self, tab: Tab, page: &WebPage) {
        if self.tab() == Some(tab) && matches!(self.state, State::On(_)) {
            self.reloading();
            page.view.pick(true);
            self.rearm = Some(Rearm {
                id: Some(self.ask(page, json!({ "pick": "start" }))),
                until: None,
            });
        }
    }

    /// An answer of the page. True when it was to a question of this.
    pub(super) fn answered(
        &mut self,
        tab: Tab,
        id: &str,
        result: &Value,
        page: &WebPage,
        ctx: &AreaCtx<'_>,
    ) -> bool {
        if !id.starts_with("pick-") {
            return false;
        }
        let ok = result.get("ok") == Some(&Value::Bool(true));
        match &self.state {
            State::Starting(asked, want, _) if *asked == tab && want == id => {
                if ok {
                    self.state = State::On(tab);
                    page.view.pick(true);
                } else {
                    self.state = State::Off;
                    not_pickable(ctx);
                }
            }
            State::On(_)
                if self
                    .rearm
                    .as_ref()
                    .is_some_and(|r| r.id.as_deref() == Some(id)) =>
            {
                self.rearm = None;
                if !ok {
                    self.stop(Some(page));
                }
            }
            _ => {}
        }
        true
    }

    /// Gives up on a page that never answered, arms the page again after a pick, and opens the
    /// card once its picture is cut. `page` is the one picked from, when it shows.
    pub(super) fn tick(&mut self, ui: &Ui, page: Option<&WebPage>, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        let wake = |left: f64| {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(left.max(0.0)));
        };
        if let State::Starting(_, _, until) = self.state {
            if until <= now {
                self.state = State::Off;
                not_pickable(ctx);
            } else {
                wake(until - now);
            }
        }
        if let Some(rearm) = &mut self.rearm {
            let wait = if rearm.id.is_some() {
                START_S
            } else {
                RELOAD_S
            };
            let until = *rearm.until.get_or_insert(now + wait);
            if until <= now {
                self.stop(page);
            } else {
                wake(until - now);
            }
        }
        if let Some(page) = page
            && std::mem::take(&mut self.resume)
            && self.on()
        {
            page.view.pick(true);
        }
        let cut = self
            .cutting
            .as_ref()
            .and_then(|(_, c)| c.lock().unwrap_or_else(PoisonError::into_inner).take());
        if let Some(cut) = cut
            && let Some((picked, _)) = self.cutting.take()
        {
            self.open_card(ui, picked, cut);
            if let Some(page) = page {
                // The note is typed into the window, not into the page.
                page.view.blur();
            }
        }
    }

    fn open_card(&mut self, ui: &Ui, picked: Picked, cut: Result<(Vec<u8>, ColorImage), String>) {
        let (png, picture, why) = match cut {
            Ok((png, pixels)) => {
                let max = ui.input(|i| i.max_texture_side);
                let picture = pixels.resolution().iter().all(|n| *n <= max).then(|| {
                    ui.ctx()
                        .load_texture("lucid-preview-pick", pixels, PICTURE_SAMPLING)
                });
                (Some(png), picture, String::new())
            }
            Err(why) => (None, None, why),
        };
        self.card = Some(Card {
            picked,
            png,
            picture,
            why,
            note: String::new(),
            fresh: true,
        });
    }

    /// Ends pick mode; `page` is the one picked from, when it still shows.
    pub(super) fn stop(&mut self, page: Option<&WebPage>) {
        if self.on()
            && let Some(page) = page
        {
            page.view.pick(false);
            self.ask(page, json!({ "pick": "stop" }));
        }
        self.state = State::Off;
        self.card = None;
        self.shooting = None;
        self.cutting = None;
        self.rearm = None;
        self.resume = false;
    }

    /// The page reports a click (or Enter) on an element.
    pub(super) fn selected(
        &mut self,
        tab: Tab,
        detail: &Value,
        shown: Shown,
        page: &mut WebPage,
        ctx: &AreaCtx<'_>,
    ) {
        if !matches!(self.state, State::On(t) if t == tab)
            || self.card.is_some()
            || self.shooting.is_some()
            || self.cutting.is_some()
        {
            return;
        }
        let Some(picked) = pick_doc::parse(detail) else {
            let toast = ToastOpts::new(
                "That element could not be read",
                "Try the element around it, or reload the preview.",
            );
            ctx.toast(toast.tone(ToastTone::Warn).timeout(3600.0));
            self.resume = true;
            return;
        };
        self.shooting = Some((picked, shown));
        page.shoot(For::Pick);
    }

    /// The photograph of the view for the element just picked.
    pub(super) fn shot(&mut self, ui: &Ui, png: Result<Vec<u8>, String>) {
        let Some((picked, shown)) = self.shooting.take() else {
            return;
        };
        let cut = Cut::default();
        self.cutting = Some((picked, Arc::clone(&cut)));
        let repaint = ui.ctx().clone();
        std::thread::spawn(move || {
            let done = match png {
                Ok(png) => crop(&png, shown),
                Err(why) => Err(format!("the capture failed: {why}")),
            };
            *cut.lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
            repaint.request_repaint();
        });
    }

    /// The Pick button was drawn as `id`; while picking it does not let the arrows move the focus.
    pub(super) fn drew_button(&mut self, ui: &Ui, id: Id) {
        self.button = Some(id);
        if self.on() {
            ui.memory_mut(|m| m.set_focus_lock_filter(id, arrows_stay()));
        }
    }

    /// Esc closes the card, then stops; the arrow keys and Enter move in the page.
    pub(super) fn keys(&mut self, ui: &Ui, page: Option<&WebPage>) {
        if !self.on() {
            return;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.escape(page);
            return;
        }
        // A focused control keeps its own keys; Pick's own button is how one starts.
        let focus = ui.memory(egui::Memory::focused);
        if self.card.is_some() || focus.is_some_and(|id| Some(id) != self.button) {
            return;
        }
        let Some(page) = page.filter(|_| matches!(self.state, State::On(_))) else {
            return;
        };
        for (key, dir) in [
            (Key::ArrowDown, "next"),
            (Key::ArrowUp, "prev"),
            (Key::ArrowLeft, "parent"),
            (Key::ArrowRight, "child"),
        ] {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                self.ask(page, json!({ "pick": "move", "dir": dir }));
            }
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            self.ask(page, json!({ "pick": "choose" }));
        }
    }

    /// Whether the Pick button gets the focus now, after its card closed.
    pub(super) fn take_refocus(&mut self) -> bool {
        std::mem::take(&mut self.refocus)
    }

    fn close_card(&mut self) -> Option<Card> {
        let card = self.card.take();
        self.refocus |= card.is_some();
        self.resume |= card.is_some();
        card
    }

    /// Esc, from the window or from the page.
    pub(super) fn escape(&mut self, page: Option<&WebPage>) {
        if self.close_card().is_none() {
            self.stop(page);
        }
    }

    /// The hint and the card, above the page: egui cannot draw over a web view.
    pub(super) fn ui(&mut self, ui: &mut Ui, path: &str, palette: &Palette, ctx: &AreaCtx<'_>) {
        if !matches!(self.state, State::On(_)) {
            return;
        }
        let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
        let mut close = false;
        let mut attach = false;
        Frame::new()
            .outer_margin(Margin::symmetric(12, 6))
            .inner_margin(Margin::symmetric(12, 10))
            .corner_radius(CornerRadius::same(10))
            .fill(color("bg-elev"))
            .stroke(Stroke::new(1.0, color("line-strong")))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 7.0);
                let Some(card) = &mut self.card else {
                    let hint = RichText::new(HINT).size(12.5).color(color("txt-2"));
                    ui.add(Label::new(hint).wrap());
                    return;
                };
                let title = if card.picked.unique {
                    "Picked element"
                } else {
                    "Picked element (selector not confirmed unique)"
                };
                let title = RichText::new(title).size(13.0).strong();
                ui.add(Label::new(title.color(color("txt"))).truncate());
                let selector = RichText::new(&card.picked.selector)
                    .monospace()
                    .size(12.0)
                    .color(color("txt-2"));
                tooltip(
                    ui.add(Label::new(selector).truncate()),
                    &card.picked.selector,
                );
                if let Some(picture) = &card.picture {
                    let room = vec2(ui.available_width(), 72.0);
                    ui.add(
                        Image::new(picture)
                            .alt_text("Screenshot of the picked element")
                            .max_size(room),
                    );
                } else {
                    let why = if card.png.is_some() {
                        "The screenshot is attached; it is too large to show here.".to_owned()
                    } else {
                        format!("No screenshot: {}.", card.why)
                    };
                    let why = RichText::new(why).size(12.0).color(color("txt-3"));
                    ui.add(Label::new(why).wrap());
                }
                let mut note = ui.add(
                    TextEdit::singleline(&mut card.note)
                        .char_limit(NOTE_MAX)
                        .hint_text("Note for the agent (optional)")
                        .desired_width(f32::INFINITY),
                );
                clipboard_menu(&mut note, &mut card.note);
                ui.ctx().accesskit_node_builder(note.id, |node| {
                    node.set_label("Note for the agent (optional)");
                });
                if std::mem::take(&mut card.fresh) {
                    note.request_focus();
                }
                attach = note.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    let cancel = button(ui, "Cancel");
                    let go = button(ui, "Attach to chat");
                    close = cancel.clicked();
                    attach |= go.clicked();
                    stay_in_card(ui, [note.id, cancel.id, go.id]);
                });
            });
        if attach {
            self.attach(path, ctx);
        } else if close {
            self.close_card();
        }
        if attach || close {
            ui.ctx().request_repaint();
        }
    }

    fn attach(&mut self, path: &str, ctx: &AreaCtx<'_>) {
        let Some(card) = self.close_card() else {
            return;
        };
        self.count += 1;
        let n = self.count;
        let shot_name = pick_doc::shot_name(n);
        let shot = if card.png.is_some() {
            format!("attached as an image ({shot_name})")
        } else {
            format!("not captured ({})", card.why)
        };
        let document = pick_doc::document(&card.picked, path, &card.note, &shot);
        ctx.raise(ShellEvent::of(PickedElement {
            file_name: pick_doc::file_name(n),
            selector: card.picked.selector,
            document: document.into_bytes().into(),
            shot: card.png.map(|png| (shot_name, png.into())),
        }));
        let toast = ToastOpts::new(
            "Element added to the composer",
            "It is scanned before it can be sent. Pick another, or press Esc to stop.",
        );
        ctx.toast(toast.timeout(2600.0));
    }
}

fn arrows_stay() -> EventFilter {
    EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        ..EventFilter::default()
    }
}

/// The card is a dialog, so Tab and Shift+Tab stay among its controls.
fn stay_in_card(ui: &Ui, stops: [Id; 3]) {
    let filter = EventFilter {
        tab: true,
        ..EventFilter::default()
    };
    ui.memory_mut(|m| {
        for id in stops {
            m.set_focus_lock_filter(id, filter);
        }
    });
    let Some(at) = ui
        .memory(egui::Memory::focused)
        .and_then(|f| stops.iter().position(|id| *id == f))
    else {
        return;
    };
    let by = if ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Tab)) {
        stops.len() - 1
    } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
        1
    } else {
        return;
    };
    ui.memory_mut(|m| m.request_focus(stops[(at + by) % stops.len()]));
}

/// A page that gives no element access.
pub(super) fn not_pickable(ctx: &AreaCtx<'_>) {
    let toast = ToastOpts::new(
        "This page cannot be picked",
        "Pick works on HTML files the preview serves from this computer. Remote sites, images and \
         PDFs give no element access.",
    );
    ctx.toast(
        toast
            .tone(ToastTone::Warn)
            .action(ToastAction::new("OK"))
            .timeout(5200.0),
    );
}

/// The element's part of the view's photograph.
fn crop(png: &[u8], shown: Shown) -> Result<(Vec<u8>, ColorImage), String> {
    let outside = || "the element is outside the visible preview".to_owned();
    let picture = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|_| "the capture failed".to_owned())?;
    // NaN and nothing to divide by end here too.
    if !(shown.view >= 1.0 && shown.w >= 2.0 && shown.h >= 2.0) {
        return Err(outside());
    }
    let scale = f64::from(picture.width()) / shown.view;
    let pixel = |v: f64| {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the picture below"
        )]
        let p = (v * scale).round().max(0.0) as u32;
        p
    };
    let (x, y) = (
        pixel(shown.x).min(picture.width()),
        pixel(shown.y).min(picture.height()),
    );
    let w = pixel(shown.x + shown.w)
        .min(picture.width())
        .saturating_sub(x);
    let h = pixel(shown.y + shown.h)
        .min(picture.height())
        .saturating_sub(y);
    if w == 0 || h == 0 {
        return Err(outside());
    }
    let cut = picture.crop_imm(x, y, w, h).into_rgba8();
    let mut out = std::io::Cursor::new(Vec::new());
    cut.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|_| "the capture failed".to_owned())?;
    let size = [cut.width(), cut.height()].map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    let pixels = ColorImage::from_rgba_unmultiplied(size, cut.as_raw());
    Ok((out.into_inner(), pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crop_is_the_element_in_the_pictures_own_pixels() {
        let picture = image::RgbaImage::from_fn(200, 100, |x, _| {
            image::Rgba([u8::try_from(x).expect("under 256"), 0, 0, 255])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("png");
        // The view is 100 wide and photographed at 2x; the element reaches past the right edge.
        let shown = Shown::of(&json!({"x": 80, "y": 10, "w": 40, "h": 20, "vw": 100}));
        let cut = crop(png.get_ref(), shown).expect("cut").0;
        let cut = image::load_from_memory(&cut).expect("png").into_rgba8();
        assert_eq!(cut.dimensions(), (40, 40));
        assert_eq!(cut.get_pixel(0, 0).0[0], 160);
        for bad in [
            json!({}),
            json!({"x": 150, "y": 0, "w": 10, "h": 10, "vw": 100}),
        ] {
            assert!(crop(png.get_ref(), Shown::of(&bad)).is_err(), "{bad}");
        }
    }
}
