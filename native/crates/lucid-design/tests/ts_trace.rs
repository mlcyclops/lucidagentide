// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/trace.test.ts`.

use lucid_design::geom::path::path_bbox;
use lucid_design::geom::trace::{TRACE_MAX_PIXELS, TraceError, TraceOptions, trace_raster};
use lucid_design::types::{PathCmd, RasterData, Rect, ShapeKind, VShape};

fn raster(width: u32, height: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> RasterData {
    let px = &px;
    let rgba = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| px(x, y)))
        .collect();
    RasterData {
        width,
        height,
        rgba,
    }
}

fn red_on_white() -> RasterData {
    raster(32, 32, |x, y| {
        if (8..24).contains(&x) && (8..24).contains(&y) {
            [255, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    })
}

fn trace(src: &RasterData, colors: f64, min_area: f64, tolerance: f64) -> Vec<VShape> {
    let options = TraceOptions {
        colors,
        min_area,
        tolerance,
    };
    trace_raster(src, &options).expect("traces")
}

fn filled<'a>(shapes: &'a [VShape], fill: &'a str) -> impl Iterator<Item = &'a VShape> {
    shapes
        .iter()
        .filter(move |s| s.paint.fill.as_deref() == Some(fill))
}

fn bbox(shape: &VShape) -> Rect {
    path_bbox(shape.d.as_deref().expect("a path"))
}

#[test]
fn a_red_square_traces_to_a_red_path_with_its_bounds() {
    let shapes = trace(&red_on_white(), 4.0, 4.0, 1.0);
    let red = filled(&shapes, "#ff0000").next().expect("a red path");
    let b = bbox(red);
    for (got, want) in [(b.x, 8.0), (b.y, 8.0), (b.w, 16.0), (b.h, 16.0)] {
        assert!((got - want).abs() <= 1.5, "{b:?}");
    }
    for (i, s) in shapes.iter().enumerate() {
        assert_eq!(s.kind, ShapeKind::Path);
        assert_eq!(s.id, format!("t{i}"));
        assert_eq!(s.paint.stroke, None);
        assert!(
            s.d.iter()
                .flatten()
                .all(|c| !matches!(c, PathCmd::C { .. }))
        );
    }
}

#[test]
fn the_surrounding_color_carries_the_hole_as_a_subpath() {
    let shapes = trace(&red_on_white(), 4.0, 4.0, 1.0);
    let white = filled(&shapes, "#ffffff").next().expect("a white path");
    let moves = white
        .d
        .iter()
        .flatten()
        .filter(|c| matches!(c, PathCmd::M { .. }));
    assert_eq!(moves.count(), 2);
    let whole = Rect {
        x: 0.0,
        y: 0.0,
        w: 32.0,
        h: 32.0,
    };
    assert_eq!(bbox(white), whole);
}

#[test]
fn a_fully_transparent_image_yields_no_shapes() {
    let src = raster(16, 16, |_, _| [255, 0, 0, 0]);
    assert_eq!(trace(&src, 8.0, 0.0, 1.0), []);
}

#[test]
fn transparent_pixels_never_become_shapes() {
    let src = raster(20, 20, |x, _| {
        if x < 10 {
            [0, 0, 255, 255]
        } else {
            [0, 0, 0, 10]
        }
    });
    let shapes = trace(&src, 4.0, 1.0, 1.0);
    assert_ne!(shapes, []);
    for s in &shapes {
        assert_eq!(s.paint.fill.as_deref(), Some("#0000ff"));
        let b = bbox(s);
        assert!(b.x + b.w <= 10.5);
    }
}

#[test]
fn min_area_drops_small_regions() {
    let src = raster(32, 32, |x, y| {
        if (4..6).contains(&x) && (4..6).contains(&y) {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let kept = trace(&src, 2.0, 1.0, 1.0);
    assert!(filled(&kept, "#000000").next().is_some());
    let dropped = trace(&src, 2.0, 10.0, 1.0);
    assert!(filled(&dropped, "#000000").next().is_none());
}

#[test]
fn two_runs_on_the_same_image_are_identical() {
    let src = raster(48, 40, |x, y| {
        let byte = |v: u32| u8::try_from(v % 256).expect("a byte");
        [
            byte(x * 5),
            byte(y * 7),
            byte((x * y) % 200),
            if (x + y) % 17 == 0 { 0 } else { 255 },
        ]
    });
    let a = trace(&src, 12.0, 2.0, 0.5);
    assert_ne!(a, []);
    assert_eq!(trace(&src, 12.0, 2.0, 0.5), a);
}

#[test]
fn settings_that_are_not_finite_take_the_defaults() {
    let src = red_on_white();
    let nan = f64::NAN;
    assert_eq!(trace(&src, nan, nan, nan), trace(&src, 16.0, 0.0, 1.0));
    assert_eq!(trace(&src, 1.0, -5.0, 0.0), trace(&src, 2.0, 0.0, 0.01));
    let default = TraceOptions::default();
    assert_eq!(
        trace_raster(&src, &default).expect("traces"),
        trace(&src, 16.0, 0.0, 1.0)
    );
}

#[test]
fn rasters_over_the_cap_and_malformed_rasters_are_refused() {
    let side = u32::try_from(TRACE_MAX_PIXELS.isqrt()).expect("small");
    let bad = |width, height, bytes| {
        let src = RasterData {
            width,
            height,
            rgba: vec![0; bytes],
        };
        trace_raster(&src, &TraceOptions::default()).expect_err("refused")
    };
    assert_eq!(bad(side + 1, side, 4), TraceError::TooManyPixels);
    assert_eq!(bad(u32::MAX, u32::MAX, 0), TraceError::TooManyPixels);
    assert_eq!(bad(4, 4, 8), TraceError::BufferTooSmall);
    assert_eq!(bad(0, 4, 0), TraceError::InvalidSize);
}
