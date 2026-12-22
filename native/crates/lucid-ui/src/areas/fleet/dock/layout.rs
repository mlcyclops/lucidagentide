// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure card geometry of the Fleet grid (port of `desktop/renderer/lane_layout.ts`): card
//! sizes and drags, drag-to-snap order, and the board layout presets (Side by side, Grid of four,
//! Focus one; Free is the per-card size). Every entry point treats NaN and infinities as "unknown"
//! the way the TS `num()` does. [`load_layout`]/[`save_layout`] are the `lucid.fleetLayout.v1`
//! payload; the caller owns the store, as with `model::groups`. `resizeShape` (the floating
//! dock's edges) is not ported: the area fills the main area.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::Value as Json;

/// `CARD_COL_W`: the default card width.
pub(crate) const CARD_DEF_W: f64 = 300.0;
/// `CARD_GAP`.
pub(crate) const CARD_GAP: f64 = 10.0;
/// `CARD_MIN_H`.
pub(crate) const CARD_MIN_H: f64 = 150.0;
/// `CARD_MAX_H`.
pub(crate) const CARD_MAX_H: f64 = 1200.0;
/// `CARD_MIN_W`: narrower and the header controls have nowhere to go.
pub(crate) const CARD_MIN_W: f64 = 260.0;
/// `CARD_MAX_W`.
pub(crate) const CARD_MAX_W: f64 = 2400.0;
/// `FIT_MIN_W`: the smallest Side by side tile before the body scrolls.
pub(crate) const FIT_MIN_W: f64 = 320.0;
/// `FIT_MIN_H`.
pub(crate) const FIT_MIN_H: f64 = 260.0;
/// `FIT_ASPECT`: the tile shape Side by side prefers (w / h).
const FIT_ASPECT: f64 = 1.4;
/// `FIT_EMPTY_COST`: score cost of one empty grid cell.
const FIT_EMPTY_COST: f64 = 0.35;
/// `FIT_WEIGHT_MIN`.
const FIT_WEIGHT_MIN: f64 = 0.1;
/// `FIT_WEIGHT_MAX`.
pub(crate) const FIT_WEIGHT_MAX: f64 = 10.0;
/// `FOCUS_STRIP_W`: the Focus one strip's width.
pub(crate) const FOCUS_STRIP_W: f64 = CARD_MIN_W;

/// A card's size in px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CardSize {
    /// Width.
    pub(crate) w: f64,
    /// Height.
    pub(crate) h: f64,
}

/// A lane's Side by side share: `fw` against its row-mates, `fh` its row against the others.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FitWeight {
    /// Width share.
    pub(crate) fw: f64,
    /// Height share.
    pub(crate) fh: f64,
}

/// The geometry the user made (`LaneLayout`): card order, Free sizes, Side by side shares.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LaneLayout {
    /// Lane ids in grid order.
    pub(crate) order: Vec<String>,
    /// Free layout sizes by lane.
    pub(crate) size: HashMap<String, CardSize>,
    /// Non-equal shares by lane.
    pub(crate) fit: HashMap<String, FitWeight>,
}

/// `num`: a finite value or the fallback.
fn num(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

/// `Math.round` (half up, not away from zero).
fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

fn clamp_int(v: f64, lo: f64, hi: f64) -> f64 {
    lo.max(hi.min(js_round(v)))
}

/// `maxCardW`: the panel body, floored at one minimum card; unmeasured means the hard maximum.
pub(crate) fn max_card_w(body_w: f64) -> f64 {
    let body = num(body_w, 0.0);
    if body <= 0.0 {
        return CARD_MAX_W;
    }
    CARD_MIN_W.max(CARD_MAX_W.min(body.floor()))
}

/// `defaultCardW`: an unsized card's width, the body tiled into equal default columns.
pub(crate) fn default_card_w(body_w: f64) -> f64 {
    let body = num(body_w, 0.0);
    if body <= 0.0 {
        return CARD_DEF_W;
    }
    let cols = ((body + CARD_GAP) / (CARD_DEF_W + CARD_GAP))
        .floor()
        .max(1.0);
    clamp_int(
        ((body - CARD_GAP * (cols - 1.0)) / cols).floor(),
        CARD_MIN_W,
        max_card_w(body),
    )
}

/// `widthFromDrag`: a right-edge drag moves the edge 1:1.
pub(crate) fn width_from_drag(start_w: f64, dx: f64, max_w: f64) -> f64 {
    clamp_int(
        num(start_w, CARD_DEF_W) + num(dx, 0.0),
        CARD_MIN_W,
        max_card_w(max_w),
    )
}

/// `heightFromDrag`: a bottom-edge drag down grows the card.
pub(crate) fn height_from_drag(start_h: f64, dy: f64) -> f64 {
    clamp_int(
        num(start_h, CARD_MIN_H) + num(dy, 0.0),
        CARD_MIN_H,
        CARD_MAX_H,
    )
}

/// `clampSize`.
pub(crate) fn clamp_size(s: CardSize, max_w: f64) -> CardSize {
    CardSize {
        w: clamp_int(num(s.w, CARD_DEF_W), CARD_MIN_W, max_card_w(max_w)),
        h: clamp_int(num(s.h, CARD_MIN_H), CARD_MIN_H, CARD_MAX_H),
    }
}

/// A laid-out card's rectangle, in grid order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CardRect {
    /// Left.
    pub(crate) x: f64,
    /// Top.
    pub(crate) y: f64,
    /// Width.
    pub(crate) w: f64,
    /// Height.
    pub(crate) h: f64,
}

/// A card's slot, top, bottom and center x.
type Cell = (usize, f64, f64, f64);

/// `snapSlot`: the slot a card dragged to `(x, y)` lands in, nearest row (by top edge) then
/// column; above the grid is first, below is last. `None` only for an empty grid.
pub(crate) fn snap_slot(rects: &[CardRect], x: f64, y: f64) -> Option<usize> {
    if rects.is_empty() {
        return None;
    }
    let (px, py) = (num(x, 0.0), num(y, 0.0));
    let cells: Vec<Cell> = rects
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let top = num(r.y, 0.0);
            let cx = num(r.x, 0.0) + num(r.w, 0.0).max(0.0) / 2.0;
            (i, top, top + num(r.h, 0.0).max(0.0), cx)
        })
        .collect();
    let top = cells.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
    let bottom = cells.iter().map(|c| c.2).fold(f64::NEG_INFINITY, f64::max);
    if py < top {
        return Some(0);
    }
    if py > bottom {
        return Some(rects.len() - 1);
    }
    // Rows keyed by the rounded top edge, in first-seen order, then sorted by top.
    let mut bands: Vec<(f64, Vec<Cell>)> = Vec::new();
    for c in &cells {
        let key = js_round(c.1);
        match bands.iter_mut().find(|b| b.0.total_cmp(&key).is_eq()) {
            Some(b) => b.1.push(*c),
            None => bands.push((key, vec![*c])),
        }
    }
    bands.sort_by(|a, b| a.1[0].1.total_cmp(&b.1[0].1));
    let mut best: &[Cell] = &[];
    let mut best_dist = f64::INFINITY;
    for (_, row) in &bands {
        let r_top = row.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        let r_bot = row.iter().map(|c| c.2).fold(f64::NEG_INFINITY, f64::max);
        let dist = if py < r_top {
            r_top - py
        } else if py > r_bot {
            py - r_bot
        } else {
            0.0
        };
        if dist < best_dist {
            best_dist = dist;
            best = row;
        }
    }
    let mut slot = best.first().map_or(0, |c| c.0);
    let mut best_dx = f64::INFINITY;
    for c in best {
        let d = (px - c.3).abs();
        if d < best_dx {
            best_dx = d;
            slot = c.0;
        }
    }
    Some(slot)
}

/// `reorder`: `id` moved to slot `to`; an unknown id or out-of-range slot changes nothing.
pub(crate) fn reorder(order: &[String], id: &str, to: usize) -> Vec<String> {
    let mut next = order.to_vec();
    let Some(from) = next.iter().position(|x| x == id) else {
        return next;
    };
    if to >= next.len() || to == from {
        return next;
    }
    let moved = next.remove(from);
    next.insert(to, moved);
    next
}

/// `reconcile`: new lanes append in server order, gone lanes release their order, size and share.
pub(crate) fn reconcile(layout: &LaneLayout, lane_ids: &[&str]) -> LaneLayout {
    let live: HashSet<&str> = lane_ids.iter().copied().filter(|s| !s.is_empty()).collect();
    let mut placed: HashSet<&str> = HashSet::new();
    let mut order: Vec<String> = Vec::new();
    for id in layout
        .order
        .iter()
        .map(String::as_str)
        .chain(lane_ids.iter().copied())
    {
        if live.contains(id) && placed.insert(id) {
            order.push(id.to_owned());
        }
    }
    let keep = |id: &String| order.contains(id);
    LaneLayout {
        size: layout
            .size
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), *v))
            .collect(),
        fit: layout
            .fit
            .iter()
            .filter(|(k, w)| keep(k) && fit_weight(**w).is_some())
            .map(|(k, w)| {
                let w = FitWeight {
                    fw: clamp_weight(w.fw),
                    fh: clamp_weight(w.fh),
                };
                (k.clone(), w)
            })
            .collect(),
        order,
    }
}

/// `fitWeight`: a share clamped, or `None` when it is exactly equal (what absence means).
fn fit_weight(w: FitWeight) -> Option<FitWeight> {
    let (fw, fh) = (clamp_weight(w.fw), clamp_weight(w.fh));
    let equal = |v: f64| v.total_cmp(&1.0).is_eq();
    (!(equal(fw) && equal(fh))).then_some(FitWeight { fw, fh })
}

/// `Number(v)` for a JSON value (`undefined` is `None`). Arrays and objects read as NaN.
fn js_number(v: Option<&Json>) -> f64 {
    match v {
        Some(Json::Null) => 0.0,
        Some(Json::Bool(b)) => f64::from(u8::from(*b)),
        Some(Json::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Json::String(t)) => {
            let t = t.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        _ => f64::NAN,
    }
}

/// `fitWeight` over a stored value: a clamped share, or `None` when unreadable or equal.
fn fit_weight_json(v: Option<&Json>) -> Option<FitWeight> {
    let o = v?.as_object()?;
    fit_weight(FitWeight {
        fw: js_number(o.get("fw")),
        fh: js_number(o.get("fh")),
    })
}

/// `loadLayout`: a corrupt or absent payload is an EMPTY layout, never an error. An `order` that
/// is not a clean string array discards everything; an unreadable size is dropped; a legacy
/// `cols` span migrates to px; a malformed `fit` loses only the shares.
pub(crate) fn load_layout(raw: Option<&str>) -> LaneLayout {
    let parsed: Option<Json> = raw
        .filter(|r| !r.is_empty())
        .and_then(|r| serde_json::from_str(r).ok());
    let Some(p) = parsed.as_ref().and_then(Json::as_object) else {
        return LaneLayout::default();
    };
    let Some(list) = p.get("order").and_then(Json::as_array) else {
        return LaneLayout::default();
    };
    let mut order: Vec<String> = Vec::new();
    for id in list {
        match id.as_str() {
            Some(s) if !s.is_empty() => {
                if !order.iter().any(|o| o == s) {
                    order.push(s.to_owned());
                }
            }
            _ => return LaneLayout::default(),
        }
    }
    let mut size = HashMap::new();
    match p.get("size") {
        None | Some(Json::Null) => {}
        Some(Json::Object(bag)) => {
            for id in &order {
                let Some(cell) = bag.get(id).and_then(Json::as_object) else {
                    continue;
                };
                let h = js_number(cell.get("h"));
                let w = js_number(cell.get("w"));
                let cols = js_number(cell.get("cols"));
                let w = if w.is_finite() {
                    w
                } else if cols.is_finite() {
                    cols * CARD_DEF_W + (cols - 1.0).max(0.0) * CARD_GAP
                } else {
                    f64::NAN
                };
                if h.is_finite() && w.is_finite() {
                    size.insert(id.clone(), clamp_size(CardSize { w, h }, CARD_MAX_W));
                }
            }
        }
        Some(_) => return LaneLayout::default(),
    }
    let bag = p.get("fit").and_then(Json::as_object);
    let fit = order
        .iter()
        .filter_map(|id| Some((id.clone(), fit_weight_json(bag?.get(id))?)))
        .collect();
    LaneLayout { order, size, fit }
}

/// `saveLayout`: duplicates dropped, sizes clamped, keys in `order` sequence and only non-equal
/// shares written, so an unchanged layout always serializes to the same bytes.
pub(crate) fn save_layout(l: &LaneLayout) -> String {
    let q = |s: &str| Json::from(s).to_string();
    let mut seen: HashSet<&str> = HashSet::new();
    let order: Vec<&str> = l
        .order
        .iter()
        .map(String::as_str)
        .filter(|id| !id.is_empty() && seen.insert(id))
        .collect();
    let ids: Vec<String> = order.iter().map(|id| q(id)).collect();
    let mut out = format!("{{\"order\":[{}],\"size\":{{", ids.join(","));
    let mut first = true;
    for (id, key) in order.iter().zip(&ids) {
        if let Some(s) = l.size.get(*id) {
            let c = clamp_size(*s, CARD_MAX_W);
            let _ = write!(
                out,
                "{}{key}:{{\"w\":{},\"h\":{}}}",
                if first { "" } else { "," },
                c.w,
                c.h
            );
            first = false;
        }
    }
    out.push('}');
    let fits: Vec<String> = order
        .iter()
        .zip(&ids)
        .filter_map(|(id, key)| {
            let w = fit_weight(*l.fit.get(*id)?)?;
            Some(format!("{key}:{{\"fw\":{},\"fh\":{}}}", w.fw, w.fh))
        })
        .collect();
    if !fits.is_empty() {
        let _ = write!(out, ",\"fit\":{{{}}}", fits.join(","));
    }
    out.push('}');
    out
}

/// `FitGrid`: the equal tile shape; `scroll` when even that could not fit at `FIT_MIN_*`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FitGrid {
    /// Columns.
    pub(crate) cols: usize,
    /// Rows.
    pub(crate) rows: usize,
    /// Equal tile width.
    pub(crate) card_w: f64,
    /// Equal tile height.
    pub(crate) card_h: f64,
    /// The body scrolls.
    pub(crate) scroll: bool,
}

/// `FitPlan`: lane ids per row, each row's widths and height.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FitPlan {
    /// The grid shape.
    pub(crate) grid: FitGrid,
    /// Lane ids per visual row.
    pub(crate) rows: Vec<Vec<String>>,
    /// Card widths per row.
    pub(crate) row_w: Vec<Vec<f64>>,
    /// Row heights.
    pub(crate) row_h: Vec<f64>,
}

impl FitPlan {
    /// A lane's `(w, h, row)`.
    pub(crate) fn cell(&self, id: &str) -> Option<(f64, f64, usize)> {
        self.rows.iter().enumerate().find_map(|(ri, r)| {
            let ci = r.iter().position(|x| x == id)?;
            Some((self.row_w[ri][ci], self.row_h[ri], ri))
        })
    }
}

/// `clampWeight`: rounded to 3 places; unreadable or non-positive is the equal share.
fn clamp_weight(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    js_round(v.clamp(FIT_WEIGHT_MIN, FIT_WEIGHT_MAX) * 1000.0) / 1000.0
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a lane count, far under 2^52"
)]
fn f(n: usize) -> f64 {
    n as f64
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a small non-negative whole count"
)]
fn u(v: f64) -> usize {
    v.max(0.0) as usize
}

/// `autofitSections`: the Side by side grid for sections (lane groups) of `counts` lanes in a
/// `w` by `h` body; each section starts a fresh row. `None` with nothing to tile or unmeasured.
pub(crate) fn autofit_sections(counts: &[usize], w: f64, h: f64) -> Option<FitGrid> {
    let secs: Vec<usize> = counts.iter().copied().filter(|c| *c > 0).collect();
    let (ww, hh) = (num(w, 0.0).floor(), num(h, 0.0).floor());
    if secs.is_empty() || ww <= 0.0 || hh <= 0.0 {
        return None;
    }
    let n: usize = secs.iter().sum();
    let widest = secs.iter().copied().max().unwrap_or(1);
    let rows_for = |cols: usize| secs.iter().map(|c| c.div_ceil(cols)).sum::<usize>();
    let cell_w = |cols: usize| ((ww - CARD_GAP * f(cols - 1)) / f(cols)).floor();
    let cell_h = |rows: usize| ((hh - CARD_GAP * f(rows - 1)) / f(rows)).floor();
    let mut best = None;
    let mut best_score = f64::INFINITY;
    for cols in 1..=widest {
        let rows = rows_for(cols);
        let (cw, ch) = (cell_w(cols), cell_h(rows));
        if cw < FIT_MIN_W || ch < FIT_MIN_H {
            continue;
        }
        let score = (cw / ch / FIT_ASPECT).ln().abs() + FIT_EMPTY_COST * f(rows * cols - n);
        if score < best_score {
            best_score = score;
            best = Some(FitGrid {
                cols,
                rows,
                card_w: cw,
                card_h: ch,
                scroll: false,
            });
        }
    }
    if best.is_some() {
        return best;
    }
    let cols = widest
        .min(u(((ww + CARD_GAP) / (FIT_MIN_W + CARD_GAP)).floor()))
        .max(1);
    let rows = rows_for(cols);
    let card_h = FIT_MIN_H.max(cell_h(rows));
    Some(FitGrid {
        cols,
        rows,
        card_w: cell_w(cols).max(1.0),
        card_h,
        scroll: f(rows) * card_h + CARD_GAP * f(rows - 1) > hh,
    })
}

/// `distribute`: `total` px split by `weights` in whole px summing exactly to `total`, each at
/// least `min` (degraded to the equal floor when that cannot fit).
pub(crate) fn distribute(total: f64, weights: &[f64], min: f64) -> Vec<f64> {
    let k = weights.len();
    if k == 0 {
        return Vec::new();
    }
    let t = num(total, 0.0).floor().max(0.0);
    let ws: Vec<f64> = weights.iter().map(|w| clamp_weight(*w)).collect();
    let lo = num(min, 0.0).floor().max(0.0).min((t / f(k)).floor());
    let mut pinned = vec![false; k];
    let mut raw = vec![0.0; k];
    loop {
        let rem = t - lo * f(pinned.iter().filter(|p| **p).count());
        let sw: f64 = ws
            .iter()
            .zip(&pinned)
            .filter(|(_, p)| !**p)
            .map(|(w, _)| w)
            .sum();
        let mut changed = false;
        for i in 0..k {
            if pinned[i] {
                raw[i] = lo;
                continue;
            }
            raw[i] = rem * ws[i] / sw;
            if raw[i] < lo {
                pinned[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: Vec<f64> = raw.iter().map(|v| v.floor()).collect();
    let mut left = t - out.iter().sum::<f64>();
    for (o, p) in out.iter_mut().zip(&pinned) {
        if left <= 0.0 {
            break;
        }
        if !p {
            *o += 1.0;
            left -= 1.0;
        }
    }
    out
}

/// Sections cleaned of blanks and repeats (the first place wins), empty ones dropped.
fn clean_sections(sections: &[Vec<String>]) -> Vec<Vec<String>> {
    let mut seen: HashSet<&str> = HashSet::new();
    sections
        .iter()
        .map(|s| {
            s.iter()
                .filter(|id| !id.is_empty() && seen.insert(id.as_str()))
                .cloned()
                .collect::<Vec<_>>()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// `autofitPlan`: Side by side. Every row's widths fill `w` exactly (gaps included) and, unless
/// the grid scrolls, the rows fill `h`; `fit` re-weights.
pub(crate) fn autofit_plan(
    sections: &[Vec<String>],
    w: f64,
    h: f64,
    fit: &HashMap<String, FitWeight>,
) -> Option<FitPlan> {
    let secs = clean_sections(sections);
    let grid = autofit_sections(&secs.iter().map(Vec::len).collect::<Vec<_>>(), w, h)?;
    let rows: Vec<Vec<String>> = secs
        .iter()
        .flat_map(|s| s.chunks(grid.cols).map(<[String]>::to_vec))
        .collect();
    let ww = num(w, 0.0).floor();
    let weight = |id: &String, pick: fn(&FitWeight) -> f64| {
        fit.get(id).map_or(1.0, |x| clamp_weight(pick(x)))
    };
    let row_w = rows
        .iter()
        .map(|r| {
            let ws: Vec<f64> = r.iter().map(|id| weight(id, |x| x.fw)).collect();
            distribute(ww - CARD_GAP * f(r.len() - 1), &ws, CARD_MIN_W)
        })
        .collect();
    let total_h = if grid.scroll {
        grid.card_h * f(rows.len())
    } else {
        num(h, 0.0).floor() - CARD_GAP * f(rows.len() - 1)
    };
    let hs: Vec<f64> = rows
        .iter()
        .map(|r| r.iter().map(|id| weight(id, |x| x.fh)).sum::<f64>() / f(r.len()))
        .collect();
    let row_h = distribute(total_h, &hs, CARD_MIN_H);
    Some(FitPlan {
        grid,
        rows,
        row_w,
        row_h,
    })
}

/// `shareResize`: member `idx` of a run takes `next` px; the others share the rest equally, each
/// keeping `min`; the total holds. Fewer than two members or a bad index changes nothing.
pub(crate) fn share_resize(sizes: &[f64], idx: usize, next: f64, min: f64) -> Vec<f64> {
    let s: Vec<f64> = sizes
        .iter()
        .map(|v| num(*v, 0.0).floor().max(0.0))
        .collect();
    let k = s.len();
    if k < 2 || idx >= k {
        return s;
    }
    let total: f64 = s.iter().sum();
    let lo = num(min, 0.0).floor().max(0.0).min((total / f(k)).floor());
    let mine = clamp_int(num(next, s[idx]), lo, total - lo * f(k - 1));
    let rest = distribute(total - mine, &vec![1.0; k - 1], lo);
    (0..k)
        .map(|j| match j.cmp(&idx) {
            std::cmp::Ordering::Equal => mine,
            std::cmp::Ordering::Less => rest[j],
            std::cmp::Ordering::Greater => rest[j - 1],
        })
        .collect()
}

/// `sharesOf`: px sizes as the mean-1 shares a [`FitWeight`] stores.
pub(crate) fn shares_of(sizes: &[f64]) -> Vec<f64> {
    let total: f64 = sizes.iter().map(|v| num(*v, 0.0).max(0.0)).sum();
    if sizes.is_empty() || total <= 0.0 {
        return vec![1.0; sizes.len()];
    }
    let k = f(sizes.len());
    sizes
        .iter()
        .map(|v| clamp_weight(num(*v, 0.0).max(0.0) * k / total))
        .collect()
}

/// `gridFourPlan`: two columns by two rows of the panel whatever the count; extra rows scroll; a
/// lone card keeps its column width; one column when too narrow for two minimum cards.
pub(crate) fn grid_four_plan(sections: &[Vec<String>], w: f64, h: f64) -> Option<FitPlan> {
    let (ww, hh) = (num(w, 0.0).floor(), num(h, 0.0).floor());
    if ww <= 0.0 || hh <= 0.0 {
        return None;
    }
    let secs = clean_sections(sections);
    if secs.is_empty() {
        return None;
    }
    let cols = if ww >= 2.0 * CARD_MIN_W + CARD_GAP {
        2
    } else {
        1
    };
    let col_w = distribute(ww - CARD_GAP * f(cols - 1), &vec![1.0; cols], CARD_MIN_W);
    let card_h = CARD_MIN_H.max(((hh - CARD_GAP) / 2.0).floor());
    let rows: Vec<Vec<String>> = secs
        .iter()
        .flat_map(|s| s.chunks(cols).map(<[String]>::to_vec))
        .collect();
    let n = rows.len();
    Some(FitPlan {
        grid: FitGrid {
            cols,
            rows: n,
            card_w: col_w[0],
            card_h,
            scroll: f(n) * card_h + CARD_GAP * f(n - 1) > hh,
        },
        row_w: rows.iter().map(|r| col_w[..r.len()].to_vec()).collect(),
        row_h: vec![card_h; n],
        rows,
    })
}

/// `FocusPlan`: the large agent, the strip in order, and the sizes; `one_column` when the strip
/// runs under the large card.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FocusPlan {
    /// The large agent.
    pub(crate) focus: String,
    /// The rest, in order.
    pub(crate) strip: Vec<String>,
    /// Large card width.
    pub(crate) main_w: f64,
    /// Large card height.
    pub(crate) main_h: f64,
    /// Strip width.
    pub(crate) strip_w: f64,
    /// Strip under the large card.
    pub(crate) one_column: bool,
}

/// `focusPlan`: `focus` when it is among `ids`, else the first one, large; the rest in a strip.
pub(crate) fn focus_plan(ids: &[String], focus: Option<&str>, w: f64, h: f64) -> Option<FocusPlan> {
    let (ww, hh) = (num(w, 0.0).floor(), num(h, 0.0).floor());
    if ww <= 0.0 || hh <= 0.0 {
        return None;
    }
    let list = clean_sections(&[ids.to_vec()]).pop()?;
    let main = focus
        .filter(|f| list.iter().any(|x| x == f))
        .unwrap_or(&list[0])
        .to_owned();
    let strip: Vec<String> = list.into_iter().filter(|x| *x != main).collect();
    let one_column = strip.is_empty() || ww < CARD_MIN_W + CARD_GAP + FOCUS_STRIP_W;
    Some(FocusPlan {
        focus: main,
        strip,
        main_w: if one_column {
            ww
        } else {
            ww - CARD_GAP - FOCUS_STRIP_W
        },
        main_h: CARD_MIN_H.max(hh),
        strip_w: if one_column { ww } else { FOCUS_STRIP_W },
        one_column,
    })
}

#[cfg(test)]
mod tests {
    //! Cases from `desktop/renderer/lane_layout.test.ts` (load/save and resizeShape excluded).
    use super::*;

    const NAN: f64 = f64::NAN;
    const INF: f64 = f64::INFINITY;

    fn ids(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("l{i}")).collect()
    }
    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }
    fn none() -> HashMap<String, FitWeight> {
        HashMap::new()
    }
    fn fills(p: Option<FitPlan>, w: f64, h: f64) -> FitPlan {
        let p = p.expect("plan");
        for r in &p.row_w {
            assert_eq!(r.iter().sum::<f64>() + CARD_GAP * f(r.len() - 1), w);
        }
        if !p.grid.scroll {
            assert_eq!(
                p.row_h.iter().sum::<f64>() + CARD_GAP * f(p.row_h.len() - 1),
                h
            );
        }
        p
    }
    fn g(cols: usize, rows: usize, card_w: f64, card_h: f64) -> FitGrid {
        let scroll = false;
        FitGrid {
            cols,
            rows,
            card_w,
            card_h,
            scroll,
        }
    }

    #[test]
    fn width_from_drag_tracks_1_to_1_and_clamps() {
        assert_eq!(width_from_drag(400.0, 1.0, 2000.0), 401.0);
        assert_eq!(width_from_drag(400.0, 149.0, 2000.0), 549.0);
        assert_eq!(width_from_drag(400.0, -1.0, 2000.0), 399.0);
        assert_eq!(width_from_drag(400.0, -400.0, 2000.0), CARD_MIN_W);
        assert_eq!(width_from_drag(400.0, 9000.0, 900.0), 900.0);
        assert_eq!(width_from_drag(400.0, 9000.0, 99999.0), CARD_MAX_W);
        assert_eq!(width_from_drag(400.0, 9000.0, 100.0), CARD_MIN_W);
        assert_eq!(width_from_drag(400.0, NAN, 2000.0), 400.0);
        assert_eq!(width_from_drag(400.0, INF, 2000.0), 400.0);
        assert_eq!(width_from_drag(NAN, 0.0, 2000.0), CARD_DEF_W);
        assert_eq!(width_from_drag(400.0, 100.0, NAN), 500.0);
    }

    #[test]
    fn max_and_default_card_w() {
        assert_eq!(max_card_w(900.0), 900.0);
        assert_eq!(max_card_w(100.0), CARD_MIN_W);
        assert_eq!(max_card_w(99999.0), CARD_MAX_W);
        for b in [0.0, -50.0, NAN, INF] {
            assert_eq!(max_card_w(b), CARD_MAX_W);
        }
        assert_eq!(default_card_w(1180.0), 386.0);
        assert_eq!(default_card_w(920.0), CARD_DEF_W);
        assert_eq!(default_card_w(1229.0), ((1229.0f64 - 20.0) / 3.0).floor());
        assert_eq!(default_card_w(280.0), 280.0);
        assert_eq!(default_card_w(100.0), CARD_MIN_W);
        for b in [0.0, NAN, -1.0] {
            assert_eq!(default_card_w(b), CARD_DEF_W);
        }
        let mut body = CARD_DEF_W;
        while body <= 2000.0 {
            let w = default_card_w(body);
            let cols = ((body + CARD_GAP) / (CARD_DEF_W + CARD_GAP)).floor();
            assert!(cols * w + (cols - 1.0) * CARD_GAP <= body);
            assert!(w >= CARD_DEF_W && w <= max_card_w(body));
            body += 7.0;
        }
    }

    #[test]
    fn height_from_drag_grows_down_and_clamps() {
        assert_eq!(height_from_drag(300.0, 100.0), 400.0);
        assert_eq!(height_from_drag(300.0, -100.0), 200.0);
        assert_eq!(height_from_drag(CARD_MIN_H, -500.0), CARD_MIN_H);
        assert_eq!(height_from_drag(200.0, 99999.0), CARD_MAX_H);
        assert_eq!(height_from_drag(-50.0, 0.0), CARD_MIN_H);
        assert_eq!(height_from_drag(300.0, NAN), 300.0);
        assert_eq!(height_from_drag(300.0, -INF), 300.0);
        assert_eq!(height_from_drag(NAN, 0.0), CARD_MIN_H);
    }

    #[test]
    fn clamp_size_both_axes() {
        let s = |w, h| CardSize { w, h };
        assert_eq!(
            clamp_size(s(99999.0, 99999.0), 99999.0),
            s(CARD_MAX_W, CARD_MAX_H)
        );
        assert_eq!(clamp_size(s(0.0, 10.0), 2000.0), s(CARD_MIN_W, CARD_MIN_H));
        assert_eq!(clamp_size(s(1200.0, 300.0), 900.0), s(900.0, 300.0));
        assert_eq!(clamp_size(s(NAN, NAN), 2000.0), s(CARD_DEF_W, CARD_MIN_H));
    }

    #[test]
    fn snap_slot_rows_then_columns() {
        let r = |x, y, w, h| CardRect { x, y, w, h };
        let grid = [
            r(0.0, 0.0, 300.0, 200.0),
            r(310.0, 0.0, 300.0, 200.0),
            r(0.0, 210.0, 300.0, 200.0),
            r(310.0, 210.0, 300.0, 200.0),
        ];
        assert_eq!(snap_slot(&grid, 100.0, 100.0), Some(0));
        assert_eq!(snap_slot(&grid, 450.0, 100.0), Some(1));
        assert_eq!(snap_slot(&grid, 100.0, 300.0), Some(2));
        assert_eq!(snap_slot(&grid, 450.0, 300.0), Some(3));
        assert_eq!(snap_slot(&grid, 100.0, 9999.0), Some(3));
        assert_eq!(snap_slot(&grid, 450.0, -50.0), Some(0));
        assert_eq!(snap_slot(&grid, 100.0, 195.0), Some(0));
        assert_eq!(snap_slot(&grid, 100.0, 215.0), Some(2));
        let mixed = [
            r(0.0, 0.0, 300.0, 400.0),
            r(310.0, 0.0, 300.0, 100.0),
            r(0.0, 410.0, 300.0, 100.0),
            r(310.0, 410.0, 300.0, 100.0),
        ];
        assert_eq!(snap_slot(&mixed, 460.0, 350.0), Some(1));
        assert_eq!(snap_slot(&mixed, 100.0, 350.0), Some(0));
        assert_eq!(snap_slot(&mixed, 460.0, 440.0), Some(3));
        assert_eq!(snap_slot(&[], 100.0, 100.0), None);
        assert_eq!(snap_slot(&grid[..1], 9999.0, 9999.0), Some(0));
        let junk = [r(NAN, NAN, NAN, NAN), r(310.0, 0.0, 300.0, 200.0)];
        assert!(snap_slot(&junk, NAN, NAN).is_some());
    }

    #[test]
    fn reorder_moves_or_does_nothing() {
        let o = v(&["a", "b", "c"]);
        assert_eq!(reorder(&o, "a", 2), v(&["b", "c", "a"]));
        assert_eq!(reorder(&o, "c", 0), v(&["c", "a", "b"]));
        assert_eq!(reorder(&o, "a", 1), v(&["b", "a", "c"]));
        assert_eq!(reorder(&o, "ghost", 0), o);
        assert_eq!(reorder(&o, "a", 3), o);
        assert_eq!(reorder(&o, "b", 1), o);
    }

    #[test]
    fn reconcile_appends_drops_and_keeps_order() {
        let sz = CardSize { w: 610.0, h: 300.0 };
        let l = LaneLayout {
            order: v(&["a"]),
            size: HashMap::from([("a".into(), sz)]),
            fit: none(),
        };
        let r = reconcile(&l, &["a", "b", "c"]);
        assert_eq!(r.order, v(&["a", "b", "c"]));
        assert_eq!(r.size.len(), 1);
        let l = LaneLayout {
            order: v(&["a", "b"]),
            size: HashMap::from([("a".into(), sz), ("b".into(), sz)]),
            fit: none(),
        };
        let r = reconcile(&l, &["a"]);
        assert_eq!(r.order, v(&["a"]));
        assert!(!r.size.contains_key("b"));
        let l = LaneLayout {
            order: v(&["c", "a", "b"]),
            ..LaneLayout::default()
        };
        assert_eq!(
            reconcile(&l, &["b", "c", "a", "d"]).order,
            v(&["c", "a", "b", "d"])
        );
        assert_eq!(
            reconcile(&LaneLayout::default(), &["a", "a", "", "b"]).order,
            v(&["a", "b"])
        );
        let l = LaneLayout {
            order: v(&["a", "b"]),
            size: HashMap::new(),
            fit: HashMap::from([
                ("a".into(), FitWeight { fw: 2.0, fh: 1.0 }),
                ("b".into(), FitWeight { fw: 0.5, fh: 1.0 }),
            ]),
        };
        let r = reconcile(&l, &["a", "c"]);
        assert_eq!(
            r.fit,
            HashMap::from([("a".into(), FitWeight { fw: 2.0, fh: 1.0 })])
        );
    }

    #[test]
    fn load_layout_corrupt_is_empty() {
        let raws = [
            None,
            Some(""),
            Some("not json"),
            Some("{}"),
            Some(r#"{"order":"nope"}"#),
            Some(r#"{"order":[1,2]}"#),
            Some("null"),
            Some("[]"),
            Some("7"),
            Some(r#"{"order":["a"],"size":7}"#),
            Some(r#"{"order":["a",""]}"#),
        ];
        for raw in raws {
            assert_eq!(load_layout(raw), LaneLayout::default(), "{raw:?}");
        }
    }

    #[test]
    fn save_load_round_trip_and_canonical() {
        let l = LaneLayout {
            order: v(&["lane-1", "lane-2"]),
            size: HashMap::from([
                ("lane-1".into(), CardSize { w: 610.0, h: 320.0 }),
                ("lane-2".into(), CardSize { w: 300.0, h: 150.0 }),
            ]),
            fit: none(),
        };
        let raw = save_layout(&l);
        assert_eq!(load_layout(Some(&raw)), l);
        assert_eq!(save_layout(&load_layout(Some(&raw))), raw);
        let one = |w, h| LaneLayout {
            order: v(&["a"]),
            size: HashMap::from([("a".into(), CardSize { w, h })]),
            fit: none(),
        };
        let dup = LaneLayout {
            order: v(&["a", "a"]),
            ..one(610.0, 300.0)
        };
        assert_eq!(save_layout(&dup), save_layout(&one(610.0, 300.0)));
        assert_eq!(
            save_layout(&one(99999.0, 1.0)),
            r#"{"order":["a"],"size":{"a":{"w":2400,"h":150}}}"#
        );
    }

    #[test]
    fn load_layout_clamps_drops_and_migrates() {
        let sz = |raw: &str, id: &str| load_layout(Some(raw)).size.get(id).copied();
        let s = |w, h| Some(CardSize { w, h });
        assert_eq!(
            sz(r#"{"order":["a"],"size":{"a":{"w":99999,"h":99999}}}"#, "a"),
            s(CARD_MAX_W, CARD_MAX_H)
        );
        let r = load_layout(Some(
            r#"{"order":["a","b"],"size":{"a":{"w":"x","h":null},"b":{"w":610,"h":300}}}"#,
        ));
        assert_eq!(r.order, v(&["a", "b"]));
        assert_eq!(
            (r.size.get("a"), r.size.get("b").copied()),
            (None, s(610.0, 300.0))
        );
        let r = load_layout(Some(
            r#"{"order":["a"],"size":{"a":{"w":300,"h":200},"ghost":{"w":610,"h":300}}}"#,
        ));
        assert_eq!(r.size.len(), 1);
        let raw = r#"{"order":["a","b","c"],"size":{"a":{"cols":2,"h":320},"b":{"cols":1,"h":150},"c":{"cols":3,"h":400}}}"#;
        assert_eq!(sz(raw, "a"), s(610.0, 320.0));
        assert_eq!(sz(raw, "b"), s(300.0, 150.0));
        assert_eq!(sz(raw, "c"), s(920.0, 400.0));
        assert_eq!(
            sz(
                r#"{"order":["a"],"size":{"a":{"w":480,"cols":6,"h":300}}}"#,
                "a"
            ),
            s(480.0, 300.0)
        );
        assert_eq!(
            sz(
                r#"{"order":["a"],"size":{"a":{"cols":"wide","h":300}}}"#,
                "a"
            ),
            None
        );
    }

    #[test]
    fn layout_fit_persistence() {
        assert!(
            load_layout(Some(r#"{"order":["a"],"size":{"a":{"w":610,"h":300}}}"#))
                .fit
                .is_empty()
        );
        let bare = LaneLayout {
            order: v(&["a"]),
            ..LaneLayout::default()
        };
        assert_eq!(save_layout(&bare), r#"{"order":["a"],"size":{}}"#);
        let eq = LaneLayout {
            fit: HashMap::from([("a".into(), FitWeight { fw: 1.0, fh: 1.0 })]),
            ..bare
        };
        assert_eq!(save_layout(&eq), r#"{"order":["a"],"size":{}}"#);
        let l = load_layout(Some(
            r#"{"order":["a"],"size":{"a":{"w":610,"h":300}},"autofit":false}"#,
        ));
        assert_eq!(
            save_layout(&l),
            r#"{"order":["a"],"size":{"a":{"w":610,"h":300}}}"#
        );
        let l = LaneLayout {
            order: v(&["a", "b"]),
            size: HashMap::new(),
            fit: HashMap::from([
                ("a".into(), FitWeight { fw: 1.5, fh: 0.75 }),
                ("b".into(), FitWeight { fw: 1.0, fh: 1.0 }),
            ]),
        };
        let raw = save_layout(&l);
        assert_eq!(
            load_layout(Some(&raw)).fit,
            HashMap::from([("a".into(), FitWeight { fw: 1.5, fh: 0.75 })])
        );
        assert_eq!(save_layout(&load_layout(Some(&raw))), raw);
        let fit = |raw: &str| load_layout(Some(raw)).fit;
        assert_eq!(
            fit(r#"{"order":["a"],"size":{},"fit":{"a":{"fw":999,"fh":1}}}"#),
            HashMap::from([(
                "a".into(),
                FitWeight {
                    fw: FIT_WEIGHT_MAX,
                    fh: 1.0
                }
            )])
        );
        assert!(fit(r#"{"order":["a"],"size":{},"fit":{"a":{"fw":"x","fh":-2}}}"#).is_empty());
        let junk = load_layout(Some(
            r#"{"order":["a"],"size":{"a":{"w":610,"h":300}},"fit":7}"#,
        ));
        assert_eq!(
            (junk.order.len(), junk.size.len(), junk.fit.len()),
            (1, 1, 0)
        );
    }

    #[test]
    fn autofit_grid_shapes() {
        let shapes: Vec<String> = (1..=8)
            .map(|n| {
                let g = autofit_sections(&[n], 1600.0, 900.0).expect("grid");
                assert!(!g.scroll && g.cols * g.rows >= n && (g.rows - 1) * g.cols < n);
                format!("{}x{}", g.cols, g.rows)
            })
            .collect();
        assert_eq!(
            shapes,
            ["1x1", "2x1", "2x2", "2x2", "3x2", "3x2", "4x2", "4x2"]
        );
        assert_eq!(
            autofit_sections(&[4], 1200.0, 800.0),
            Some(g(2, 2, 595.0, 395.0))
        );
        assert_eq!(
            autofit_sections(&[4], 1800.0, 500.0),
            Some(g(4, 1, 442.0, 500.0))
        );
        assert_eq!(
            autofit_sections(&[3], 3000.0, 400.0),
            Some(g(3, 1, 993.0, 400.0))
        );
        assert_eq!(
            autofit_sections(&[4], 400.0, 2000.0),
            Some(g(1, 4, 400.0, 492.0))
        );
        assert_eq!(
            autofit_sections(&[6], 700.0, 400.0),
            Some(g(2, 3, 345.0, FIT_MIN_H)).map(|g| FitGrid { scroll: true, ..g })
        );
        assert_eq!(
            autofit_sections(&[2], 300.0, 1000.0),
            Some(g(1, 2, 300.0, 495.0))
        );
        for (n, w, h) in [
            (0, 1200.0, 800.0),
            (4, 0.0, 800.0),
            (4, 1200.0, 0.0),
            (4, NAN, 800.0),
            (4, 1200.0, INF),
        ] {
            assert_eq!(autofit_sections(&[n], w, h), None);
        }
        assert_eq!(
            autofit_sections(&[3, 1], 1200.0, 800.0),
            Some(g(3, 2, 393.0, 395.0))
        );
        assert_eq!(
            autofit_sections(&[0, 2], 1200.0, 800.0),
            autofit_sections(&[2], 1200.0, 800.0)
        );
    }

    #[test]
    fn distribute_whole_px() {
        assert_eq!(distribute(1190.0, &[1.0, 1.0], 0.0), [595.0, 595.0]);
        assert_eq!(
            distribute(1000.0, &[1.0, 1.0, 1.0], 0.0),
            [334.0, 333.0, 333.0]
        );
        let r = distribute(1190.0, &[2.0, 1.0], 0.0);
        assert_eq!(r[0] + r[1], 1190.0);
        assert!(r[0] > r[1]);
        assert_eq!(
            distribute(1180.0, &[10.0, 1.0, 1.0], CARD_MIN_W),
            [1180.0 - 2.0 * CARD_MIN_W, CARD_MIN_W, CARD_MIN_W]
        );
        let r = distribute(500.0, &[1.0, 1.0, 1.0], 260.0);
        assert_eq!(r.iter().sum::<f64>(), 500.0);
        assert_eq!(
            distribute(600.0, &[NAN, -1.0, 0.0], 0.0),
            [200.0, 200.0, 200.0]
        );
        assert_eq!(distribute(NAN, &[1.0, 1.0], 0.0), [0.0, 0.0]);
        assert_eq!(distribute(100.0, &[], 0.0), Vec::<f64>::new());
    }

    #[test]
    fn autofit_plan_fills() {
        let p = fills(
            autofit_plan(&[ids(4)], 1200.0, 800.0, &none()),
            1200.0,
            800.0,
        );
        assert_eq!(p.rows, [v(&["l1", "l2"]), v(&["l3", "l4"])]);
        assert_eq!(p.cell("l4").map(|c| (c.0, c.1)), Some((595.0, 395.0)));
        for (w, h) in [
            (1600.0, 900.0),
            (3000.0, 400.0),
            (420.0, 2400.0),
            (1201.0, 777.0),
        ] {
            for n in 1..=8 {
                fills(autofit_plan(&[ids(n)], w, h, &none()), w, h);
            }
        }
        let p = fills(
            autofit_plan(&[ids(3)], 1600.0, 900.0, &none()),
            1600.0,
            900.0,
        );
        assert_eq!(p.cell("l3").map(|c| c.0), Some(1600.0));
        let p = fills(autofit_plan(&[ids(6)], 700.0, 400.0, &none()), 700.0, 400.0);
        assert!(p.grid.scroll);
        let fit = HashMap::from([
            ("l1".into(), FitWeight { fw: 2.0, fh: 1.5 }),
            ("l2".into(), FitWeight { fw: 1.0, fh: 1.5 }),
        ]);
        let p = fills(autofit_plan(&[ids(4)], 1200.0, 800.0, &fit), 1200.0, 800.0);
        assert!(p.row_w[0][0] > p.row_w[0][1]);
        assert_eq!(p.row_w[1][0], p.row_w[1][1]);
        assert!(p.row_h[0] > p.row_h[1]);
        let p = fills(
            autofit_plan(&[v(&["a", "b", "c"]), v(&["d"])], 1200.0, 800.0, &none()),
            1200.0,
            800.0,
        );
        assert_eq!(p.cell("d").map(|c| (c.0, c.2)), Some((1200.0, 1)));
        let q = autofit_plan(
            &[v(&["a", "a", ""]), vec![], v(&["a", "b"])],
            1200.0,
            800.0,
            &none(),
        );
        assert_eq!(q.map(|q| q.rows), Some(vec![v(&["a"]), v(&["b"])]));
        assert_eq!(autofit_plan(&[], 1200.0, 800.0, &none()), None);
        assert_eq!(autofit_plan(&[ids(2)], 0.0, 800.0, &none()), None);
    }

    #[test]
    fn share_resize_and_shares_of() {
        assert_eq!(
            share_resize(&[400.0, 400.0, 400.0], 0, 600.0, 260.0),
            [600.0, 300.0, 300.0]
        );
        assert_eq!(
            share_resize(&[400.0, 400.0, 400.0], 1, 500.0, 260.0),
            [350.0, 500.0, 350.0]
        );
        assert_eq!(
            share_resize(&[400.0, 400.0, 400.0], 0, 1000.0, 260.0),
            [680.0, 260.0, 260.0]
        );
        assert_eq!(
            share_resize(&[400.0, 400.0, 400.0], 2, 10.0, 260.0),
            [470.0, 470.0, 260.0]
        );
        for next in [-50.0, 0.0, 333.0, 9999.0, NAN] {
            assert_eq!(
                share_resize(&[300.0, 500.0, 400.0], 1, next, 260.0)
                    .iter()
                    .sum::<f64>(),
                1200.0
            );
        }
        assert_eq!(share_resize(&[1200.0], 0, 600.0, 260.0), [1200.0]);
        assert_eq!(
            share_resize(&[400.0, 400.0], 5, 600.0, 260.0),
            [400.0, 400.0]
        );
        assert_eq!(shares_of(&[600.0, 300.0, 300.0]), [1.5, 0.75, 0.75]);
        assert_eq!(shares_of(&[395.0, 395.0]), [1.0, 1.0]);
        assert_eq!(shares_of(&[0.0, 0.0]), [1.0, 1.0]);
        let p = autofit_plan(&[ids(2)], 1200.0, 800.0, &none()).expect("plan");
        let px = share_resize(&p.row_w[0], 0, 700.0, CARD_MIN_W);
        let s = shares_of(&px);
        let fit = HashMap::from([
            ("l1".into(), FitWeight { fw: s[0], fh: 1.0 }),
            ("l2".into(), FitWeight { fw: s[1], fh: 1.0 }),
        ]);
        assert_eq!(
            autofit_plan(&[ids(2)], 1200.0, 800.0, &fit)
                .expect("plan")
                .row_w[0],
            px
        );
    }

    #[test]
    fn grid_four_plan_two_by_two() {
        let p = fills(grid_four_plan(&[ids(4)], 1200.0, 800.0), 1200.0, 800.0);
        assert_eq!(p.rows, [v(&["l1", "l2"]), v(&["l3", "l4"])]);
        let p = grid_four_plan(&[ids(3)], 1200.0, 800.0).expect("plan");
        assert_eq!(p.cell("l3"), Some((595.0, 395.0, 1)));
        assert!(!p.grid.scroll);
        let p = grid_four_plan(&[ids(5)], 1200.0, 800.0).expect("plan");
        assert_eq!(p.cell("l5"), Some((595.0, 395.0, 2)));
        assert!(p.grid.scroll);
        assert_eq!(
            grid_four_plan(&[v(&["a"]), v(&["b", "c"])], 1200.0, 800.0).map(|p| p.rows),
            Some(vec![v(&["a"]), v(&["b", "c"])])
        );
        assert_eq!(
            grid_four_plan(&[ids(4)], 1200.0, 200.0)
                .and_then(|p| p.cell("l1"))
                .map(|c| c.1),
            Some(CARD_MIN_H)
        );
        let nw = 2.0 * CARD_MIN_W + CARD_GAP - 1.0;
        let n = grid_four_plan(&[ids(2)], nw, 800.0).expect("plan");
        assert_eq!((n.grid.cols, n.cell("l1").map(|c| c.0)), (1, Some(nw)));
        assert_eq!(grid_four_plan(&[], 1200.0, 800.0), None);
        assert_eq!(grid_four_plan(&[ids(2)], 1200.0, NAN), None);
    }

    #[test]
    fn focus_plan_large_and_strip() {
        let p = focus_plan(&v(&["a", "b", "c"]), Some("b"), 1200.0, 700.0).expect("plan");
        assert_eq!(
            p,
            FocusPlan {
                focus: "b".into(),
                strip: v(&["a", "c"]),
                main_w: 1200.0 - CARD_GAP - FOCUS_STRIP_W,
                main_h: 700.0,
                strip_w: FOCUS_STRIP_W,
                one_column: false,
            }
        );
        assert_eq!(
            focus_plan(&v(&["a", "b"]), Some("gone"), 1200.0, 700.0).map(|p| p.focus),
            Some("a".into())
        );
        assert_eq!(
            focus_plan(&v(&["a", "b"]), None, 1200.0, 700.0).map(|p| p.focus),
            Some("a".into())
        );
        let one = focus_plan(&v(&["a"]), Some("a"), 1200.0, 700.0).expect("plan");
        assert!(one.one_column);
        assert_eq!(one.main_w, 1200.0);
        let n = focus_plan(
            &v(&["a", "b"]),
            Some("a"),
            CARD_MIN_W + CARD_GAP + FOCUS_STRIP_W - 1.0,
            700.0,
        )
        .expect("plan");
        assert!(n.one_column);
        assert_eq!(n.main_w, n.strip_w);
        assert_eq!(
            focus_plan(&v(&["a", "b"]), Some("a"), 1200.0, 40.0).map(|p| p.main_h),
            Some(CARD_MIN_H)
        );
        assert_eq!(focus_plan(&[], Some("a"), 1200.0, 700.0), None);
        assert_eq!(focus_plan(&v(&["a"]), Some("a"), 0.0, 700.0), None);
    }
}
