// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What goes to Lucid with a question besides its words: the text on the screen
//! (`desktop/renderer/screen_digest.ts`) and a picture of the window with everything typed
//! painted over (`desktop/renderer/screen_shot.ts`, rules in `desktop/ask_lucid_shot.ts`).
//!
//! The DOM's job is done by what egui already produces each frame: the paint list gives the text
//! that is drawn, the AccessKit tree gives the rect of every field. [`ScreenReader`] reads both
//! through an [`egui::Plugin`], so no other area has to tell it anything. The shell names its
//! regions with [`publish`].

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::accesskit::{Affine, NodeId, Point, Role, TreeUpdate};
use egui::epaint::ClippedShape;
use egui::{
    Color32, ColorImage, Context, FullOutput, Id, Order, Pos2, Rect, Shape, Vec2, ViewportCommand,
    ViewportId, pos2,
};
use lucid_features::ask_lucid_screen::{SCREEN_LIMITS, ScreenDigest, normalize_screen};
use serde_json::{Value as Json, json};

use super::attach::base64;
use super::recs::RecSurface;
use crate::areas::UiPrefs;

/// Preference key of "Lucid may look at a picture of the screen" (`PICTURE_KEY`).
pub const PICTURE_KEY: &str = "lucid.asklucid.picture";
/// The longest edge of the picture, in pixels.
const MAX_EDGE: usize = 1568;
/// The shortest edge a picture may have.
const MIN_EDGE: usize = 64;
/// Base64 characters the engine accepts.
const MAX_CHARS: usize = 3_000_000;
/// Picture pixels each mask is grown by: a field's border and caret are part of what was typed.
const MASK_PAD: f32 = 2.0;
/// The colour painted over what must not leave (`MASK_COLOR`).
pub const MASK_COLOR: Color32 = Color32::from_rgb(0x7f, 0x7f, 0x7f);
/// Seconds the screen may hold a question up (`PREP_SHOT_MS`).
const WAIT_S: f64 = 2.0;

/// "Lucid may look at a picture of the screen": on unless the user turned it off.
pub fn picture_enabled(prefs: &dyn UiPrefs) -> bool {
    prefs.get(PICTURE_KEY).as_deref() != Some("0")
}

/// A named region of the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    /// What it is ("Dialog", "Chat", "Sidebar").
    pub kind: &'static str,
    /// Its own title, or empty.
    pub title: &'static str,
    /// Where it is, in points.
    pub rect: Rect,
    /// Title bar and status bar: read, but never a place the user "is".
    pub chrome: bool,
}

/// What the shell says about the frame it drew.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    /// Dialogs first (top first), then the window's regions.
    pub surfaces: Vec<Surface>,
    /// Layers that are never read (toasts).
    pub skip: Vec<Id>,
}

fn layout_id() -> Id {
    Id::unique("lucid-screen-layout")
}

/// The shell's word on what is where this frame.
pub fn publish(ctx: &Context, layout: Layout) {
    ctx.data_mut(|d| d.insert_temp(layout_id(), Arc::new(layout)));
}

fn published(ctx: &Context) -> Option<Arc<Layout>> {
    ctx.data(|d| d.get_temp(layout_id()))
}

/// The open surfaces as the suggestions see them (`surfaceKinds`); `None` outside the shell.
pub fn rec_surfaces(ctx: &Context) -> Option<Vec<RecSurface>> {
    published(ctx).map(|l| {
        l.surfaces
            .iter()
            .filter(|s| !s.chrome)
            .map(|s| RecSurface {
                kind: s.kind.to_owned(),
                title: s.title.to_owned(),
            })
            .collect()
    })
}

/// A picture ready to post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// Base64 PNG, no data URL prefix.
    pub data: String,
    /// Pixels across.
    pub width: usize,
    /// Pixels down.
    pub height: usize,
}

/// What was read for one question.
#[derive(Debug, Clone, Default)]
pub struct Captured {
    /// The text on the screen.
    pub screen: Option<ScreenDigest>,
    /// The masked picture, when pictures are on and one was taken.
    pub shot: Option<Shot>,
}

impl Captured {
    /// `body` (the question's JSON, ending in [`super::wire::STREAM_TAIL`]) with `screen` and
    /// `shot` added before the tail. A picture never goes without the text view.
    pub fn add_to_body(&self, body: String) -> String {
        let Some(screen) = &self.screen else {
            return body;
        };
        let tail = super::wire::STREAM_TAIL;
        let (Some(head), Ok(screen)) = (body.strip_suffix(tail), serde_json::to_string(screen))
        else {
            return body;
        };
        let mut out = format!("{head},\"screen\":{screen}");
        if let Some(s) = &self.shot {
            // Writing to a `String` cannot fail.
            let _ = write!(
                out,
                ",\"shot\":{{\"mime\":\"image/png\",\"data\":\"{}\",\"width\":{},\"height\":{}}}",
                s.data, s.width, s.height
            );
        }
        out.push_str(tail);
        out
    }
}

#[derive(Debug)]
struct Job {
    picture: bool,
    /// AccessKit was off and is turned off again afterwards.
    enabled_accesskit: bool,
    deadline: f64,
    /// The text view was read (it may hold nothing).
    read: bool,
    screen: Option<ScreenDigest>,
    /// Field rects of every frame from the question to the picture, so a field that appeared or
    /// moved meanwhile is covered too.
    masks: Vec<Rect>,
    window: Vec2,
    image: Arc<Mutex<Option<Arc<ColorImage>>>>,
}

#[derive(Debug, Default)]
struct State {
    accesskit_on: bool,
    /// Where Ask Lucid is drawn: never read, always painted over.
    own: Option<Rect>,
    job: Option<Job>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads the screen for a question. One per egui context.
#[derive(Debug, Default)]
pub struct ScreenReader {
    state: Arc<Mutex<State>>,
    registered: bool,
}

impl ScreenReader {
    /// Starts watching `ctx`'s frames. Safe to call every frame.
    pub fn attach(&mut self, ctx: &Context) {
        if !self.registered {
            self.registered = true;
            ctx.add_plugin(Hook(Arc::clone(&self.state)));
        }
    }

    /// Where Ask Lucid is drawn this frame.
    pub fn set_own(&self, rect: Rect) {
        lock(&self.state).own = Some(rect);
    }

    /// Reads the screen as this frame leaves it, with a picture unless `prefs` turn it off.
    pub fn arm(&self, ctx: &Context, prefs: &dyn UiPrefs, now: f64) {
        let picture = picture_enabled(prefs);
        let mut s = lock(&self.state);
        let enabled_accesskit = !s.accesskit_on;
        if enabled_accesskit {
            ctx.enable_accesskit();
        }
        s.job = Some(Job {
            picture,
            enabled_accesskit,
            deadline: now + WAIT_S,
            read: false,
            screen: None,
            masks: Vec::new(),
            window: Vec2::ZERO,
            image: Arc::default(),
        });
        ctx.request_repaint();
    }

    /// What was read, once it is all there or the wait is over. `None` while still reading.
    /// A picture that did not arrive in time is left out.
    pub fn take(&self, ctx: &Context, now: f64) -> Option<Captured> {
        let job = {
            let mut s = lock(&self.state);
            let Some(job) = &s.job else {
                return Some(Captured::default());
            };
            let ready = job.read && (!job.picture || lock(&job.image).is_some());
            if !ready && now < job.deadline {
                return None;
            }
            s.job.take()?
        };
        if job.enabled_accesskit {
            ctx.disable_accesskit();
        }
        let screen = job.screen;
        let shot = match (&screen, lock(&job.image).take()) {
            (Some(_), Some(image)) => picture(&image, &job.masks, job.window),
            _ => None,
        };
        Some(Captured { screen, shot })
    }

    /// Drops a read that is under way.
    pub fn cancel(&self, ctx: &Context) {
        if lock(&self.state)
            .job
            .take()
            .is_some_and(|j| j.enabled_accesskit)
        {
            ctx.disable_accesskit();
        }
    }
}

#[derive(Debug)]
struct Hook(Arc<Mutex<State>>);

impl egui::Plugin for Hook {
    fn debug_name(&self) -> &'static str {
        "lucid-ask-screen"
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        let mut s = lock(&self.0);
        let tree = output.platform_output.accesskit_update.as_ref();
        let own = s.own;
        let Some(job) = &mut s.job else {
            s.accesskit_on = tree.is_some();
            return;
        };
        // Without the field rects there is nothing safe to read or send yet.
        let Some(tree) = tree else { return };
        let fields = field_rects(tree, ctx.pixels_per_point());
        job.masks.extend(fields.iter().copied());
        job.masks.extend(own);
        if job.read {
            return;
        }
        job.window = ctx.content_rect().size();
        job.screen = digest(ctx, &output.shapes, &fields, own);
        job.read = true;
        if job.picture
            && let Some(viewport) = output.viewport_output.get_mut(&ViewportId::ROOT)
        {
            let slot = Arc::clone(&job.image);
            let ctx = ctx.clone();
            viewport
                .commands
                .push(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                    move |image| {
                        *lock(&slot) = Some(image);
                        ctx.request_repaint();
                    },
                )));
        }
    }
}

/// Every role whose node holds something the user typed or can type into.
fn is_field(role: Role) -> bool {
    matches!(
        role,
        Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::EmailInput
            | Role::NumberInput
            | Role::PasswordInput
            | Role::PhoneNumberInput
            | Role::UrlInput
            | Role::DateInput
            | Role::DateTimeInput
            | Role::TimeInput
            | Role::SpinButton
            | Role::ComboBox
            | Role::EditableComboBox
    )
}

/// The rects of the fields in `tree`, in points.
fn field_rects(tree: &TreeUpdate, pixels_per_point: f32) -> Vec<Rect> {
    let mut parent: std::collections::HashMap<NodeId, NodeId> = std::collections::HashMap::new();
    let mut transform: std::collections::HashMap<NodeId, Affine> = std::collections::HashMap::new();
    for (id, node) in &tree.nodes {
        for child in node.children() {
            parent.insert(*child, *id);
        }
        if let Some(t) = node.transform() {
            transform.insert(*id, *t);
        }
    }
    let scale = f64::from(pixels_per_point);
    tree.nodes
        .iter()
        .filter(|(_, n)| is_field(n.role()))
        .filter_map(|(id, n)| {
            let b = n.bounds()?;
            let (mut a, mut z) = (Point::new(b.x0, b.y0), Point::new(b.x1, b.y1));
            let mut at = Some(*id);
            while let Some(node) = at {
                if let Some(t) = transform.get(&node) {
                    (a, z) = (*t * a, *t * z);
                }
                at = parent.get(&node).copied();
            }
            Some(Rect::from_two_pos(
                point(a.x / scale, a.y / scale),
                point(z.x / scale, z.y / scale),
            ))
        })
        .collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "screen coordinates"
)]
fn point(x: f64, y: f64) -> Pos2 {
    pos2(x as f32, y as f32)
}

/// One line of text as drawn.
struct Line<'a> {
    text: std::borrow::Cow<'a, str>,
    rect: Rect,
    clip: Rect,
}

/// The text the paint list shows: rows inside their clip rect, without the ones an opaque fill
/// painted later covers (what a dialog or menu hides).
fn drawn_lines(shapes: &[ClippedShape]) -> Vec<Line<'_>> {
    fn walk<'a>(shape: &'a Shape, clip: Rect, out: &mut Vec<Line<'a>>) {
        match shape {
            Shape::Vec(all) => all.iter().for_each(|s| walk(s, clip, out)),
            Shape::Rect(r) if r.fill.is_opaque() && r.blur_width == 0.0 => {
                let cover = r.rect.intersect(clip);
                out.retain(|l| !cover.contains_rect(l.rect));
            }
            Shape::Text(t) => {
                for row in &t.galley.rows {
                    let rect = row.rect().translate(t.pos.to_vec2()).intersect(clip);
                    let text = row.row.text();
                    if rect.is_positive() && !text.trim().is_empty() {
                        out.push(Line {
                            text: text.into(),
                            rect,
                            clip,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

/// The screen as text: each drawn line under the topmost surface that holds it.
fn digest(
    ctx: &Context,
    shapes: &[ClippedShape],
    fields: &[Rect],
    own: Option<Rect>,
) -> Option<ScreenDigest> {
    let layout = published(ctx).unwrap_or_default();
    let (layers, mut skipped) = ctx.memory(|m| {
        let visible = m.areas().visible_layer_ids();
        let mut layers = Vec::new();
        let mut skipped = Vec::new();
        // Top first.
        for layer in m.layer_ids().collect::<Vec<_>>().into_iter().rev() {
            let Some(rect) = m.area_rect(layer.id).filter(|_| visible.contains(&layer)) else {
                continue;
            };
            if layer.order == Order::Tooltip || layout.skip.contains(&layer.id) {
                skipped.push(rect);
            } else if layer.order != Order::Background {
                layers.push(rect);
            }
        }
        (layers, skipped)
    });
    skipped.extend(own);
    let mut surfaces = layout.surfaces.clone();
    let mut at = 0;
    for rect in layers {
        let known = surfaces
            .iter()
            .any(|s| !s.chrome && s.rect.expand(1.0).contains_rect(rect));
        let mine = own.is_some_and(|o| o.expand(8.0).contains_rect(rect));
        if !known && !mine {
            surfaces.insert(
                at,
                Surface {
                    kind: "Dialog",
                    title: "",
                    rect,
                    chrome: false,
                },
            );
            at += 1;
        }
    }
    let window = ctx.content_rect();
    surfaces.push(Surface {
        kind: "Window",
        title: "",
        rect: window,
        chrome: false,
    });
    let mut texts = vec![String::new(); surfaces.len()];
    for line in drawn_lines(shapes) {
        let c = line.rect.center();
        if !window.contains(c)
            || skipped.iter().any(|r| r.contains(c))
            // A field paints its text clipped to itself, so a dialog over a field is still read.
            || fields.iter().any(|r| r.expand(1.0).contains_rect(line.clip))
        {
            continue;
        }
        if let Some(i) = surfaces.iter().position(|s| s.rect.contains(c))
            && texts[i].len() < SCREEN_LIMITS.text + 200
        {
            texts[i].push_str(&line.text);
            texts[i].push('\n');
        }
    }
    let surfaces: Vec<Json> = surfaces
        .iter()
        .zip(&texts)
        .filter(|(s, t)| !t.is_empty() || !s.title.is_empty())
        .map(|(s, t)| json!({ "kind": s.kind, "title": s.title, "text": t.trim_end() }))
        .collect();
    let fact = format!(
        "The window is {:.0} by {:.0} pixels.",
        window.width(),
        window.height()
    );
    normalize_screen(&json!({ "surfaces": surfaces, "facts": [fact] }))
}

/// The capture scaled down, with every mask painted, as a PNG the engine accepts. `masks` are
/// in points of a window `window` points large.
fn picture(image: &ColorImage, masks: &[Rect], window: Vec2) -> Option<Shot> {
    let [w, h] = [image.width(), image.height()];
    let mut edge = MAX_EDGE;
    while edge >= MIN_EDGE {
        let longest = w.max(h);
        let (tw, th) = if longest > edge {
            (
                (w * edge + longest / 2) / longest,
                (h * edge + longest / 2) / longest,
            )
        } else {
            (w, h)
        };
        if tw < MIN_EDGE || th < MIN_EDGE || window.x <= 0.0 || window.y <= 0.0 {
            return None;
        }
        let mut rgb = scale_down(image, tw, th);
        paint_masks(&mut rgb, [tw, th], masks, window);
        let mut png = Vec::new();
        let mut encoder =
            png::Encoder::new(&mut png, u32::try_from(tw).ok()?, u32::try_from(th).ok()?);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
        writer.finish().ok()?;
        let data = base64(&png);
        if data.len() <= MAX_CHARS {
            return Some(Shot {
                data,
                width: tw,
                height: th,
            });
        }
        edge = edge * 3 / 4;
    }
    None
}

/// RGB bytes of `image` at `tw` by `th`, each pixel the mean of the source pixels it covers.
fn scale_down(image: &ColorImage, tw: usize, th: usize) -> Vec<u8> {
    let [w, h] = [image.width(), image.height()];
    let mut rgb = Vec::with_capacity(tw * th * 3);
    for y in 0..th {
        let rows = y * h / th..((y + 1) * h).div_ceil(th).min(h);
        for x in 0..tw {
            let cols = x * w / tw..((x + 1) * w).div_ceil(tw).min(w);
            let mut sum = [0_usize; 3];
            for row in rows.clone() {
                for p in &image.pixels()[row * w + cols.start..row * w + cols.end] {
                    sum[0] += usize::from(p.r());
                    sum[1] += usize::from(p.g());
                    sum[2] += usize::from(p.b());
                }
            }
            let n = (rows.len() * cols.len()).max(1);
            rgb.extend(sum.map(|c| u8::try_from(c / n).unwrap_or(u8::MAX)));
        }
    }
    rgb
}

/// `maskRects` and the `fillRect`s: each rect grown, clamped to the picture and painted.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "pixel coordinates clamped to the picture"
)]
fn paint_masks(rgb: &mut [u8], [w, h]: [usize; 2], masks: &[Rect], window: Vec2) {
    let (sx, sy) = (w as f32 / window.x, h as f32 / window.y);
    let gray = [MASK_COLOR.r(), MASK_COLOR.g(), MASK_COLOR.b()];
    for r in masks.iter().filter(|r| r.is_finite() && r.is_positive()) {
        let left = ((r.min.x * sx).floor() - MASK_PAD).max(0.0) as usize;
        let top = ((r.min.y * sy).floor() - MASK_PAD).max(0.0) as usize;
        let right = (((r.max.x * sx).ceil() + MASK_PAD).max(0.0) as usize).min(w);
        let bottom = (((r.max.y * sy).ceil() + MASK_PAD).max(0.0) as usize).min(h);
        for y in top..bottom {
            for x in left..right {
                rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&gray);
            }
        }
    }
}
