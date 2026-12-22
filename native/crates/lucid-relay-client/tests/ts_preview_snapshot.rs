//! Port of `desktop/collab/preview_snapshot.test.ts`: the pure downscale sizing and markup math.
use lucid_relay_client::preview_snapshot::{
    MAX_SNAPSHOT_EDGE, NormPoint, Rect, Size, fit_within, pen_width_for, to_norm_point,
};

fn size(w: f64, h: f64) -> Size {
    Size { w, h }
}

fn pt(x: f64, y: f64) -> NormPoint {
    NormPoint { x, y }
}

const RECT: Rect = Rect {
    left: 100.0,
    top: 50.0,
    width: 200.0,
    height: 100.0,
};

#[test]
fn ts_preview_snapshot_never_upscales_an_already_small_image() {
    assert_eq!(fit_within(800.0, 600.0, 1280.0), size(800.0, 600.0));
    assert_eq!(fit_within(1280.0, 720.0, 1280.0), size(1280.0, 720.0)); // exactly at the cap
}

#[test]
fn ts_preview_snapshot_caps_the_longest_edge_preserving_aspect_landscape_portrait() {
    assert_eq!(fit_within(2560.0, 1440.0, 1280.0), size(1280.0, 720.0));
    assert_eq!(fit_within(1440.0, 2560.0, 1280.0), size(720.0, 1280.0));
}

#[test]
fn ts_preview_snapshot_rounds_to_integer_dimensions() {
    assert_eq!(fit_within(1000.0, 333.0, 500.0), size(500.0, 167.0)); // scale 0.5 -> 166.5 rounds to 167
}

#[test]
fn ts_preview_snapshot_degrades_a_zero_negative_non_positive_max_input_to_0_0() {
    assert_eq!(fit_within(0.0, 100.0, 1280.0), size(0.0, 0.0));
    assert_eq!(fit_within(100.0, -1.0, 1280.0), size(0.0, 0.0));
    assert_eq!(fit_within(100.0, 100.0, 0.0), size(0.0, 0.0));
}

#[test]
fn ts_preview_snapshot_defaults_to_max_snapshot_edge() {
    // Rust has no default argument: the TS default is MAX_SNAPSHOT_EDGE, so callers pass it explicitly.
    assert_eq!(
        fit_within(4000.0, 2000.0, MAX_SNAPSHOT_EDGE),
        size(1280.0, 640.0)
    );
    assert_eq!(MAX_SNAPSHOT_EDGE, 1280.0);
}

#[test]
fn ts_preview_snapshot_maps_a_pointer_position_into_normalized_image_space() {
    assert_eq!(to_norm_point(100.0, 50.0, RECT), pt(0.0, 0.0));
    assert_eq!(to_norm_point(300.0, 150.0, RECT), pt(1.0, 1.0));
    assert_eq!(to_norm_point(200.0, 100.0, RECT), pt(0.5, 0.5));
}

#[test]
fn ts_preview_snapshot_clamps_a_stroke_that_wanders_off_the_image_edge_never_outside_the_composite()
{
    assert_eq!(to_norm_point(50.0, 20.0, RECT), pt(0.0, 0.0));
    assert_eq!(to_norm_point(999.0, 999.0, RECT), pt(1.0, 1.0));
}

#[test]
fn ts_preview_snapshot_degrades_a_degenerate_rect_to_0_never_nan() {
    let p = to_norm_point(
        10.0,
        10.0,
        Rect {
            left: 0.0,
            top: 0.0,
            width: 0.0,
            height: 0.0,
        },
    );
    assert_eq!(p, pt(0.0, 0.0));
}

#[test]
fn ts_preview_snapshot_pen_width_scales_with_the_image_floored_at_3() {
    assert_eq!(pen_width_for(100.0), 3.0); // tiny capture still legible
    assert_eq!(pen_width_for(1280.0), 6.0); // the MAX_SNAPSHOT_EDGE case
    assert_eq!(pen_width_for(2560.0), 12.0); // scales linearly
}
