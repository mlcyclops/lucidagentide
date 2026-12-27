// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `preview_zoom.test.ts`.

use lucid_ui::preview_zoom::{
    PREVIEW_CONTENT_MAX_PX, PREVIEW_ZOOM_MIN, PreviewContentSize, PreviewLayout, PreviewWheelSteps,
    ZoomMode, ZoomStep, preview_layout, step_preview_zoom,
};

fn step(z: f64, s: ZoomStep) -> f64 {
    step_preview_zoom(z, s)
}

#[test]
fn off_grid_snaps_to_the_grid() {
    assert_eq!(step(2.14, ZoomStep::In), 2.2);
    assert_eq!(step(2.14, ZoomStep::Out), 2.1);
}

#[test]
fn grid_steps_absorb_float_noise() {
    assert_eq!(step(1.0, ZoomStep::In), 1.1);
    assert_eq!(step(1.0, ZoomStep::Out), 0.9);
    assert_eq!(step(0.1 + 0.2 + 0.4, ZoomStep::In), 0.8);
    assert_eq!(step(2.099_999_999_9, ZoomStep::Out), 2.0);
}

#[test]
fn the_range_clamps() {
    assert_eq!(step(0.3, ZoomStep::Out), 0.25);
    assert_eq!(step(0.25, ZoomStep::Out), 0.25);
    assert_eq!(step(0.25, ZoomStep::In), 0.3);
    assert_eq!(step(4.0, ZoomStep::In), 4.0);
}

#[test]
fn notches_step_trackpads_accumulate_reversal_restarts() {
    let mut w = PreviewWheelSteps::default();
    assert_eq!([w.feed(-100.0), w.feed(-80.0), w.feed(120.0)], [1, 1, -1]);
    assert_eq!(
        [w.feed(-30.0), w.feed(-30.0), w.feed(-30.0), w.feed(-30.0)],
        [0, 0, 0, 1]
    );
    assert_eq!(w.feed(40.0), 0);
    assert_eq!([w.feed(40.0), w.feed(40.0)], [0, -1]);
}

const CARD: PreviewContentSize = PreviewContentSize {
    w: 1920.0,
    h: 1080.0,
    fixed: true,
};

#[test]
fn an_oversized_card_fits_by_default() {
    let l = preview_layout(780.0, 700.0, Some(CARD), ZoomMode::Fit);
    assert!((l.zoom - 780.0 / 1920.0).abs() < 1e-5);
    assert!(l.stage_w >= 1920.0 && l.stage_h >= 1080.0);
    assert!((l.stage_w * l.zoom - 780.0).abs() < 1e-3);
}

#[test]
fn at_a_picked_zoom_the_card_is_still_laid_out_whole() {
    let l = preview_layout(780.0, 700.0, Some(CARD), ZoomMode::Manual(1.0));
    assert_eq!((l.zoom, l.stage_w, l.stage_h), (1.0, 1920.0, 1080.0));
}

#[test]
fn a_page_that_fits_is_unchanged() {
    assert_eq!(
        preview_layout(780.0, 700.0, None, ZoomMode::Fit),
        PreviewLayout {
            stage_w: 780.0,
            stage_h: 700.0,
            zoom: 1.0,
            fit_zoom: 1.0
        }
    );
    let long = PreviewContentSize {
        w: 0.0,
        h: 5000.0,
        fixed: false,
    };
    assert_eq!(
        preview_layout(780.0, 700.0, Some(long), ZoomMode::Fit).stage_h,
        700.0
    );
}

#[test]
fn zoomed_out_fills_zoomed_in_magnifies() {
    let out = preview_layout(800.0, 600.0, None, ZoomMode::Manual(0.5));
    assert_eq!((out.stage_w, out.stage_h, out.zoom), (1600.0, 1200.0, 0.5));
    let in_ = preview_layout(800.0, 600.0, None, ZoomMode::Manual(2.0));
    assert_eq!((in_.stage_w, in_.stage_h, in_.zoom), (800.0, 600.0, 2.0));
    assert_eq!(
        preview_layout(800.0, 600.0, None, ZoomMode::Manual(9.0)).zoom,
        4.0
    );
}

#[test]
fn a_runaway_size_is_capped() {
    let huge = PreviewContentSize {
        w: 1e6,
        h: 1e6,
        fixed: true,
    };
    let l = preview_layout(300.0, 300.0, Some(huge), ZoomMode::Fit);
    assert!(l.stage_w <= PREVIEW_CONTENT_MAX_PX);
    assert_eq!(l.zoom, PREVIEW_ZOOM_MIN);
}
