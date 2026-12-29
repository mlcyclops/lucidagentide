// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `resample.test.ts`, plus `box_blur3` edge cases.

use lucid_design::export::{ResizeRequest, box_blur3, plan_resize, resample_lanczos3, unsharp};
use lucid_design::types::RasterData;

fn solid(width: u32, height: u32, px: [u8; 4]) -> RasterData {
    let rgba = px.repeat(usize::try_from(width * height).expect("small"));
    RasterData {
        width,
        height,
        rgba,
    }
}

#[test]
fn identity_size_is_a_byte_exact_copy() {
    let mut src = solid(7, 5, [1, 2, 3, 4]);
    for (i, v) in src.rgba.iter_mut().enumerate() {
        *v = u8::try_from(i * 37 % 256).expect("byte");
    }
    let out = resample_lanczos3(&src, 7, 5).expect("identity");
    assert_eq!(out, src, "identity copy");
}

#[test]
fn output_dimensions_for_up_and_down_scaling() {
    let src = solid(10, 8, [9, 9, 9, 255]);
    let up = resample_lanczos3(&src, 25, 3).expect("up");
    assert_eq!((up.width, up.height, up.rgba.len()), (25, 3, 25 * 3 * 4));
    let down = resample_lanczos3(&src, 1, 1).expect("down");
    assert_eq!((down.width, down.height, down.rgba.len()), (1, 1, 4));
}

#[test]
fn a_constant_color_stays_constant_after_up_and_down_scaling() {
    let color = [200, 100, 50, 255];
    let src = solid(17, 13, color);
    for (w, h) in [(40, 30), (5, 4), (17, 2), (3, 50)] {
        let out = resample_lanczos3(&src, w, h).expect("resize");
        for (i, v) in out.rgba.iter().enumerate() {
            assert!(v.abs_diff(color[i % 4]) <= 1, "{w}x{h} byte {i}: {v}");
        }
    }
}

#[test]
fn premultiplied_filtering_red_next_to_transparent_black_keeps_its_hue() {
    let src = RasterData {
        width: 2,
        height: 1,
        rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
    };
    for w in [8, 3] {
        let out = resample_lanczos3(&src, w, 1).expect("resize");
        let mut partial = 0;
        for px in out.rgba.as_chunks::<4>().0.iter().filter(|px| px[3] != 0) {
            partial += u32::from(px[3] < 255);
            assert!(px[0] >= 254 && px[1] == 0 && px[2] == 0, "{px:?}");
        }
        assert!(partial > 0, "no partially covered pixel at width {w}");
    }
}

#[test]
fn refuses_invalid_targets_and_malformed_sources() {
    // 1.5 px cannot be written: the sides are `u32`.
    let src = solid(2, 2, [0, 0, 0, 255]);
    for (w, h) in [(0, 2), (2, 0), (70_000, 1), (65_535, 65_535)] {
        assert!(resample_lanczos3(&src, w, h).is_err(), "{w}x{h}");
    }
    let short = RasterData {
        width: 2,
        height: 2,
        rgba: vec![0; 15],
    };
    assert_eq!(
        resample_lanczos3(&short, 1, 1).unwrap_err().to_string(),
        "source raster is malformed"
    );
    assert!(
        unsharp(&short, 1.0, 1.0).is_err(),
        "unsharp of a short raster"
    );
}

#[expect(clippy::fn_params_excessive_bools, reason = "one bool")]
fn req(width: Option<f64>, height: Option<f64>, keep_aspect: bool) -> ResizeRequest {
    ResizeRequest {
        width,
        height,
        scale: None,
        keep_aspect,
    }
}

#[test]
fn keep_aspect_derives_the_missing_side() {
    let plan = |w, h, r| plan_resize(w, h, r).expect("plan");
    assert_eq!(plan(1000, 500, req(Some(200.0), None, true)), (200, 100));
    assert_eq!(plan(1000, 500, req(None, Some(50.0), true)), (100, 50));
    assert_eq!(plan(1000, 500, req(Some(333.0), None, true)), (333, 167));
    assert_eq!(plan(1000, 1, req(Some(10.0), None, true)), (10, 1));
    assert_eq!(plan(1000, 500, req(Some(200.0), None, false)), (200, 500));
    assert_eq!(plan(1000, 500, req(None, Some(50.0), false)), (1000, 50));
    assert_eq!(
        plan(1000, 500, req(Some(200.0), Some(300.0), true)),
        (200, 300)
    );
}

#[test]
fn scale_wins_over_width_and_height() {
    let both = ResizeRequest {
        scale: Some(0.5),
        ..req(Some(1.0), Some(1.0), true)
    };
    assert_eq!(plan_resize(1000, 500, both), Ok((500, 250)));
    let tiny = ResizeRequest {
        scale: Some(0.01),
        keep_aspect: true,
        ..ResizeRequest::default()
    };
    assert_eq!(plan_resize(3, 3, tiny), Ok((1, 1)));
}

#[test]
fn refusals() {
    let scale = |s| ResizeRequest {
        scale: Some(s),
        keep_aspect: true,
        ..ResizeRequest::default()
    };
    let bad = [
        req(None, None, true),
        req(Some(0.0), None, true),
        req(Some(-5.0), None, true),
        req(Some(f64::NAN), None, true),
        req(None, Some(f64::INFINITY), true),
        req(Some(70_000.0), None, false),
        scale(0.0),
        scale(-1.0),
        scale(f64::MAX),
        req(Some(65_535.0), Some(65_535.0), false),
        ResizeRequest {
            scale: Some(1000.0),
            ..req(Some(100.0), None, true)
        },
    ];
    for r in bad {
        assert!(plan_resize(1000, 500, r).is_err(), "{r:?}");
    }
    assert!(plan_resize(0, 500, req(Some(10.0), None, true)).is_err());
}

#[test]
fn unsharp_leaves_a_constant_image_and_alpha_alone() {
    let src = solid(9, 9, [120, 60, 30, 77]);
    assert_eq!(unsharp(&src, 1.5, 4.0).expect("unsharp"), src);
}

#[test]
fn unsharp_raises_contrast_on_both_sides_of_an_edge() {
    let mut src = solid(20, 4, [50, 50, 50, 255]);
    for y in 0..4 {
        for x in 10..20 {
            src.rgba[(y * 20 + x) * 4..][..4].copy_from_slice(&[200, 200, 200, 255]);
        }
    }
    let out = unsharp(&src, 1.0, 3.0).expect("unsharp");
    assert!(out.rgba[(20 + 10) * 4] > 200, "bright side");
    assert!(out.rgba[(20 + 9) * 4] < 50, "dark side");
    assert_eq!(out.rgba[(20 + 9) * 4 + 3], 255);
    assert_eq!(unsharp(&src, 0.0, 3.0).expect("zero amount"), src);
    assert!(unsharp(&src, f64::NAN, 3.0).is_err(), "NaN amount");
    assert!(unsharp(&src, 1.0, -1.0).is_err(), "negative radius");
}

#[test]
fn box_blur_ignores_a_radius_that_is_not_positive_and_a_short_plane() {
    let plane = vec![0.0_f32, 9.0, 0.0, 0.0];
    for radius in [0.0, -3.0, f64::NAN] {
        let mut p = plane.clone();
        box_blur3(&mut p, 4, 1, radius);
        assert_eq!(p, plane, "radius {radius}");
    }
    let mut short = plane.clone();
    box_blur3(&mut short, 4, 2, 3.0);
    assert_eq!(short, plane, "plane shorter than w * h");
    // An endless radius is capped at the longer side instead of overflowing.
    let mut huge = plane;
    box_blur3(&mut huge, 4, 1, f64::INFINITY);
    assert!(huge.iter().all(|v| v.is_finite()), "{huge:?}");
}
