// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/fit.test.ts`.

use std::f64::consts::PI;

use lucid_design::geom::fit::{FIT_MAX_POINTS, FitError, fit_bezier};
use lucid_design::types::PathCmd;

fn cubic_at(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let m = 1.0 - t;
    m * m * m * p0 + 3.0 * m * m * t * p1 + 3.0 * m * t * t * p2 + t * t * t * p3
}

fn fit(points: &[[f64; 2]], max_error: f64) -> Vec<PathCmd> {
    fit_bezier(points, max_error).expect("fits")
}

/// Dense polyline sampling of an `[M, C, ...]` path.
fn sample(cmds: &[PathCmd], per_curve: u32) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    let (mut px, mut py) = (0.0, 0.0);
    for c in cmds {
        match *c {
            PathCmd::M { x, y } => {
                (px, py) = (x, y);
                out.push([x, y]);
            }
            PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                for k in 1..=per_curve {
                    let t = f64::from(k) / f64::from(per_curve);
                    out.push([cubic_at(px, x1, x2, x, t), cubic_at(py, y1, y2, y, t)]);
                }
                (px, py) = (x, y);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    out
}

fn max_deviation(points: &[[f64; 2]], cmds: &[PathCmd]) -> f64 {
    let samples = sample(cmds, 2000);
    points
        .iter()
        .map(|[x, y]| {
            samples
                .iter()
                .map(|[sx, sy]| (sx - x) * (sx - x) + (sy - y) * (sy - y))
                .fold(f64::INFINITY, f64::min)
                .sqrt()
        })
        .fold(0.0, f64::max)
}

fn last_cubic(cmds: &[PathCmd]) -> (f64, f64) {
    match cmds.last() {
        Some(&PathCmd::C { x, y, .. }) => (x, y),
        other => panic!("expected cubic, got {other:?}"),
    }
}

#[test]
fn points_from_a_known_cubic_stay_within_the_tolerance() {
    let pts: Vec<[f64; 2]> = (0..=60)
        .map(|i| {
            let t = f64::from(i) / 60.0;
            [
                cubic_at(0.0, 30.0, 70.0, 100.0, t),
                cubic_at(0.0, 100.0, 100.0, 0.0, t),
            ]
        })
        .collect();
    let cmds = fit(&pts, 1.0);
    assert_eq!(cmds[0], PathCmd::M { x: 0.0, y: 0.0 });
    assert!(cmds[1..].iter().all(|c| matches!(c, PathCmd::C { .. })));
    assert!(max_deviation(&pts, &cmds) <= 1.05);
    assert_eq!(last_cubic(&cmds), (100.0, 0.0));
}

#[test]
fn circle_arc_points_need_several_curves() {
    let pts: Vec<[f64; 2]> = (0..=120)
        .map(|i| {
            let a = f64::from(i) / 120.0 * 1.5 * PI;
            [
                200.0 + 100.0 * pxfm::f_cos(a),
                200.0 + 100.0 * pxfm::f_sin(a),
            ]
        })
        .collect();
    let max_error: f64 = 0.25;
    let cmds = fit(&pts, max_error);
    assert!(cmds.len() > 2);
    assert!(max_deviation(&pts, &cmds) <= max_error.sqrt() + 0.05);
}

#[test]
fn two_points_produce_one_cubic_along_the_chord() {
    assert_eq!(
        fit(&[[0.0, 0.0], [30.0, 0.0]], 1.0),
        [
            PathCmd::M { x: 0.0, y: 0.0 },
            PathCmd::C {
                x1: 10.0,
                y1: 0.0,
                x2: 20.0,
                y2: 0.0,
                x: 30.0,
                y: 0.0
            },
        ]
    );
}

#[test]
fn consecutive_duplicates_are_removed_before_fitting() {
    assert_eq!(fit(&[[1.0, 1.0], [1.0, 1.0], [1.0, 1.0]], 1.0), []);
    assert_eq!(fit(&[], 1.0), []);
    let cmds = fit(&[[0.0, 0.0], [0.0, 0.0], [30.0, 0.0], [30.0, 0.0]], 1.0);
    assert_eq!(cmds.len(), 2);
}

#[test]
fn non_finite_points_and_oversize_input_are_refused() {
    assert_eq!(
        fit_bezier(&[[0.0, 0.0], [f64::NAN, 1.0]], 1.0),
        Err(FitError::NotFinite)
    );
    let many = vec![[0.0, 0.0]; FIT_MAX_POINTS + 1];
    assert_eq!(fit_bezier(&many, 1.0), Err(FitError::TooManyPoints));
}

#[test]
fn a_bad_tolerance_counts_as_zero() {
    let pts = [[0.0, 0.0], [10.0, 5.0], [20.0, 0.0], [30.0, 9.0]];
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        assert_eq!(fit(&pts, bad), fit(&pts, 0.0), "{bad}");
    }
}

#[test]
fn a_long_noisy_line_fits_without_overflowing_the_stack() {
    let pts: Vec<[f64; 2]> = (0..u32::try_from(FIT_MAX_POINTS).expect("small"))
        .map(|i| {
            let i = f64::from(i);
            [i * 0.1, 3.0 * pxfm::f_sin(i * 12.9898)]
        })
        .collect();
    let cmds = fit(&pts, 1.0);
    assert!(matches!(cmds[0], PathCmd::M { .. }));
    assert!((last_cubic(&cmds).0 - pts[FIT_MAX_POINTS - 1][0]).abs() < 1e-9);
    assert!(cmds.iter().all(lucid_design::geom::path::cmd_is_finite));
}
