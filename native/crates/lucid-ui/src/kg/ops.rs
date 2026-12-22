// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Fit, frame budget, optimistic edits, seeding and the force step behind the flat graph view.
//!
//! Port of `desktop/renderer/kg_ops.ts`.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::f64::consts::PI;

/// Per-node mean kinetic energy below which the layout has stopped moving.
pub const KE_REST: f64 = 0.02;
/// Squared-distance floor of the charge force.
pub const MIN_D2: f64 = 36.0;
/// Per-frame speed cap in points.
pub const MAX_SPEED: f64 = 24.0;
/// Centering multiplier for unlinked nodes in a linked graph.
pub const ISOLATE_GRAVITY: f64 = 4.0;
/// Seed spiral spacing.
pub const SEED_SPACING: f64 = 34.0;
/// Below this zoom only hubs keep labels.
pub const LABEL_ALL_SCALE: f64 = 0.85;

/// A bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitBox {
    /// Left.
    pub min_x: f64,
    /// Top.
    pub min_y: f64,
    /// Right.
    pub max_x: f64,
    /// Bottom.
    pub max_y: f64,
}

/// Scale and translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitTransform {
    /// Scale.
    pub sc: f64,
    /// X offset.
    pub tx: f64,
    /// Y offset.
    pub ty: f64,
}

/// Limits of [`fit_transform`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitOpts {
    /// Total margin.
    pub margin: f64,
    /// Smallest scale.
    pub min: f64,
    /// Largest scale.
    pub max: f64,
}

impl Default for FitOpts {
    fn default() -> Self {
        Self {
            margin: 70.0,
            min: 0.05,
            max: 1.5,
        }
    }
}

/// What a frame must do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameWork {
    /// Recompute layout.
    pub layout: bool,
    /// Step the particles.
    pub particles: bool,
    /// Halt the loop.
    pub stop: bool,
}

/// Inputs of [`frame_work`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameInputs {
    /// The sim is stepping.
    pub sim_active: bool,
    /// A fit is easing.
    pub easing: bool,
    /// Reduced motion.
    pub calm: bool,
    /// Frame counter.
    pub parity: u64,
}

/// A graph node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Degree or mention count.
    pub count: u64,
}

/// A graph edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// Source id.
    pub from: String,
    /// Target id.
    pub to: String,
    /// Relation.
    pub relation: String,
}

/// A remembered fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    /// Id.
    pub id: String,
    /// Node it belongs to.
    pub entity_id: String,
}

/// The personal graph, reduced to what these functions read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphData {
    /// Nodes.
    pub nodes: Vec<Node>,
    /// Edges.
    pub edges: Vec<Edge>,
    /// Facts.
    pub facts: Vec<Fact>,
}

/// A node's hit circle.
#[derive(Debug, Clone, PartialEq)]
pub struct HitNode {
    /// Id.
    pub id: String,
    /// Center x.
    pub x: f64,
    /// Center y.
    pub y: f64,
    /// Radius.
    pub r: f64,
}

/// A simulated body.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SimBody {
    /// X.
    pub x: f64,
    /// Y.
    pub y: f64,
    /// X velocity.
    pub vx: f64,
    /// Y velocity.
    pub vy: f64,
    /// Radius.
    pub r: f64,
}

/// Frame budget of a fresh mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleStart {
    /// Frame counter to start at.
    pub frames: u32,
    /// Fit once without simulating.
    pub needs_fit: bool,
}

/// Level of detail at a zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomLod {
    /// Show every label.
    pub all_labels: bool,
    /// Label size multiplier.
    pub label_scale: f64,
    /// Node size multiplier.
    pub node_grow: f64,
}

/// Limits of [`presettle`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresettleOpts {
    /// Frame budget.
    pub settle: u32,
    /// Starting frame.
    pub frames: u32,
    /// Wall-clock cap in milliseconds.
    pub deadline_ms: f64,
}

/// A count as a float; graph sizes never reach the `u32` ceiling.
fn float(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Centers and scales `b` into a `w` by `h` viewport; `None` when the viewport has no size.
pub fn fit_transform(b: FitBox, w: f64, h: f64, opts: FitOpts) -> Option<FitTransform> {
    // NaN counts as no size.
    if [w, h].iter().any(|v| v.is_nan() || *v <= 0.0) {
        return None;
    }
    let bw = (b.max_x - b.min_x).max(1.0);
    let bh = (b.max_y - b.min_y).max(1.0);
    let sc = ((w - opts.margin) / bw)
        .min((h - opts.margin) / bh)
        .min(opts.max)
        .max(opts.min);
    Some(FitTransform {
        sc,
        tx: w / 2.0 - f64::midpoint(b.min_x, b.max_x) * sc,
        ty: h / 2.0 - f64::midpoint(b.min_y, b.max_y) * sc,
    })
}

/// The least work this frame needs.
pub fn frame_work(inputs: FrameInputs) -> FrameWork {
    let moving = inputs.sim_active || inputs.easing;
    FrameWork {
        layout: moving,
        // Idle particles run every other frame.
        particles: !inputs.calm && (moving || inputs.parity.is_multiple_of(2)),
        stop: inputs.calm && !moving,
    }
}

/// The graph without `fact_id`, and the node dropped because that was its last fact.
pub fn apply_forget(data: &GraphData, fact_id: &str) -> (GraphData, Option<String>) {
    let mut out = data.clone();
    let Some(at) = data.facts.iter().position(|f| f.id == fact_id) else {
        return (out, None);
    };
    let entity = &data.facts[at].entity_id;
    out.facts.retain(|f| f.id != fact_id);
    if out.facts.iter().any(|f| f.entity_id == *entity) {
        for n in out.nodes.iter_mut().filter(|n| n.id == *entity) {
            n.count = n.count.saturating_sub(1);
        }
        return (out, None);
    }
    out.nodes.retain(|n| n.id != *entity);
    out.edges.retain(|e| e.from != *entity && e.to != *entity);
    (out, Some(entity.clone()))
}

/// The node under a point, skipping `exclude`.
pub fn node_at_point(nodes: &[HitNode], x: f64, y: f64, exclude: Option<&str>) -> Option<String> {
    nodes
        .iter()
        .filter(|n| Some(n.id.as_str()) != exclude)
        .find(|n| {
            let (dx, dy, rr) = (n.x - x, n.y - y, n.r + 6.0); // grab padding
            dx * dx + dy * dy <= rr * rr
        })
        .map(|n| n.id.clone())
}

/// Adds or removes `id`, keeping click order.
pub fn toggle_pick(picks: &[String], id: &str) -> Vec<String> {
    let mut out: Vec<String> = picks.iter().filter(|p| *p != id).cloned().collect();
    if out.len() == picks.len() {
        out.push(id.to_owned());
    }
    out
}

/// Consecutive pairs of the picks.
pub fn chain_pairs(ids: &[String]) -> Vec<(String, String)> {
    ids.windows(2)
        .map(|w| (w[0].clone(), w[1].clone()))
        .collect()
}

/// Ids whose name contains the query, ignoring case; empty query matches nothing.
pub fn match_nodes(nodes: &[Node], query: &str) -> HashSet<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return HashSet::new();
    }
    nodes
        .iter()
        .filter(|n| n.name.to_lowercase().contains(&q))
        .map(|n| n.id.clone())
        .collect()
}

/// The trimmed label, or `related`.
pub fn resolve_relation_label(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(label) if !label.is_empty() => label.to_owned(),
        _ => "related".to_owned(),
    }
}

/// The graph with the edge added; `None` when it is already there.
pub fn add_edge_optimistic(
    data: &GraphData,
    from: &str,
    to: &str,
    relation: &str,
) -> Option<GraphData> {
    if data
        .edges
        .iter()
        .any(|e| e.from == from && e.to == to && e.relation == relation)
    {
        return None;
    }
    let mut out = data.clone();
    out.edges.push(Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        relation: relation.to_owned(),
    });
    Some(out)
}

/// The graph with the edge removed; `None` when there is no such edge.
pub fn remove_edge_optimistic(
    data: &GraphData,
    from: &str,
    to: &str,
    relation: &str,
) -> Option<GraphData> {
    let matches = |e: &Edge| e.from == from && e.to == to && e.relation == relation;
    if !data.edges.iter().any(matches) {
        return None;
    }
    let mut out = data.clone();
    out.edges.retain(|e| !matches(e));
    Some(out)
}

/// How much of the `settle` budget a mount with `seeded` of `total` nodes still needs.
pub fn settle_start(seeded: usize, total: usize, settle: u32) -> SettleStart {
    let (frames, needs_fit) = if total > 0 && seeded >= total {
        (settle, true)
    } else if seeded > 0 && seeded >= total - total / 5 {
        // At least 80% seeded: a short nestle.
        (settle.saturating_sub(120), false)
    } else {
        (0, false)
    };
    SettleStart { frames, needs_fit }
}

/// Motion has died after a grace period of `grace` frames (30 in the view).
pub fn settle_done(kinetic: f64, count: usize, frames: u32, grace: u32) -> bool {
    count > 0 && frames > grace && kinetic < float(count) * KE_REST
}

/// Cold-mount order: breadth-first from the busiest node of each component, unlinked nodes last.
pub fn seed_order(n: usize, springs: &[(usize, usize)], counts: &[u64]) -> Vec<usize> {
    let mut adj = vec![Vec::new(); n];
    for &(a, b) in springs {
        if a != b && a < n && b < n {
            adj[a].push(b);
            adj[b].push(a);
        }
    }
    let mut busiest: Vec<usize> = (0..n).collect();
    busiest.sort_by_key(|&i| (Reverse(counts.get(i).copied().unwrap_or(0)), i));
    let mut seen = vec![false; n];
    let mut out = Vec::with_capacity(n);
    for &root in &busiest {
        if seen[root] || adj[root].is_empty() {
            continue;
        }
        seen[root] = true;
        // `out` doubles as the breadth-first queue.
        let mut head = out.len();
        out.push(root);
        while let Some(&u) = out.get(head) {
            head += 1;
            for &v in &adj[u] {
                if !seen[v] {
                    seen[v] = true;
                    out.push(v);
                }
            }
        }
    }
    out.extend(busiest.into_iter().filter(|&i| !seen[i]));
    out
}

/// The `k`-th point of a golden-angle spiral around `(cx, cy)`.
pub fn spiral_point(k: usize, cx: f64, cy: f64, spacing: f64) -> (f64, f64) {
    let a = float(k) * PI * (3.0 - 5.0_f64.sqrt());
    let r = spacing * (float(k) + 0.5).sqrt();
    (cx + a.cos() * r, cy + a.sin() * r)
}

/// Fit box that ignores the outer `trim` share on each axis above 60 bodies, padded by the
/// largest radius plus `pad`.
pub fn robust_box(bodies: &[SimBody], trim: f64, pad: f64) -> Option<FitBox> {
    if bodies.is_empty() {
        return None;
    }
    let t = if bodies.len() > 60 { trim } else { 0.0 };
    let sorted = |axis: fn(&SimBody) -> f64| {
        let mut v: Vec<f64> = bodies.iter().map(axis).collect();
        v.sort_unstable_by(f64::total_cmp);
        v
    };
    let (xs, ys) = (sorted(|b| b.x), sorted(|b| b.y));
    // Value at floor(p * (len - 1)), clamped to the slice.
    let at = |v: &[f64], p: f64| {
        let target = p * float(v.len() - 1);
        let below = (0..v.len()).take_while(|&i| float(i) <= target).count();
        v[below.saturating_sub(1)]
    };
    let grow = bodies.iter().fold(0.0_f64, |m, b| m.max(b.r)) + pad;
    Some(FitBox {
        min_x: at(&xs, t) - grow,
        max_x: at(&xs, 1.0 - t) + grow,
        min_y: at(&ys, t) - grow,
        max_y: at(&ys, 1.0 - t) + grow,
    })
}

/// Level of detail at `scale`.
pub fn zoom_lod(scale: f64) -> ZoomLod {
    let s = scale.max(0.01);
    ZoomLod {
        all_labels: s >= LABEL_ALL_SCALE,
        label_scale: (1.0 / s).clamp(1.0, 2.6),
        node_grow: (0.55 / s).clamp(1.0, 2.2),
    }
}

/// Ids of the busiest `max(10, 3%)` nodes, ties by id.
pub fn hub_ids(nodes: &[Node]) -> HashSet<String> {
    let k = (nodes.len() * 3).div_ceil(100).max(10);
    let mut sorted: Vec<&Node> = nodes.iter().collect();
    sorted.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
    sorted.into_iter().take(k).map(|n| n.id.clone()).collect()
}

/// One physics frame in place; returns the sum of squared speeds. `hold` is a dragged body.
///
/// # Panics
/// When a spring index is out of range.
pub fn step_forces(
    bodies: &mut [SimBody],
    springs: &[(usize, usize)],
    cx: f64,
    cy: f64,
    frames: u32,
    hold: Option<usize>,
) -> f64 {
    // Charge and light collision. The distance floor keeps stacked bodies from being flung.
    for i in 0..bodies.len() {
        for j in i + 1..bodies.len() {
            let (a, b) = (bodies[i], bodies[j]);
            let (mut dx, mut dy) = (a.x - b.x, a.y - b.y);
            let d2 = (dx * dx + dy * dy).max(MIN_D2);
            let d = d2.sqrt();
            let mut f = 3000.0 / d2;
            dx /= d;
            dy /= d;
            let overlap = a.r + b.r + 6.0 - d;
            if overlap > 0.0 {
                f += overlap * 0.35;
            }
            bodies[i].vx += dx * f;
            bodies[i].vy += dy * f;
            bodies[j].vx -= dx * f;
            bodies[j].vy -= dy * f;
        }
    }
    // Springs: link distance scales with node sizes.
    for &(i, j) in springs {
        let (a, b) = (bodies[i], bodies[j]);
        let (mut dx, mut dy) = (b.x - a.x, b.y - a.y);
        let mut d = dx.hypot(dy);
        if d == 0.0 {
            d = 0.01;
        }
        let f = (d - (72.0 + a.r + b.r)) * 0.03;
        dx /= d;
        dy /= d;
        bodies[i].vx += dx * f;
        bodies[i].vy += dy * f;
        bodies[j].vx -= dx * f;
        bodies[j].vy -= dy * f;
    }
    let damp = if frames < 120 { 0.86 } else { 0.8 };
    // Unlinked bodies in a linked graph get a stronger pull so they do not set the fit box.
    let linked = (!springs.is_empty()).then(|| {
        let mut linked = vec![false; bodies.len()];
        for &(a, b) in springs {
            linked[a] = true;
            linked[b] = true;
        }
        linked
    });
    let mut kinetic = 0.0;
    for (i, n) in bodies.iter_mut().enumerate() {
        if hold == Some(i) {
            n.vx = 0.0;
            n.vy = 0.0;
            continue;
        }
        let isolated = linked.as_ref().is_some_and(|l| !l[i]);
        let pull = if isolated {
            0.0025 * ISOLATE_GRAVITY
        } else {
            0.0025
        };
        n.vx += (cx - n.x) * pull;
        n.vy += (cy - n.y) * pull;
        n.vx *= damp;
        n.vy *= damp;
        let speed = n.vx.hypot(n.vy);
        if speed > MAX_SPEED {
            n.vx *= MAX_SPEED / speed;
            n.vy *= MAX_SPEED / speed;
        }
        n.x += n.vx;
        n.y += n.vy;
        kinetic += n.vx * n.vx + n.vy * n.vy;
    }
    kinetic
}

/// Runs the simulation off screen until rest, budget or deadline; returns the frame reached.
/// `now` is a millisecond clock.
pub fn presettle(
    bodies: &mut [SimBody],
    springs: &[(usize, usize)],
    cx: f64,
    cy: f64,
    opts: PresettleOpts,
    now: &mut dyn FnMut() -> f64,
) -> u32 {
    let start = now();
    let mut frame = opts.frames;
    let mut ran = 0;
    while frame < opts.settle {
        let kinetic = step_forces(bodies, springs, cx, cy, frame, None);
        frame += 1;
        ran += 1;
        // The grace counts iterations run, so a late restart does not skip new bodies.
        if settle_done(kinetic, bodies.len(), ran, 30) || now() - start >= opts.deadline_ms {
            break;
        }
    }
    frame
}
