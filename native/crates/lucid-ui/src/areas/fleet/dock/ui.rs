// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the dock chrome: the header's Next, More and minimize buttons, the boards handle
//! and tab row with its menus, the grouped and laid-out card body, and the minimized pill.

use egui::{
    Button, Color32, CornerRadius, Frame, Id, Key, Label, Margin, Modifiers, Rect, Response,
    RichText, Sense, Stroke, TextEdit, Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{Popover, icon_button, tooltip};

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
use crate::areas::fleet::status::{RollupLane, lane_rollup};
use crate::areas::fleet::view::lane_colors;
use crate::areas::fleet::wire::Lane;

/// Draws one lane card at a size (and whether a preset fixed it), padded so its compose bar sits a target below its top, with the
/// dock's chips beside the status; returns the natural height above the compose bar.
pub(in crate::areas::fleet) type Paint<'a> =
    dyn FnMut(&mut Ui, &Lane, (f32, f32, bool), f32, &mut dyn FnMut(&mut Ui)) -> f32 + 'a;

/// `.fleet-board-tab`: `max-width: 180px`.
const TAB_MAX_W: f32 = 180.0;
/// A group divider's height, kept out of the tiles' share of the body.
const DIVIDER_H: f32 = 30.0;
const EVERYTHING_TIP: &str = "Everything|Every agent on this computer and on your remote computers. A board shows just the ones you pick.";
const MIN_TIP: &str = "Minimize (Esc, agents keep running)";

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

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

/// The header's right side: "Next that needs you (N)", Ask, More, and minimize. Esc minimizes
/// when no menu or field took it first.
pub(in crate::areas::fleet) fn header_controls(ui: &mut Ui, f: &mut Fleet, live: &[LiveAgent]) {
    let n = live.iter().filter(|a| a.needs).count();
    // Fixed ids: Next shows only while something needs you, and must not shift the ids of Ask, More
    // and minimize. Skipping its id keeps them stable without a scope, which would stop the wrap.
    if n == 0 {
        ui.skip_ahead_auto_ids(1);
    } else if ui
        .add(Button::new(format!("Next that needs you ({n})")).min_size(vec2(0.0, 24.0)))
        .clicked()
    {
        jump_next(f, live);
        // The card it brought up is outlined a moment (the actions' flash).
        if let Some(j) = &f.dock.last_jump {
            f.acts.focus = Some((j.key.clone(), ui.input(|i| i.time)));
        }
    }
    actions::ask_button(ui, &mut f.acts);
    let more = icon_button(ui, "\u{2026}", "More");
    if more.clicked() {
        f.dock.menu = if f.dock.menu == Menu::More {
            Menu::None
        } else {
            Menu::More
        };
    }
    more_menu(ui, f, more.rect);
    if icon_button(ui, "\u{2212}", MIN_TIP).clicked() {
        f.dock.minimized = true;
    }
}

/// The More menu's layout presets, Group by repo and New board (`moreMenuItems`).
fn more_menu(ui: &Ui, f: &mut Fleet, anchor: Rect) {
    let mode = board_layout_of(f.boards.as_ref(), &f.current).layout;
    let mut open = f.dock.menu == Menu::More;
    let d = &mut f.dock;
    let acts = &mut f.acts;
    Popover::new("fleet-more").show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.set_min_width(190.0);
        if actions::more_items(ui, acts) {
            d.menu = Menu::None;
        }
        ui.separator();
        let item = |ui: &mut Ui, label: &str, on: bool, tip: &str| {
            let r = ui.add(Button::selectable(on, label).min_size(vec2(180.0, 24.0)));
            tooltip(r, &format!("{label}|{tip}")).clicked()
        };
        for l in BOARD_LAYOUTS {
            let label = if l == BoardLayout::Free { "Free layout" } else { l.label() };
            if item(ui, label, l == mode, layout_tip(l)) {
                d.act(Action::Layout(l, None));
                d.menu = Menu::None;
            }
        }
        if item(ui, "Group by repo", d.by_repo, "Section the cards by the codebase each agent works on. Your named groups come back when this is off.") {
            d.by_repo = !d.by_repo;
            d.menu = Menu::None;
        }
        if item(ui, "New board", false, "A named set of agents with its own layout. Board tabs appear once you have one.") {
            d.act(Action::Create(After::ShowAndRename));
            d.menu = Menu::None;
        }
    });
    if !open && f.dock.menu == Menu::More {
        f.dock.menu = Menu::None;
    }
}

fn dot(ui: &mut Ui, p: &Palette, tip: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, c(p, "red"));
    r.on_hover_text(tip);
}

/// The boards handle and tab row (`paintTabs`, `paintBoardsOpen`, `paintNeeds`). Neither shows
/// with no boards.
pub(in crate::areas::fleet) fn tabs(ui: &mut Ui, p: &Palette, f: &mut Fleet, live: &[LiveAgent]) {
    let Some(view) = f.boards.clone() else { return };
    if view.boards.is_empty() {
        return;
    }
    let cur = find_board(Some(&view), &f.current)
        .map_or(EVERYTHING, |b| b.id.as_str())
        .to_owned();
    let elsewhere = std::iter::once(None)
        .chain(view.boards.iter().map(Some))
        .any(|b| b.map_or(EVERYTHING, |b| b.id.as_str()) != cur && board_has_needs(b, live));
    let full = view.boards.len() >= BOARDS_MAX;
    // The handle leads the row; shut, it is all that shows.
    ui.horizontal_wrapped(|ui| {
        let open = !f.dock.boards_shut;
        let (glyph, name) = if open {
            ("\u{ab}", "Hide boards")
        } else {
            ("\u{bb}", "Show boards")
        };
        let shown = find_board(Some(&view), &cur).map_or("Everything", |b| b.name.as_str());
        let tip = format!(
            "{name}|Showing {shown}.{}",
            if elsewhere {
                " An agent on another board needs you."
            } else {
                ""
            }
        );
        if tooltip(icon_button(ui, glyph, name), &tip).clicked() {
            f.dock.boards_shut = open;
        }
        if elsewhere {
            dot(ui, p, "An agent on another board needs you");
        }
        if f.dock.boards_shut {
            return;
        }
        tab(ui, p, f, EVERYTHING, "Everything", None, live);
        for (i, b) in view.boards.iter().enumerate() {
            if let Some(rn) = f.dock.renaming.clone().filter(|r| r.id == b.id) {
                rename_field(ui, f, &view, rn, b.name.as_str());
                continue;
            }
            let r = tab(ui, p, f, &b.id, &b.name, Some(b), live);
            if r.double_clicked() {
                f.dock.renaming = Some(Rename { id: b.id.clone(), buf: b.name.clone(), focus: true });
            }
            let more = icon_button(ui, "\u{2026}", &format!("Board options: {}", b.name));
            if more.clicked() {
                f.dock.menu = Menu::Board(b.id.clone());
            }
            board_menu(ui, f, &b.id, &b.name, i, view.boards.len(), more.rect);
        }
        let add = ui.add_enabled(!full, Button::new("+ Board").min_size(vec2(0.0, 24.0)));
        if full {
            add.on_disabled_hover_text(format!(
                "Board limit reached|You have {BOARDS_MAX} boards, the most there can be. Delete one to make another."
            ));
        } else if tooltip(add, "New board|Make a new board, then add agents to it").clicked() {
            f.dock.act(Action::Create(After::ShowAndRename));
        }
    });
}

fn tab(
    ui: &mut Ui,
    p: &Palette,
    f: &mut Fleet,
    id: &str,
    name: &str,
    board: Option<&crate::areas::fleet::model::boards::Board>,
    live: &[LiveAgent],
) -> Response {
    let on = f.current == id;
    let needs = board_has_needs(board, live);
    let text = RichText::new(name).color(if on { c(p, "accent-2") } else { c(p, "txt-3") });
    let r = ui
        .scope(|ui| {
            ui.set_max_width(TAB_MAX_W);
            ui.add(
                Button::selectable(on, text)
                    .truncate()
                    .min_size(vec2(0.0, 24.0)),
            )
        })
        .inner;
    let r = tooltip(
        r,
        if id == EVERYTHING {
            EVERYTHING_TIP
        } else {
            "Double-click to rename"
        },
    );
    if r.clicked() && f.current != id {
        id.clone_into(&mut f.current);
    }
    // `paintNeeds`: a tab's dot shows whenever an agent it shows needs you.
    if needs {
        dot(ui, p, "An agent here needs you");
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
    let r = ui.add(
        TextEdit::singleline(&mut rn.buf)
            .char_limit(BOARD_NAME_MAX)
            .desired_width(140.0)
            .id(Id::unique(("fleet-board-rename", &rn.id))),
    );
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

/// `openBoardMenu` and `confirmDelete`.
fn board_menu(ui: &Ui, f: &mut Fleet, id: &str, name: &str, at: usize, count: usize, anchor: Rect) {
    let d = &mut f.dock;
    let mut open = d.menu == Menu::Board(id.to_owned());
    let mut next = None;
    Popover::new(("fleet-board-menu", id)).show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let pick = |ui: &mut Ui, label: &str, on: bool| {
            ui.add_enabled(
                on,
                Button::new(label).frame(false).min_size(vec2(120.0, 24.0)),
            )
            .clicked()
        };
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
    Popover::new(("fleet-board-del", id)).show(ui.ctx(), anchor, &mut confirm, |ui| {
        ui.set_max_width(260.0);
        ui.add(
            Label::new(format!(
                "Delete the board {name}? Its agents keep running; only the board goes."
            ))
            .wrap(),
        );
        ui.horizontal(|ui| {
            if ui.button("Delete board").clicked() {
                d.act(Action::Remove(id.to_owned()));
                next = Some(Menu::None);
            }
            if ui.button("Keep it").clicked() {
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

/// The cards of the board shown, sectioned by group (or repo) and laid out in its preset
/// (`applyOrder`, `applySizes`). `lanes` are the board's lanes; their order is the dock's.
pub(in crate::areas::fleet) fn body(
    ui: &mut Ui,
    p: &Palette,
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
    let left = ui.clip_rect().bottom() - ui.cursor().top();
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
        let ids: Vec<String> = secs
            .iter()
            .filter(|s| !s.collapsed)
            .flat_map(|s| s.lanes.iter().map(|l| l.id.clone()))
            .collect();
        // The headings of folded groups sit in the strip, as in Electron, so they never take
        // height from the large card.
        let folded: Vec<&Section<'_>> = secs.iter().filter(|s| s.collapsed).collect();
        match focus_plan(&ids, lay.focus.as_deref(), body_w, f64::from(left.max(0.0))) {
            Some(plan) => focus(ui, p, d, &lanes, &plan, &folded, paint),
            None => {
                for s in folded {
                    divider(ui, p, d, s);
                }
            }
        }
        // A grip drag on the large card ends here too; it never reorders a later layout.
        finish_drag(ui, d, &[]);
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
            divider(ui, p, d, s);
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
                    let (r, top) = card_at(ui, p, d, lane, (cw, ch, plan.is_some()), target, paint);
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
    p: &Palette,
    d: &mut Dock,
    lane: &Lane,
    (cw, ch, fit): (f64, f64, bool),
    target: f32,
    paint: &mut Paint<'_>,
) -> (Response, f32) {
    let out = ui.push_id(("fleet-lane", &lane.id), |ui| {
        paint(ui, lane, (px(cw), px(ch), fit), target, &mut |ui| {
            extras(ui, p, d, lane);
        })
    });
    let r = out.response;
    if d.scroll_to.as_deref() == Some(lane.id.as_str()) {
        r.scroll_to_me(None);
        d.scroll_to = None;
    }
    (r, out.inner)
}

/// The card's group chip, Boards button and drag grip (`fleet-grp-chip`, `data-fleet-card-boards`).
fn extras(ui: &mut Ui, p: &Palette, d: &mut Dock, lane: &Lane) {
    let name = d.groups.group_of(&lane.id).map(str::to_owned);
    let chip_text = name
        .as_ref()
        .map_or_else(|| "\u{2022}".to_owned(), |n| format!("\u{2022} {n}"));
    let chip = ui
        .scope(|ui| {
            ui.set_max_width(120.0);
            ui.add(
                Button::new(RichText::new(chip_text).size(11.0).color(c(p, "txt-3")))
                    .truncate()
                    .min_size(vec2(24.0, 22.0)),
            )
        })
        .inner;
    ui.ctx()
        .accesskit_node_builder(chip.id, |n| n.set_label("Group"));
    let chip = tooltip(
        chip,
        "Group|File this agent under a named group on the grid. Presentation only: the agent's work is untouched.",
    );
    if chip.clicked() {
        d.menu = Menu::Group(lane.id.clone(), String::new());
    }
    group_menu(ui, d, lane, chip.rect);
    let boards = ui.add(Button::new(RichText::new("Boards").size(11.0)).min_size(vec2(0.0, 22.0)));
    ui.ctx()
        .accesskit_node_builder(boards.id, |n| n.set_label("Boards for this agent"));
    let boards = tooltip(
        boards,
        "Boards|Add this agent to a board, or take it off the board shown. The agent keeps running either way.",
    );
    if boards.clicked() {
        d.menu = Menu::CardBoards(lane.id.clone());
    }
    d.card_anchor.insert(lane.id.clone(), boards.rect);
    if d.shown > 1 {
        let grip = ui.add(
            Button::new("::")
                .sense(Sense::click_and_drag())
                .min_size(vec2(24.0, 22.0)),
        );
        ui.ctx()
            .accesskit_node_builder(grip.id, |n| n.set_label("Drag to reorder"));
        if grip.drag_started() {
            d.drag = Some(Drag::Reorder(lane.id.clone()));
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
    Popover::new(("fleet-grp-menu", &id)).show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let row = |ui: &mut Ui, label: &str, on: bool| {
            ui.add(Button::selectable(on, label).min_size(vec2(180.0, 24.0)))
                .clicked()
        };
        if row(ui, "No group", cur.is_none()) {
            d.groups = assign_lane(&d.groups, &id, None);
            done = true;
        }
        for g in d.groups.groups.clone() {
            if row(ui, &g, cur.as_deref() == Some(g.as_str())) {
                d.groups = assign_lane(&d.groups, &id, Some(&g));
                done = true;
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let field = ui.add(
                TextEdit::singleline(&mut buf)
                    .hint_text("New group\u{2026}")
                    .char_limit(40)
                    .desired_width(110.0),
            );
            ui.ctx()
                .accesskit_node_builder(field.id, |n| n.set_label("New group"));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button("+ Create").clicked() || enter {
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
    if !modal && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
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
    Popover::new("fleet-card-boards").show(ui.ctx(), anchor, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut any = false;
        let item = |ui: &mut Ui, label: &str, on: bool, any: &mut bool| {
            *any = true;
            ui.add_enabled(
                on,
                Button::new(label).frame(false).min_size(vec2(200.0, 24.0)),
            )
            .clicked()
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

/// A group divider: collapse chevron, name, count, disband (`fleet-group-head`). A repo heading
/// has only the name and count.
fn divider(ui: &mut Ui, p: &Palette, d: &mut Dock, s: &Section<'_>) {
    let Some(name) = &s.head else { return };
    // Ids from the group's name, never its position: after a disband the next heading must not
    // inherit the focused button (Enter twice would disband two groups).
    ui.push_id(("fleet-group-head", name), |ui| ui.horizontal(|ui| {
        ui.set_height(DIVIDER_H - px(CARD_GAP));
        if s.named_group {
            let (glyph, word) = if s.collapsed { ("+", "Expand") } else { ("\u{2212}", "Collapse") };
            let r = icon_button(ui, glyph, &format!("{word} {name}"));
            if tooltip(r, &format!("{word}|The agents keep running either way; collapse only tidies the grid.")).clicked() {
                d.groups = toggle_collapsed(&d.groups, name);
            }
        }
        ui.scope(|ui| {
            ui.set_max_width(260.0);
            ui.add(Label::new(RichText::new(name).strong().color(c(p, "txt-2"))).truncate());
        });
        ui.label(RichText::new(s.lanes.len().to_string()).color(c(p, "txt-4")));
        if s.named_group {
            let r = icon_button(ui, "\u{d7}", &format!("Disband group {name}"));
            if tooltip(r, "Disband group|Frees its agents back to the ungrouped tail. Never touches the agents themselves.").clicked() {
                d.groups = remove_group(&d.groups, name);
            }
        }
    }));
}

/// Focus one: the large card beside (or above) a header-only strip; a strip card comes up on click.
fn focus(
    ui: &mut Ui,
    p: &Palette,
    d: &mut Dock,
    lanes: &[&Lane],
    plan: &layout::FocusPlan,
    folded: &[&Section<'_>],
    paint: &mut Paint<'_>,
) {
    let Some(main) = lanes.iter().find(|l| l.id == plan.focus) else {
        return;
    };
    let strip = |ui: &mut Ui, d: &mut Dock| {
        for id in &plan.strip {
            let Some(l) = lanes.iter().find(|l| l.id == *id) else {
                continue;
            };
            let (accent, border) = lane_colors(p, &l.shown);
            let r = Frame::new()
                .fill(c(p, "bg-2"))
                .stroke(Stroke::new(1.0, border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(px(plan.strip_w) - 22.0);
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
                        ui.painter().circle_filled(rect.center(), 4.5, accent);
                        let name = if l.name.is_empty() { &l.id } else { &l.name };
                        ui.add(
                            Label::new(RichText::new(name).strong().color(c(p, "txt")))
                                .truncate()
                                .selectable(false),
                        );
                    });
                })
                .response
                .interact(Sense::click());
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label(format!("Bring up {}", l.name)));
            if r.on_hover_text("Click to bring this agent up").clicked() {
                d.act(Action::Layout(BoardLayout::Focus, Some(l.id.clone())));
            }
        }
        for s in folded {
            divider(ui, p, d, s);
        }
    };
    if plan.one_column {
        card_at(ui, p, d, main, (plan.main_w, plan.main_h, true), 0.0, paint);
        strip(ui, d);
    } else {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = px(CARD_GAP);
            card_at(ui, p, d, main, (plan.main_w, plan.main_h, true), 0.0, paint);
            ui.vertical(|ui| strip(ui, d));
        });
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
            Sense::click_and_drag(),
        );
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(if east {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::ResizeVertical
            });
        }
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

/// The minimized dock (`paintPill`): one colored dot and count per lane state, "No agents running"
/// when empty; the tooltip names the lanes. Clicking it restores the dock. In the Rust app the
/// pill sits at the top of the fleet area, which keeps polling.
pub(in crate::areas::fleet) fn pill(ui: &mut Ui, p: &Palette, f: &mut Fleet) {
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
    let edge = if roll.attention {
        c(p, "red")
    } else {
        c(p, "line")
    };
    let r = Frame::new()
        .fill(c(p, "bg-2"))
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(Label::new(RichText::new("LUCID Fleet").strong()).selectable(false));
                let pips: Vec<(String, usize)> = if roll.counts.is_empty() {
                    vec![("idle".to_owned(), 0)]
                } else {
                    roll.counts
                        .iter()
                        .map(|c| (c.status.clone(), c.count))
                        .collect()
                };
                for (status, n) in pips {
                    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 4.0, lane_colors(p, &status).0);
                    ui.add(Label::new(RichText::new(n.to_string()).strong()).selectable(false));
                }
            });
        })
        .response
        .interact(Sense::click());
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label("Restore the fleet panel"));
    ui.label(
        RichText::new("The fleet is minimized. Its agents keep running.")
            .size(12.0)
            .color(c(p, "txt-3")),
    );
    if r.on_hover_text(format!(
        "LUCID Fleet\n{tip}. Click to reopen; agents keep running either way."
    ))
    .clicked()
    {
        f.dock.minimized = false;
    }
}
