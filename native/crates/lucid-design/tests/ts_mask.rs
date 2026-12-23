// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/mask.test.ts`.

use lucid_design::geom::mask::{
    MaskError, MaskOp, apply_mask, combine_masks, feather_mask, grow_shrink_mask,
    hint_from_strokes, invert_mask, mask_area, mask_bbox, rasterize_stroke, simplify_polyline,
    strokes_to_prompts, trace_contours,
};
use lucid_design::types::{
    BrushStroke, HintIntent, MaskData, RasterData, Rect, StrokeMode, StrokePoint,
};
use lucid_design::util::is_valid_id;

fn blank(width: u32, height: u32) -> MaskData {
    MaskData {
        width,
        height,
        alpha: vec![0; usize::try_from(width * height).expect("small")],
    }
}

fn index(m: &MaskData, x: u32, y: u32) -> usize {
    usize::try_from(y * m.width + x).expect("small")
}

/// Fills `width` by `height` pixels from `(left, top)`.
fn fill_rect(mut mask: MaskData, [left, top, width, height]: [u32; 4], value: u8) -> MaskData {
    for y in top..top + height {
        for x in left..left + width {
            let i = index(&mask, x, y);
            mask.alpha[i] = value;
        }
    }
    mask
}

fn at(m: &MaskData, x: u32, y: u32) -> u8 {
    m.alpha[index(m, x, y)]
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

fn stroke(points: &[[f64; 2]], radius: f64, hardness: f64, mode: StrokeMode) -> BrushStroke {
    BrushStroke {
        points: points
            .iter()
            .map(|&[x, y]| StrokePoint { x, y, p: None })
            .collect(),
        radius,
        hardness,
        mode,
    }
}

fn paint(m: &mut MaskData, s: &BrushStroke) {
    rasterize_stroke(m, s, 0.0, 0.0).expect("valid stroke");
}

/// Distance from `(px, py)` to the segment `a`-`b`.
fn segment_distance([px, py]: [f64; 2], [ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> f64 {
    let (vx, vy) = (bx - ax, by - ay);
    let t = (((px - ax) * vx + (py - ay) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    pxfm::f_hypot(px - ax - t * vx, py - ay - t * vy)
}

#[test]
fn a_horizontal_stroke_covers_its_centerline_and_nothing_far() {
    let mut m = blank(100, 40);
    let points = [[10.0, 20.0], [50.0, 20.0], [90.0, 20.0]];
    paint(&mut m, &stroke(&points, 5.0, 1.0, StrokeMode::Add));
    for x in 10..90 {
        assert_eq!((at(&m, x, 19), at(&m, x, 20)), (255, 255), "{x}");
    }
    for y in 0..40_u32 {
        for x in 0..100_u32 {
            let center = [f64::from(x) + 0.5, f64::from(y) + 0.5];
            if segment_distance(center, [10.0, 20.0], [90.0, 20.0]) > 6.0 {
                assert_eq!(at(&m, x, y), 0, "{x},{y}");
            }
        }
    }
}

#[test]
fn the_mask_offset_maps_document_coordinates_into_pixels() {
    let mut m = blank(20, 20);
    let s = stroke(&[[110.0, 210.0]], 3.0, 1.0, StrokeMode::Add);
    rasterize_stroke(&mut m, &s, 100.0, 200.0).expect("valid");
    assert_eq!((at(&m, 9, 9), at(&m, 10, 10), at(&m, 0, 0)), (255, 255, 0));
    assert!(mask_bbox(&m, 1).expect("well formed").is_some());
}

#[test]
fn subtract_clears_what_add_painted() {
    let mut m = blank(100, 40);
    let points = [[10.0, 20.0], [90.0, 20.0]];
    paint(&mut m, &stroke(&points, 5.0, 0.5, StrokeMode::Add));
    assert!(mask_area(&m, 1).expect("ok") > 0);
    paint(&mut m, &stroke(&points, 8.0, 1.0, StrokeMode::Subtract));
    assert_eq!(mask_area(&m, 1), Ok(0));
}

#[test]
fn soft_brushes_fall_off_monotonically() {
    let mut m = blank(60, 60);
    paint(&mut m, &stroke(&[[30.0, 30.0]], 20.0, 0.0, StrokeMode::Add));
    for x in 30..59 {
        assert!(at(&m, x + 1, 30) <= at(&m, x, 30));
    }
    assert!(at(&m, 30, 30) > 240);
    assert_eq!(at(&m, 50, 30), 0);
}

#[test]
fn bad_radii_are_refused_and_non_finite_points_ignored() {
    let mut m = blank(10, 10);
    for radius in [0.0, 5000.0, f64::NAN, -1.0] {
        let s = stroke(&[[1.0, 1.0]], radius, 1.0, StrokeMode::Add);
        assert_eq!(
            rasterize_stroke(&mut m, &s, 0.0, 0.0),
            Err(MaskError::BrushRadius),
            "{radius}"
        );
    }
    let points = [[f64::NAN, 1.0], [5.0, f64::INFINITY]];
    paint(&mut m, &stroke(&points, 2.0, 1.0, StrokeMode::Add));
    assert_eq!(mask_area(&m, 1), Ok(0));
    let s = stroke(&[[1.0, 1.0]], 1.0, 1.0, StrokeMode::Add);
    assert_eq!(
        rasterize_stroke(&mut m, &s, f64::NAN, 0.0),
        Err(MaskError::Offset)
    );
}

#[test]
fn a_segment_whose_length_overflows_terminates() {
    let mut m = blank(10, 10);
    let points = [[5.0, 5.0], [-1e308, 0.0], [1e308, 0.0]];
    paint(&mut m, &stroke(&points, 2.0, 1.0, StrokeMode::Add));
    assert_eq!(at(&m, 5, 5), 255, "the first point is still stamped");
}

#[test]
fn feather_is_monotonic_across_an_edge() {
    let m = fill_rect(blank(80, 80), [16, 16, 48, 48], 255);
    let f = feather_mask(&m, 6.0).expect("ok");
    for x in 40..79 {
        assert!(at(&f, x + 1, 40) <= at(&f, x, 40));
    }
    assert_eq!((at(&f, 40, 40), at(&f, 0, 0)), (255, 0));
    assert!(at(&f, 63, 40) > 0 && at(&f, 63, 40) < 255);
    assert_eq!(feather_mask(&m, 0.0).expect("ok").alpha, m.alpha);
    assert_eq!(feather_mask(&m, -1.0), Err(MaskError::FeatherRadius));
}

#[test]
fn grow_then_shrink_restores_a_square() {
    let m = fill_rect(blank(64, 64), [20, 20, 20, 20], 255);
    let grown = grow_shrink_mask(&m, 5.0).expect("ok");
    assert_eq!(mask_area(&grown, 128), Ok(30 * 30));
    assert_eq!(mask_bbox(&grown, 1), Ok(Some(rect(15.0, 15.0, 30.0, 30.0))));
    let back = grow_shrink_mask(&grown, -5.0).expect("ok");
    assert!(mask_area(&back, 128).expect("ok").abs_diff(400) <= 8);
    let shrunk = grow_shrink_mask(&m, -3.0).expect("ok");
    assert_eq!(
        mask_bbox(&shrunk, 1),
        Ok(Some(rect(23.0, 23.0, 14.0, 14.0)))
    );
    assert_eq!(grow_shrink_mask(&m, f64::NAN), Err(MaskError::GrowAmount));
}

#[test]
fn bbox_and_area_of_known_shapes() {
    let mut m = fill_rect(blank(12, 12), [3, 5, 5, 5], 255);
    m.alpha[0] = 50;
    assert_eq!(mask_bbox(&m, 128), Ok(Some(rect(3.0, 5.0, 5.0, 5.0))));
    assert_eq!(mask_bbox(&m, 1), Ok(Some(rect(0.0, 0.0, 8.0, 10.0))));
    assert_eq!((mask_area(&m, 128), mask_area(&m, 1)), (Ok(25), Ok(26)));
    assert_eq!(mask_bbox(&blank(5, 5), 1), Ok(None));
    m.alpha.pop();
    assert_eq!(mask_area(&m, 1), Err(MaskError::Malformed("mask")));
}

fn extent(c: &[[f64; 2]], axis: usize) -> (f64, f64) {
    c.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[axis]), hi.max(p[axis]))
        })
}

#[test]
fn a_filled_rectangle_yields_one_closed_contour_on_the_edge_lattice() {
    let m = fill_rect(blank(10, 10), [2, 3, 4, 5], 255);
    let contours = trace_contours(&m, 128).expect("ok");
    assert_eq!(contours.len(), 1);
    let c = &contours[0];
    assert_eq!(extent(c, 0), (2.0, 6.0));
    assert_eq!(extent(c, 1), (3.0, 8.0));
    assert_ne!(c[0], c[c.len() - 1]);
    for (i, a) in c.iter().enumerate() {
        let b = c[(i + 1) % c.len()];
        assert!(pxfm::f_hypot(b[0] - a[0], b[1] - a[1]) <= 1.0 + 1e-9);
        assert!((a[0] * 2.0).fract() == 0.0 && (a[1] * 2.0).fract() == 0.0);
        assert!(!c[..i].contains(a), "repeated point");
    }
}

#[test]
fn a_ring_yields_an_outer_contour_and_a_hole() {
    let m = fill_rect(blank(20, 20), [3, 3, 14, 14], 255);
    let m = fill_rect(m, [7, 7, 6, 6], 0);
    assert_eq!(trace_contours(&m, 128).expect("ok").len(), 2);
}

#[test]
fn a_shape_on_the_border_closes_and_an_empty_mask_has_none() {
    let m = fill_rect(blank(5, 5), [0, 0, 5, 5], 255);
    let contours = trace_contours(&m, 128).expect("ok");
    assert_eq!(contours.len(), 1);
    assert_eq!(extent(&contours[0], 0), (0.0, 5.0));
    assert_eq!(
        trace_contours(&blank(5, 5), 128),
        Ok(Vec::<Vec<[f64; 2]>>::new())
    );
}

#[test]
fn diagonal_pixels_are_separate_contours() {
    let mut m = blank(4, 4);
    m.alpha[5] = 255;
    m.alpha[10] = 255;
    assert_eq!(trace_contours(&m, 128).expect("ok").len(), 2);
}

#[test]
fn simplify_collapses_collinear_points_and_keeps_corners() {
    let line: Vec<[f64; 2]> = (0..11).map(|i| [f64::from(i), 0.0]).collect();
    assert_eq!(
        simplify_polyline(&line, 0.1),
        Ok(vec![[0.0, 0.0], [10.0, 0.0]])
    );
    let corner = [
        [0.0, 0.0],
        [5.0, 0.0],
        [10.0, 0.0],
        [10.0, 5.0],
        [10.0, 10.0],
    ];
    assert_eq!(
        simplify_polyline(&corner, 0.1),
        Ok(vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]])
    );
    assert_eq!(simplify_polyline(&line, -1.0), Err(MaskError::Tolerance));
}

#[test]
fn simplify_handles_unbalanced_splits_without_recursion() {
    // A zigzag peels one point per split: a recursive RDP would nest 30k frames deep here.
    let zigzag: Vec<[f64; 2]> = (0..30_000_u32)
        .map(|i| [f64::from(i), f64::from(i % 2) * 3.0])
        .collect();
    assert_eq!(simplify_polyline(&zigzag, 1.0), Ok(zigzag));
    let smooth: Vec<[f64; 2]> = (0..100_000_u32)
        .map(|i| [f64::from(i), pxfm::f_sin(f64::from(i) / 5000.0) * 100.0])
        .collect();
    let out = simplify_polyline(&smooth, 0.5).expect("ok");
    assert!(out.len() > 2 && out.len() < 1000, "{}", out.len());
}

#[test]
fn alpha_is_scaled_by_coverage_and_zero_outside_the_mask() {
    let raster = RasterData {
        width: 3,
        height: 1,
        rgba: vec![200; 12],
    };
    let mask = MaskData {
        width: 1,
        height: 1,
        alpha: vec![128],
    };
    let out = apply_mask(&raster, &mask, 1, 0).expect("ok");
    assert_eq!(
        out.rgba,
        [200, 200, 200, 0, 200, 200, 200, 100, 200, 200, 200, 0]
    );
    let short = RasterData { width: 4, ..raster };
    assert_eq!(
        apply_mask(&short, &mask, 0, 0),
        Err(MaskError::MalformedRaster)
    );
}

#[test]
fn invert_and_combine() {
    let plane = |alpha: [u8; 2]| MaskData {
        width: 2,
        height: 1,
        alpha: alpha.to_vec(),
    };
    let (a, b) = (plane([200, 10]), plane([100, 50]));
    assert_eq!(invert_mask(&a).expect("ok").alpha, [55, 245]);
    let combined = |op| combine_masks(&a, &b, op).expect("ok").alpha;
    assert_eq!(combined(MaskOp::Add), [200, 50]);
    assert_eq!(combined(MaskOp::Subtract), [155, 10]);
    assert_eq!(combined(MaskOp::Intersect), [100, 10]);
    assert_eq!(
        combine_masks(&a, &blank(1, 2), MaskOp::Add),
        Err(MaskError::SizeMismatch)
    );
}

#[test]
fn a_hint_cleans_the_label_and_shifts_the_bbox() {
    let m = fill_rect(blank(20, 20), [4, 5, 3, 2], 255);
    let strokes = [stroke(
        &[[1.0, 2.0], [f64::NAN, 0.0]],
        4.0,
        0.5,
        StrokeMode::Add,
    )];
    let label = "cat\u{0}\u{202e} head\u{7}";
    let hint = |id: &str, strokes: &[BrushStroke], mask: &MaskData, x, y| {
        hint_from_strokes(id, strokes, label, HintIntent::Isolate, mask, x, y)
    };
    let h = hint("mask_1", &strokes, &m, 100.0, 50.0).expect("ok");
    assert!(is_valid_id(&h.id) && h.id.starts_with("hint_"), "{}", h.id);
    assert_eq!(h.id.len(), "hint_".len() + 8);
    assert_eq!(h.label, "cat head");
    assert_eq!(h.bbox, rect(104.0, 55.0, 3.0, 2.0));
    assert_eq!(h.area, 6.0);
    assert_eq!(
        h.strokes[0].points,
        [StrokePoint {
            x: 1.0,
            y: 2.0,
            p: None
        }]
    );
    assert!(h.created_at > 1.7e12);
    let other = hint("mask_1", &strokes, &m, 0.0, 0.0).expect("ok");
    assert_ne!(other.id, h.id);
    assert_eq!(
        hint("bad id!", &strokes, &m, 0.0, 0.0),
        Err(MaskError::MaskId)
    );
    let empty = hint("m", &[], &blank(3, 3), 0.0, 0.0).expect("ok");
    assert_eq!(empty.bbox, rect(0.0, 0.0, 0.0, 0.0));
}

#[test]
fn a_hint_keeps_only_usable_strokes_within_the_caps() {
    let mut kept = stroke(&[[1.0, 1.0]], 9000.0, 7.0, StrokeMode::Add);
    kept.points[0].p = Some(3.0);
    let dropped = [
        stroke(&[[1.0, 1.0]], 0.0, 1.0, StrokeMode::Add),
        stroke(&[[f64::NAN, 1.0]], 2.0, 1.0, StrokeMode::Add),
        stroke(&[], 2.0, 1.0, StrokeMode::Add),
    ];
    let mut strokes = dropped.to_vec();
    strokes.extend(vec![kept; 300]);
    let m = blank(1, 1);
    let h = hint_from_strokes("m", &strokes, "x", HintIntent::Keep, &m, 0.0, 0.0).expect("ok");
    assert_eq!(h.strokes.len(), lucid_design::limits::MAX_STROKES_PER_HINT);
    let s = &h.strokes[0];
    assert_eq!(
        (s.radius, s.hardness, s.points[0].p),
        (4096.0, 1.0, Some(1.0))
    );
}

#[test]
fn prompts_respect_max_and_separate_add_from_subtract() {
    let strokes = [
        stroke(&[[0.0, 0.0], [1000.0, 0.0]], 10.0, 1.0, StrokeMode::Add),
        stroke(
            &[[0.0, 50.0], [100.0, 50.0]],
            10.0,
            1.0,
            StrokeMode::Subtract,
        ),
    ];
    let p = strokes_to_prompts(&strokes, 20);
    assert_eq!(p.positive.len() + p.negative.len(), 20);
    assert!(!p.negative.is_empty() || p.positive.is_empty());
    assert!(p.positive.iter().all(|[_, y]| y.abs() < 1e-9));
    assert!(p.negative.iter().all(|[_, y]| (y - 50.0).abs() < 1e-9));
    assert_eq!(p.bbox, [-10.0, -10.0, 1010.0, 10.0]);
    let mut all = p.positive.iter().chain(&p.negative).flatten();
    assert!(all.all(|v| v.fract() == 0.0));
}

#[test]
fn spacing_is_radius_aware_and_the_box_falls_back_to_all_strokes() {
    let s = stroke(&[[0.0, 0.0], [100.0, 0.0]], 25.0, 1.0, StrokeMode::Subtract);
    let p = strokes_to_prompts(&[s], 64);
    assert_eq!(p.positive, Vec::<[f64; 2]>::new());
    assert_eq!(
        p.negative,
        [
            [0.0, 0.0],
            [25.0, 0.0],
            [50.0, 0.0],
            [75.0, 0.0],
            [100.0, 0.0]
        ]
    );
    assert_eq!(p.bbox, [-25.0, -25.0, 125.0, 25.0]);
}

#[test]
fn every_non_empty_stroke_gets_a_point_while_the_budget_allows() {
    let strokes: Vec<BrushStroke> = (0..5)
        .map(|i| stroke(&[[f64::from(i) * 10.0, 0.0]], 2.0, 1.0, StrokeMode::Add))
        .collect();
    for (max, want) in [(3, 3), (64, 5), (0, 0)] {
        assert_eq!(strokes_to_prompts(&strokes, max).positive.len(), want);
    }
    assert_eq!(strokes_to_prompts(&[], 64).bbox, [0.0; 4]);
}
