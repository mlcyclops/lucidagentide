// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/blend.test.ts`.
#![expect(
    clippy::as_conversions,
    clippy::unwrap_used,
    reason = "test helpers on small fixed inputs"
)]

use lucid_design::blend::{
    CompositeOptions, PlacedMask, blend_channel, blend_non_separable, composite_into,
};
use lucid_design::types::{BlendMode, MaskData, RasterData};

fn lum(c: [f64; 3]) -> f64 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn solid(w: u32, h: u32, px: [u8; 4]) -> RasterData {
    RasterData {
        width: w,
        height: h,
        rgba: px.repeat((w * h) as usize),
    }
}

fn pixel(r: &RasterData, x: u32, y: u32) -> [u8; 4] {
    r.rgba[((y * r.width + x) * 4) as usize..][..4]
        .try_into()
        .unwrap()
}

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 0.5 / (0..digits).fold(1.0, |p, _| p * 10.0),
        "{a} is not {b} to {digits} digits"
    );
}

fn channel(mode: BlendMode, cb: f64, cs: f64) -> f64 {
    blend_channel(mode, cb, cs).expect("a separable mode")
}

fn mixed(mode: BlendMode, cb: [f64; 3], cs: [f64; 3]) -> [f64; 3] {
    blend_non_separable(mode, cb, cs).expect("a non-separable mode")
}

fn opts(blend: BlendMode, opacity: f64, dx: i32, dy: i32) -> CompositeOptions<'static> {
    CompositeOptions {
        blend,
        opacity,
        dx,
        dy,
        mask: None,
    }
}

#[test]
fn multiply_screen_darken_lighten() {
    use BlendMode::{Darken, Lighten, Multiply, Normal, Screen};
    close(channel(Multiply, 0.5, 0.5), 0.25, 12);
    close(channel(Screen, 0.5, 0.5), 0.75, 12);
    assert_eq!(channel(Darken, 0.3, 0.6), 0.3);
    assert_eq!(channel(Lighten, 0.3, 0.6), 0.6);
    assert_eq!(channel(Normal, 0.3, 0.6), 0.6);
}

#[test]
fn overlay_is_hard_light_with_arguments_swapped() {
    close(channel(BlendMode::Overlay, 0.25, 0.8), 0.4, 12);
    close(channel(BlendMode::Overlay, 0.75, 0.2), 0.6, 12);
    close(channel(BlendMode::HardLight, 0.8, 0.25), 0.4, 12);
    close(channel(BlendMode::HardLight, 0.2, 0.75), 0.6, 12);
}

#[test]
fn color_dodge_edge_cases() {
    let m = BlendMode::ColorDodge;
    assert_eq!(channel(m, 0.0, 1.0), 0.0);
    assert_eq!(channel(m, 0.5, 1.0), 1.0);
    close(channel(m, 0.25, 0.5), 0.5, 12);
    assert_eq!(channel(m, 0.75, 0.5), 1.0);
}

#[test]
fn color_burn_edge_cases() {
    let m = BlendMode::ColorBurn;
    assert_eq!(channel(m, 1.0, 0.0), 1.0);
    assert_eq!(channel(m, 0.5, 0.0), 0.0);
    close(channel(m, 0.75, 0.5), 0.5, 12);
    assert_eq!(channel(m, 0.25, 0.5), 0.0);
}

#[test]
fn soft_light_both_cs_branches_and_both_d_branches() {
    let m = BlendMode::SoftLight;
    close(channel(m, 0.5, 0.25), 0.375, 12);
    close(channel(m, 0.2, 0.75), 0.324, 12);
    close(channel(m, 0.64, 0.75), 0.72, 12);
    close(channel(m, 0.3, 0.5), 0.3, 12);
}

#[test]
fn difference_and_exclusion() {
    close(channel(BlendMode::Difference, 0.2, 0.7), 0.5, 12);
    close(channel(BlendMode::Difference, 0.7, 0.2), 0.5, 12);
    close(channel(BlendMode::Exclusion, 0.2, 0.7), 0.62, 12);
    close(channel(BlendMode::Exclusion, 0.5, 0.5), 0.5, 12);
}

#[test]
fn each_function_refuses_the_other_family() {
    for &m in BlendMode::ALL {
        let non_separable = matches!(
            m,
            BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity
        );
        assert_eq!(blend_channel(m, 0.5, 0.5).is_none(), non_separable, "{m:?}");
        assert_eq!(
            blend_non_separable(m, [0.5; 3], [0.5; 3]).is_some(),
            non_separable,
            "{m:?}"
        );
    }
}

#[test]
fn luminosity_keeps_lum_cs_and_color_keeps_lum_cb() {
    let cb = [0.2, 0.6, 0.9];
    let cs = [0.9, 0.1, 0.3];
    close(lum(mixed(BlendMode::Luminosity, cb, cs)), lum(cs), 10);
    close(lum(mixed(BlendMode::Color, cb, cs)), lum(cb), 10);
}

#[test]
fn clip_color_keeps_channels_in_range_at_the_target_luminosity() {
    let in_range = |c: [f64; 3]| c.iter().all(|v| (-1e-12..=1.0 + 1e-12).contains(v));
    let out = mixed(BlendMode::Color, [0.9; 3], [1.0, 0.0, 0.0]);
    assert!(in_range(out), "{out:?}");
    close(lum(out), 0.9, 10);
    close(out[0], 1.0, 10);
    let dark = mixed(BlendMode::Luminosity, [0.0, 0.0, 1.0], [0.02; 3]);
    assert!(in_range(dark), "{dark:?}");
    close(lum(dark), 0.02, 10);
}

#[test]
fn hue_takes_the_source_hue_with_backdrop_saturation_and_luminosity() {
    let out = mixed(BlendMode::Hue, [0.0, 0.5, 0.0], [1.0, 0.0, 0.0]);
    close(out[0], 0.645, 10);
    close(out[1], 0.145, 10);
    close(out[2], 0.145, 10);
}

#[test]
fn saturation_of_a_gray_backdrop_stays_gray() {
    let out = mixed(BlendMode::Saturation, [0.4; 3], [1.0, 0.0, 0.0]);
    for c in out {
        close(c, 0.4, 10);
    }
}

#[test]
fn normal_at_half_opacity_over_opaque_black() {
    let mut dst = solid(1, 1, [0, 0, 0, 255]);
    let src = solid(1, 1, [255, 0, 0, 255]);
    composite_into(&mut dst, &src, &opts(BlendMode::Normal, 0.5, 0, 0)).unwrap();
    assert_eq!(pixel(&dst, 0, 0), [128, 0, 0, 255]);
}

#[test]
fn source_over_alpha_of_two_half_layers_is_three_quarters() {
    let mut dst = solid(1, 1, [0; 4]);
    let src = solid(1, 1, [10, 20, 30, 255]);
    for _ in 0..2 {
        composite_into(&mut dst, &src, &opts(BlendMode::Normal, 0.5, 0, 0)).unwrap();
    }
    let px = pixel(&dst, 0, 0);
    assert!((f64::from(px[3]) - 0.75 * 255.0).abs() <= 1.0, "{px:?}");
    assert_eq!(px[..3], [10, 20, 30]);
}

#[test]
fn multiply_over_an_opaque_backdrop() {
    let mut dst = solid(1, 1, [128, 255, 0, 255]);
    let src = solid(1, 1, [128, 128, 255, 255]);
    composite_into(&mut dst, &src, &opts(BlendMode::Multiply, 1.0, 0, 0)).unwrap();
    assert_eq!(pixel(&dst, 0, 0), [64, 128, 0, 255]);
}

#[test]
fn a_blend_mode_over_a_transparent_backdrop_is_plain_source() {
    let mut dst = solid(1, 1, [0; 4]);
    let src = solid(1, 1, [200, 100, 50, 255]);
    composite_into(&mut dst, &src, &opts(BlendMode::Difference, 1.0, 0, 0)).unwrap();
    assert_eq!(pixel(&dst, 0, 0), [200, 100, 50, 255]);
}

#[test]
fn mask_coverage_zero_or_outside_leaves_dst_unchanged() {
    let mut dst = solid(2, 1, [5, 6, 7, 200]);
    let before = dst.clone();
    let mask = MaskData {
        width: 1,
        height: 1,
        alpha: vec![0],
    };
    let o = CompositeOptions {
        mask: Some(PlacedMask {
            data: &mask,
            dx: 0,
            dy: 0,
        }),
        ..opts(BlendMode::Screen, 1.0, 0, 0)
    };
    composite_into(&mut dst, &solid(2, 1, [255; 4]), &o).unwrap();
    assert_eq!(dst, before);
}

#[test]
fn mask_placement_selects_which_pixels_receive_the_source() {
    let mut dst = solid(3, 1, [0, 0, 0, 255]);
    let mask = MaskData {
        width: 1,
        height: 1,
        alpha: vec![255],
    };
    let o = CompositeOptions {
        mask: Some(PlacedMask {
            data: &mask,
            dx: 1,
            dy: 0,
        }),
        ..opts(BlendMode::Normal, 1.0, 0, 0)
    };
    composite_into(&mut dst, &solid(3, 1, [255; 4]), &o).unwrap();
    assert_eq!(pixel(&dst, 0, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(&dst, 1, 0), [255; 4]);
    assert_eq!(pixel(&dst, 2, 0), [0, 0, 0, 255]);
}

#[test]
fn offset_placement_clips_at_every_edge() {
    let red = [255, 0, 0, 255];
    let src = solid(2, 2, red);
    let mut a = solid(3, 3, [0; 4]);
    composite_into(&mut a, &src, &opts(BlendMode::Normal, 1.0, 2, 2)).unwrap();
    let mut b = solid(3, 3, [0; 4]);
    composite_into(&mut b, &src, &opts(BlendMode::Normal, 1.0, -1, -1)).unwrap();
    for y in 0..3 {
        for x in 0..3 {
            assert_eq!(pixel(&a, x, y), if (x, y) == (2, 2) { red } else { [0; 4] });
            assert_eq!(pixel(&b, x, y), if (x, y) == (0, 0) { red } else { [0; 4] });
        }
    }
    let mut c = solid(3, 3, [0; 4]);
    for (dx, dy) in [(5, 0), (0, 5), (-5, 0), (i32::MAX, i32::MIN)] {
        composite_into(&mut c, &src, &opts(BlendMode::Normal, 1.0, dx, dy)).unwrap();
    }
    assert!(c.rgba.iter().all(|&v| v == 0));
}

#[test]
fn opacity_is_clamped_and_malformed_buffers_are_refused() {
    let mut dst = solid(1, 1, [0, 0, 0, 255]);
    let white = solid(1, 1, [255; 4]);
    composite_into(&mut dst, &white, &opts(BlendMode::Normal, f64::NAN, 0, 0)).unwrap();
    assert_eq!(pixel(&dst, 0, 0), [0, 0, 0, 255]);
    composite_into(&mut dst, &white, &opts(BlendMode::Normal, 7.0, 0, 0)).unwrap();
    assert_eq!(pixel(&dst, 0, 0), [255; 4]);
    let mut short = white.clone();
    short.rgba.pop();
    assert!(composite_into(&mut dst, &short, &opts(BlendMode::Normal, 1.0, 0, 0)).is_err());
    assert!(composite_into(&mut short, &white, &opts(BlendMode::Normal, 1.0, 0, 0)).is_err());
    let mask = MaskData {
        width: 2,
        height: 2,
        alpha: vec![255],
    };
    let o = CompositeOptions {
        mask: Some(PlacedMask {
            data: &mask,
            dx: 0,
            dy: 0,
        }),
        ..opts(BlendMode::Normal, 1.0, 0, 0)
    };
    assert!(composite_into(&mut dst, &white, &o).is_err());
}
