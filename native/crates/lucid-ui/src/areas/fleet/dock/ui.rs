// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the dock chrome: the header's Next, Ask, Agent, More and minimize buttons, the boards
//! handle and tab row with its menus, the grouped and laid-out card body, and the minimized pill.

use crate::areas::settings::form::clicked_once;
use egui::{
    Color32, CursorIcon, FontId, Id, Key, Modifiers, Rect, Response, Role, Sense, Shape, Stroke,
    StrokeKind, TextEdit, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::{Part, look};
use lucid_ui_kit::paint::{alpha, hairline, paint_icon};
use lucid_ui_kit::parts::form::Chip;
use lucid_ui_kit::parts::thread::chevron;
use lucid_ui_kit::parts::{Button, ButtonKind, Chosen, paint_part, set_face};
use lucid_ui_kit::type_scale::{MICRO, ROW, SMALL, TypeStyle};
use lucid_ui_kit::widgets::{Popover, clipboard_menu, field_id, tooltip};

use super::layout::{
    self, CARD_GAP, CARD_MIN_H, CardRect, CardSize, FitWeight, default_card_w, focus_plan,
    height_from_drag, share_resize, shares_of, snap_slot, width_from_drag,
};
use super::{Action, After, BOARD_AGENTS_MAX, BOARDS_MAX, Dock, Drag, Menu, Rename, jump_next};
use crate::areas::fleet::Fleet;
use crate::areas::fleet::actions;
use crate::areas::fleet::model::boards::{
    BOARD_LAYOUTS, BOARD_NAME_MAX, BoardLayout, EVERYTHING, LayoutState, LiveAgent,
    board_has_needs, board_layout_of, board_name_problem, find_board,
};
use crate::areas::fleet::model::groups::{
    assign_lane, create_group, group_sections, remove_group, toggle_collapsed,
};
use crate::areas::fleet::skin::{IconBtn, at, line_in, mini, mini_width, text_width};
use crate::areas::fleet::status::{RollupLane, lane_rollup};
use crate::areas::fleet::view::lane_colors;
use crate::areas::fleet::wire::Lane;

/// Where and how large a card is drawn.
#[derive(Debug, Clone, Copy)]
pub(in crate::areas::fleet) struct Place {
    /// Its width.
    pub(in crate::areas::fleet) w: f32,
    /// Its least height.
    pub(in crate::areas::fleet) h: f32,
    /// A layout fixed that height: the transcript takes what the rest leaves.
    pub(in crate::areas::fleet) fit: bool,
    /// Only its head shows (Focus one's strip).
    pub(in crate::areas::fleet) head_only: bool,
    /// How far below its top the compose bar sits at least.
    pub(in crate::areas::fleet) target: f32,
}

/// The parts of a card's head that belong to the dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::areas::fleet) enum HeadPart {
    /// Drag to reorder.
    Grip,
    /// The named group.
    Group,
    /// The Boards menu.
    Boards,
}

/// The dock's controls in a card's head, drawn where the head puts them.
pub(in crate::areas::fleet) struct HeadExtras<'a> {
    /// The card's named group.
    pub(in crate::areas::fleet) group: Option<String>,
    /// It can be dragged to another place; a card of Focus one's strip cannot.
    pub(in crate::areas::fleet) grip: bool,
    /// Draws one of them in a rect.
    pub(in crate::areas::fleet) draw: &'a mut dyn FnMut(&mut Ui, HeadPart, Rect),
}

/// Draws one lane card with the dock's controls in its head; returns the natural height above the
/// compose bar.
pub(in crate::areas::fleet) type Paint<'a> =
    dyn FnMut(&mut Ui, &Lane, Place, &mut HeadExtras<'_>) -> f32 + 'a;

/// `.fleet-board-tab`: `max-width: 180px`.
const TAB_MAX_W: f32 = 180.0;
/// What a group divider takes with its margin and the gap under it (`.fleet-group-head`).
const DIVIDER_H: f32 = 38.0;
const EVERYTHING_TIP: &str = "Everything|Every agent on this computer and on your remote computers. A board shows just the ones you pick.";
const MIN_TIP: &str = "Minimize (Esc, agents keep running)";

/// `LAYOUT_TIPS`.
fn layout_tip(l: BoardLayout) -> &'static str {
    match l {
        BoardLayout::Side => {
            "The agents on this board fill the panel. Drag an edge to resize; double-click an edge for equal sizes."
        }
        BoardLayout::Grid4 => "Two by two.",
        BoardLayout::Focus => {
            "One agent large, the rest in a strip. Click a strip card to bring it up."
        }
        BoardLayout::Free => "You size each card.",
    }
}

/// The buttons at the right of the dock's head, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::areas::fleet) enum HeadButton {
    /// "Next that needs you (N)".
    Next(usize),
    /// Ask Lucid.
    Ask,
    /// New agent.
    Add,
    /// The menu of views, layouts and boards.
    More,
    /// Puts the dock away.
    Minimize,
}

impl HeadButton {
    pub(in crate::areas::fleet) fn key(self) -> &'static str {
        match self {
            Self::Next(_) => "next",
            Self::Ask => "ask",
            Self::Add => "add",
            Self::More => "more",
            Self::Minimize => "minimize",
        }
    }
}

const MORE: TypeStyle = lucid_ui_kit::type_scale::BUTTON;

fn next_words(n: usize) -> String {
    format!("Next that needs you ({n})")
}

/// The buttons the head shows now.
pub(in crate::areas::fleet) fn head_buttons(live: &[LiveAgent]) -> Vec<HeadButton> {
    let n = live.iter().filter(|a| a.needs).count();
    let next = (n > 0).then_some(HeadButton::Next(n));
    let rest = [
        HeadButton::Ask,
        HeadButton::Add,
        HeadButton::More,
        HeadButton::Minimize,
    ];
    next.into_iter().chain(rest).collect()
}

/// How wide a head button is.
pub(in crate::areas::fleet) fn head_button_width(ui: &Ui, b: HeadButton) -> f32 {
    let l = look(ui.ctx());
    match b {
        HeadButton::Next(n) => {
            let part = &l.fleet_next;
            (text_width(ui, part.text, &next_words(n)) + part.margin().sum().x).ceil()
        }
        HeadButton::Ask => actions::ask_width(ui),
        HeadButton::Add => crate::areas::fleet::spawn::add_width(ui),
        HeadButton::More => {
            (text_width(ui, MORE, "More") + 14.0 + l.button.margin().sum().x).ceil()
        }
        HeadButton::Minimize => l.dock_button.size.x,
    }
}

/// Draws a head button. Esc minimizes when no menu or field took it first.
pub(in crate::areas::fleet) fn head_button(
    ui: &mut Ui,
    f: &mut Fleet,
    live: &[LiveAgent],
    button: HeadButton,
) {
    let l = look(ui.ctx());
    match button {
        HeadButton::Next(n) => {
            let words = next_words(n);
            let r = ui.add(Chip::new(&l.fleet_next, &words));
            let tip = "Next that needs you|Jumps to the next agent waiting for your approval or likely stuck: this board first, then your other boards, then Everything. Press again for the one after.";
            if tooltip(r, tip).clicked() {
                jump_next(f, live);
                // The card it brought up is outlined a moment (the actions' flash).
                if let Some(j) = &f.dock.last_jump {
                    f.acts.focus = Some((j.key.clone(), ui.input(|i| i.time)));
                }
            }
        }
        HeadButton::Ask => actions::ask_button(ui, &mut f.acts),
        HeadButton::Add => f.spawn.add_button(ui),
        HeadButton::More => more_button(ui, f),
        HeadButton::Minimize => {
            let size = l.dock_button.size;
            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, MIN_TIP));
            let painted = paint_part(ui, rect, &r, &l.dock_button, Chosen::No);
            up_arrow(&painted.painter, rect.center(), 16.0, painted.text);
            if tooltip(r.on_hover_cursor(CursorIcon::PointingHand), MIN_TIP).clicked() {
                f.dock.minimized = true;
            }
        }
    }
}

/// `upArrow`: the filled triangle of the dock's put-away button and its pill.
fn up_arrow(p: &egui::Painter, center: egui::Pos2, px: f32, ink: Color32) {
    let k = px / 24.0;
    let pt = |x: f32, y: f32| center + vec2(x - 12.0, y - 12.0) * k;
    let points = vec![pt(12.0, 8.0), pt(18.0, 15.0), pt(6.0, 15.0)];
    p.add(Shape::convex_polygon(points, ink, Stroke::NONE));
}

/// `.fleet-more-btn`: "More" and a chevron that points up while its menu is open.
fn more_button(ui: &mut Ui, f: &mut Fleet) {
    let l = look(ui.ctx());
    let part = &l.button;
    let size = vec2(head_button_width(ui, HeadButton::More), part.height());
    let (rect, more) = ui.allocate_exact_size(size, Sense::click());
    let open = f.dock.menu == Menu::More;
    more.widget_info(|| WidgetInfo::labeled(Role::Button, true, "More"));
    ui.ctx()
        .accesskit_node_builder(more.id, |n| n.set_expanded(open));
    let painted = paint_part(ui, rect, &more, part, Chosen::No);
    let g = MORE.one_line(ui.ctx(), "More", painted.text, f32::INFINITY);
    let left = pos2(
        rect.left() + part.margin().leftf(),
        rect.center().y - g.size().y / 2.0,
    );
    let mark = Rect::from_center_size(
        pos2(left.x + g.size().x + 3.0 + 5.5, rect.center().y),
        Vec2::splat(11.0),
    );
    painted.painter.galley(left, g, painted.text);
    let turn = if open { -1.0 } else { 1.0 };
    chevron(&painted.painter, mark, turn, painted.text);
    let tip = "More|Orbit view, Visualize, layouts, boards and Group by repo";
    let more = tooltip(more.on_hover_cursor(CursorIcon::PointingHand), tip);
    if more.clicked() {
        f.dock.menu = if open { Menu::None } else { Menu::More };
    }
    more_menu(ui, f, more.rect, more.id);
}

/// `.att-menu-opt`: an icon, a label, and a check when it is on.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "reads as egui's own `selected(bool)`"
)]
pub(in crate::areas::fleet) fn menu_row(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    on: bool,
) -> Response {
    let l = look(ui.ctx());
    let part = &l.row_option;
    let pad = part.margin();
    let height = part.outer_height(ROW.line_px());
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    let lit = r.hovered() || r.has_focus();
    if lit {
        ui.painter().rect_filled(rect, part.rest.radius, l.bg_2);
    }
    let ink = if lit { l.txt } else { part.rest.text };
    let mid = rect.center().y;
    let mut x = rect.left() + pad.leftf();
    if !icon.is_empty() {
        let at = Rect::from_center_size(pos2(x + 7.5, mid), Vec2::splat(15.0));
        paint_icon(ui.painter(), at, icon, l.accent_2);
        x += 15.0 + part.gap;
    }
    let mut right = rect.right() - pad.rightf();
    if on {
        let key = Rect::from_center_size(pos2(right - 9.0, mid), vec2(18.0, 18.0));
        ui.painter().rect(
            key,
            4.0,
            l.bg_2,
            Stroke::new(1.0, l.line),
            StrokeKind::Inside,
        );
        let at = Rect::from_center_size(key.center(), Vec2::splat(11.0));
        paint_icon(ui.painter(), at, "check", l.txt_3);
        right = key.left() - part.gap;
    }
    let label_g = part
        .text
        .one_line(ui.ctx(), label, ink, (right - x).max(0.0));
    ui.painter()
        .galley(pos2(x, mid - label_g.size().y / 2.0), label_g, ink);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// Tells the box audit that the rows drawn in `ui` stand [`MENU_GAP`] apart, as `.att-menu` sets them.
fn close_rows(ui: &Ui) {
    lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), MENU_GAP);
}

/// A line between groups of [`menu_row`]s.
fn menu_line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    let at = Rect::from_center_size(r.center(), vec2(r.width(), 1.0));
    hairline(ui.painter(), at, look(ui.ctx()).line_soft);
}

/// Between two rows of a menu.
const MENU_GAP: f32 = 2.0;

/// `LAYOUT_ICONS`.
fn layout_icon(l: BoardLayout) -> &'static str {
    match l {
        BoardLayout::Side => "layoutSide",
        BoardLayout::Grid4 => "layoutGrid4",
        BoardLayout::Focus => "layoutFocus",
        BoardLayout::Free => "layoutFree",
    }
}

/// The More menu (`moreMenuItems`): views, layouts, Group by repo and New board; under them what the
/// old app opens from the Orbit, the Jobs tile and the rail.
fn more_menu(ui: &Ui, f: &mut Fleet, anchor: Rect, opener: Id) {
    let mode = board_layout_of(f.boards.as_ref(), &f.current).layout;
    let mut open = f.dock.menu == Menu::More;
    let mut done = false;
    // `.popover.att-menu-pop`.
    let pop = Popover::new("fleet-more").width(236.0).padding(6);
    pop.show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = MENU_GAP;
        done |= actions::more_items(ui, &mut f.acts);
        let d = &mut f.dock;
        let item = |ui: &mut Ui, icon: &str, label: &str, on: bool, tip: &str| {
            tooltip(menu_row(ui, icon, label, on), &format!("{label}|{tip}")).clicked()
        };
        for l in BOARD_LAYOUTS {
            let label = if l == BoardLayout::Free { "Free layout" } else { l.label() };
            if item(ui, layout_icon(l), label, l == mode, layout_tip(l)) {
                d.act(Action::Layout(l, None));
                done = true;
            }
        }
        if item(ui, "git", "Group by repo", d.by_repo, "Section the cards by the codebase each agent works on. Your named groups come back when this is off.") {
            d.by_repo = !d.by_repo;
            done = true;
        }
        if item(ui, "plus", "New board", false, "A named set of agents with its own layout. Board tabs appear once you have one.") {
            d.act(Action::Create(After::ShowAndRename));
            done = true;
        }
        menu_line(ui);
        done |= f.automations.menu_item(ui, opener);
        done |= f.jobs.menu_item(ui, opener);
        let tip = "Agent Builder|Build a reusable agent workflow, schedule an Agent, run and share it";
        if tooltip(menu_row(ui, "spark", "Agent Builder", false), tip).clicked() {
            f.builder_asked = true;
            done = true;
        }
        close_rows(ui);
    });
    if (done || !open) && f.dock.menu == Menu::More {
        f.dock.menu = Menu::None;
    }
}

/// `.fleet-board-dot`: an agent there needs you. `r` is its radius.
fn dot(ui: &mut Ui, center: egui::Pos2, r: f32, tip: &str) {
    let l = look(ui.ctx());
    let rect = Rect::from_center_size(center, Vec2::splat(2.0 * r));
    let resp = ui.interact(rect, ui.scope_id().with(("dot", tip)), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, tip));
    let p = ui.painter();
    p.circle_filled(center, r + 2.0, alpha(l.red, 0.25));
    p.circle_filled(center, r, l.red);
    resp.on_hover_text(tip);
}

/// The boards handle and tab row (`paintTabs`, `paintBoardsOpen`, `paintNeeds`). Neither shows
/// with no boards.
pub(in crate::areas::fleet) fn tabs(ui: &mut Ui, f: &mut Fleet, live: &[LiveAgent]) {
    let Some(view) = f.boards.clone() else { return };
    if view.boards.is_empty() {
        return;
    }
    let cur = find_board(Some(&view), &f.current)
        .map_or(EVERYTHING, |b| b.id.as_str())
        .to_owned();
    if !f.dock.boards_shut {
        tab_row(ui, f, &view, live);
    }
    let elsewhere = std::iter::once(None)
        .chain(view.boards.iter().map(Some))
        .any(|b| b.map_or(EVERYTHING, |b| b.id.as_str()) != cur && board_has_needs(b, live));
    let shown = find_board(Some(&view), &cur).map_or("Everything", |b| b.name.as_str());
    boards_handle(ui, f, shown, elsewhere);
}

/// `.fleet-boards-handle`: a 12 px strip with a small arrow that slides the tab row open.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn boards_handle(ui: &mut Ui, f: &mut Fleet, shown: &str, elsewhere: bool) {
    let l = look(ui.ctx());
    let open = !f.dock.boards_shut;
    let name = if open { "Hide boards" } else { "Show boards" };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::click());
    let tip = format!(
        "{name}|Showing {shown}.{}",
        if elsewhere {
            " An agent on another board needs you."
        } else {
            ""
        }
    );
    r.widget_info(|| WidgetInfo::labeled(Role::DisclosureTriangle, true, name));
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_expanded(open));
    let lit = r.hovered() || r.has_focus();
    let (fill, ink) = if lit {
        (l.bg_2, l.txt)
    } else {
        (l.bg_1, l.txt_4)
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let edge = rect.with_min_y(rect.bottom() - 1.0);
    hairline(ui.painter(), edge, l.line_soft);
    let mut x = rect.center().x;
    if elsewhere {
        x -= 5.0;
        dot(
            ui,
            pos2(x + 12.0, rect.center().y),
            2.5,
            "An agent on another board needs you",
        );
    }
    let mark = Rect::from_center_size(pos2(x, rect.center().y - 0.5), Vec2::splat(9.0));
    chevron(ui.painter(), mark, if open { -1.0 } else { 1.0 }, ink);
    if tooltip(r.on_hover_cursor(CursorIcon::PointingHand), &tip).clicked() {
        f.dock.boards_shut = open;
    }
}

/// `.fleet-boards { gap }`.
const TAB_GAP: f32 = 4.0;

/// `.fleet-boards`: Everything, each board with its menu button, + Board. It scrolls sideways.
fn tab_row(
    ui: &mut Ui,
    f: &mut Fleet,
    view: &crate::areas::fleet::model::boards::BoardsView,
    live: &[LiveAgent],
) {
    let l = look(ui.ctx());
    let part = &l.boards;
    let height = part.outer_height(l.board_tab.size.y);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height + 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, l.bg_1);
    let edge = rect.with_min_y(rect.bottom() - 1.0);
    hairline(ui.painter(), edge, l.line_soft);
    let room = rect.with_max_y(edge.top()) - part.margin();
    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("fleet-boards")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = TAB_GAP;
                    tab_items(ui, f, view, live);
                });
                lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), TAB_GAP);
            });
    });
    ui.advance_cursor_after_rect(rect);
}

fn tab_items(
    ui: &mut Ui,
    f: &mut Fleet,
    view: &crate::areas::fleet::model::boards::BoardsView,
    live: &[LiveAgent],
) {
    let l = look(ui.ctx());
    tab(ui, f, (EVERYTHING, "Everything"), None, live);
    for (i, b) in view.boards.iter().enumerate() {
        if let Some(rn) = f.dock.renaming.clone().filter(|r| r.id == b.id) {
            rename_field(ui, f, view, rn, b.name.as_str());
            continue;
        }
        let r = tab(ui, f, (&b.id, &b.name), Some(b), live);
        if r.double_clicked() {
            f.dock.renaming = Some(Rename {
                id: b.id.clone(),
                buf: b.name.clone(),
                focus: true,
            });
        }
        let name = format!("Board options: {}", b.name);
        let btn = IconBtn {
            part: &l.board_more,
            icon: ("more", 11.0),
            name: &name,
            tip: "Board options|Rename, move or delete this board",
            ink: None,
        };
        let more = btn.show(ui);
        if more.clicked() {
            f.dock.menu = Menu::Board(b.id.clone());
        }
        board_menu(ui, f, (&b.id, &b.name), i, view.boards.len(), more.rect);
    }
    let full = view.boards.len() >= BOARDS_MAX;
    let add = ui.add_enabled_ui(!full, board_add).inner;
    if full {
        add.on_disabled_hover_text(format!(
            "Board limit reached|You have {BOARDS_MAX} boards, the most there can be. Delete one to make another."
        ));
    } else if tooltip(add, "New board|Make a new board, then add agents to it").clicked() {
        f.dock.act(Action::Create(After::ShowAndRename));
    }
}

/// `.fleet-board-add`: a plus and "Board" in a dashed box.
fn board_add(ui: &mut Ui) -> Response {
    let l = look(ui.ctx());
    let part = &l.board_add;
    let pad = part.margin();
    let w = (text_width(ui, part.text, "Board") + 11.0 + part.gap + pad.sum().x).ceil();
    let (rect, r) = ui.allocate_exact_size(vec2(w, part.height()), Sense::click());
    let on = ui.is_enabled();
    r.widget_info(|| WidgetInfo::labeled(Role::Button, on, "+ Board"));
    let lit = r.hovered() || r.has_focus();
    let (ink, edge) = if lit {
        (l.txt, l.accent)
    } else {
        (l.txt_3, l.line)
    };
    dashed(ui.painter(), rect, part.rest.radius, Stroke::new(1.0, edge));
    let mid = rect.center().y;
    let x = rect.left() + pad.leftf();
    let plus = Rect::from_center_size(pos2(x + 5.5, mid), Vec2::splat(11.0));
    paint_icon(ui.painter(), plus, "plus", ink);
    let label_g = part.text.one_line(ui.ctx(), "Board", ink, f32::INFINITY);
    let at = pos2(x + 11.0 + part.gap, mid - label_g.size().y / 2.0);
    ui.painter().galley(at, label_g, ink);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A dashed rounded border inside `rect`.
fn dashed(p: &egui::Painter, rect: Rect, radius: f32, stroke: Stroke) {
    let mut path = Vec::new();
    let rect = egui::epaint::RoundedRect::new(rect.shrink(0.5), radius);
    egui::epaint::tessellator::path::rounded_rectangle(&mut path, rect);
    path.extend(path.first().copied());
    p.extend(Shape::dashed_line(&path, stroke, 3.0, 3.0));
}

/// `.fleet-board-tab`.
fn tab(
    ui: &mut Ui,
    f: &mut Fleet,
    (id, name): (&str, &str),
    board: Option<&crate::areas::fleet::model::boards::Board>,
    live: &[LiveAgent],
) -> Response {
    const DOT: f32 = 7.0;
    let part = &look(ui.ctx()).board_tab;
    let on = f.current == id;
    // `paintNeeds`: a tab's dot shows whenever an agent it shows needs you.
    let needs = board_has_needs(board, live);
    let pad = part.margin();
    let tail = if needs { part.gap + DOT } else { 0.0 };
    let w = (text_width(ui, part.text, name) + tail + pad.sum().x)
        .ceil()
        .min(TAB_MAX_W);
    let (rect, r) = ui.allocate_exact_size(vec2(w, part.height()), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let painted = paint_part(ui, rect, &r, part, on.into());
    let room = rect.width() - pad.sum().x - tail;
    let name_g = part.text.one_line(ui.ctx(), name, painted.text, room);
    let at = pos2(
        rect.left() + pad.leftf(),
        rect.center().y - name_g.size().y / 2.0,
    );
    painted.painter.galley(at, name_g, painted.text);
    if needs {
        let dot_at = pos2(rect.right() - pad.rightf() - DOT / 2.0, rect.center().y);
        ui.push_id(id, |ui| {
            dot(ui, dot_at, DOT / 2.0, "An agent here needs you");
        });
    }
    let r = tooltip(
        r.on_hover_cursor(CursorIcon::PointingHand),
        if id == EVERYTHING {
            EVERYTHING_TIP
        } else {
            "Double-click to rename"
        },
    );
    if r.clicked() && f.current != id {
        id.clone_into(&mut f.current);
    }
    r
}

/// `startRename`: Enter or leaving the field saves, Esc keeps the old name; a refused name says
/// why in a toast.
fn rename_field(
    ui: &mut Ui,
    f: &mut Fleet,
    view: &crate::areas::fleet::model::boards::BoardsView,
    mut rn: Rename,
    old: &str,
) {
    let l = look(ui.ctx());
    let mut r = boxed_line(
        ui,
        &l.board_rename,
        150.0,
        TextEdit::singleline(&mut rn.buf)
            .char_limit(BOARD_NAME_MAX)
            .id(Id::unique(("fleet-board-rename", &rn.id))),
    );
    clipboard_menu(&mut r, &mut rn.buf);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label("Board name"));
    if std::mem::take(&mut rn.focus) {
        r.request_focus();
    }
    // Esc keeps the old name and never minimizes the dock.
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        f.dock.renaming = None;
        return;
    }
    if !r.lost_focus() {
        f.dock.renaming = Some(rn);
        return;
    }
    f.dock.renaming = None;
    let name = rn.buf.trim();
    if name == old {
        return;
    }
    match board_name_problem(Some(view), name, Some(&rn.id)) {
        Some(why) => f.dock.act(Action::Refused("Board not renamed", why)),
        None => f.dock.act(Action::Rename(rn.id.clone(), name.to_owned())),
    }
}

/// A one-line text field in `part`'s box, `width` wide.
pub(in crate::areas::fleet) fn boxed_line(
    ui: &mut Ui,
    part: &Part,
    width: f32,
    edit: TextEdit<'_>,
) -> Response {
    let slot = ui.painter().add(Shape::Noop);
    let m = part.margin();
    let r = ui.add(
        edit.frame(egui::Frame::NONE.inner_margin(m))
            .font(FontId::proportional(part.text.size))
            .text_color(part.rest.text)
            .align(egui::Align2::LEFT_CENTER)
            .min_size(vec2(width, part.height()))
            .desired_width(width - m.sum().x),
    );
    let face = if r.has_focus() {
        &part.focus
    } else {
        &part.rest
    };
    set_face(ui, slot, r.rect, face);
    r
}

/// `openBoardMenu` and `confirmDelete`.
fn board_menu(
    ui: &Ui,
    f: &mut Fleet,
    (id, name): (&str, &str),
    at: usize,
    count: usize,
    anchor: Rect,
) {
    let d = &mut f.dock;
    let mut open = d.menu == Menu::Board(id.to_owned());
    let mut next = None;
    let menu = Popover::new(("fleet-board-menu", id))
        .width(172.0)
        .padding(4);
    menu.show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let pick = |ui: &mut Ui, label: &str, on: bool| plain_row(ui, label, on).clicked();
        if pick(ui, "Rename", true) {
            d.renaming = Some(Rename {
                id: id.to_owned(),
                buf: name.to_owned(),
                focus: true,
            });
            next = Some(Menu::None);
        }
        if pick(ui, "Move left", at > 0) {
            d.act(Action::Move(id.to_owned(), at - 1));
            next = Some(Menu::None);
        }
        if pick(ui, "Move right", at + 1 < count) {
            d.act(Action::Move(id.to_owned(), at + 1));
            next = Some(Menu::None);
        }
        if pick(ui, "Delete", true) {
            next = Some(Menu::Confirm(id.to_owned()));
        }
    });
    let mut confirm = d.menu == Menu::Confirm(id.to_owned());
    let ask = Popover::new(("fleet-board-del", id))
        .width(292.0)
        .padding(6);
    ask.show(ui.ctx(), anchor, &mut confirm, |ui| {
        let l = look(ui.ctx());
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        let q = format!("Delete the board {name}? Its agents keep running; only the board goes.");
        SMALL.line(1.45).label(ui, &q, l.txt_2);
        ui.horizontal(|ui| {
            let kind = ButtonKind::Danger;
            let icon = ("close", 11.0);
            let used = mini_width(ui, "Delete board", icon, kind)
                + mini_width(ui, "Keep it", ("", 0.0), ButtonKind::Default)
                + 6.0;
            ui.add_space((ui.available_width() - used - 6.0).max(0.0));
            if mini(ui, "Delete board", icon, kind, "Delete board").clicked() {
                d.act(Action::Remove(id.to_owned()));
                next = Some(Menu::None);
            }
            if ui.add(Button::new("Keep it")).clicked() {
                next = Some(Menu::None);
            }
        });
    });
    let mine = matches!(&d.menu, Menu::Board(b) | Menu::Confirm(b) if b == id);
    if let Some(m) = next {
        d.menu = m;
    } else if mine && !open && !confirm {
        d.menu = Menu::None;
    }
}

/// `.ctx-it`: a row of a small menu.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "reads as egui's own `add_enabled`"
)]
fn plain_row(ui: &mut Ui, label: &str, on: bool) -> Response {
    let part = &look(ui.ctx()).menu_item;
    ui.add_enabled_ui(on, |ui| {
        let m = part.margin();
        let size = vec2(ui.available_width(), part.height());
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        // A menu item, so the rows may touch as the CSS has them.
        r.widget_info(|| WidgetInfo::labeled(Role::MenuItem, on, label));
        let painted = paint_part(ui, rect, &r, part, Chosen::No);
        let inner = rect - m;
        let g = part
            .text
            .one_line(ui.ctx(), label, painted.text, inner.width());
        let at = pos2(inner.left(), inner.center().y - g.size().y / 2.0);
        painted.painter.galley(at, g, painted.text);
        r.on_hover_cursor(CursorIcon::PointingHand)
    })
    .inner
}

/// One section of the grid: a named group or repo heading (or none), its lanes, and whether it is
/// folded away.
struct Section<'a> {
    head: Option<String>,
    named_group: bool,
    lanes: Vec<&'a Lane>,
    collapsed: bool,
}

fn sections<'a>(d: &Dock, lanes: &[&'a Lane]) -> Vec<Section<'a>> {
    let find = |id: &str| lanes.iter().copied().find(|l| l.id == id);
    if d.by_repo {
        // `repoSections`: one section per repo KEY (two repos may share a name), sorted by name
        // ignoring case, then key.
        let mut out: Vec<(&str, Section<'a>)> = Vec::new();
        for l in lanes {
            match out.iter_mut().find(|(k, _)| *k == l.repo_key) {
                Some((_, s)) => s.lanes.push(l),
                None => out.push((
                    &l.repo_key,
                    Section {
                        head: Some(l.chip.clone()),
                        named_group: false,
                        lanes: vec![l],
                        collapsed: false,
                    },
                )),
            }
        }
        out.sort_by_cached_key(|(k, s)| {
            (
                s.head.as_deref().unwrap_or("").to_lowercase(),
                (*k).to_owned(),
            )
        });
        return out.into_iter().map(|(_, s)| s).collect();
    }
    let order: Vec<&str> = lanes.iter().map(|l| l.id.as_str()).collect();
    group_sections(&order, &d.groups)
        .into_iter()
        .map(|s| Section {
            collapsed: s.group.as_deref().is_some_and(|g| d.groups.is_collapsed(g)),
            named_group: s.group.is_some(),
            head: s.group,
            lanes: s.ids.iter().filter_map(|id| find(id)).collect(),
        })
        .collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "px, well inside f32"
)]
fn px(v: f64) -> f32 {
    v as f32
}

/// `.fleet-body { padding }`, which its scroll area draws around the cards.
pub(in crate::areas::fleet) const BODY_PAD: f32 = 10.0;

/// The board in Focus one, over a body `body_w` wide with `left` px below what is drawn above it.
fn focus_board(
    ui: &mut Ui,
    d: &mut Dock,
    lay: &LayoutState,
    lanes: &[&Lane],
    secs: &[Section<'_>],
    (body_w, left): (f64, f32),
    paint: &mut Paint<'_>,
) {
    let ids: Vec<String> = secs
        .iter()
        .filter(|s| !s.collapsed)
        .flat_map(|s| s.lanes.iter().map(|l| l.id.clone()))
        .collect();
    // The headings of folded groups sit in the strip, as in Electron, so they never take
    // height from the large card.
    let folded: Vec<&Section<'_>> = secs.iter().filter(|s| s.collapsed).collect();
    match focus_plan(&ids, lay.focus.as_deref(), body_w, f64::from(left.max(0.0))) {
        Some(plan) => focus(ui, d, lanes, &plan, &folded, paint),
        None => {
            for s in folded {
                divider(ui, d, s);
            }
        }
    }
    // A grip drag on the large card ends here too; it never reorders a later layout.
    finish_drag(ui, d, &[]);
}

/// The cards of the board shown, sectioned by group (or repo) and laid out in its preset
/// (`applyOrder`, `applySizes`). `lanes` are the board's lanes; their order is the dock's.
pub(in crate::areas::fleet) fn body(
    ui: &mut Ui,
    d: &mut Dock,
    lay: &LayoutState,
    lanes: &[&Lane],
    paint: &mut Paint<'_>,
) {
    let mut lanes = lanes.to_vec();
    lanes.sort_by_key(|l| {
        d.layout
            .order
            .iter()
            .position(|x| *x == l.id)
            .unwrap_or(usize::MAX)
    });
    let secs = sections(d, &lanes);
    let body_w = f64::from(ui.available_width());
    let heads = secs.iter().filter(|s| s.head.is_some()).count();
    // What is left of the viewport below anything drawn above (the New agent form), as `measureFit`.
    let left = ui.clip_rect().bottom() - BODY_PAD - ui.cursor().top();
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a handful of dividers"
    )]
    let body_h = f64::from((left - DIVIDER_H * heads as f32).max(0.0));
    // Anchors are re-recorded by every card drawn this frame; gone lanes drop out.
    d.card_anchor.clear();
    d.shown = lanes.len();
    ui.spacing_mut().item_spacing.y = px(CARD_GAP);
    let mut rects: Vec<(String, Rect)> = Vec::new();
    if lay.layout == BoardLayout::Focus {
        focus_board(ui, d, lay, &lanes, &secs, (body_w, left), paint);
        return;
    }
    let shown: Vec<Vec<String>> = secs
        .iter()
        .filter(|s| !s.collapsed)
        .map(|s| s.lanes.iter().map(|l| l.id.clone()).collect())
        .collect();
    let plan = match lay.layout {
        BoardLayout::Side => layout::autofit_plan(&shown, body_w, body_h, &d.layout.fit),
        BoardLayout::Grid4 => layout::grid_four_plan(&shown, body_w, body_h),
        _ => None,
    };
    for s in &secs {
        if s.head.is_some() {
            divider(ui, d, s);
        }
        if s.collapsed {
            continue;
        }
        let rows: Vec<Vec<(&Lane, f64, f64)>> = match &plan {
            Some(plan) => plan
                .rows
                .iter()
                .filter(|r| s.lanes.iter().any(|l| l.id == r[0]))
                .map(|r| {
                    r.iter()
                        .filter_map(|id| {
                            let (cw, ch, _) = plan.cell(id)?;
                            Some((*s.lanes.iter().find(|l| l.id == *id)?, cw, ch))
                        })
                        .collect()
                })
                .collect(),
            None => free_rows(d, &s.lanes, body_w),
        };
        for row in rows {
            // Cards in a row line up (`lane_layout.ts`): the tallest card's top part, measured
            // last pass, pads the others so every compose bar sits at the same height.
            let key = ui
                .scope_id()
                .with(("fleet-row-top", &row[0].0.id, row.len()));
            let target = ui.ctx().data(|m| m.get_temp::<f32>(key)).unwrap_or(0.0);
            let mut tallest = 0.0_f32;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = px(CARD_GAP);
                for (lane, cw, ch) in row.iter().copied() {
                    let (r, top) = card_at(
                        ui,
                        d,
                        lane,
                        Place {
                            w: px(cw),
                            h: px(ch),
                            fit: plan.is_some(),
                            head_only: false,
                            target,
                        },
                        paint,
                    );
                    tallest = tallest.max(top);
                    rects.push((lane.id.clone(), r.rect));
                    edges(ui, d, lane, r.rect, lay.layout, plan.as_ref(), body_w);
                }
            });
            if (tallest - target).abs() > 0.5 {
                ui.ctx().data_mut(|m| m.insert_temp(key, tallest));
                settle(ui, "fleet row height");
            }
        }
    }
    finish_drag(ui, d, &rects);
}

/// Re-runs this frame with a measurement that changed, unless the frame carries a pointer press
/// or release: egui 0.38 hands input to the first pass only, so a discard there would swallow the
/// click. Such a frame repaints instead and settles on the next one.
pub(in crate::areas::fleet) fn settle(ui: &Ui, reason: &'static str) {
    if ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) {
        ui.ctx().request_repaint();
    } else {
        ui.ctx().request_discard(reason);
    }
}

/// Free layout: each card at its own size (or the default tile width), wrapped into rows.
fn free_rows<'a>(d: &Dock, lanes: &[&'a Lane], w: f64) -> Vec<Vec<(&'a Lane, f64, f64)>> {
    let mut rows: Vec<Vec<(&'a Lane, f64, f64)>> = Vec::new();
    let mut used = 0.0;
    for l in lanes {
        let s = d.layout.size.get(&l.id).map_or(
            CardSize {
                w: default_card_w(w),
                h: CARD_MIN_H,
            },
            |s| layout::clamp_size(*s, w),
        );
        match rows.last_mut() {
            Some(row) if used + CARD_GAP + s.w <= w => {
                row.push((l, s.w, s.h));
                used += CARD_GAP + s.w;
            }
            _ => {
                rows.push(vec![(l, s.w, s.h)]);
                used = s.w;
            }
        }
    }
    rows
}

fn card_at(
    ui: &mut Ui,
    d: &mut Dock,
    lane: &Lane,
    place: Place,
    paint: &mut Paint<'_>,
) -> (Response, f32) {
    let group = d.groups.group_of(&lane.id).map(str::to_owned);
    let out = ui.push_id(("fleet-lane", &lane.id), |ui| {
        let mut draw = |ui: &mut Ui, part: HeadPart, rect: Rect| head_part(ui, d, lane, part, rect);
        let mut extras = HeadExtras {
            grip: !place.head_only,
            group,
            draw: &mut draw,
        };
        paint(ui, lane, place, &mut extras)
    });
    let r = out.response;
    if d.scroll_to.as_deref() == Some(lane.id.as_str()) {
        r.scroll_to_me(None);
        d.scroll_to = None;
    }
    (r, out.inner)
}

/// `.fleet-grp-chip { max-width }`.
const GROUP_MAX: f32 = 96.0;
const GROUP_ICON: f32 = 10.0;

/// How wide the group chip is: its glyph, and the group's name when it has one.
pub(in crate::areas::fleet) fn group_width(ui: &Ui, group: Option<&str>) -> f32 {
    let part = &look(ui.ctx()).lane_group;
    let words = group.map_or(0.0, |g| text_width(ui, part.text, g) + part.gap);
    (words + GROUP_ICON + part.margin().sum().x)
        .ceil()
        .min(GROUP_MAX)
}

/// Draws the card's grip, group chip or Boards button (`fleet-grip`, `fleet-grp-chip`,
/// `data-fleet-card-boards`) in `rect`.
fn head_part(ui: &mut Ui, d: &mut Dock, lane: &Lane, part: HeadPart, rect: Rect) {
    let l = look(ui.ctx());
    match part {
        HeadPart::Grip => grip(ui, d, lane, rect),
        HeadPart::Group => {
            let name = d.groups.group_of(&lane.id).map(str::to_owned);
            let look = &l.lane_group;
            let at = Rect::from_center_size(rect.center(), vec2(rect.width(), look.height()));
            let chip = ui.allocate_rect(at, Sense::click());
            chip.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Group"));
            let painted = paint_part(ui, at, &chip, look, name.is_some().into());
            let x = at.left() + look.margin().leftf();
            let icon = Rect::from_center_size(
                pos2(x + GROUP_ICON / 2.0, at.center().y),
                Vec2::splat(GROUP_ICON),
            );
            paint_icon(&painted.painter, icon, "graph", painted.text);
            if let Some(n) = &name {
                let left = icon.right() + look.gap;
                let room = at.right() - look.margin().rightf() - left;
                let g = look.text.one_line(ui.ctx(), n, painted.text, room);
                let at = pos2(left, at.center().y - g.size().y / 2.0);
                painted.painter.galley(at, g, painted.text);
            }
            let tip = "Group|File this agent under a named group on the grid. Presentation only: the agent's work is untouched.";
            let chip = tooltip(chip.on_hover_cursor(CursorIcon::PointingHand), tip);
            if chip.clicked() {
                d.menu = Menu::Group(lane.id.clone(), String::new());
            }
            group_menu(ui, d, lane, chip.rect);
        }
        HeadPart::Boards => {
            let boards = IconBtn {
                part: &l.lane_button,
                icon: ("layout", 12.0),
                name: "Boards for this agent",
                tip: "Boards|Add this agent to a board, or take it off the board shown. The agent keeps running either way.",
                ink: None,
            }
            .show(ui);
            if boards.clicked() {
                d.menu = Menu::CardBoards(lane.id.clone());
            }
            d.card_anchor.insert(lane.id.clone(), boards.rect);
        }
    }
}

/// `.fleet-grip`: a texture of dots. It takes a drag while there is another card to pass.
fn grip(ui: &mut Ui, d: &mut Dock, lane: &Lane, rect: Rect) {
    let l = look(ui.ctx());
    let at = Rect::from_center_size(rect.center(), vec2(10.0, 16.0));
    let mut ink = l.txt_4;
    if d.shown > 1 {
        let grip = ui
            .allocate_rect(at, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        grip.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Drag to reorder"));
        if grip.hovered() || grip.has_focus() {
            ink = l.txt_2;
        }
        if grip.drag_started() {
            d.drag = Some(Drag::Reorder(lane.id.clone()));
        }
    }
    // `radial-gradient(circle, currentColor .9px, transparent 1.4px)`, 4 px apart.
    let p = ui.painter().with_clip_rect(at.intersect(ui.clip_rect()));
    for x in [2.0, 6.0, 10.0] {
        for y in [2.0, 6.0, 10.0, 14.0] {
            p.circle_filled(at.min + vec2(x, y), 1.1, ink);
        }
    }
}

/// `openGroupMenu`: No group, each group, and a New group field with Create.
fn group_menu(ui: &Ui, d: &mut Dock, lane: &Lane, anchor: Rect) {
    let Menu::Group(id, mut buf) = d.menu.clone() else {
        return;
    };
    if id != lane.id {
        return;
    }
    let cur = d.groups.group_of(&id).map(str::to_owned);
    let mut open = true;
    let mut done = false;
    let pop = Popover::new(("fleet-grp-menu", &id))
        .width(230.0)
        .padding(6);
    pop.show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = MENU_GAP;
        if menu_row(ui, "close", "No group", cur.is_none()).clicked() {
            d.groups = assign_lane(&d.groups, &id, None);
            done = true;
        }
        for g in d.groups.groups.clone() {
            if menu_row(ui, "graph", &g, cur.as_deref() == Some(g.as_str())).clicked() {
                d.groups = assign_lane(&d.groups, &id, Some(&g));
                done = true;
            }
        }
        close_rows(ui);
        menu_line(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let plus = ("plus", 11.0);
            let w = mini_width(ui, "Create", plus, ButtonKind::Default);
            let l = look(ui.ctx());
            let hint =
                l.spawn_input
                    .text
                    .job(ui.ctx(), "New group\u{2026}", l.txt_4, f32::INFINITY);
            let room = ui.available_width() - w - 6.0;
            let new = field_id(ui, "New group");
            let mut field = boxed_line(
                ui,
                &l.spawn_input,
                room,
                TextEdit::singleline(&mut buf)
                    .id(new)
                    .hint_text(hint)
                    .char_limit(40),
            );
            clipboard_menu(&mut field, &mut buf);
            ui.ctx()
                .accesskit_node_builder(field.id, |n| n.set_label("New group"));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let create = mini(ui, "Create", plus, ButtonKind::Default, "+ Create");
            if create.clicked() || enter {
                // A blank name creates nothing and keeps the menu open.
                if let (next, Some(n)) = create_group(&d.groups, &buf) {
                    d.groups = assign_lane(&next, &id, Some(&n));
                    done = true;
                }
            }
        });
    });
    d.menu = if open && !done {
        Menu::Group(id, buf)
    } else {
        Menu::None
    };
}

/// `openCardBoardsMenu`: add to any board the agent is not on (or a new one), or take it off the
/// board shown. Drawn after the cards, from the anchor the card recorded.
pub(in crate::areas::fleet) fn overlays(ui: &Ui, f: &mut Fleet) {
    card_boards_menu(ui, f);
    // Esc minimizes (agents keep running) once every menu and field had its turn at it; an
    // open Jobs sheet or automations panel (drawn after the grid) closes on it instead.
    let modal = f.jobs.is_open() || f.automations.is_open();
    let typing = std::mem::replace(&mut f.dock.typing, ui.ctx().text_edit_focused());
    if !modal && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) && !typing {
        f.dock.minimized = true;
    }
}

fn card_boards_menu(ui: &Ui, f: &mut Fleet) {
    let Menu::CardBoards(key) = f.dock.menu.clone() else {
        return;
    };
    let Some(anchor) = f.dock.card_anchor.get(&key).copied() else {
        f.dock.menu = Menu::None;
        return;
    };
    let list = f
        .boards
        .as_ref()
        .map(|v| v.boards.clone())
        .unwrap_or_default();
    let shown = find_board(f.boards.as_ref(), &f.current).cloned();
    let d = &mut f.dock;
    let mut open = true;
    let mut done = false;
    let pop = Popover::new("fleet-card-boards").width(230.0).padding(4);
    pop.show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut any = false;
        let item = |ui: &mut Ui, label: &str, on: bool, any: &mut bool| {
            *any = true;
            plain_row(ui, label, on).clicked()
        };
        for b in list.iter().filter(|b| !b.agents.contains(&key)) {
            let room = b.agents.len() < BOARD_AGENTS_MAX;
            let label = if room {
                format!("Add to board: {}", b.name)
            } else {
                format!("Board full: {}", b.name)
            };
            if item(ui, &label, room, &mut any) {
                d.act(Action::Agents {
                    id: b.id.clone(),
                    add: vec![key.clone()],
                    drop: Vec::new(),
                    fail: "The agent was not added to the board",
                });
                done = true;
            }
        }
        if list.len() < BOARDS_MAX && item(ui, "Add to a new board", true, &mut any) {
            d.act(Action::Create(After::AddAgent(key.clone())));
            done = true;
        }
        if let Some(b) = shown.as_ref().filter(|b| b.agents.contains(&key))
            && item(ui, "Remove from this board", true, &mut any)
        {
            d.act(Action::Agents {
                id: b.id.clone(),
                add: Vec::new(),
                drop: vec![key.clone()],
                fail: "The agent was not taken off the board",
            });
            done = true;
        }
        if !any {
            item(ui, "Already on every board", false, &mut any);
        }
    });
    if !open || done {
        d.menu = Menu::None;
    }
}

/// `.fleet-group-head`: collapse chevron, name, count, disband. A repo heading has only the chip in its
/// color and the count.
fn divider(ui: &mut Ui, d: &mut Dock, s: &Section<'_>) {
    const NAME: TypeStyle = MICRO.weight(700.0).spacing(1.05).upper();
    const COUNT: TypeStyle = TypeStyle::new(9.5).mono();
    const BTN: f32 = 18.0;
    let Some(name) = &s.head else { return };
    let l = look(ui.ctx());
    // Ids from the group's name, never its position: after a disband the next heading must not
    // inherit the focused button (Enter twice would disband two groups).
    ui.push_id(("fleet-group-head", name), |ui| {
        let size = vec2(ui.available_width(), DIVIDER_H - px(CARD_GAP));
        let (all, _) = ui.allocate_exact_size(size, Sense::hover());
        // `margin-top: 2px; padding: 4px 6px 3px`.
        let row = Rect::from_min_max(
            all.min + vec2(6.0, 6.0),
            pos2(all.right() - 6.0, all.bottom() - 4.0),
        );
        let edge = all.with_min_y(all.bottom() - 1.0);
        let mut line = l.line_soft;
        let mut x = row.left();
        let button = |ui: &mut Ui, x: f32, icon: &str, name: &str, tip: &str| {
            let spot = Rect::from_center_size(pos2(x + BTN / 2.0, row.center().y), Vec2::splat(BTN));
            let salt = if icon == "close" { "disband" } else { "fold" };
            at(ui, spot, salt, |ui| {
                IconBtn {
                    part: &l.group_button,
                    icon: (icon, 11.0),
                    name,
                    tip,
                    ink: None,
                }
                .show(ui)
            })
        };
        if s.named_group {
            let (icon, word) = if s.collapsed {
                ("chevron", "Expand")
            } else {
                ("chevronDown", "Collapse")
            };
            let tip = format!("{word}|The agents keep running either way; collapse only tidies the grid.");
            if button(ui, x, icon, &format!("{word} {name}"), &tip).clicked() {
                d.groups = toggle_collapsed(&d.groups, name);
            }
            x += BTN + 7.0;
        }
        let count = s.lanes.len().to_string();
        let tail = if s.named_group { BTN + 7.0 } else { 0.0 };
        let room = row.right() - x - tail - 7.0 - text_width(ui, COUNT, &count);
        if s.named_group {
            let name_w = text_width(ui, NAME, name).min(room);
            let spot = Rect::from_min_size(pos2(x, row.top()), vec2(name_w + 0.5, row.height()));
            line_in(ui, spot, NAME, name, l.txt_3);
            x += name_w + 7.0;
        } else if let Some(lane) = s.lanes.first() {
            x += crate::areas::fleet::view::repo_tag(ui, pos2(x, row.center().y), room, lane) + 7.0;
            line = crate::areas::fleet::view::repo_line(lane);
        }
        hairline(ui.painter(), edge, line);
        let spot = Rect::from_min_max(pos2(x, row.top()), row.max);
        line_in(ui, spot, COUNT, &count, l.txt_4);
        if s.named_group {
            let tip = "Disband group|Frees its agents back to the ungrouped tail. Never touches the agents themselves.";
            let off = button(ui, row.right() - BTN, "close", &format!("Disband group {name}"), tip);
            if clicked_once(&off) {
                d.groups = remove_group(&d.groups, name);
            }
        }
    });
}

/// Focus one: the large card beside (or above) a header-only strip; a strip card comes up on click.
fn focus(
    ui: &mut Ui,
    d: &mut Dock,
    lanes: &[&Lane],
    plan: &layout::FocusPlan,
    folded: &[&Section<'_>],
    paint: &mut Paint<'_>,
) {
    let Some(main) = lanes.iter().find(|l| l.id == plan.focus) else {
        return;
    };
    let strip = |ui: &mut Ui, d: &mut Dock, paint: &mut Paint<'_>| {
        for id in &plan.strip {
            let Some(l) = lanes.iter().find(|l| l.id == *id) else {
                continue;
            };
            // Registered before the card, so the buttons of its head win their presses.
            let key = Id::unique(("fleet-strip", id));
            let last: Option<Rect> = ui.data(|m| m.get_temp(key));
            let up = last.map(|r| {
                // The whole card takes the press; its first row, where the name is, carries the words
                // and the focus.
                let all = ui.interact(r, key.with("card"), Sense::CLICK);
                let row = r.with_max_y(r.bottom().min(r.top() + 38.0));
                let row = ui.interact(row, key, Sense::click());
                let words = format!("Bring up {}", l.name);
                row.widget_info(|| WidgetInfo::labeled(Role::Unknown, true, &words));
                row | all
            });
            let place = Place {
                w: px(plan.strip_w),
                h: 0.0,
                fit: false,
                head_only: true,
                target: 0.0,
            };
            let (r, _) = card_at(ui, d, l, place, paint);
            if last != Some(r.rect) {
                ui.data_mut(|m| m.insert_temp(key, r.rect));
                ui.ctx().request_repaint();
            }
            if let Some(up) = up {
                let up = up.on_hover_cursor(CursorIcon::PointingHand);
                if up.on_hover_text("Click to bring this agent up").clicked() {
                    d.act(Action::Layout(BoardLayout::Focus, Some(l.id.clone())));
                }
            }
        }
        for s in folded {
            divider(ui, d, s);
        }
    };
    let place = Place {
        w: px(plan.main_w),
        h: px(plan.main_h),
        fit: true,
        head_only: false,
        target: 0.0,
    };
    if plan.one_column {
        card_at(ui, d, main, place, paint);
        strip(ui, d, paint);
    } else {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = px(CARD_GAP);
            card_at(ui, d, main, place, paint);
            ui.vertical(|ui| strip(ui, d, paint));
        });
    }
}

/// `.fleet-card-rz::after`: a thin line, faint until the card or the edge is under the pointer.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn edge_mark(ui: &Ui, rect: Rect, east: bool, r: &Response) {
    let l = look(ui.ctx());
    let held = r.hovered() || r.dragged();
    let ink = if held {
        l.accent
    } else if ui.rect_contains_pointer(rect) {
        alpha(l.accent, 0.5)
    } else {
        alpha(l.accent, 0.175)
    };
    let (mark, cursor) = if east {
        let from = pos2(rect.right() - 3.0, rect.top() + 12.0);
        let to = pos2(rect.right() - 1.0, rect.bottom() - 12.0);
        (Rect::from_min_max(from, to), CursorIcon::ResizeHorizontal)
    } else {
        let from = pos2(rect.left() + 12.0, rect.bottom() - 3.0);
        let to = pos2(rect.right() - 12.0, rect.bottom() - 1.0);
        (Rect::from_min_max(from, to), CursorIcon::ResizeVertical)
    };
    ui.painter().rect_filled(mark, 1.0, ink);
    if held {
        ui.ctx().set_cursor_icon(cursor);
    }
}

/// Card edge handles: Free resizes the card (east, south), Side by side re-shares its row's widths
/// (east) or the rows' heights (south), and a double-click there puts every share back to equal.
fn edges(
    ui: &mut Ui,
    d: &mut Dock,
    lane: &Lane,
    rect: Rect,
    mode: BoardLayout,
    plan: Option<&layout::FitPlan>,
    body_w: f64,
) {
    if !matches!(mode, BoardLayout::Free | BoardLayout::Side) {
        return;
    }
    for east in [true, false] {
        let strip = if east {
            Rect::from_min_max(
                rect.right_top() + vec2(-3.0, 12.0),
                rect.right_bottom() + vec2(3.0, -12.0),
            )
        } else {
            Rect::from_min_max(
                rect.left_bottom() + vec2(12.0, -3.0),
                rect.right_bottom() + vec2(-12.0, 3.0),
            )
        };
        let r = ui.interact(
            strip,
            Id::unique(("fleet-edge", &lane.id, east)),
            // The pointer's alone: no Tab stop.
            Sense::CLICK | Sense::DRAG,
        );
        edge_mark(ui, rect, east, &r);
        if r.double_clicked() && mode == BoardLayout::Side {
            d.layout.fit.clear();
        }
        let row = plan.and_then(|p| p.cell(&lane.id)).map(|c| c.2);
        if r.drag_started() {
            d.drag = Some(match (mode, plan, row) {
                (BoardLayout::Side, Some(p), Some(ri)) => Drag::Share {
                    id: lane.id.clone(),
                    east,
                    start: if east {
                        p.row_w[ri].clone()
                    } else {
                        p.row_h.clone()
                    },
                },
                _ => Drag::Free {
                    id: lane.id.clone(),
                    east,
                    start: f64::from(if east { rect.width() } else { rect.height() }),
                },
            });
        }
        if !r.dragged() {
            continue;
        }
        let total = ui.input(|i| {
            i.pointer
                .interact_pos()
                .zip(i.pointer.press_origin())
                .map_or(egui::Vec2::ZERO, |(at, from)| at - from)
        });
        let delta = f64::from(if east { total.x } else { total.y });
        match d.drag.clone() {
            Some(Drag::Free { id, east, start }) if id == lane.id => {
                let cur = d.layout.size.get(&id).copied().unwrap_or(CardSize {
                    w: f64::from(rect.width()),
                    h: f64::from(rect.height()),
                });
                let next = if east {
                    CardSize {
                        w: width_from_drag(start, delta, body_w),
                        h: cur.h,
                    }
                } else {
                    CardSize {
                        w: cur.w,
                        h: height_from_drag(start, delta),
                    }
                };
                d.layout.size.insert(id, next);
            }
            Some(Drag::Share { id, east, start }) if id == lane.id => {
                if let (Some(p), Some(ri)) = (plan, row) {
                    drag_share(
                        d,
                        p,
                        ri,
                        &id,
                        if east { Edge::East } else { Edge::South },
                        &start,
                        delta,
                    );
                }
            }
            _ => {}
        }
    }
}

/// The edge a Side by side drag holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    East,
    South,
}

/// Side by side: re-shares one row's widths (`east`) or the rows' heights; siblings share the rest.
fn drag_share(
    d: &mut Dock,
    p: &layout::FitPlan,
    ri: usize,
    id: &str,
    edge: Edge,
    start: &[f64],
    delta: f64,
) {
    let (idx, min) = if edge == Edge::East {
        (
            p.rows[ri].iter().position(|x| x == id).unwrap_or(0),
            layout::CARD_MIN_W,
        )
    } else {
        (ri, CARD_MIN_H)
    };
    let next = start.get(idx).copied().unwrap_or(0.0) + delta;
    let shares = shares_of(&share_resize(start, idx, next, min));
    if edge == Edge::East {
        for (m, s) in p.rows[ri].iter().zip(shares) {
            d.layout
                .fit
                .entry(m.clone())
                .or_insert(FitWeight { fw: 1.0, fh: 1.0 })
                .fw = s;
        }
    } else {
        // A row's height share is carried by every card in it.
        for (r, s) in p.rows.iter().zip(shares) {
            for m in r {
                d.layout
                    .fit
                    .entry(m.clone())
                    .or_insert(FitWeight { fw: 1.0, fh: 1.0 })
                    .fh = s;
            }
        }
    }
}

/// Ends a released drag. A dragged grip drops its card in the slot nearest the pointer
/// (`snapSlot`); an edge drag already applied its size, and ending it lets it be written.
fn finish_drag(ui: &Ui, d: &mut Dock, rects: &[(String, Rect)]) {
    let (released, down) = ui.input(|i| (i.pointer.any_released(), i.pointer.any_down()));
    let Some(Drag::Reorder(id)) = d.drag.clone() else {
        if !down {
            d.drag = None;
        }
        return;
    };
    if !released {
        // A release this area never saw (outside the window) strands no drag.
        if !down {
            d.drag = None;
        }
        return;
    }
    d.drag = None;
    let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let cards: Vec<CardRect> = rects
        .iter()
        .map(|(_, r)| CardRect {
            x: f64::from(r.left()),
            y: f64::from(r.top()),
            w: f64::from(r.width()),
            h: f64::from(r.height()),
        })
        .collect();
    let Some(slot) = snap_slot(&cards, f64::from(pos.x), f64::from(pos.y)) else {
        return;
    };
    let Some(target) = rects.get(slot).map(|(t, _)| t) else {
        return;
    };
    let to = d.layout.order.iter().position(|x| x == target).unwrap_or(0);
    d.layout.order = layout::reorder(&d.layout.order, &id, to);
}

/// The minimized dock (`paintPill`): one colored dot and count per lane state, a 0 when no agent runs;
/// the tooltip names the lanes. Clicking it restores the dock. The shell shows it in the status bar.
pub(in crate::areas::fleet) fn pill(ui: &mut Ui, f: &mut Fleet) {
    const COUNT: TypeStyle = MICRO.weight(700.0).mono();
    let lanes: Vec<RollupLane<'_>> = f
        .last
        .as_ref()
        .map(|st| {
            st.lanes
                .iter()
                .map(|l| RollupLane::new(&l.shown, &l.name, &l.id))
                .collect()
        })
        .unwrap_or_default();
    let roll = lane_rollup(&lanes);
    let tip = if roll.lines.is_empty() {
        "No agents running".to_owned()
    } else {
        roll.lines.join(" \u{b7} ")
    };
    let pips: Vec<(String, String)> = if roll.counts.is_empty() {
        vec![("idle".to_owned(), "0".to_owned())]
    } else {
        roll.counts
            .iter()
            .map(|c| (c.status.clone(), c.count.to_string()))
            .collect()
    };
    let l = look(ui.ctx());
    let part = if roll.busy {
        &l.fleet_pill_live
    } else {
        &l.fleet_pill
    };
    let pad = part.margin();
    let widths: Vec<f32> = pips
        .iter()
        .map(|(_, n)| 10.0 + text_width(ui, COUNT, n))
        .collect();
    let inner = widths.iter().sum::<f32>() + 6.0 * px_count(widths.len().saturating_sub(1));
    let w = pad.sum().x + 12.0 + part.gap + inner + part.gap + 13.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w.ceil(), part.height()), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Restore the fleet panel"));
    let face = paint_part(ui, rect, &resp, part, roll.attention.into());
    let painter = &face.painter;
    let mid = rect.center().y;
    let mut x = rect.left() + pad.leftf();
    let bolt = Rect::from_center_size(pos2(x + 6.0, mid), Vec2::splat(12.0));
    paint_icon(painter, bolt, "bolt", l.txt);
    x += 12.0 + part.gap;
    for ((status, n), w) in pips.iter().zip(widths) {
        let (ink, _) = lane_colors(ui, status);
        let quiet = matches!(status.as_str(), "idle" | "stopped");
        let ink = if quiet { alpha(ink, 0.55) } else { ink };
        painter.circle_filled(pos2(x + 3.5, mid), 3.5, ink);
        let asks = matches!(
            status.as_str(),
            "needs-approval" | "awaiting-input" | "likely-stuck"
        );
        let words = if asks { l.txt } else { l.txt_2 };
        let count_g = COUNT.one_line(ui.ctx(), n, words, f32::INFINITY);
        painter.galley(pos2(x + 10.0, mid - count_g.size().y / 2.0), count_g, words);
        x += w + 6.0;
    }
    up_arrow(
        painter,
        pos2(rect.right() - pad.rightf() - 6.5, mid),
        13.0,
        l.accent_2,
    );
    let tip = format!("LUCID Fleet|{tip}. Click to reopen; agents keep running either way.");
    if tooltip(resp.on_hover_cursor(CursorIcon::PointingHand), &tip).clicked() {
        f.dock.minimized = false;
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a handful of lane states"
)]
fn px_count(n: usize) -> f32 {
    n as f32
}
