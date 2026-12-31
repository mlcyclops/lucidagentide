// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Agents rail: the toggle, the tiles (`tileHtml`), the scroll arrows, the hover
//! module (`moduleHtml`) and the add popout (`introHtml`, `kindHtml`). Sizes follow `.agr-*` in
//! `desktop/renderer/styles.css`, roughly.

use std::time::Duration;

use egui::text::{CCursor, CCursorRange};
use egui::{
    Button, Color32, CornerRadius, Frame, Id, Key, Label, Margin, Modifiers, Order, Rect, Response,
    RichText, Role, ScrollArea, Sense, Slider, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2,
    vec2,
};
use lucid_ui_kit::look::{T, T_FAST, look, motion};
use lucid_ui_kit::paint::{
    BoxShadow, Gradient, GradientShape, alpha, box_shadows, fill_rect, mix, paint_icon, ring_light,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::{clipboard_menu, field_id, tooltip};

use super::super::super::AreaCtx;
use super::super::activate::folder::FolderOutcome;
use super::super::activate::takeover::{busy_sheet, folder_name};
use super::art::{AgentPalette, ArtState, palette_of, theme_palette};
use super::geom::{arrow_state, page_target, place_module, scroll_target, slot_for};
use super::store::{self, AgentColor, AgentRecord, Purpose, Theme, norm_folder};
use super::{
    ADD_ID, Activate, AddFlow, Agents, HOVER_GRACE_S, HOVER_INTENT_S, Module, RING_S, UNDO_S,
};
use crate::areas::lucid_art::{
    BRICK_RATIO, Doing, EASE_IN_OUT, EASE_OUT_LUCID, Lucid, SMOOTH_FPS, Toggle, bezier, frames,
    loop_offset, next_step, turn,
};
use crate::areas::settings::form::clicked_once;

/// `.rail-head`: two 32 by 30 buttons, 6 apart; the shell draws the left one (expand).
const HEAD: (f32, f32, f32) = (32.0, 30.0, 6.0);
/// `.agr-tile`: the metric tile around 28 px of art and a 10 px caption.
const TILE_H: f32 = 51.5;
/// `.agr-list { gap }`.
const TILE_GAP: f32 = 7.0;
/// `.tile { border-radius }`.
const TILE_R: f32 = 12.0;
/// `.agr-art`: 28 tall in the shape the art is drawn in.
const ART: egui::Vec2 = vec2(28.0 * BRICK_RATIO, 28.0);
/// `.agr-ph-art .agr-art`: the figure in a popout's head.
const HEAD_ART: egui::Vec2 = vec2(46.0 * BRICK_RATIO, 46.0);
/// How long the light of an ended turn runs (`tileRace`, `tileShine`).
const RACE_S: f64 = 1.5;
/// How long a dropped tile slides into its place.
const DROP_S: f64 = 0.18;
/// `.agr-arrow`.
const ARROW_H: f32 = 14.0;
/// `.agents-view:not(:hover)`: how much of a resting tile shows.
const REST: f32 = 0.55;
/// The popouts' width.
const POP_W: f32 = 290.0;
/// Shown on the controls of rows this slice leaves for later.
const NOT_YET: &str = "Arrives in a later fleet PR";
const TOGGLE_ON: &str = "Metrics|Back to the live metrics";
const TOGGLE_OFF: &str = "Agents|Show your Agents: one Lucid per folder you work in";
const INTRO_1: &str = "An Agent is a mini Lucid that lives in one folder on this computer: an application's repo, a project, or a set of documents.";
const INTRO_2: &str = "Everything it starts (taking over the main composer, a Fleet session) works inside that folder, and its box here shows when any agent is working there.";

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

fn small(text: &str, color: Color32) -> RichText {
    RichText::new(text).size(11.0).color(color)
}

fn repaint_in(ui: &Ui, ms: u64) {
    ui.ctx().request_repaint_after(Duration::from_millis(ms));
}

/// One labelled, one-line row button that fills the popout's width (`.ctx-it`).
fn row(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        Button::new(text)
            .min_size(vec2(ui.available_width(), 26.0))
            .truncate(),
    )
}

/// A row this slice does not wire yet: disabled, saying when it arrives.
fn row_later(ui: &mut Ui, text: &str) {
    let r = ui.add_enabled(
        false,
        Button::new(text)
            .min_size(vec2(ui.available_width(), 26.0))
            .truncate(),
    );
    r.on_disabled_hover_text(NOT_YET);
}

fn art_state(s: &Agents, id: &str) -> ArtState {
    if s.working.contains(id) {
        ArtState::Work
    } else {
        ArtState::Idle
    }
}

/// Draws the toggle at the right of the rail's head and, with Agents shown, the list under it and
/// the popouts above everything. `ui` is the whole rail inside its padding.
pub(super) fn draw(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, now: f64) {
    let all = ui.max_rect();
    let hot = ui.rect_contains_pointer(all.expand(8.0));
    let (w, h, gap) = HEAD;
    let at = pos2(all.center().x + f32::midpoint(w, gap), all.top() + h / 2.0);
    ui.scope(|ui| {
        if s.shown && !hot {
            ui.multiply_opacity(REST);
        }
        toggle(ui, s, Rect::from_center_size(at, vec2(w, h)));
    });
    if s.shown {
        let body = all.with_min_y(all.top() + h + gap);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, TILE_GAP);
            rail(ui, s, now);
        });
    }
    if s.shown {
        let screen = ui.ctx().content_rect();
        module(ui, ctx, s, now, screen);
        add_popout(ui, ctx, s, screen);
        takeover_sheet(ui, ctx, s, now, screen);
        folder_popout(ui, ctx, s, screen);
    }
}

/// The tile rect of agent `id` and its accent, for a popout anchored on it.
fn anchor_of(s: &Agents, id: &str) -> Option<(Rect, Color32)> {
    let idx = s.doc.agents.iter().position(|a| a.id == id)?;
    Some((*s.tile_rects.get(idx)?, palette_of(&s.doc.agents[idx]).g))
}

/// Take over while Main is busy (`askTakeover`): the busy confirm beside the tile. It never
/// times out and an outside click never answers it.
fn takeover_sheet(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, now: f64, screen: Rect) {
    let Some(id) = s.takeover.clone() else { return };
    let Some((anchor, accent)) = anchor_of(s, &id) else {
        s.takeover = None;
        return;
    };
    let from = s
        .main
        .as_deref()
        .map_or("this folder", folder_name)
        .to_owned();
    let to = s.name_of(&id);
    let p = ctx.palette();
    let out = popout(ui, "agents-takeover", anchor, accent, screen, |ui| {
        busy_sheet(ui, p, &from, &to)
    });
    if let Some(choice) = out.inner {
        s.answer_takeover(ctx, choice, now);
    }
}

/// The Change folder form beside the tile; Back or Esc closes it.
fn folder_popout(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, screen: Rect) {
    let Some((id, mut form)) = s.folder.take() else {
        return;
    };
    let Some((anchor, accent)) = anchor_of(s, &id) else {
        // The tile is gone; a change that still runs has to land all the same.
        if form.is_running() {
            s.changing.push((id, form));
        }
        return;
    };
    let out = popout(ui, "agents-folder", anchor, accent, screen, |ui| {
        form.ui(ui, ctx)
    });
    match out.inner {
        FolderOutcome::Closed => {}
        // `runFold`: relocate the record, then reopen on the new folder's tile with the result.
        FolderOutcome::Changed { path, mode } => {
            s.relocate(ui.ctx(), ctx, &id, &path, mode);
            s.folder = Some((norm_folder(&path), form));
        }
        _ => s.folder = Some((id, form)),
    }
}

/// The mini Lucid toggle (`#railAgents`).
fn toggle(ui: &mut Ui, s: &mut Agents, rect: Rect) {
    let resp = ui.interact(rect, Id::unique("rail-agents"), Sense::click());
    let name = if s.shown {
        "Show metrics"
    } else {
        "Show Agents"
    };
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, s.shown, name));
    let now = ui.input(|i| i.time);
    s.toggle_hover = resp.hovered().then(|| s.toggle_hover.unwrap_or(now));
    let since = now - *s.toggle_since.get_or_insert(now);
    let still = s.motion.still;
    let l = look(ui.ctx());
    let p = ui.painter();
    // `.agr-toggle:hover`: lifted by a pixel.
    let up = ui
        .ctx()
        .animate_bool_with_time(resp.id, resp.hovered(), motion(ui.ctx(), T_FAST));
    let rect = rect.translate(vec2(0.0, -up));
    if s.shown {
        let glow = BoxShadow {
            offset: vec2(0.0, 0.0),
            blur: 14.0,
            spread: -6.0,
            color: alpha(l.hero, 0.8),
            inset: false,
        };
        box_shadows(p, rect, 8.0, [glow].iter());
        let fill = Gradient::linear(162.0, mix(l.hero, 0.14, l.bg_3), l.bg_2);
        fill_rect(p, rect, 8, &fill.into());
    } else {
        p.rect_filled(rect, 8, if resp.hovered() { l.bg_3 } else { l.bg_2 });
    }
    let edge = if s.shown {
        mix(l.hero, 0.42, l.line)
    } else {
        l.line
    };
    p.rect_stroke(rect, 8, Stroke::new(1.0, edge), StrokeKind::Inside);
    if resp.has_focus() {
        p.rect_stroke(rect, 8, ui.visuals().selection.stroke, StrokeKind::Inside);
    }
    if let (Some(from), false) = (s.toggle_hover, still) {
        // `.agr-toggle:hover::after`: a light runs around it.
        let light = Gradient {
            shape: GradientShape::Linear { deg: 90.0 },
            stops: vec![
                (0.50, Color32::TRANSPARENT),
                (0.72, alpha(l.hero, 0.5)),
                (0.86, l.hero),
                (0.90, l.tint),
                (0.96, Color32::TRANSPARENT),
            ],
        };
        ring_light(
            p,
            rect.expand(1.0),
            9.0,
            1.4,
            turn(now - from, 1.8) * 360.0,
            &light,
        );
        next_step(p, SMOOTH_FPS);
    }
    // `.agr-tb-fig`: muted until it is on or under the pointer.
    let mut p = p.clone();
    if !s.shown && !resp.hovered() {
        p.multiply_opacity(0.8);
    }
    let hover = s.toggle_hover.map(|from| now - from);
    let art = Rect::from_center_size(rect.center(), vec2(24.0, 24.0));
    let suit = theme_palette(Theme::Lucid).suit();
    let face = Toggle {
        on: s.shown,
        since,
        hover,
        still,
    };
    face.draw(&p, art, &suit);
    let clicked = resp.clicked();
    tooltip(resp, if s.shown { TOGGLE_ON } else { TOGGLE_OFF });
    if clicked {
        s.flip_view(ui.ctx());
    }
}

/// One press of a scroll arrow.
enum Step {
    /// A click: `SCROLL_STEP` boxes.
    One,
    /// A double-click: a page.
    Page,
}

/// The list with its arrows and the Undo button.
fn rail(ui: &mut Ui, s: &mut Agents, now: f64) {
    let pitch = TILE_H + TILE_GAP;
    let undo_live = s.undo.as_ref().is_some_and(|(_, t)| now - t < UNDO_S);
    let footer = if undo_live { 34.0 } else { 0.0 };
    // Whole tiles only, so no tile peeks out under an arrow.
    let room = ui.available_height() - 2.0 * (ARROW_H + TILE_GAP) - footer;
    let list_h = (((room + TILE_GAP) / pitch).floor() * pitch - TILE_GAP).max(TILE_H);
    let state_id = ui.scope_id().with("agents-scroll");
    let (top, content) = ui
        .ctx()
        .data(|d| d.get_temp::<(f32, f32)>(state_id))
        .unwrap_or((0.0, 0.0));
    let (up, down) = arrow_state(top, list_h, content);
    let go = |step: Step, dir: f32| match step {
        Step::One => scroll_target(top, list_h, content, pitch, dir),
        Step::Page => page_target(top, list_h, content, pitch, TILE_GAP, dir),
    };
    if let Some(step) = arrow(ui, up.then_some("Scroll Agents up"), -1.0) {
        s.scroll_to = Some(go(step, -1.0));
    }
    let mut area = ScrollArea::vertical()
        .id_salt("agents-list")
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(t) = s.scroll_to.take() {
        area = area.vertical_scroll_offset(t);
    }
    let out = area.show(ui, |ui| tiles(ui, s, now));
    ui.ctx().data_mut(|d| {
        d.insert_temp(state_id, (out.state.clamped_offset().y, out.content_size.y));
    });
    if let Some(step) = arrow(ui, down.then_some("Scroll Agents down"), 1.0) {
        s.scroll_to = Some(go(step, 1.0));
    }
    if !undo_live {
        s.undo = None;
        return;
    }
    let r = ui.add(Button::new("Undo").min_size(vec2(ui.available_width(), 26.0)));
    let clicked = r.clicked();
    tooltip(r, "Undo|Put the removed Agent back where it was");
    if clicked && let Some((removed, _)) = s.undo.take() {
        let next = store::restore_agent(&s.doc, &removed);
        s.commit(ui.ctx(), next);
    }
    repaint_in(ui, 500);
}

/// A scroll arrow named `name`, or its empty room when there is nothing more that way.
fn arrow(ui: &mut Ui, name: Option<&str>, dir: f32) -> Option<Step> {
    let size = vec2(ui.available_width(), ARROW_H);
    let Some(name) = name else {
        ui.allocate_exact_size(size, Sense::hover());
        return None;
    };
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let color = if r.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    triangle(ui, rect.center(), vec2(0.0, dir), color);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if r.double_clicked() {
        Some(Step::Page)
    } else {
        r.clicked().then_some(Step::One)
    }
}

/// A small filled triangle at `center` pointing along `dir` (a unit axis): the TS chevrons.
fn triangle(ui: &Ui, center: egui::Pos2, dir: egui::Vec2, color: Color32) {
    let side = vec2(-dir.y, dir.x) * 4.0;
    let tip = center + dir * 3.5;
    let back = center - dir * 3.5;
    ui.painter().add(egui::Shape::convex_polygon(
        vec![tip, back + side, back - side],
        color,
        Stroke::NONE,
    ));
}

/// How a tile shows.
struct TileLook {
    st: ArtState,
    doing: Doing,
    /// At full strength: open, focused, dragged or just done.
    lit: bool,
    /// How far it is raised under the pointer, 0 to 1.
    raised: f32,
    /// Seconds since a turn ended in its folder.
    ring: Option<f64>,
    still: bool,
}

/// Paints one tile (its box, brick, LED and name) at `drawn`.
fn paint_tile(ui: &Ui, a: &AgentRecord, name: &str, drawn: Rect, t: &TileLook) {
    let (st, lit) = (t.st, t.lit);
    let now = ui.input(|i| i.time);
    let clock = now + loop_offset(&a.id);
    // `.tile:hover`.
    let drawn = drawn.translate(vec2(0.0, -2.0 * t.raised));
    let pal = palette_of(a);
    let l = look(ui.ctx());
    let painter = ui.painter();
    // A resting tile dims its box and art, never its name (#776).
    let mut quiet = painter.clone();
    if !lit && st != ArtState::Work && !ui.rect_contains_pointer(ui.clip_rect()) {
        quiet.multiply_opacity(REST);
    }
    let glow = t.raised.max(if lit { 1.0 } else { 0.0 });
    let shadow = |y: f32, blur: f32, spread: f32, color: Color32, inset: bool| BoxShadow {
        offset: vec2(0.0, y),
        blur,
        spread,
        color,
        inset,
    };
    let below = [
        shadow(2.0, 6.0, -4.0, alpha(l.shade, 0.5), false),
        shadow(10.0, 22.0, -12.0, alpha(pal.g, 0.55 * glow), false),
    ];
    box_shadows(&quiet, drawn, TILE_R, below.iter());
    let fill = Gradient::linear(162.0, l.bg_3, l.bg_2);
    fill_rect(&quiet, drawn, TILE_R, &fill.into());
    let inside = [shadow(1.0, 0.0, 0.0, alpha(l.tint, 0.045), true)];
    box_shadows(&quiet, drawn, TILE_R, inside.iter());
    let border = mix(pal.g, 0.34 * glow, l.line);
    quiet.rect_stroke(drawn, TILE_R, Stroke::new(1.0, border), StrokeKind::Inside);
    let art = Rect::from_center_size(pos2(drawn.center().x, drawn.top() + 5.0 + ART.y / 2.0), ART);
    Lucid {
        id: Id::unique(("agent-art", &a.id)),
        suit: &pal.suit(),
        doing: t.doing,
        t: clock,
        still: t.still,
    }
    .in_brick(&quiet, art);
    if st == ArtState::Work {
        // `agrLed`, on the figures' clock.
        let pulse = if t.still {
            1.0
        } else {
            frames(
                turn(clock, 2.4),
                EASE_IN_OUT,
                &[(0.0, 1.0), (0.5, 0.35), (1.0, 1.0)],
            )
        };
        let led = Rect::from_center_size(drawn.right_top() + vec2(-7.5, 7.5), vec2(5.0, 5.0));
        let halo = [shadow(0.0, 6.0, 0.0, alpha(pal.g, pulse), false)];
        box_shadows(painter, led, 2.5, halo.iter());
        painter.circle_filled(led.center(), 2.5, alpha(pal.g, pulse));
    }
    caption(ui, drawn, name, l.txt);
    if let (Some(since), false) = (t.ring.filter(|s| *s < RACE_S), t.still) {
        race(ui, drawn, &pal, since);
    }
}

/// `.tile.changed`: a turn ended here. A light runs twice around the tile and a shine crosses it.
fn race(ui: &Ui, tile: Rect, pal: &AgentPalette, since: f64) {
    let l = look(ui.ctx());
    let p = turn(since, RACE_S);
    next_step(ui.painter(), 2.0 * SMOOTH_FPS);
    let shine = frames(p, EASE_OUT_LUCID, &[(0.0, -1.3), (0.55, 1.3)]);
    let band = Gradient {
        shape: GradientShape::Linear { deg: 115.0 },
        stops: vec![
            (0.32, Color32::TRANSPARENT),
            (0.50, mix(pal.g, 0.30, l.tint)),
            (0.68, Color32::TRANSPARENT),
        ],
    };
    let over = tile.translate(vec2(shine * tile.width(), 0.0));
    let inside = ui
        .painter()
        .with_clip_rect(tile.shrink(1.0).intersect(ui.clip_rect()));
    fill_rect(&inside, over, 0, &band.into());
    let fade = frames(p, EASE_OUT_LUCID, &[(0.0, 0.0), (0.12, 1.0), (1.0, 0.0)]);
    let light = Gradient {
        shape: GradientShape::Linear { deg: 90.0 },
        stops: vec![
            (0.52, Color32::TRANSPARENT),
            (0.70, alpha(pal.g, 0.55 * fade)),
            (0.84, alpha(pal.g, fade)),
            (0.89, alpha(l.tint, fade)),
            (0.95, Color32::TRANSPARENT),
        ],
    };
    ring_light(
        ui.painter(),
        tile,
        TILE_R,
        1.5,
        720.0 * bezier(EASE_OUT_LUCID, p),
        &light,
    );
}

/// `.agr-tile .l`: the name, on one line at the bottom of its tile.
fn caption(ui: &Ui, tile: Rect, text: &str, color: Color32) {
    let style = TypeStyle::new(10.0).weight(600.0).line(1.15).spacing(-0.2);
    let g = style.one_line(ui.ctx(), text, color, tile.width() - 8.0);
    let at = pos2(
        tile.center().x - g.size().x / 2.0,
        tile.bottom() - 5.0 - g.size().y,
    );
    ui.painter().galley(at, g, color);
}

/// A dashed rounded border.
fn dashed(painter: &egui::Painter, rect: Rect, radius: f32, stroke: Stroke) {
    let mut path = Vec::new();
    let rect = egui::epaint::RoundedRect::new(rect.shrink(0.5), radius);
    egui::epaint::tessellator::path::rounded_rectangle(&mut path, rect);
    path.extend(path.first().copied());
    painter.extend(egui::Shape::dashed_line(&path, stroke, 4.0, 3.0));
}

/// The tiles and the add tile; hover intent, clicks, keys and drags.
fn tiles(ui: &mut Ui, s: &mut Agents, now: f64) {
    let names = store::display_names(&s.doc.agents);
    let w = ui.available_width();
    let agents = s.doc.agents.clone();
    let mut rects: Vec<Rect> = Vec::with_capacity(agents.len() + 1);
    let mut hovered_any = false;
    let mut key: Option<(String, KeyAct)> = None;
    let idle: Vec<&str> = agents
        .iter()
        .map(|a| a.id.as_str())
        .filter(|id| !s.working.contains(*id))
        .collect();
    let may_glance = s.motion.glances && s.drag.is_none();
    s.motion.tick(now, if may_glance { &idle } else { &[] });
    let sliding = Sliding::now(ui, s, ui.cursor().top());
    let mut top = None;
    for (i, a) in agents.iter().enumerate() {
        let name = names.get(&a.id).map_or(a.path.as_str(), String::as_str);
        // The tile's widget id is its folder, so focus and clicks follow the Agent when the list
        // changes around it.
        let (_, rect) = ui.allocate_space(vec2(w, TILE_H));
        let resp = ui.interact(
            rect,
            Id::unique(("agent-tile", &a.id)),
            Sense::click_and_drag(),
        );
        // A tile scrolled out of the list is not announced: its box would sit under the arrows.
        if ui.clip_rect().contains_rect(rect) {
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        }
        rects.push(rect);
        if s.focus.as_deref() == Some(a.id.as_str()) {
            resp.request_focus();
            ui.scroll_to_rect(rect, None);
            s.focus = None;
        }
        let (dy, watch) = sliding.as_ref().map_or((0.0, None), |d| d.of(i));
        let drawn = rect.translate(vec2(0.0, slide(ui, s, &a.id, dy, now)));
        let ring = s.rings.get(&a.id).map(|t| now - t).filter(|t| *t < RING_S);
        if ring.is_some() {
            repaint_in(ui, 200);
        }
        let hot = s.module.as_ref().is_some_and(|m| m.id == a.id);
        let dragged = s.drag.as_ref().is_some_and(|d| d.0 == a.id);
        let st = art_state(s, &a.id);
        let shown = TileLook {
            st,
            doing: s.motion.doing(&a.id, st, watch, now),
            lit: ring.is_some() || hot || resp.has_focus() || dragged,
            raised: ui.ctx().animate_bool_with_time(
                resp.id,
                resp.hovered() && s.drag.is_none(),
                motion(ui.ctx(), T_FAST),
            ),
            ring,
            still: s.motion.still,
        };
        if dragged {
            // Over the others, painted after them.
            top = Some((a, name, drawn, shown));
        } else {
            paint_tile(ui, a, name, drawn, &shown);
        }
        hovered_any |= tile_hover(ui, s, &resp, &a.id, now);
        if resp.clicked() {
            s.add = None;
            match &mut s.module {
                Some(m) if m.id == a.id => {
                    m.activate_open = true;
                }
                _ => {
                    s.module = Some(Module {
                        activate_open: true,
                        ..Module::new(&a.id)
                    });
                }
            }
        }
        if resp.has_focus()
            && let Some(k) = arrow_key(ui)
        {
            key = Some((a.id.clone(), k));
        }
        tile_drag(ui, s, &resp, &a.id, rect, &rects);
    }
    if let Some((a, name, drawn, shown)) = top {
        paint_tile(ui, a, name, drawn, &shown);
    }
    rects.push(add_tile(ui, s, w));
    if !hovered_any {
        s.hover = None;
    }
    if let Some((id, k)) = key {
        key_move(ui, s, &id, k);
    }
    s.tile_rects = rects;
}

/// A tile on its way to another place.
struct Sliding {
    /// Its place in the list, and the one it would drop in.
    from: usize,
    slot: usize,
    /// How far the pointer took it.
    dy: f32,
}

impl Sliding {
    /// The tile that is dragged now; `first` is the top of the first tile.
    fn now(ui: &Ui, s: &Agents, first: f32) -> Option<Self> {
        let (id, y0) = s.drag.as_ref()?;
        let from = s.doc.agents.iter().position(|a| &a.id == id)?;
        let dy = ui.ctx().pointer_latest_pos()?.y - y0;
        let slot = drop_slot(s.doc.agents.len(), from, first, dy);
        Some(Self { from, slot, dy })
    }

    /// How far tile `i` is from its place, and whether it looks up or down at the dragged one (`dragMove`).
    fn of(&self, i: usize) -> (f32, Option<bool>) {
        if i == self.from {
            return (self.dy, None);
        }
        let pitch = TILE_H + TILE_GAP;
        // Its place among the others.
        let k = if i > self.from { i - 1 } else { i };
        let shift = match i > self.from {
            true if k < self.slot => -pitch,
            false if k >= self.slot => pitch,
            _ => 0.0,
        };
        let (lo, hi) = (self.from.min(self.slot), self.from.max(self.slot));
        let near = k + 1 == self.slot || k == self.slot || (lo..=hi).contains(&i);
        let row = |n: usize| f32::from(u16::try_from(n).unwrap_or(u16::MAX)) * pitch;
        let above = row(self.from) + self.dy < row(i) + shift;
        (shift, near.then_some(above))
    }
}

/// The place a tile dragged by `dy` from `from` drops in: the other tiles sit at a fixed pitch from `first` on.
fn drop_slot(count: usize, from: usize, first: f32, dy: f32) -> usize {
    let mut y = first + TILE_H / 2.0;
    let mut center = y;
    let mut others = Vec::with_capacity(count);
    for i in 0..count {
        if i == from {
            center = y + dy;
        } else {
            others.push(y);
        }
        y += TILE_H + TILE_GAP;
    }
    slot_for(&others, center)
}

/// How far to draw tile `id` from its place: `dy` at once for the dragged one, sliding for those that make room,
/// and back into its place after the drop.
fn slide(ui: &Ui, s: &Agents, id: &str, dy: f32, now: f64) -> f32 {
    let dragged = s.drag.as_ref().map(|d| d.0.as_str());
    let time = if dragged.is_some() && dragged != Some(id) && !s.motion.still {
        T
    } else {
        0.0
    };
    let at = ui
        .ctx()
        .animate_value_with_time(Id::unique(("agent-slide", id)), dy, time);
    match &s.dropped {
        Some((who, off, since)) if who == id && now - since < DROP_S && !s.motion.still => {
            next_step(ui.painter(), 2.0 * SMOOTH_FPS);
            off * (1.0 - bezier(EASE_OUT_LUCID, turn(now - since, DROP_S)))
        }
        _ => at,
    }
}

/// Hover intent: 140 ms over a tile opens its module. True while the tile is hovered.
fn tile_hover(ui: &Ui, s: &mut Agents, resp: &Response, id: &str, now: f64) -> bool {
    if !resp.hovered() || s.drag.is_some() {
        return false;
    }
    let since = match &s.hover {
        Some((h, t)) if h == id => *t,
        _ => {
            s.hover = Some((id.to_owned(), now));
            now
        }
    };
    let hot = s.module.as_ref().is_some_and(|m| m.id == id);
    if !hot && s.add.is_none() {
        if now - since >= HOVER_INTENT_S {
            s.module = Some(Module::new(id));
        } else {
            repaint_in(ui, 40);
        }
    }
    true
}

/// An arrow key on a focused tile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyAct {
    /// ArrowUp/Down: focus the neighbor that way.
    Focus(isize),
    /// Alt+ArrowUp/Down: move the Agent that way.
    Move(isize),
}

/// ArrowUp/Down, with Alt or not.
fn arrow_key(ui: &Ui) -> Option<KeyAct> {
    ui.input_mut(|i| {
        [(Key::ArrowUp, -1), (Key::ArrowDown, 1)]
            .into_iter()
            .find_map(|(k, d)| {
                if i.consume_key(Modifiers::ALT, k) {
                    Some(KeyAct::Move(d))
                } else {
                    i.consume_key(Modifiers::NONE, k)
                        .then_some(KeyAct::Focus(d))
                }
            })
    })
}

/// Alt+Arrow moves the focused Agent; Arrow moves focus (`keyMove`, the list keydown).
fn key_move(ui: &Ui, s: &mut Agents, id: &str, k: KeyAct) {
    let Some(i) = s.doc.agents.iter().position(|a| a.id == id) else {
        return;
    };
    let (KeyAct::Focus(dir) | KeyAct::Move(dir)) = k;
    let to = i.checked_add_signed(dir);
    if matches!(k, KeyAct::Move(_)) {
        if let Some(to) = to.filter(|t| *t < s.doc.agents.len()) {
            let id = s.doc.agents[i].id.clone();
            s.module = None;
            let next = store::move_agent(&s.doc, &id, isize::try_from(to).unwrap_or(0));
            s.commit(ui.ctx(), next);
            s.motion.moved(&s.doc.agents, i, to, ui.input(|i| i.time));
            s.focus = Some(id);
        }
    } else if let Some(to) = to {
        s.focus = Some(
            s.doc
                .agents
                .get(to)
                .map_or_else(|| ADD_ID.to_owned(), |a| a.id.clone()),
        );
    }
}

/// Drag to reorder: the drop slot counts the other tiles' centers above the dragged center.
fn tile_drag(ui: &Ui, s: &mut Agents, resp: &Response, id: &str, rect: Rect, drawn: &[Rect]) {
    let count = s.doc.agents.len();
    if resp.drag_started() && count > 1 {
        s.module = None;
        s.drag = ui
            .ctx()
            .pointer_interact_pos()
            .map(|ptr| (id.to_owned(), ptr.y));
    }
    if !resp.drag_stopped() {
        return;
    }
    let (Some((dragged, y0)), Some(ptr)) = (s.drag.take(), ui.ctx().pointer_latest_pos()) else {
        return;
    };
    let Some(from) = s.doc.agents.iter().position(|a| a.id == dragged) else {
        return;
    };
    let first = drawn.first().map_or(rect.top(), Rect::top);
    let dy = ptr.y - y0;
    let slot = drop_slot(count, from, first, dy);
    let next = store::move_agent(&s.doc, &dragged, isize::try_from(slot).unwrap_or(0));
    s.commit(ui.ctx(), next);
    let now = ui.input(|i| i.time);
    s.motion.moved(&s.doc.agents, from, slot, now);
    // It was let go beside its place: that far it slides.
    let row = |n: usize| f32::from(u16::try_from(n).unwrap_or(u16::MAX)) * (TILE_H + TILE_GAP);
    s.dropped = Some((dragged.clone(), row(from) + dy - row(slot), now));
    s.focus = Some(dragged);
}

/// The "Add agent" tile (`.agr-add`); returns its rect.
fn add_tile(ui: &mut Ui, s: &mut Agents, w: f32) -> Rect {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, TILE_H), Sense::click());
    if ui.clip_rect().contains_rect(rect) {
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a folder as an Agent"));
    }
    if s.focus.as_deref() == Some(ADD_ID) {
        resp.request_focus();
        s.focus = None;
    }
    let on = s.add.is_some() || resp.has_focus() || resp.hovered();
    let l = look(ui.ctx());
    let mut quiet = ui.painter().clone();
    if !on && !ui.rect_contains_pointer(ui.clip_rect()) {
        quiet.multiply_opacity(REST);
    }
    let line = Stroke::new(1.0, if on { l.accent } else { l.line });
    dashed(&quiet, rect, TILE_R, line);
    let art = Rect::from_center_size(pos2(rect.center().x, rect.top() + 5.0 + ART.y / 2.0), ART);
    dashed(&quiet, art, 6.0, Stroke::new(1.0, l.txt_3));
    let plus = Rect::from_center_size(art.center(), vec2(16.0, 16.0));
    paint_icon(&quiet, plus, "plus", l.txt_2);
    caption(ui, rect, "Add agent", l.txt_2);
    if resp.clicked() {
        s.module = None;
        s.add = s.add.is_none().then(AddFlow::default);
    }
    if resp.has_focus()
        && let Some(KeyAct::Focus(-1)) = arrow_key(ui)
    {
        s.focus = s.doc.agents.last().map(|a| a.id.clone());
    }
    rect
}

/// The popout frame placed beside `anchor` (`placeModule`).
fn popout<R>(
    ui: &Ui,
    id: &str,
    anchor: Rect,
    accent: Color32,
    screen: Rect,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let size_id = Id::unique(id).with("size");
    let size = ui
        .ctx()
        .data(|d| d.get_temp::<egui::Vec2>(size_id))
        .unwrap_or(vec2(POP_W, 300.0));
    let (x, y, max_h) = place_module(
        anchor.left() - screen.left(),
        anchor.right() - screen.left(),
        anchor.center().y - screen.top(),
        (size.x, size.y),
        (screen.width(), screen.height()),
    );
    let fill = ui.visuals().window_fill;
    let r = egui::Area::new(Id::unique(id))
        .order(Order::Foreground)
        .fixed_pos(screen.min + vec2(x, y))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style())
                .fill(fill)
                .stroke(Stroke::new(1.0, accent.gamma_multiply(0.6)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(POP_W - 24.0);
                    ui.set_max_height(max_h - 24.0);
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    add(ui)
                })
                .inner
        });
    ui.ctx()
        .data_mut(|d| d.insert_temp(size_id, r.response.rect.size()));
    r
}

/// What a frame of the module asked for.
#[derive(Default)]
struct ModuleEvents {
    act: Option<Activate>,
    remove: bool,
    /// Change folder was clicked.
    folder: bool,
    recolor: Option<AgentColor>,
    /// The rename field finished: `true` saves.
    rename_done: Option<bool>,
}

/// What the module header shows.
struct Head<'a> {
    a: &'a AgentRecord,
    pal: &'a AgentPalette,
    name: &'a str,
    line: &'a str,
    st: ArtState,
    still: bool,
}

/// The module header: art, name (or the rename field), path, purpose and live state line.
fn module_head(ui: &mut Ui, p: &Palette, h: &Head<'_>, md: &mut Module, ev: &mut ModuleEvents) {
    ui.horizontal(|ui| {
        let (art, _) = ui.allocate_exact_size(HEAD_ART, Sense::hover());
        let doing = match h.st {
            ArtState::Work => Doing::Work,
            ArtState::Idle => Doing::Idle,
        };
        Lucid {
            id: Id::unique("agent-module-art"),
            suit: &h.pal.suit(),
            doing,
            t: ui.input(|i| i.time) + loop_offset(&h.a.id),
            still: h.still,
        }
        .in_brick(ui.painter(), art);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if let Some(text) = &mut md.rename {
                let id = Id::unique("agents-rename");
                let mut resp = ui.add(
                    TextEdit::singleline(text)
                        .id(id)
                        .char_limit(store::NAME_MAX)
                        .desired_width(f32::INFINITY),
                );
                clipboard_menu(&mut resp, text);
                ui.ctx()
                    .accesskit_node_builder(resp.id, |n| n.set_label("Agent name"));
                if !resp.has_focus() && !resp.lost_focus() && ui.memory(|m| m.focused().is_none()) {
                    resp.request_focus();
                }
                if resp.lost_focus() {
                    // Enter and blur save; Escape (egui turns it into a focus loss before any
                    // widget runs) discards.
                    let esc = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
                    ev.rename_done = Some(!esc);
                }
            } else {
                ui.add(Label::new(RichText::new(h.name).strong()).truncate());
            }
            ui.add(Label::new(small(&h.a.path, c(p, "txt-3"))).truncate());
            if let Some(pu) = h.a.purpose {
                ui.add(Label::new(small(pu.line(), c(p, "txt-2"))).truncate());
            }
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                let lit = if h.st == ArtState::Work {
                    h.pal.g
                } else {
                    c(p, "txt-4")
                };
                ui.painter().circle_filled(dot.center(), 3.0, lit);
                ui.add(Label::new(small(h.line, c(p, "txt-2"))).truncate());
            });
        });
    });
}

/// The Color section: hue slider and the six preset swatches.
fn module_color(ui: &mut Ui, p: &Palette, h: &Head<'_>, ev: &mut ModuleEvents) {
    ui.horizontal(|ui| {
        ui.label(small("Color", c(p, "txt-3")));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(Label::new(small(&h.pal.name, c(p, "txt-2"))).truncate());
        });
    });
    let mut hue = f32::from(h.pal.hue);
    ui.spacing_mut().slider_width = ui.available_width();
    let slider = ui.add(Slider::new(&mut hue, 0.0..=359.0).show_value(false));
    ui.ctx()
        .accesskit_node_builder(slider.id, |n| n.set_label("Agent color hue"));
    if slider.changed() {
        ev.recolor = Some(AgentColor::Hue(f64::from(hue)));
    }
    ui.horizontal(|ui| {
        for t in Theme::ALL {
            let tp = theme_palette(t);
            let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
            let on = h.a.theme == Some(t);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &tp.name));
            ui.painter().circle_filled(rect.center(), 10.0, tp.g);
            ui.painter()
                .circle_filled(rect.center() + vec2(3.0, 3.0), 5.0, tp.k);
            if on || resp.has_focus() {
                ui.painter()
                    .circle_stroke(rect.center(), 12.0, Stroke::new(1.5, c(p, "txt-1")));
            }
            let clicked = resp.clicked();
            tooltip(resp, &tp.name);
            if clicked {
                ev.recolor = Some(AgentColor::Theme(t));
            }
        }
    });
}

/// Rename, Change folder, Activate (and its submenu), Remove, the message line.
fn module_actions(ui: &mut Ui, p: &Palette, h: &Head<'_>, md: &mut Module, ev: &mut ModuleEvents) {
    if md.rename.is_none() && row(ui, "Rename").clicked() {
        md.rename = Some(h.a.name.clone().unwrap_or_else(|| h.name.to_owned()));
    }
    ev.folder = row(ui, "Change folder").clicked();
    let r = row(ui, "Activate");
    let tip = r.rect.right_center() - vec2(14.0, 0.0);
    let dir = if md.activate_open {
        vec2(0.0, 1.0)
    } else {
        vec2(1.0, 0.0)
    };
    triangle(ui, tip, dir, c(p, "txt-2"));
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, md.activate_open, "Activate"));
    if r.clicked() {
        md.activate_open = !md.activate_open;
    }
    if md.activate_open {
        ui.indent("agents-activate", |ui| {
            for (k, t, sub) in [
                (
                    Activate::Takeover,
                    "Take over main composer",
                    "Main moves to this folder",
                ),
                (
                    Activate::Fleet,
                    "Start new Fleet session",
                    "A fresh lane in this folder",
                ),
            ] {
                let r = row(ui, t);
                let clicked = r.clicked();
                tooltip(r, &format!("{t}|{sub}"));
                if clicked {
                    ev.act = Some(k);
                }
            }
            row_later(ui, "Schedule this Agent");
        });
    }
    if md.confirm_remove {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Remove?").color(c(p, "red")));
            // It stands where "Remove from rail" was pressed.
            ev.remove = clicked_once(&ui.button("Yes"));
            if ui.button("Cancel").clicked() {
                md.confirm_remove = false;
            }
        });
    } else if row(ui, "Remove from rail").clicked() {
        md.confirm_remove = true;
    }
    if let Some(msg) = &md.msg {
        ui.label(RichText::new(msg).color(c(p, "amber")));
    }
}

/// The hover module (`moduleHtml`) and its closing rules.
fn module(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, now: f64, screen: Rect) {
    let Some(mut md) = s.module.take() else {
        return;
    };
    let Some(idx) = s.doc.agents.iter().position(|a| a.id == md.id) else {
        return;
    };
    let Some(&anchor) = s.tile_rects.get(idx) else {
        return;
    };
    let agent = s.doc.agents[idx].clone();
    let pal = palette_of(&agent);
    let p = ctx.palette();
    let name = s.name_of(&agent.id);
    let line = s.where_line(&agent.id);
    let head = Head {
        a: &agent,
        pal: &pal,
        name: &name,
        line: &line,
        st: art_state(s, &agent.id),
        still: s.motion.still,
    };
    let mut ev = ModuleEvents::default();
    let out = popout(ui, "agents-module", anchor, pal.g, screen, |ui| {
        module_head(ui, p, &head, &mut md, &mut ev);
        ui.separator();
        module_color(ui, p, &head, &mut ev);
        ui.separator();
        module_actions(ui, p, &head, &mut md, &mut ev);
    });
    let pop = out.response.rect;
    let ptr = ui.ctx().pointer_hover_pos();
    let escape =
        md.rename.is_none() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let outside = ui.input(|i| i.pointer.primary_pressed())
        && ptr.is_some_and(|q| !pop.contains(q) && !s.tile_rects.iter().any(|t| t.contains(q)));
    match ev.rename_done {
        Some(true) => {
            let text = md.rename.take().unwrap_or_default();
            if text.trim() != name {
                let next = store::rename_agent(&s.doc, &agent.id, &text);
                s.commit(ui.ctx(), next);
            }
        }
        Some(false) => md.rename = None,
        None => {}
    }
    if let Some(col) = ev.recolor {
        let next = store::recolor_agent(&s.doc, &agent.id, col);
        s.commit(ui.ctx(), next);
    }
    let locked = md.rename.is_some() || md.confirm_remove;
    let entered = md.entered;
    s.module = Some(md);
    if let Some(k) = ev.act {
        s.activate(ctx, k);
    } else if ev.folder {
        s.open_folder();
    } else if ev.remove {
        s.remove(ui.ctx(), ctx, now);
    } else if escape {
        s.module = None;
        s.focus = Some(agent.id);
    } else if outside {
        s.module = None;
    } else if ptr.is_some_and(|q| pop.contains(q) || anchor.contains(q)) {
        s.away_since = None;
        if let Some(m) = &mut s.module {
            m.entered = true;
        }
    } else if locked || !entered || focus_inside(ui, pop) {
        s.away_since = None;
    } else {
        grace(ui, s, now);
    }
}

/// Keyboard focus is on a widget inside the module (TS: `pop.contains(document.activeElement)`).
fn focus_inside(ui: &Ui, pop: Rect) -> bool {
    let ctx = ui.ctx();
    ctx.memory(egui::Memory::focused)
        .and_then(|f| ctx.read_response(f))
        .is_some_and(|r| pop.contains_rect(r.rect))
}

/// Hover grace: once the pointer is outside the tile and the module, it closes after 260 ms.
fn grace(ui: &Ui, s: &mut Agents, now: f64) {
    if ui.ctx().pointer_hover_pos().is_none() {
        return;
    }
    match s.away_since {
        None => s.away_since = Some(now),
        Some(t) if now - t >= HOVER_GRACE_S => {
            s.module = None;
            s.away_since = None;
        }
        Some(_) => repaint_in(ui, 40),
    }
}

/// Step 1 (`introHtml`): what an Agent is, recent folders, a folder path.
fn add_intro(ui: &mut Ui, p: &Palette, recents: &[(String, String)], add: &mut AddFlow) -> bool {
    let mut close = false;
    ui.label(small(INTRO_1, c(p, "txt-2")));
    ui.label(small(INTRO_2, c(p, "txt-2")));
    if !recents.is_empty() {
        ui.label(small("Recent folders", c(p, "txt-3")));
    }
    for (path, name) in recents {
        let r = row(ui, name);
        let clicked = r.clicked();
        tooltip(r, path);
        if clicked {
            add.path = Some(path.clone());
        }
    }
    ui.label(small("Or type a folder path", c(p, "txt-3")));
    let mut resp = ui.add(
        TextEdit::singleline(&mut add.typed)
            .id(field_id(ui, "Folder path"))
            .hint_text("/path/to/folder")
            .desired_width(f32::INFINITY),
    );
    clipboard_menu(&mut resp, &mut add.typed);
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_label("Folder path"));
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let typed = add.typed.trim().to_owned();
    ui.horizontal(|ui| {
        close = ui.button("Cancel").clicked();
        let go = ui.add_enabled(!typed.is_empty(), Button::new("Use this folder"));
        if (go.clicked() || enter) && !typed.is_empty() {
            add.path = Some(typed.clone());
        }
    });
    close
}

/// Step 2 (`kindHtml`): what the Agent will do, Back, Add agent. True when Add was pressed.
fn add_kind(ui: &mut Ui, p: &Palette, add: &mut AddFlow) -> bool {
    let mut done = false;
    ui.label(small("What will this Agent do?", c(p, "txt-3")));
    for pu in Purpose::ALL {
        let r = ui.add(
            Button::selectable(add.purpose == Some(pu), pu.label())
                .min_size(vec2(ui.available_width(), 26.0))
                .truncate(),
        );
        if r.clicked() {
            add.purpose = Some(pu);
        }
    }
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            add.path = None;
            add.purpose = None;
        }
        done = ui
            .add_enabled(add.purpose.is_some(), Button::new("Add agent"))
            .clicked();
    });
    done
}

/// The add popout's header: the title, or the name field (auto name selected) and the path.
fn add_head(ui: &mut Ui, p: &Palette, add: &mut AddFlow) -> bool {
    let mut enter = false;
    let brand = theme_palette(Theme::Lucid);
    ui.horizontal(|ui| {
        let (art, _) = ui.allocate_exact_size(HEAD_ART, Sense::hover());
        Lucid {
            id: Id::unique("agent-add-art"),
            suit: &brand.suit(),
            doing: Doing::Idle,
            t: 0.0,
            still: true,
        }
        .in_brick(ui.painter(), art);
        ui.vertical(|ui| {
            let Some(path) = add.path.clone() else {
                ui.add(Label::new(RichText::new("Add an Agent").strong()).truncate());
                ui.add(Label::new(small("A mini Lucid for one folder", c(p, "txt-2"))).truncate());
                return;
            };
            let id = Id::unique("agents-add-name");
            let mut resp = ui.add(
                TextEdit::singleline(&mut add.name)
                    .id(id)
                    .char_limit(store::NAME_MAX)
                    .desired_width(f32::INFINITY),
            );
            clipboard_menu(&mut resp, &mut add.name);
            ui.ctx()
                .accesskit_node_builder(resp.id, |n| n.set_label("Agent name"));
            if add.select_name {
                resp.request_focus();
                if let Some(mut st) = TextEdit::load_state(ui.ctx(), id) {
                    add.select_name = false;
                    let n = add.name.chars().count();
                    st.cursor
                        .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(n))));
                    st.store(ui.ctx(), id);
                }
            }
            enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add(Label::new(small(&path, c(p, "txt-3"))).truncate());
        });
    });
    enter
}

/// The add popout (`openAdd` .. `finishAdd`).
fn add_popout(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, screen: Rect) {
    let Some(mut add) = s.add.take() else { return };
    let Some(&anchor) = s.tile_rects.last() else {
        return;
    };
    let p = ctx.palette();
    let recents = s.fresh_recents();
    let had_path = add.path.is_some();
    let (mut done, mut close) = (false, false);
    let r = popout(
        ui,
        "agents-add",
        anchor,
        theme_palette(Theme::Lucid).g,
        screen,
        |ui| {
            done = add_head(ui, p, &mut add);
            ui.separator();
            if had_path {
                done |= add_kind(ui, p, &mut add);
            } else {
                close = add_intro(ui, p, &recents, &mut add);
            }
        },
    );
    if !had_path && let Some(path) = &add.path {
        add.name = s.auto_name(path);
        add.select_name = true;
    }
    let pop = r.response.rect;
    let escape = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let outside = ui.input(|i| i.pointer.primary_pressed())
        && ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|q| !pop.contains(q) && !anchor.contains(q));
    s.add = Some(add);
    if done && s.add.as_ref().is_some_and(|a| a.purpose.is_some()) {
        s.finish_add(ui.ctx(), ctx);
    } else if escape || close {
        s.add = None;
        s.focus = Some(ADD_ID.to_owned());
    } else if outside {
        s.add = None;
    }
}
