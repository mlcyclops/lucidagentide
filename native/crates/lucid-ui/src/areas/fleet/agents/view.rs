// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Agents rail: the toggle, the tiles (`tileHtml`), the scroll arrows, the hover
//! module (`moduleHtml`) and the add popout (`introHtml`, `kindHtml`). Sizes follow `.agr-*` in
//! `desktop/renderer/styles.css`, roughly.

use std::time::Duration;

use egui::text::{CCursor, CCursorRange};
use egui::{
    Color32, Frame, Id, Key, Margin, Modifiers, Order, Rect, Response, Role, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{BoxShadow, Gradient, alpha, box_shadows, fill_rect, mix, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput, surface};
use lucid_ui_kit::type_scale::{NOTE, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};

use super::super::super::{AreaCtx, FileDialog, FileDialogResult};
use super::super::activate::folder::FolderOutcome;
use super::super::activate::takeover::{busy_sheet, folder_name};
use super::art::{AgentPalette, ArtState, agent_art, palette_of, theme_palette, toggle_art};
use super::geom::{arrow_state, page_target, place_module, scroll_target, slot_for};
use super::pop;
use super::store::{self, AgentColor, AgentRecord, Purpose, Theme, norm_folder};
use super::{
    ADD_ID, Activate, AddFlow, Agents, HOVER_GRACE_S, HOVER_INTENT_S, Module, RING_S, UNDO_S,
};

/// `.rail-head`: two 32 by 30 buttons, 6 apart; the shell draws the left one (expand).
const HEAD: (f32, f32, f32) = (32.0, 30.0, 6.0);
/// `.agr-tile`: the metric tile around 28 px of art and a 10 px caption.
const TILE_H: f32 = 51.5;
/// `.agr-list { gap }`.
const TILE_GAP: f32 = 7.0;
/// `.tile { border-radius }`.
const TILE_R: f32 = 12.0;
/// `.agr-art`: 28 tall in the shape the art is drawn in.
const ART: egui::Vec2 = vec2(37.0, 28.0);
/// `.agr-arrow`.
const ARROW_H: f32 = 14.0;
/// `.agents-view:not(:hover)`: how much of a resting tile shows.
const REST: f32 = 0.55;
/// `.popover.agr-pop`, `.agr-add-pop`, and a form in the module.
const POP_W: f32 = 272.0;
const ADD_W: f32 = 300.0;
const FORM_W: f32 = 304.0;
/// The question before a take over, which the original docks over the prompt box.
const ASK_W: f32 = 420.0;
const TOGGLE_ON: &str = "Metrics|Back to the live metrics";
const TOGGLE_OFF: &str = "Agents|Show your Agents: one Lucid per folder you work in";
const INTRO_1: &str = "An Agent is a mini Lucid that lives in one folder on this computer: an application's repo, a project, or a set of documents.";
const INTRO_2: &str = "Everything it starts (taking over the main composer, a Fleet session) works inside that folder, and its box here shows when any agent is working there.";

fn repaint_in(ui: &Ui, ms: u64) {
    ui.ctx().request_repaint_after(Duration::from_millis(ms));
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
        sched_popout(ui, ctx, s, screen);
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
    let Some((anchor, _)) = anchor_of(s, &id) else {
        s.takeover = None;
        return;
    };
    let from = s
        .main
        .as_deref()
        .map_or("this folder", folder_name)
        .to_owned();
    let to = s.name_of(&id);
    let place = (anchor, screen, ASK_W);
    let out = popout(ui, "agents-takeover", place, |ui| {
        busy_sheet(ui, &from, &to)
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
    let place = (anchor, screen, FORM_W);
    let out = popout(ui, "agents-folder", place, |ui| {
        form_head(ui, s, &id);
        form.set_tint(accent);
        form.ui(ui, ctx)
    });
    match out.inner {
        FolderOutcome::Closed => {}
        // `runFold`: relocate the record, then reopen on the new folder's tile with the result.
        FolderOutcome::Changed { path, mode } => {
            s.relocate(ui.ctx(), &id, &path, mode);
            s.folder = Some((norm_folder(&path), form));
        }
        _ => s.folder = Some((id, form)),
    }
}

/// The head over a form of the Agent `id`: its art, name and folder.
fn form_head(ui: &mut Ui, s: &Agents, id: &str) {
    let Some(a) = s.doc.agents.iter().find(|a| a.id == id) else {
        return;
    };
    let l = look(ui.ctx());
    pop::head(ui, &palette_of(a), art_state(s, id), |ui| {
        pop::text(ui, pop::NAME, &s.name_of(id), l.txt);
        pop::text(ui, pop::PATH, &a.path, l.txt_3);
    });
}

/// "Schedule this Agent" (`schedHtml`) in place of the module; Back and Escape return to it.
fn sched_popout(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, screen: Rect) {
    let Some((id, mut form)) = s.sched.take() else {
        return;
    };
    let Some((anchor, accent)) = anchor_of(s, &id) else {
        return;
    };
    let typing = ui.ctx().text_edit_focused() || egui::Popup::is_any_open(ui.ctx());
    let escape = !typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let out = popout(ui, "agents-sched", (anchor, screen, FORM_W), |ui| {
        form_head(ui, s, &id);
        form.ui(ui, ctx, accent)
    });
    if out.inner || escape {
        s.module = Some(Module {
            activate_open: true,
            ..Module::new(&id)
        });
    } else {
        s.sched = Some((id, form));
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
    let l = look(ui.ctx());
    let p = ui.painter();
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
    // `.agr-tb-fig`: muted until it is on or under the pointer.
    let mut p = p.clone();
    if !s.shown && !resp.hovered() {
        p.multiply_opacity(0.8);
    }
    toggle_art(&p, rect.center(), 24.0);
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
    let undo = Button::new("Undo");
    let side = ((ui.available_width() - undo.measure(ui)) / 2.0).max(0.0);
    let r = ui
        .horizontal(|ui| {
            ui.add_space(side);
            ui.add(undo)
        })
        .inner;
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

/// Paints one tile (its box, brick, LED and name) at `drawn`.
fn paint_tile(ui: &Ui, a: &AgentRecord, name: &str, drawn: Rect, state: (ArtState, bool)) {
    let (st, lit) = state;
    let pal = palette_of(a);
    let l = look(ui.ctx());
    let painter = ui.painter();
    // A resting tile dims its box and art, never its name (#776).
    let mut quiet = painter.clone();
    if !lit && st != ArtState::Work && !ui.rect_contains_pointer(ui.clip_rect()) {
        quiet.multiply_opacity(REST);
    }
    let fill = Gradient::linear(162.0, l.bg_3, l.bg_2);
    fill_rect(&quiet, drawn, TILE_R, &fill.into());
    let border = if lit {
        mix(pal.g, 0.34, l.line)
    } else {
        l.line
    };
    quiet.rect_stroke(drawn, TILE_R, Stroke::new(1.0, border), StrokeKind::Inside);
    let art = Rect::from_center_size(pos2(drawn.center().x, drawn.top() + 5.0 + ART.y / 2.0), ART);
    agent_art(&quiet, art, &pal, st);
    if st == ArtState::Work {
        painter.circle_filled(drawn.right_top() + vec2(-7.5, 7.5), 2.5, pal.g);
    }
    caption(ui, drawn, name, l.txt);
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
    for a in &agents {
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
        if ui.clip_rect().expand(1.0).contains_rect(rect) {
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        }
        rects.push(rect);
        if s.focus.as_deref() == Some(a.id.as_str()) {
            resp.request_focus();
            ui.scroll_to_rect(rect, None);
            s.focus = None;
        }
        let drawn = match (&s.drag, ui.ctx().pointer_latest_pos()) {
            (Some((id, y0)), Some(ptr)) if *id == a.id => rect.translate(vec2(0.0, ptr.y - y0)),
            _ => rect,
        };
        let ring = s.rings.get(&a.id).is_some_and(|t| now - t < RING_S);
        if ring {
            repaint_in(ui, 200);
        }
        let hot = s.module.as_ref().is_some_and(|m| m.id == a.id)
            || s.folder.as_ref().is_some_and(|(id, _)| *id == a.id)
            || s.sched.as_ref().is_some_and(|(id, _)| *id == a.id);
        let lit = ring || hot || resp.has_focus() || drawn != rect;
        paint_tile(ui, a, name, drawn, (art_state(s, &a.id), lit));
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
    rects.push(add_tile(ui, s, w));
    if !hovered_any {
        s.hover = None;
    }
    if let Some((id, k)) = key {
        key_move(ui, s, &id, k);
    }
    s.tile_rects = rects;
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
    let center = rect.center().y + ptr.y - y0;
    // Tiles below the dragged one are not laid out yet this frame: they sit at a fixed pitch.
    let first = drawn.first().map_or(rect.top(), Rect::top);
    let mut y = first + TILE_H / 2.0;
    let mut others = Vec::with_capacity(count);
    for a in &s.doc.agents {
        if a.id != dragged {
            others.push(y);
        }
        y += TILE_H + TILE_GAP;
    }
    let slot = slot_for(&others, center);
    let next = store::move_agent(&s.doc, &dragged, isize::try_from(slot).unwrap_or(0));
    s.commit(ui.ctx(), next);
    s.focus = Some(dragged);
}

/// The "Add agent" tile (`.agr-add`); returns its rect.
fn add_tile(ui: &mut Ui, s: &mut Agents, w: f32) -> Rect {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, TILE_H), Sense::click());
    if ui.clip_rect().expand(1.0).contains_rect(rect) {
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

/// The popout frame placed beside its anchor (`placeModule`), with the nub that points there.
fn popout<R>(
    ui: &Ui,
    id: &str,
    (anchor, screen, width): (Rect, Rect, f32),
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let l = look(ui.ctx());
    let size_id = Id::unique(id).with("size");
    let size = ui
        .ctx()
        .data(|d| d.get_temp::<egui::Vec2>(size_id))
        .unwrap_or(vec2(width, 300.0));
    let (x, y, max_h) = place_module(
        anchor.left() - screen.left(),
        anchor.right() - screen.left(),
        anchor.center().y - screen.top(),
        (width, size.y),
        (screen.width(), screen.height()),
    );
    let r = egui::Area::new(Id::unique(id))
        .order(Order::Foreground)
        .fixed_pos(screen.min + vec2(x, y))
        .show(ui.ctx(), |ui| {
            surface(ui, &l.popover, &l.popover.rest, |ui| {
                ui.set_width(width - 2.0);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                ScrollArea::vertical()
                    .id_salt(id)
                    .max_height(max_h - 2.0)
                    .min_scrolled_height(max_h - 2.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        lucid_ui_kit::clip::report_clip(ui);
                        add(ui)
                    })
                    .inner
            })
            .inner
        });
    nub(ui, r.response.rect, anchor);
    ui.ctx()
        .data_mut(|d| d.insert_temp(size_id, r.response.rect.size()));
    r
}

/// `.agr-nub`: a corner of the popout's border turned toward its tile.
fn nub(ui: &Ui, pop: Rect, anchor: Rect) {
    let l = look(ui.ctx());
    let y = anchor.center().y.clamp(
        pop.top() + 16.0,
        (pop.bottom() - 16.0).max(pop.top() + 16.0),
    );
    let (x, dir) = if anchor.center().x > pop.center().x {
        (pop.right() - 1.0, 1.0)
    } else {
        (pop.left() + 1.0, -1.0)
    };
    let half = 6.0 * std::f32::consts::SQRT_2;
    let points = [
        pos2(x, y - half),
        pos2(x + dir * half, y),
        pos2(x, y + half),
    ];
    let p = ui.ctx().layer_painter(egui::LayerId::new(
        Order::Foreground,
        Id::unique("agents-nub"),
    ));
    p.add(egui::Shape::convex_polygon(
        points.to_vec(),
        l.bg_1,
        Stroke::NONE,
    ));
    p.add(egui::Shape::line(
        points.to_vec(),
        Stroke::new(1.0, l.line_strong),
    ));
}

/// What a frame of the module asked for.
#[derive(Default)]
struct ModuleEvents {
    act: Option<Activate>,
    remove: bool,
    /// Change folder was clicked.
    folder: bool,
    schedule: bool,
    recolor: Option<AgentColor>,
    /// The rename field finished: `true` saves.
    rename_done: Option<bool>,
}

/// What the module header shows.
struct Head<'a> {
    /// What is scheduled for it, in a line.
    scheduled: &'a str,
    a: &'a AgentRecord,
    pal: &'a AgentPalette,
    name: &'a str,
    line: &'a str,
    st: ArtState,
}

/// The module header: art, name (or the rename field), path, purpose and live state line.
fn module_head(ui: &mut Ui, h: &Head<'_>, md: &mut Module, ev: &mut ModuleEvents) {
    const KIND: TypeStyle = lucid_ui_kit::type_scale::CAPTION;
    let l = look(ui.ctx());
    pop::head(ui, h.pal, h.st, |ui| {
        if let Some(text) = &mut md.rename {
            let id = Id::unique("agents-rename");
            let resp = name_field(ui, id, text, h.pal.g);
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
            pop::text(ui, pop::NAME, h.name, l.txt);
        }
        pop::text(ui, pop::PATH, &h.a.path, l.txt_3);
        if let Some(pu) = h.a.purpose {
            ui.add_space(2.0);
            pop::text(ui, KIND, pu.line(), mix(h.pal.g, 0.70, l.txt));
        }
        let lit = (h.st == ArtState::Work).then_some(h.pal.g);
        pop::state(ui, h.line, lit);
    });
}

/// `.agr-ph-name-in`: the name while it is typed, edged in the Agent's color.
fn name_field(ui: &mut Ui, id: Id, text: &mut String, g: Color32) -> Response {
    let l = look(ui.ctx());
    let slot = ui.painter().add(egui::Shape::Noop);
    let out = Frame::new()
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().interact_size.y = 0.0;
            ui.add(
                TextEdit::singleline(text)
                    .id(id)
                    .frame(Frame::NONE)
                    .font(egui::FontId::proportional(13.0))
                    .text_color(l.txt)
                    .char_limit(store::NAME_MAX)
                    .desired_width(f32::INFINITY),
            )
        });
    ui.ctx()
        .accesskit_node_builder(id, |n| n.set_label("Agent name"));
    let edge = Stroke::new(1.0, mix(g, 0.50, l.line));
    let shape =
        egui::epaint::RectShape::new(out.response.rect, 6, l.bg_2, edge, StrokeKind::Inside);
    ui.painter().set(slot, shape);
    out.inner
}

/// The Color section: hue slider and the six preset swatches.
fn module_color(ui: &mut Ui, h: &Head<'_>, ev: &mut ModuleEvents) {
    pop::label(ui, "Color", &h.pal.name);
    ui.add_space(8.0);
    if let Some(hue) = hue_slider(ui, h.pal) {
        ev.recolor = Some(AgentColor::Hue(f64::from(hue)));
    }
    ui.add_space(9.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        for t in Theme::ALL {
            let tp = theme_palette(t);
            let on = h.a.theme == Some(t);
            let resp = swatch(ui, &tp, on);
            let clicked = resp.clicked();
            tooltip(resp, &tp.name);
            if clicked {
                ev.recolor = Some(AgentColor::Theme(t));
            }
        }
    });
}

/// `.agr-hue`: the hues on a 6 px track under a 14 px thumb. Returns the hue it was moved to; the arrow keys
/// step it too.
fn hue_slider(ui: &mut Ui, pal: &AgentPalette) -> Option<f32> {
    const LAST: f32 = 359.0;
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), 16.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let hue = f32::from(pal.hue);
    r.widget_info(|| WidgetInfo::slider(true, f64::from(hue), "Agent color hue"));
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
    // The CSS has ten stops, 40 degrees apart; between two of them the colors run straight.
    let mut mesh = egui::Mesh::default();
    for i in 0_u16..=9 {
        let x = track.left() + 3.0 + (track.width() - 6.0) * f32::from(i) / 9.0;
        let c = super::art::hsl(i * 40, 1.0, 0.63);
        mesh.colored_vertex(pos2(x, track.top()), c);
        mesh.colored_vertex(pos2(x, track.bottom()), c);
        if i > 0 {
            let at = u32::from(i) * 2;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    let p = ui.painter();
    let red = super::art::hsl(0, 1.0, 0.63);
    p.rect_filled(track, 3.0, red);
    p.add(mesh);
    let edge = Stroke::new(1.0, alpha(Color32::BLACK, 0.35));
    p.rect_stroke(track, 3.0, edge, StrokeKind::Inside);
    let run = rect.shrink2(vec2(7.0, 0.0));
    let at = pos2(run.left() + run.width() * hue / LAST, rect.center().y);
    let shade = BoxShadow {
        offset: vec2(0.0, 1.0),
        blur: 4.0,
        spread: 0.0,
        color: alpha(Color32::BLACK, 0.6),
        inset: false,
    };
    let thumb = Rect::from_center_size(at, egui::Vec2::splat(14.0));
    box_shadows(p, thumb, 7.0, [shade].iter());
    let rim = if l.dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    p.circle_filled(at, 7.0, rim);
    p.circle_filled(at, 5.0, pal.g);
    if r.has_focus() {
        let ring = Stroke::new(2.0, l.accent);
        p.rect_stroke(rect.expand(1.0), 8.0, ring, StrokeKind::Outside);
        let step = ui.input_mut(|i| {
            let mut n = 0.0;
            for (k, d) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
                if i.consume_key(Modifiers::NONE, k) {
                    n += d;
                }
            }
            n
        });
        if step != 0.0 {
            return Some((hue + step).clamp(0.0, LAST));
        }
    }
    let at = r.interact_pointer_pos()?;
    let to = ((at.x - run.left()) / run.width() * LAST)
        .clamp(0.0, LAST)
        .round();
    (to != hue).then_some(to)
}

/// `.agr-sw button`: a preset, half its glow and half its ground.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn swatch(ui: &mut Ui, pal: &AgentPalette, on: bool) -> Response {
    let l = look(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &pal.name));
    let (c, rad) = (rect.center(), if r.hovered() { 11.2 } else { 10.0 });
    let p = ui.painter();
    if on {
        p.circle_filled(c, 13.5, pal.g);
        p.circle_filled(c, 12.0, l.bg_1);
    }
    if r.has_focus() {
        p.circle_stroke(c, 14.0, Stroke::new(2.0, l.accent));
    }
    p.circle_filled(c, rad, pal.g);
    // The far half of `linear-gradient(135deg, …)`.
    let half = (0_u8..=16)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_4 + f32::from(i) / 16.0 * std::f32::consts::PI;
            c + rad * vec2(a.cos(), a.sin())
        })
        .collect();
    p.add(egui::Shape::convex_polygon(half, pal.k, Stroke::NONE));
    p.circle_stroke(c, rad, Stroke::new(1.0, alpha(Color32::BLACK, 0.5)));
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Rename, Change folder, Activate (and its submenu), Remove, the message line.
fn module_actions(ui: &mut Ui, h: &Head<'_>, md: &mut Module, ev: &mut ModuleEvents) {
    let l = look(ui.ctx());
    let from = ui.cursor().min;
    if pop::item(ui, "pen", "Rename").clicked() && md.rename.is_none() {
        md.rename = Some(h.a.name.clone().unwrap_or_else(|| h.name.to_owned()));
    }
    ev.folder = pop::item(ui, "folder", "Change folder").clicked();
    let under = ui.painter().add(egui::Shape::Noop);
    let r = pop::item(ui, "play", "Activate");
    let open = md.activate_open;
    if open && !r.hovered() {
        // Behind the row, which is drawn already: a wash of the same ground.
        let shape = egui::epaint::RectShape::filled(r.rect, 7, l.bg_3);
        ui.painter().set(under, shape);
    }
    let mark = Rect::from_center_size(
        r.rect.right_center() - vec2(17.0, 0.0),
        egui::Vec2::splat(14.0),
    );
    let glyph = if open { "chevronDown" } else { "chevron" };
    paint_icon(ui.painter(), mark, glyph, l.txt_3);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_expanded(open));
    if r.clicked() {
        md.activate_open = !md.activate_open;
    }
    if open {
        ui.add_space(3.0);
        let all = ui.available_rect_before_wrap();
        let room = all.with_min_x(all.left() + 21.0);
        let out = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
            for (k, icon, t, sub) in [
                (
                    Activate::Takeover,
                    "chat",
                    "Take over main composer",
                    "Main moves to this folder",
                ),
                (
                    Activate::Fleet,
                    "layoutGrid4",
                    "Start new Fleet session",
                    "A fresh lane in this folder",
                ),
            ] {
                let r = pop::plate_item(ui, h.pal.g, icon, (t, sub), false);
                let clicked = r.clicked();
                tooltip(r, &format!("{t}|{sub}"));
                if clicked {
                    ev.act = Some(k);
                }
            }
            let words = ("Schedule this Agent", h.scheduled);
            ev.schedule = pop::plate_item(ui, h.pal.g, "clock", words, false).clicked();
        });
        let y = out.response.rect.y_range();
        let rule = Stroke::new(1.0, mix(h.pal.g, 0.40, l.line));
        ui.painter().vline(all.left() + 12.5, y, rule);
        ui.add_space(2.0);
    }
    ui.add_space(2.0);
    let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rule, 0, l.line_soft);
    ui.add_space(4.0);
    pop::close_rows(ui, from);
    if md.confirm_remove {
        let (yes, no) = confirm(ui, "Remove?");
        ev.remove = yes;
        if no {
            md.confirm_remove = false;
        }
    } else if pop::item(ui, "trash", "Remove from rail").clicked() {
        md.confirm_remove = true;
    }
    if let Some(msg) = &md.msg {
        ui.add_space(6.0);
        pop::message(ui, msg, false);
    }
}

/// `.agr-confirm`: the question in place of its row, Yes and Cancel.
fn confirm(ui: &mut Ui, question: &str) -> (bool, bool) {
    let l = look(ui.ctx());
    let yes = Button::new("Yes").kind(ButtonKind::Danger);
    let no = Button::new("Cancel");
    ui.horizontal(|ui| {
        ui.set_height(33.0);
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(10.0);
        let style = NOTE.weight(600.0);
        let w = super::super::skin::text_width(ui, style, question);
        ui.scope(|ui| {
            ui.set_max_width(w + 1.0);
            pop::text(ui, style, question, l.red_txt);
        });
        let used = yes.measure(ui) + no.measure(ui) + 8.0 + 4.0;
        ui.add_space((ui.available_width() - used).max(0.0));
        let yes = ui.add(yes).clicked();
        ui.add_space(8.0);
        (yes, ui.add(no).clicked())
    })
    .inner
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
    let name = s.name_of(&agent.id);
    let line = s.where_line(&agent.id);
    let scheduled = s.schedule_line(ui, ctx, &agent);
    let head = Head {
        scheduled: &scheduled,
        a: &agent,
        pal: &pal,
        name: &name,
        line: &line,
        st: art_state(s, &agent.id),
    };
    let mut ev = ModuleEvents::default();
    let place = (anchor, screen, POP_W);
    let out = popout(ui, "agents-module", place, |ui| {
        module_head(ui, &head, &mut md, &mut ev);
        pop::section(ui, (12, 10), false, |ui| module_color(ui, &head, &mut ev));
        pop::section(ui, (6, 6), true, |ui| {
            module_actions(ui, &head, &mut md, &mut ev);
        });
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
    } else if ev.schedule {
        s.open_schedule();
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

/// What step 1 asked for besides a folder.
#[derive(Default, Clone, Copy)]
struct IntroAsks {
    close: bool,
    pick: bool,
}

/// Step 1 (`introHtml`): what an Agent is, recent folders, the folder dialog, a folder path.
fn add_intro(ui: &mut Ui, recents: &[(String, String)], add: &mut AddFlow) -> IntroAsks {
    const TEXT: TypeStyle = lucid_ui_kit::type_scale::SMALL.line(1.5);
    let l = look(ui.ctx());
    let mut asks = IntroAsks::default();
    pop::section(ui, (12, 10), false, |ui| {
        TEXT.label(ui, INTRO_1, l.txt_2);
        ui.add_space(8.0);
        TEXT.label(ui, INTRO_2, l.txt_2);
    });
    pop::section(ui, (6, 6), true, |ui| {
        if !recents.is_empty() {
            pop::label(ui, "Recent folders", "");
            ui.add_space(8.0);
        }
        let from = ui.cursor().min;
        for (path, name) in recents {
            let r = pop::item(ui, "folder", name);
            let clicked = r.clicked();
            tooltip(r, path);
            if clicked {
                add.path = Some(path.clone());
            }
        }
        asks.pick = pop::item(ui, "folder", "Choose a folder\u{2026}").clicked();
        pop::close_rows(ui, from);
        ui.add_space(8.0);
        // Not in the original, which has the dialog alone: a path can be typed too.
        let resp = ui.add(
            TextInput::new(&mut add.typed, "Folder path")
                .part(&l.spawn_input)
                .hint("Or type a folder path"),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let typed = add.typed.trim().to_owned();
        ui.add_space(8.0);
        let cancel = Button::new("Cancel");
        let go = Button::new("Use this folder").kind(ButtonKind::Ok);
        let used = cancel.measure(ui) + go.measure(ui) + 6.0;
        pop::ends(ui, used, |ui| {
            asks.close = ui.add(cancel).clicked();
            let go = ui.add_enabled(!typed.is_empty(), go);
            if (go.clicked() || enter) && !typed.is_empty() {
                add.path = Some(typed.clone());
            }
        });
        ui.add_space(2.0);
    });
    asks
}

/// Step 2 (`kindHtml`): what the Agent will do, Back, Add agent. True when Add was pressed.
fn add_kind(ui: &mut Ui, add: &mut AddFlow, g: Color32) -> bool {
    let mut done = false;
    pop::section(ui, (6, 6), true, |ui| {
        pop::label(ui, "What will this Agent do?", "");
        ui.add_space(8.0);
        let from = ui.cursor().min;
        for (pu, icon) in Purpose::ALL
            .into_iter()
            .zip(["terminal", "report", "search", "spark"])
        {
            let on = add.purpose == Some(pu);
            let r = pop::plate_item(ui, g, icon, (pu.label(), ""), on);
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_toggled(egui::accesskit::Toggled::from(on));
            });
            if r.clicked() {
                add.purpose = Some(pu);
            }
        }
        pop::close_rows(ui, from);
        ui.add_space(8.0);
        let back = Button::new("Back");
        let go = Button::new("Add agent").kind(ButtonKind::Ok);
        let used = back.measure(ui) + go.measure(ui) + 6.0;
        pop::ends(ui, used, |ui| {
            if ui.add(back).clicked() {
                add.path = None;
                add.purpose = None;
            }
            done = ui.add_enabled(add.purpose.is_some(), go).clicked();
        });
        ui.add_space(2.0);
    });
    done
}

/// The add popout's header: the title, or the name field (auto name selected) and the path.
fn add_head(ui: &mut Ui, add: &mut AddFlow) -> bool {
    let brand = theme_palette(Theme::Lucid);
    let l = look(ui.ctx());
    pop::head(ui, &brand, ArtState::Idle, |ui| {
        let Some(path) = add.path.clone() else {
            pop::text(ui, pop::NAME, "Add an Agent", l.txt);
            pop::state(ui, "A mini Lucid for one folder", None);
            return false;
        };
        let id = Id::unique("agents-add-name");
        let resp = name_field(ui, id, &mut add.name, brand.g);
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
        pop::text(ui, pop::PATH, &path, l.txt_3);
        resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    })
}

/// The add popout (`openAdd` .. `finishAdd`).
fn add_popout(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Agents, screen: Rect) {
    let Some(mut add) = s.add.take() else { return };
    let Some(&anchor) = s.tile_rects.last() else {
        return;
    };
    let recents = s.fresh_recents();
    let had_path = add.path.is_some();
    let (mut done, mut asks) = (false, IntroAsks::default());
    let g = theme_palette(Theme::Lucid).g;
    let r = popout(ui, "agents-add", (anchor, screen, ADD_W), |ui| {
        done = add_head(ui, &mut add);
        if had_path {
            done |= add_kind(ui, &mut add, g);
        } else {
            asks = add_intro(ui, &recents, &mut add);
        }
    });
    if asks.pick && add.pick.is_none() {
        add.pick = Some(ctx.file_dialog(FileDialog::PickFolder {
            title: "Choose the folder this Agent lives in".to_owned(),
            default_path: None,
            button_label: "Use this folder".to_owned(),
        }));
    }
    if let Some(answer) = add.pick.and_then(|t| ctx.dialog_result(t)) {
        add.pick = None;
        match answer {
            FileDialogResult::Picked(path) => {
                add.path = Some(path.to_string_lossy().into_owned());
            }
            FileDialogResult::Failed(why) => ctx
                .toast(ToastOpts::new("The folder dialog did not open", why).tone(ToastTone::Warn)),
            FileDialogResult::Cancelled => {}
        }
    }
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
    } else if escape || asks.close {
        s.add = None;
        s.focus = Some(ADD_ID.to_owned());
    } else if outside {
        s.add = None;
    }
}
