// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/freehand.test.ts`, plus the option branches it leaves out (the
//! differential cases compare those against the TypeScript number by number).

use lucid_design::geom::freehand::{
    FreehandError, InputPoint, StrokeOptions, get_stroke, get_stroke_points, stroke_to_path,
};
use lucid_design::limits::{MAX_PATH_CMDS, MAX_POINTS_PER_STROKE};
use lucid_design::types::PathCmd;

/// `(min_x, min_y, max_x, max_y)`.
fn bounds(pts: &[[f64; 2]]) -> (f64, f64, f64, f64) {
    pts.iter().fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |b, p| (b.0.min(p[0]), b.1.min(p[1]), b.2.max(p[0]), b.3.max(p[1])),
    )
}

fn xy(points: &[[f64; 2]]) -> Vec<InputPoint> {
    points
        .iter()
        .map(|[x, y]| InputPoint::new(*x, *y))
        .collect()
}

fn stroke(points: &[InputPoint], options: &StrokeOptions) -> Vec<[f64; 2]> {
    get_stroke(points, options).expect("valid stroke")
}

#[test]
fn a_straight_drag_is_as_high_as_the_stroke_size() {
    let pts: Vec<[f64; 2]> = (0..=100).map(|i| [f64::from(i) * 2.0, 100.0]).collect();
    let size = 16.0;
    let options = StrokeOptions {
        size,
        thinning: 0.0,
        last: true,
        ..StrokeOptions::default()
    };
    let outline = stroke(&xy(&pts), &options);
    assert!(outline.len() > 10);
    assert!(outline.iter().flatten().all(|v| v.is_finite()));
    let (min_x, min_y, max_x, max_y) = bounds(&outline);
    assert!(max_y - min_y > size * 0.9 && max_y - min_y < size * 1.1);
    assert!((f64::midpoint(max_y, min_y) - 100.0).abs() < 1.0);
    assert!(min_x <= 1.0 && max_x >= 199.0);
    // the polygon closes on itself: the start cap ends next to where the left side begins
    let (first, last) = (outline[0], outline[outline.len() - 1]);
    assert!(pxfm::f_hypot(first[0] - last[0], first[1] - last[1]) < size);
}

#[test]
fn object_points_with_pressure_are_accepted() {
    let pts: Vec<InputPoint> = [0.0, 50.0, 100.0]
        .iter()
        .map(|x| InputPoint {
            x: *x,
            y: 0.0,
            pressure: Some(0.5),
        })
        .collect();
    let options = StrokeOptions {
        size: 8.0,
        last: true,
        ..StrokeOptions::default()
    };
    let (min_x, _, max_x, _) = bounds(&stroke(&pts, &options));
    assert!(max_x - min_x > 100.0);
}

#[test]
fn a_single_point_yields_a_small_dot() {
    let options = StrokeOptions {
        size: 10.0,
        ..StrokeOptions::default()
    };
    let outline = stroke(&xy(&[[50.0, 50.0]]), &options);
    assert!(outline.len() >= 8);
    assert!(
        outline
            .iter()
            .all(|p| pxfm::f_hypot(p[0] - 50.0, p[1] - 50.0) < 10.0)
    );
    let (min_x, min_y, max_x, max_y) = bounds(&outline);
    assert!(max_x - min_x > 2.0 && max_y - min_y > 2.0);
}

#[test]
fn empty_input_zero_size_and_oversize_input() {
    let defaults = StrokeOptions::default();
    assert_eq!(get_stroke(&[], &defaults), Ok(Vec::new()));
    let zero = StrokeOptions {
        size: 0.0,
        ..StrokeOptions::default()
    };
    assert_eq!(
        get_stroke(&xy(&[[0.0, 0.0], [10.0, 0.0]]), &zero),
        Ok(Vec::new())
    );
    let many = vec![InputPoint::new(0.0, 0.0); MAX_POINTS_PER_STROKE + 1];
    assert_eq!(
        get_stroke(&many, &defaults),
        Err(FreehandError::TooManyPoints)
    );
    assert_eq!(
        get_stroke(&xy(&[[0.0, 0.0], [f64::NAN, 0.0]]), &defaults),
        Err(FreehandError::NotFinite)
    );
}

#[test]
fn a_point_without_usable_pressure_gets_the_default() {
    let at = |pressure| {
        let p = InputPoint {
            x: 0.0,
            y: 0.0,
            pressure,
        };
        get_stroke_points(&[p], &StrokeOptions::default()).expect("valid")[0].pressure
    };
    for unusable in [None, Some(f64::NAN), Some(f64::INFINITY), Some(-1.0)] {
        assert_eq!(at(unusable), 0.25, "{unusable:?}");
    }
    assert_eq!(at(Some(0.9)), 0.9);
}

#[test]
fn closed_quadratic_path_through_outline_midpoints() {
    let q = |x1, y1, x, y| PathCmd::Q { x1, y1, x, y };
    assert_eq!(
        stroke_to_path(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]),
        Ok(vec![
            PathCmd::M { x: 0.0, y: 0.0 },
            q(0.0, 0.0, 5.0, 0.0),
            q(10.0, 0.0, 10.0, 5.0),
            q(10.0, 10.0, 5.0, 5.0),
            PathCmd::Z,
        ])
    );
}

#[test]
fn a_real_outline_starts_with_m_and_ends_with_z() {
    let options = StrokeOptions {
        size: 6.0,
        ..StrokeOptions::default()
    };
    let outline = stroke(&xy(&[[0.0, 0.0], [40.0, 10.0], [80.0, 0.0]]), &options);
    let cmds = stroke_to_path(&outline).expect("fits");
    assert!(matches!(cmds[0], PathCmd::M { .. }));
    assert_eq!(cmds[cmds.len() - 1], PathCmd::Z);
    assert!(
        cmds[1..cmds.len() - 1]
            .iter()
            .all(|c| matches!(c, PathCmd::Q { .. }))
    );
}

#[test]
fn empty_non_finite_and_oversize_outlines() {
    assert_eq!(stroke_to_path(&[]), Ok(Vec::new()));
    assert_eq!(stroke_to_path(&[[f64::NAN, 1.0]]), Ok(Vec::new()));
    let many = vec![[0.0, 0.0]; MAX_PATH_CMDS - 1];
    assert_eq!(stroke_to_path(&many), Err(FreehandError::OutlineTooLong));
    assert!(stroke_to_path(&many[1..]).is_ok());
}
