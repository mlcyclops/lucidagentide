// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The painted flat force graph: the drawing half of `desktop/renderer/graph.ts`. Layout, seeding,
//! physics, fit, level of detail and the frame budget all come from [`crate::kg::ops`].

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use egui::{
    Align2, Color32, FontId, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, Vec2,
    WidgetInfo, epaint::QuadraticBezierShape, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;

use crate::areas::settings::security::perf_tier::GraphTierOpts;

use crate::kg::ops::{
    self, FitBox, FitOpts, FitTransform, FrameInputs, GraphData, HitNode, PresettleOpts,
    SEED_SPACING, SimBody,
};

/// Wheel zoom limits (`onWheel`).
const ZOOM: (f64, f64) = (0.3, 3.0);
/// Label truncation (`n.name.slice(0, 21)`).
const LABEL_CHARS: usize = 22;

/// What the pointer did this frame.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CanvasEvent {
    /// A node was clicked (again to deselect), or empty space (`None`).
    Select(Option<String>),
    /// Relate mode: one node was dragged onto another.
    Relate(String, String),
    /// Relate mode: a node was clicked.
    Pick(String),
}

/// What [`Canvas::ui`] draws over the layout.
#[derive(Debug)]
pub(super) struct Marks<'a> {
    pub selected: Option<&'a str>,
    pub matched: &'a HashSet<String>,
    pub relate: bool,
    pub picks: &'a [String],
}

/// Whether edge particles flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Full,
    Calm,
}

#[derive(Debug, Clone, Copy)]
enum Drag {
    Node(usize),
    Link(usize, Pos2),
    Pan,
}

/// The layout and camera of one mounted graph.
#[derive(Debug, Default)]
pub(super) struct Canvas {
    ids: Vec<String>,
    names: Vec<String>,
    kinds: Vec<String>,
    edges: Vec<(usize, usize)>,
    bodies: Vec<SimBody>,
    hubs: HashSet<String>,
    view: Option<FitTransform>,
    size: Vec2,
    frames: u32,
    settle: u32,
    calm: bool,
    drag: Option<Drag>,
    user_moved: bool,
    phase: u64,
    last_matched: HashSet<String>,
}

fn point(t: FitTransform, origin: Pos2, b: &SimBody) -> Pos2 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "screen coordinates"
    )]
    pos2(
        origin.x + (b.x * t.sc + t.tx) as f32,
        origin.y + (b.y * t.sc + t.ty) as f32,
    )
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "screen lengths"
)]
fn px(x: f64) -> f32 {
    x as f32
}

fn kind_color(p: &Palette, kind: &str) -> Color32 {
    let token = match kind {
        "preference" => "accent-2",
        "interest" => "green",
        "decision" => "accent",
        "behavior" => "amber",
        "personality" => "red",
        _ => {
            // Unknown kinds (code symbols, KB page kinds) get a stable hue.
            let h = kind
                .bytes()
                .fold(0u8, |h, b| h.wrapping_mul(31).wrapping_add(b));
            ["accent", "accent-2", "green", "amber"][usize::from(h % 4)]
        }
    };
    p.color(token).unwrap_or(Color32::GRAY)
}

impl Canvas {
    /// Positions by node id, for the next mount of this graph.
    pub(super) fn positions(&self) -> HashMap<String, (f64, f64)> {
        self.ids
            .iter()
            .zip(&self.bodies)
            .map(|(id, b)| (id.clone(), (b.x, b.y)))
            .collect()
    }

    /// Lays `data` out, seeded from `seen`, and settles it off screen (`graph.ts` mount/update).
    pub(super) fn mount(
        data: &GraphData,
        kinds: &HashMap<String, String>,
        seen: &HashMap<String, (f64, f64)>,
        knobs: GraphTierOpts,
    ) -> Self {
        let (calm, settle) = (knobs.force_calm, knobs.settle_frames);
        let index: HashMap<&str, usize> = data
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect();
        let edges: Vec<(usize, usize)> = data
            .edges
            .iter()
            .filter_map(|e| Some((*index.get(e.from.as_str())?, *index.get(e.to.as_str())?)))
            .collect();
        let counts: Vec<u64> = data.nodes.iter().map(|n| n.count).collect();
        let mut rank = vec![0; data.nodes.len()];
        for (k, i) in ops::seed_order(data.nodes.len(), &edges, &counts)
            .into_iter()
            .enumerate()
        {
            rank[i] = k;
        }
        let mut seeded = 0;
        let mut bodies: Vec<SimBody> = data
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let r = 7.0
                    + f64::from(u32::try_from(n.count).unwrap_or(6))
                        .mul_add(2.5, 0.0)
                        .min(15.0);
                let (x, y) = if let Some(&p) = seen.get(&n.id) {
                    seeded += 1;
                    p
                } else {
                    ops::spiral_point(rank[i], 0.0, 0.0, SEED_SPACING)
                };
                SimBody {
                    x,
                    y,
                    r,
                    ..SimBody::default()
                }
            })
            .collect();
        let plan = ops::settle_start(seeded, bodies.len(), settle);
        if plan.frames < settle && !bodies.is_empty() {
            let start = Instant::now();
            ops::presettle(
                &mut bodies,
                &edges,
                0.0,
                0.0,
                PresettleOpts {
                    settle,
                    frames: plan.frames,
                    deadline_ms: if calm { 220.0 } else { 420.0 },
                },
                &mut || start.elapsed().as_secs_f64() * 1000.0,
            );
        }
        Self {
            hubs: ops::hub_ids(&data.nodes),
            ids: data.nodes.iter().map(|n| n.id.clone()).collect(),
            names: data.nodes.iter().map(|n| n.name.clone()).collect(),
            kinds: data
                .nodes
                .iter()
                .map(|n| kinds.get(&n.id).cloned().unwrap_or_default())
                .collect(),
            edges,
            bodies,
            frames: settle,
            settle,
            calm,
            ..Self::default()
        }
    }

    /// Carries the camera over from the graph this one replaces.
    pub(super) fn keep_camera(&mut self, old: &Self) {
        self.view = old.view;
        self.size = old.size;
        self.user_moved = old.user_moved;
    }

    fn fit(&mut self, only: Option<&HashSet<String>>) {
        let subset: Vec<&SimBody> = only.map_or_else(Vec::new, |ids| {
            self.ids
                .iter()
                .zip(&self.bodies)
                .filter(|(id, _)| ids.contains(*id))
                .map(|(_, b)| b)
                .collect()
        });
        let bounds = if subset.is_empty() {
            ops::robust_box(&self.bodies, 0.02, 24.0)
        } else {
            subset
                .iter()
                .map(|b| FitBox {
                    min_x: b.x - b.r,
                    min_y: b.y - b.r,
                    max_x: b.x + b.r,
                    max_y: b.y + b.r,
                })
                .reduce(|a, b| FitBox {
                    min_x: a.min_x.min(b.min_x),
                    min_y: a.min_y.min(b.min_y),
                    max_x: a.max_x.max(b.max_x),
                    max_y: a.max_y.max(b.max_y),
                })
        };
        if let Some(t) = bounds.and_then(|b| {
            ops::fit_transform(
                b,
                f64::from(self.size.x),
                f64::from(self.size.y),
                FitOpts::default(),
            )
        }) {
            self.view = Some(t);
        }
    }

    /// Draws the graph into the rest of `ui` and returns what the pointer did.
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        marks: &Marks<'_>,
    ) -> Option<CanvasEvent> {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if rect.size() != self.size {
            self.size = rect.size();
            if !self.user_moved || self.view.is_none() {
                self.fit(None);
            }
        }
        if *marks.matched != self.last_matched {
            self.last_matched.clone_from(marks.matched);
            if !marks.matched.is_empty() {
                // Centre on the matches and leave the camera there.
                self.user_moved = true;
                self.fit(Some(marks.matched));
            }
        }
        let event = self.pointer(ui, rect, &response, marks);
        let motion = self.step(ui);
        self.paint(ui, rect, p, marks, motion);
        event
    }

    fn pointer(
        &mut self,
        ui: &Ui,
        rect: Rect,
        response: &Response,
        marks: &Marks<'_>,
    ) -> Option<CanvasEvent> {
        let t = self.view?;
        let lod = ops::zoom_lod(t.sc);
        let hits: Vec<HitNode> = self
            .ids
            .iter()
            .zip(&self.bodies)
            .map(|(id, b)| HitNode {
                id: id.clone(),
                x: b.x,
                y: b.y,
                r: b.r * lod.node_grow,
            })
            .collect();
        let graph = |at: Pos2| {
            (
                (f64::from(at.x - rect.min.x) - t.tx) / t.sc,
                (f64::from(at.y - rect.min.y) - t.ty) / t.sc,
            )
        };
        let index = |ids: &[String], id: &str| ids.iter().position(|x| x == id);
        let under = |at: Pos2, skip: Option<&str>| {
            let (x, y) = graph(at);
            ops::node_at_point(&hits, x, y, skip).and_then(|id| index(&self.ids, &id))
        };

        let mut event = None;
        if response.drag_started()
            && let Some(at) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = Some(match under(at, None) {
                Some(i) if marks.relate => Drag::Link(i, at),
                Some(i) => Drag::Node(i),
                None => Drag::Pan,
            });
        }
        if let (Some(drag), Some(at)) = (self.drag, response.interact_pointer_pos()) {
            match drag {
                Drag::Node(i) => {
                    (self.bodies[i].x, self.bodies[i].y) = graph(at);
                    self.user_moved = true;
                    self.frames = self.frames.min(self.settle.saturating_sub(160));
                }
                Drag::Link(i, _) => self.drag = Some(Drag::Link(i, at)),
                Drag::Pan => {
                    let d = response.drag_delta();
                    if let Some(v) = &mut self.view {
                        v.tx += f64::from(d.x);
                        v.ty += f64::from(d.y);
                    }
                    self.user_moved = true;
                }
            }
        }
        if response.drag_stopped() {
            if let Some(Drag::Link(from, at)) = self.drag
                && let Some(to) = under(at, Some(&self.ids[from]))
            {
                event = Some(CanvasEvent::Relate(
                    self.ids[from].clone(),
                    self.ids[to].clone(),
                ));
            }
            self.drag = None;
        }
        if response.double_clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|at| under(at, None).is_none())
        {
            self.user_moved = false;
            self.fit(None);
        } else if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            event = match under(at, None) {
                Some(i) if marks.relate => Some(CanvasEvent::Pick(self.ids[i].clone())),
                Some(i) => {
                    let id = &self.ids[i];
                    Some(CanvasEvent::Select(
                        (marks.selected != Some(id.as_str())).then(|| id.clone()),
                    ))
                }
                None => marks.selected.map(|_| CanvasEvent::Select(None)),
            };
        }
        if let Some(at) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0
                && let Some(v) = &mut self.view
            {
                let sc = (v.sc * (f64::from(scroll) * 0.0015).exp()).clamp(ZOOM.0, ZOOM.1);
                let (mx, my) = (f64::from(at.x - rect.min.x), f64::from(at.y - rect.min.y));
                v.tx = mx - (mx - v.tx) * (sc / v.sc);
                v.ty = my - (my - v.ty) * (sc / v.sc);
                v.sc = sc;
                self.user_moved = true;
            }
        }

        event
    }

    /// Runs the physics a frame and asks for the next one; returns how it moves.
    fn step(&mut self, ui: &Ui) -> Motion {
        let dragged = match self.drag {
            Some(Drag::Node(i)) => Some(i),
            _ => None,
        };
        let sim = self.frames < self.settle || dragged.is_some();
        if sim {
            let kinetic = ops::step_forces(
                &mut self.bodies,
                &self.edges,
                0.0,
                0.0,
                self.frames,
                dragged,
            );
            self.frames = self.frames.saturating_add(1);
            if dragged.is_none() && ops::settle_done(kinetic, self.bodies.len(), self.frames, 30) {
                self.frames = self.settle;
            }
        }
        let calm = self.calm || ui.style().animation_time <= 0.0;
        let work = ops::frame_work(FrameInputs {
            sim_active: sim,
            easing: false,
            calm,
            parity: self.phase,
        });
        if work.layout {
            ui.ctx().request_repaint();
        } else if !work.stop {
            // Idle particles move at half rate.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        self.phase = self.phase.wrapping_add(1);
        if calm { Motion::Calm } else { Motion::Full }
    }

    #[expect(
        clippy::many_single_char_names,
        reason = "bezier terms keep their usual names"
    )]
    fn paint(&self, ui: &mut Ui, rect: Rect, p: &Palette, marks: &Marks<'_>, motion: Motion) {
        let Some(t) = self.view else { return };
        let lod = ops::zoom_lod(t.sc);
        let painter = ui.painter_at(rect);
        let color = |token: &str| p.color(token).unwrap_or(Color32::GRAY);
        let at = |i: usize| point(t, rect.min, &self.bodies[i]);
        let particles: usize = match self.edges.len() {
            _ if motion == Motion::Calm => 0,
            n if n > 36 => 1,
            n if n > 14 => 2,
            _ => 3,
        };
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "an animation phase"
        )]
        let travel = (self.phase % 100_000) as f32 * 0.0045;
        for &(a, b) in &self.edges {
            let (from, to) = (at(a), at(b));
            let d = to - from;
            let len = d.length().max(1.0);
            let bend = (len * 0.16).min(46.0);
            let ctrl = from + d * 0.5 + vec2(-d.y, d.x) / len * bend;
            painter.add(Shape::QuadraticBezier(
                QuadraticBezierShape::from_points_stroke(
                    [from, ctrl, to],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(1.2, color("line-strong")),
                ),
            ));
            for k in 0..particles {
                #[expect(
                    clippy::cast_precision_loss,
                    clippy::as_conversions,
                    reason = "at most three"
                )]
                let s = (travel + k as f32 / particles as f32).fract();
                let u = 1.0 - s;
                let q = pos2(
                    u * u * from.x + 2.0 * u * s * ctrl.x + s * s * to.x,
                    u * u * from.y + 2.0 * u * s * ctrl.y + s * s * to.y,
                );
                painter.circle_filled(q, 1.7, kind_color(p, &self.kinds[a]));
            }
        }
        if let Some(Drag::Link(from, to)) = self.drag {
            painter.line_segment([at(from), to], Stroke::new(2.0, color("accent")));
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        let searching = !marks.matched.is_empty();
        for (i, id) in self.ids.iter().enumerate() {
            let c = at(i);
            let r = px(self.bodies[i].r * lod.node_grow * t.sc).max(2.0);
            let hovered = hover.is_some_and(|h| h.distance(c) <= r + 6.0);
            let selected = marks.selected == Some(id.as_str());
            let picked = marks.picks.contains(id);
            let matched = marks.matched.contains(id);
            let mut fill = kind_color(p, &self.kinds[i]);
            if searching && !matched {
                fill = fill.gamma_multiply(0.25);
            }
            painter.circle_filled(c, r, fill);
            if selected || picked || matched {
                let ring = if picked { "amber" } else { "txt" };
                painter.circle_stroke(c, r + 3.0, Stroke::new(2.0, color(ring)));
            }
            if lod.all_labels || self.hubs.contains(id) || hovered || selected || picked || matched
            {
                let name = &self.names[i];
                let label = if name.chars().count() > LABEL_CHARS {
                    let head: String = name.chars().take(LABEL_CHARS - 1).collect();
                    format!("{head}\u{2026}")
                } else {
                    name.clone()
                };
                let size = px(11.0 * lod.label_scale * t.sc).clamp(9.0, 18.0);
                painter.text(
                    c - vec2(0.0, r + 3.0),
                    Align2::CENTER_BOTTOM,
                    label,
                    FontId::proportional(size),
                    color(if searching && !matched {
                        "txt-3"
                    } else {
                        "txt"
                    }),
                );
            }
            // A screen reader (and a test) finds each node by name; the canvas takes the pointer.
            let hit = Rect::from_center_size(c, Vec2::splat(r * 2.0)).intersect(rect);
            if hit.is_positive() {
                let node = ui.interact(hit, ui.scope_id().with(("kg-node", id)), Sense::hover());
                node.widget_info(|| WidgetInfo::labeled(Role::Label, true, &self.names[i]));
            }
        }
    }
}
