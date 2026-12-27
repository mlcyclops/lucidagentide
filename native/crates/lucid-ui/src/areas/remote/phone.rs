// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "To phone" on the Preview's toolbar (`sendPreviewToPhone`, `app.ts`): a picture of the open
//! preview, sent to everyone in the live share.
//!
//! The Preview says each frame what it shows and where ([`showing`]); a press asks the engine
//! whether a share is live and the file still opens, and only then takes a picture of the window,
//! with no toast or share dock over it, and cuts the preview out. Anything else the shell draws
//! over the preview meanwhile (the Fleet dock, a dialog, a float) stops the send: guests get only
//! the preview.

use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use egui::{ColorImage, Context, Id, Rect, Ui};
use lucid_relay_client::preview_snapshot::{MAX_SNAPSHOT_EDGE, fit_within};
use lucid_ui_kit::parts::Button;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::json;

use super::share::{Answer, READ_WITHIN, answer};
use crate::areas::{AreaCtx, EngineCall};

const STATUS: &str = "/api/collab/status";
const PROBE: &str = "/api/preview/probe?path=";
const PREVIEW: &str = "/api/collab/preview";
/// How long the window may take to hand over its picture.
const SHOT_WITHIN: f64 = 3.0;

/// What the Preview shows, for as long as it draws it.
#[derive(Debug, Clone, PartialEq)]
struct Showing {
    /// Its page on screen, under the toolbar.
    rect: Rect,
    target: Arc<str>,
    pass: u64,
}

fn showing_id() -> Id {
    Id::unique("lucid-phone-showing")
}

fn pressed_id() -> Id {
    Id::unique("lucid-phone-pressed")
}

fn capturing_id() -> Id {
    Id::unique("lucid-phone-capturing")
}

/// Whether a picture for a phone is being taken: toasts and share docks stay out of it.
pub(crate) fn capturing(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(capturing_id())).unwrap_or(false)
}

fn covered_id() -> Id {
    Id::unique("lucid-phone-covered")
}

/// The shell drew `front` over the areas in this pass; `all` when something (a modal dialog, the
/// palette) covers the whole window. While a picture is taken, any of it over the preview
/// spoils the picture.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(crate) fn in_front(ctx: &Context, front: &[Rect], all: bool) {
    if !capturing(ctx) {
        return;
    }
    let Some(s) = ctx.data(|d| d.get_temp::<Showing>(showing_id())) else {
        return;
    };
    if all || front.iter().any(|r| r.intersects(s.rect)) {
        ctx.data_mut(|d| d.insert_temp(covered_id(), true));
    }
}

/// The toolbar's button.
pub(crate) fn button(ui: &mut Ui) {
    let tip = "To phone|Send a picture of this preview to everyone in your live share";
    let button = Button::new("To phone").icon("phone").tip(tip);
    if ui.add(button).clicked() {
        ui.data_mut(|d| d.insert_temp(pressed_id(), true));
        ui.ctx().request_repaint();
    }
}

/// The Preview draws the file `target` at `rect` in this frame.
pub(crate) fn showing(ctx: &Context, rect: Rect, target: &str) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let kept: Option<Showing> = d.get_temp(showing_id());
        let target = kept
            .map(|s| s.target)
            .filter(|t| **t == *target)
            .unwrap_or_else(|| target.into());
        d.insert_temp(showing_id(), Showing { rect, target, pass });
    });
}

/// What is on screen now; the Preview draws after this runs, so its last word is a pass old.
fn shown_now(ctx: &Context) -> Option<Showing> {
    let s: Showing = ctx.data(|d| d.get_temp(showing_id()))?;
    let fresh = ctx.cumulative_pass_nr() <= s.pass + 1;
    let area = s.rect.width() >= 2.0 && s.rect.height() >= 2.0;
    (fresh && area).then_some(s)
}

/// A finished step.
enum Reply {
    Status(Answer),
    Probe(Answer),
    /// The window's picture.
    Shot(Arc<ColorImage>),
    /// The picture as a data URL.
    Picture(Option<String>),
    Sent(Answer),
}

#[derive(Debug, Default)]
enum Step {
    #[default]
    Idle,
    /// Waiting for a [`Reply`] of send number `Phone::seq` until this time.
    Waiting(f64),
    /// The window draws once without toasts and docks.
    Clearing(u64),
    /// The window was asked for its picture; until this time.
    Shooting(f64),
}

#[derive(Default)]
pub(super) struct Phone {
    step: Step,
    target: Arc<str>,
    /// Numbers the sends, so a late answer to an older one is dropped.
    seq: u64,
    replies: Arc<Mutex<Vec<(u64, Reply)>>>,
}

/// Without the replies: a status holds the room key, a picture is large.
impl std::fmt::Debug for Phone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Phone")
            .field("step", &self.step)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

fn say(ctx: &AreaCtx<'_>, tone: Option<ToastTone>, title: &str, desc: &str) {
    let mut toast = ToastOpts::new(title, desc).timeout(3400.0);
    if let Some(tone) = tone {
        toast = toast.tone(tone);
    }
    ctx.toast(toast);
}

fn warn(ctx: &AreaCtx<'_>, title: &str, desc: &str) {
    say(ctx, Some(ToastTone::Warn), title, desc);
}

impl Phone {
    fn call(&mut self, ctx: &AreaCtx<'_>, call: EngineCall, wrap: fn(Answer) -> Reply) {
        self.step = Step::Waiting(ctx.time() + READ_WITHIN);
        let (replies, seq) = (Arc::clone(&self.replies), self.seq);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((seq, wrap(answer(r))));
            }),
        );
    }

    /// Takes a press and moves the send under way on. Returns when to come back.
    pub(super) fn tick(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Option<f64> {
        let pressed = ui.data_mut(|d| d.remove_temp::<bool>(pressed_id()));
        if pressed.is_some() && matches!(self.step, Step::Idle) {
            self.start(ctx);
        }
        let replies =
            std::mem::take(&mut *self.replies.lock().unwrap_or_else(PoisonError::into_inner));
        for (seq, reply) in replies {
            if seq == self.seq && matches!(self.step, Step::Waiting(_) | Step::Shooting(_)) {
                self.on_reply(ui, ctx, reply);
            }
        }
        let now = ctx.time();
        match self.step {
            Step::Idle => None,
            Step::Waiting(until) if now >= until => {
                self.step = Step::Idle;
                warn(ctx, "Not sent", "The engine has not answered.");
                None
            }
            Step::Waiting(until) => Some(until),
            Step::Clearing(pass) => {
                if ui.ctx().cumulative_pass_nr() > pass {
                    let (replies, seq) = (Arc::clone(&self.replies), self.seq);
                    let wake = ui.ctx().clone();
                    ui.ctx().request_screenshot(move |image| {
                        replies
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((seq, Reply::Shot(image)));
                        wake.request_repaint();
                    });
                    self.step = Step::Shooting(now + SHOT_WITHIN);
                }
                ui.ctx().request_repaint();
                None
            }
            Step::Shooting(until) => {
                if now >= until {
                    set_capturing(ui.ctx(), Overlays::Shown);
                    self.step = Step::Idle;
                    warn(ctx, "Capture failed", "Could not capture the preview.");
                    return None;
                }
                Some(until)
            }
        }
    }

    fn start(&mut self, ctx: &AreaCtx<'_>) {
        self.seq += 1;
        if ctx.engine().is_running() {
            self.call(ctx, EngineCall::get(STATUS), Reply::Status);
        } else {
            warn(ctx, "Not sent", "The engine is not running.");
        }
    }

    fn on_reply(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, reply: Reply) {
        self.step = Step::Idle;
        match reply {
            Reply::Status(Err(why)) | Reply::Sent(Err(why)) => warn(ctx, "Not sent", &why),
            Reply::Status(Ok(status)) => {
                if status["active"].as_bool() != Some(true) {
                    let desc =
                        "Open Session Share and start sharing, then send a preview to your phone.";
                    warn(ctx, "Start a share first", desc);
                } else if let Some(s) = shown_now(ui.ctx()) {
                    let path = format!("{PROBE}{}", encode(&s.target));
                    self.target = s.target;
                    self.call(ctx, EngineCall::get(path), Reply::Probe);
                } else {
                    let desc = "Open a local file in the preview first.";
                    say(ctx, None, "Nothing to send", desc);
                }
            }
            Reply::Probe(a) => {
                if a.is_ok_and(|v| v["resolves"].as_bool() == Some(true)) {
                    set_capturing(ui.ctx(), Overlays::Hidden);
                    self.step = Step::Clearing(ui.ctx().cumulative_pass_nr());
                } else {
                    let desc = "This preview did not load, so there is only an error page to capture. Fix or reopen the file, then send it.";
                    warn(ctx, "Nothing to send yet", desc);
                }
            }
            Reply::Shot(image) => {
                set_capturing(ui.ctx(), Overlays::Shown);
                if ui.data_mut(|d| d.remove_temp::<bool>(covered_id())) == Some(true) {
                    let desc = "Something lay over the preview. Move or close it, then send again.";
                    warn(ctx, "Not sent", desc);
                    return;
                }
                self.cut(ui, ctx, &image);
            }
            Reply::Picture(None) => {
                warn(ctx, "Capture failed", "Could not capture the preview.");
            }
            Reply::Picture(Some(image)) => {
                let body = json!({ "image": image, "label": "Preview snapshot" }).to_string();
                self.call(ctx, EngineCall::post(PREVIEW, body), Reply::Sent);
            }
            Reply::Sent(Ok(v)) if v["sent"].as_bool() == Some(true) => say(
                ctx,
                None,
                "Preview sent to phone",
                "Connected guests can view + save it.",
            ),
            Reply::Sent(Ok(_)) => warn(ctx, "Not sent", "The relay share is not live."),
        }
    }

    /// Cuts the preview out and scales it down, off the UI thread.
    fn cut(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, image: &Arc<ColorImage>) {
        // Another file opened, or the panel closed, while the picture was taken.
        let same = shown_now(ui.ctx()).filter(|s| s.target == self.target);
        let Some(shown) = same else {
            self.step = Step::Idle;
            let desc = "Open a local file in the preview first.";
            say(ctx, None, "Nothing to send", desc);
            return;
        };
        self.step = Step::Waiting(ctx.time() + READ_WITHIN);
        let (replies, seq) = (Arc::clone(&self.replies), self.seq);
        let (scale, wake) = (ui.pixels_per_point(), ui.ctx().clone());
        let image = Arc::clone(image);
        std::thread::spawn(move || {
            let picture = data_url(&image, shown.rect, scale);
            replies
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((seq, Reply::Picture(picture)));
            wake.request_repaint();
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlays {
    Shown,
    Hidden,
}

fn set_capturing(ctx: &Context, overlays: Overlays) {
    ctx.data_mut(|d| {
        if overlays == Overlays::Hidden {
            d.remove_temp::<bool>(covered_id());
        }
        d.insert_temp(capturing_id(), overlays == Overlays::Hidden);
    });
    ctx.request_repaint();
}

/// The part `rect` (in points) of a window picture as a PNG data URL, at most
/// [`MAX_SNAPSHOT_EDGE`] on its long edge.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel positions, clamped to the picture first"
)]
fn data_url(window: &ColorImage, rect: Rect, scale: f32) -> Option<String> {
    let [w, h] = window.resolution();
    let px = |v: f32, max: usize| ((v * scale).round().max(0.0) as usize).min(max);
    let (x0, x1) = (px(rect.left(), w), px(rect.right(), w));
    let (y0, y1) = (px(rect.top(), h), px(rect.bottom(), h));
    let (cw, ch) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if cw < 2 || ch < 2 {
        return None;
    }
    let mut rgb = Vec::with_capacity(cw * ch * 3);
    for row in window.pixels().chunks_exact(w).take(y1).skip(y0) {
        for p in &row[x0..x1] {
            rgb.extend([p.r(), p.g(), p.b()]);
        }
    }
    let (cw, ch) = (u32::try_from(cw).ok()?, u32::try_from(ch).ok()?);
    let mut picture = image::RgbImage::from_raw(cw, ch, rgb)?;
    let fit = fit_within(f64::from(cw), f64::from(ch), MAX_SNAPSHOT_EDGE);
    let (fw, fh) = (fit.w as u32, fit.h as u32);
    if (fw, fh) != (cw, ch) {
        let filter = image::imageops::FilterType::Triangle;
        picture = image::imageops::resize(&picture, fw, fh, filter);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    Some(format!("data:image/png;base64,{data}"))
}

/// `encodeURIComponent`.
fn encode(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, pos2, vec2};

    fn decoded(url: &str) -> image::RgbImage {
        let data = url.strip_prefix("data:image/png;base64,").expect("png");
        let png = base64::engine::general_purpose::STANDARD
            .decode(data)
            .expect("base64");
        image::load_from_memory(&png).expect("image").to_rgb8()
    }

    #[test]
    fn only_the_preview_is_cut_out_at_the_window_scale() {
        // Red, with the preview's 20 by 10 points in green at twice the pixels.
        let mut window = ColorImage::filled([100, 60], Color32::RED);
        for y in 20..40 {
            for x in 10..50 {
                window[(x, y)] = Color32::GREEN;
            }
        }
        let rect = Rect::from_min_size(pos2(5.0, 10.0), vec2(20.0, 10.0));
        let cut = decoded(&data_url(&window, rect, 2.0).expect("a picture"));
        assert_eq!(cut.dimensions(), (40, 20));
        assert!(cut.pixels().all(|p| p.0 == [0, 255, 0]));
    }

    #[test]
    fn a_large_preview_is_scaled_to_the_longest_edge_and_an_empty_one_is_none() {
        let window = ColorImage::filled([2600, 1000], Color32::BLUE);
        let all = Rect::from_min_size(pos2(0.0, 0.0), vec2(2600.0, 1000.0));
        let cut = decoded(&data_url(&window, all, 1.0).expect("a picture"));
        assert_eq!(cut.dimensions(), (1280, 492));
        let outside = all.translate(vec2(5000.0, 0.0));
        assert_eq!(data_url(&window, outside, 1.0), None);
    }

    #[test]
    fn a_window_that_hands_over_no_picture_gives_the_toasts_back() {
        let requests = crate::areas::Requests::default();
        let mut phone = Phone {
            step: Step::Shooting(3.0),
            ..Phone::default()
        };
        egui::__run_test_ui(|ui| {
            set_capturing(ui.ctx(), Overlays::Hidden);
            let palette = lucid_ui_kit::theme::lucid_dark();
            let ctx = AreaCtx::new(palette, &requests, &crate::areas::NoEngine).with_time(4.0);
            phone.tick(ui, &ctx);
            assert!(!capturing(ui.ctx()));
        });
        let toasts = format!("{:?}", requests.take_toasts());
        assert!(toasts.contains("Capture failed"), "{toasts}");
    }

    #[test]
    fn a_windows_path_is_encoded() {
        assert_eq!(encode("C:\\a b\\\u{e9}.md"), "C%3A%5Ca%20b%5C%C3%A9.md");
    }
}
