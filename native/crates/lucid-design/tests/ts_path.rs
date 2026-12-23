// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/path.test.ts`.

use lucid_design::geom::path::{
    MAX_PATH_DATA_LENGTH, cmd_is_finite, format_path_number, parse_path_data, path_bbox,
    scan_number_end, serialize_path, transform_path,
};
use lucid_design::limits::MAX_PATH_CMDS;
use lucid_design::types::{PathCmd, Rect};

fn parse_ok(d: &str) -> Vec<PathCmd> {
    parse_path_data(d).unwrap_or_else(|e| panic!("expected ok for {d:?}: {e}"))
}

/// Commands as `(letter, numbers)` for numeric comparison.
fn flat(cmds: &[PathCmd]) -> Vec<(char, Vec<f64>)> {
    cmds.iter()
        .map(|c| match *c {
            PathCmd::M { x, y } => ('M', vec![x, y]),
            PathCmd::L { x, y } => ('L', vec![x, y]),
            PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => ('C', vec![x1, y1, x2, y2, x, y]),
            PathCmd::Q { x1, y1, x, y } => ('Q', vec![x1, y1, x, y]),
            PathCmd::Z => ('Z', Vec::new()),
        })
        .collect()
}

fn check(d: &str, want: &[(char, &[f64])]) {
    let want: Vec<(char, Vec<f64>)> = want.iter().map(|(c, v)| (*c, v.to_vec())).collect();
    assert_eq!(flat(&parse_ok(d)), want, "{d}");
}

fn cubic_at(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let m = 1.0 - t;
    m * m * m * p0 + 3.0 * m * m * t * p1 + 3.0 * m * t * t * p2 + t * t * t * p3
}

fn end_of(c: PathCmd) -> (f64, f64) {
    match c {
        PathCmd::C { x, y, .. } => (x, y),
        other => panic!("expected cubic, got {other:?}"),
    }
}

#[test]
fn relative_and_shorthand_commands_resolve_to_absolute() {
    check(
        "m10 10 h5 v5 H0 V0 l1 1 c1 0 2 1 2 2 s1 2 3 3 q1 1 2 0 t2 0 z",
        &[
            ('M', &[10.0, 10.0]),
            ('L', &[15.0, 10.0]),
            ('L', &[15.0, 15.0]),
            ('L', &[0.0, 15.0]),
            ('L', &[0.0, 0.0]),
            ('L', &[1.0, 1.0]),
            ('C', &[2.0, 1.0, 3.0, 2.0, 3.0, 3.0]),
            // S reflects the previous second control (3,2) about (3,3) -> (3,4)
            ('C', &[3.0, 4.0, 4.0, 5.0, 6.0, 6.0]),
            ('Q', &[7.0, 7.0, 8.0, 6.0]),
            // T reflects (7,7) about (8,6) -> (9,5)
            ('Q', &[9.0, 5.0, 10.0, 6.0]),
            ('Z', &[]),
        ],
    );
}

#[test]
fn extra_move_pairs_become_lines() {
    check(
        "m1 1 2 2 3 3",
        &[('M', &[1.0, 1.0]), ('L', &[3.0, 3.0]), ('L', &[6.0, 6.0])],
    );
    check(
        "M0,0L1,1,2,2",
        &[('M', &[0.0, 0.0]), ('L', &[1.0, 1.0]), ('L', &[2.0, 2.0])],
    );
}

#[test]
fn number_syntax_signs_decimals_exponents_adjacency() {
    check(
        "M.5.5L-1-2l1e1-2E-1",
        &[
            ('M', &[0.5, 0.5]),
            ('L', &[-1.0, -2.0]),
            ('L', &[9.0, -2.2]),
        ],
    );
    assert_eq!(scan_number_end("1.e5x", 0), Some(4));
    assert_eq!(scan_number_end("2e+", 0), Some(1));
    assert_eq!(scan_number_end("+.", 0), None);
    assert_eq!(scan_number_end("", 0), None);
}

#[test]
fn close_returns_to_the_subpath_start() {
    check(
        "M5 5 l10 0 z l1 1",
        &[
            ('M', &[5.0, 5.0]),
            ('L', &[15.0, 5.0]),
            ('Z', &[]),
            ('L', &[6.0, 6.0]),
        ],
    );
}

#[test]
fn smooth_without_a_preceding_cubic_uses_the_current_point() {
    check(
        "M0 0 S5 5 10 0",
        &[('M', &[0.0, 0.0]), ('C', &[0.0, 0.0, 5.0, 5.0, 10.0, 0.0])],
    );
}

#[test]
fn semicircle_arc_is_exact_at_the_ends_and_follows_sweep() {
    for (sweep, mid_y) in [(1, -50.0), (0, 50.0)] {
        let cmds = parse_ok(&format!("M0 0 A50 50 0 0 {sweep} 100 0"));
        assert!(
            cmds.iter()
                .all(|c| matches!(c, PathCmd::M { .. } | PathCmd::C { .. }))
        );
        assert_eq!(cmds.len(), 3, "180 degrees is two segments of 90");
        assert_eq!(end_of(cmds[2]), (100.0, 0.0));
        let (mx, my) = end_of(cmds[1]);
        assert!((mx - 50.0).abs() < 0.5 && (my - mid_y).abs() < 0.5);
        let (mut px, mut py) = (0.0, 0.0);
        for c in &cmds[1..] {
            let PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } = *c
            else {
                panic!("expected cubic")
            };
            let mut t = 0.0;
            while t <= 1.0 {
                let cx = cubic_at(px, x1, x2, x, t);
                let cy = cubic_at(py, y1, y2, y, t);
                assert!((pxfm::f_hypot(cx - 50.0, cy) - 50.0).abs() < 0.1);
                t += 0.05;
            }
            (px, py) = (x, y);
        }
    }
}

#[test]
fn arc_flags_pack_without_separators() {
    let cmds = parse_ok("M0 0 a1 1 0 00 1 1");
    assert_eq!(end_of(cmds[cmds.len() - 1]), (1.0, 1.0));
    let large = parse_ok("M0 0a10 10 0 1110 0");
    assert_eq!(end_of(large[large.len() - 1]).0, 10.0);
    assert!(large.len() > 3, "large arc: more than 180 degrees");
}

#[test]
fn degenerate_arcs() {
    check(
        "M0 0 A0 5 0 0 1 10 10",
        &[('M', &[0.0, 0.0]), ('L', &[10.0, 10.0])],
    );
    check("M3 3 A5 5 0 0 1 3 3", &[('M', &[3.0, 3.0])]);
}

#[test]
fn radii_too_small_are_scaled_up() {
    let cmds = parse_ok("M0 0 A1 1 0 0 1 100 0");
    assert_eq!(end_of(cmds[cmds.len() - 1]).0, 100.0);
    assert!((end_of(cmds[1]).1 + 50.0).abs() < 0.5);
}

#[test]
fn empty_and_whitespace_input_is_an_empty_path() {
    assert_eq!(parse_ok(""), []);
    assert_eq!(parse_ok(" \n\t "), []);
}

#[test]
fn malformed_input_is_refused_with_an_offset() {
    for (bad, message) in [
        ("M 10", "missing arguments at offset 4"),
        ("L 1 2", "path must start with M at offset 0"),
        ("M 1 2 X", "unexpected character at offset 6"),
        ("M 1e999 2", "non-finite number at offset 2"),
        ("M --1 2", "expected number at offset 2"),
        ("M 1 2,", "dangling comma at offset 6"),
        ("M,1 2", "expected number at offset 1"),
        ("M1 2 Z 3", "unexpected character at offset 7"),
        ("M 0 0 A 1 1 0 2 0 5 5", "invalid arc flag at offset 14"),
        ("M1 2e", "unexpected character at offset 4"),
        ("M1 2é", "unexpected character at offset 4"),
    ] {
        let err = parse_path_data(bad).expect_err(bad);
        assert_eq!(err.to_string(), message, "{bad}");
    }
}

#[test]
fn oversize_data_is_refused_before_scanning() {
    let at_cap = " ".repeat(MAX_PATH_DATA_LENGTH);
    assert_eq!(parse_path_data(&at_cap), Ok(Vec::new()));
    let over = " ".repeat(MAX_PATH_DATA_LENGTH + 1);
    assert_eq!(
        parse_path_data(&over).map_err(|e| e.to_string()),
        Err("path data too long".to_owned())
    );
    // the cap counts UTF-16 units: these bytes are over it, the units are not
    let wide = "é".repeat(MAX_PATH_DATA_LENGTH / 2 + 1);
    assert_eq!(
        parse_path_data(&wide).map_err(|e| e.to_string()),
        Err("unexpected character at offset 0".to_owned())
    );
}

#[test]
fn overflowing_coordinates_from_finite_inputs_are_refused() {
    assert!(parse_path_data("M1e308 0 l1e308 0").is_err());
    assert!(!cmd_is_finite(&PathCmd::L {
        x: f64::INFINITY,
        y: 0.0
    }));
    assert!(cmd_is_finite(&PathCmd::Z));
}

#[test]
fn command_count_over_the_cap_is_refused() {
    let over = format!("M0 0{}", " L1 1".repeat(MAX_PATH_CMDS));
    assert!(parse_path_data(&over).is_err());
    let fits = format!("M0 0{}", " L1 1".repeat(MAX_PATH_CMDS - 1));
    assert!(parse_path_data(&fits).is_ok());
}

#[test]
fn round_trip_is_stable_within_precision() {
    for d in [
        "M10 20 L30 40 C1 2 3 4 5 6 Q7 8 9 10 Z",
        "m10.12345 20.98765 h5 v-5 s1 2 3 4 t5 6 l-1.5 .25 z",
        "M0 0 A25 40 30 1 0 50 -10",
    ] {
        let a = flat(&parse_ok(d));
        let b = flat(&parse_ok(&serialize_path(&parse_ok(d), 3)));
        assert_eq!(a.len(), b.len());
        for ((ca, va), (cb, vb)) in a.iter().zip(&b) {
            assert_eq!(ca, cb);
            for (x, y) in va.iter().zip(vb) {
                assert!((x - y).abs() <= 0.0005 + 1e-9, "{d}: {x} {y}");
            }
        }
    }
}

#[test]
fn output_is_limited_to_the_safe_alphabet() {
    let s = serialize_path(
        &[
            PathCmd::M {
                x: f64::NAN,
                y: -0.0,
            },
            PathCmd::L {
                x: f64::INFINITY,
                y: -0.0001,
            },
            PathCmd::C {
                x1: 1e25,
                y1: -1e25,
                x2: 1.23456,
                y2: 0.1 + 0.2,
                x: -5.0,
                y: 2.5,
            },
            PathCmd::Q {
                x1: 0.0,
                y1: 0.0,
                x: 1.0,
                y: 1.0,
            },
            PathCmd::Z,
        ],
        3,
    );
    assert!(
        s.bytes().all(|b| b"MLCQZ0123456789 .e-".contains(&b)),
        "{s}"
    );
    assert!(s.starts_with("M 0 0 L 0 0 C 1e25 -1e25 1.235 0.3 -5 2.5 Q 0 0 1 1 Z"));
}

#[test]
fn precision_controls_decimals_and_trims_zeros() {
    let two = [
        PathCmd::M { x: 1.5, y: 2.0 },
        PathCmd::L { x: 1.23456, y: 7.1 },
    ];
    assert_eq!(serialize_path(&two, 2), "M 1.5 2 L 1.23 7.1");
    assert_eq!(
        serialize_path(&[PathCmd::M { x: 1.5, y: 2.49 }], 0),
        "M 2 2"
    );
}

#[test]
fn exact_ties_round_away_from_zero_like_to_fixed() {
    for (v, p, want) in [
        (0.125, 2, "0.13"),
        (-0.125, 2, "-0.13"),
        (2.5, 0, "3"),
        (-2.5, 0, "-3"),
        (9.5, 0, "10"),
        (99.9375, 3, "99.938"),
        (1.005, 2, "1"),
        (1_125_899_906_842_624.2, 1, "1125899906842624.3"),
        (-0.0, 3, "0"),
        (-0.0004, 3, "0"),
        (1e21, 3, "1e21"),
        (-1.5e22, 3, "-1.5e22"),
        (0.1, 99, "0.10000000000000000555"),
    ] {
        assert_eq!(format_path_number(v, p), want, "{v} {p}");
    }
}

#[test]
fn cubic_extremum_beyond_its_endpoints_is_included() {
    let b = path_bbox(&parse_ok("M0 0 C0 100 100 100 100 0"));
    assert_eq!((b.x, b.y), (0.0, 0.0));
    assert!((b.w - 100.0).abs() < 1e-9 && (b.h - 75.0).abs() < 1e-9);
}

#[test]
fn quadratic_extremum_and_empty_path() {
    let b = path_bbox(&parse_ok("M0 0 Q50 -100 100 0"));
    assert!((b.y + 50.0).abs() < 1e-9 && (b.h - 50.0).abs() < 1e-9);
    let empty = Rect {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    };
    assert_eq!(path_bbox(&[]), empty);
}

#[test]
fn control_points_outside_the_curve_do_not_inflate_the_box() {
    let b = path_bbox(&parse_ok("M0 0 C50 0 50 0 100 0"));
    let want = Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 0.0,
    };
    assert_eq!(b, want);
}

#[test]
fn translate_and_scale_apply_to_anchors_and_controls() {
    let src = parse_ok("M1 2 C3 4 5 6 7 8 Q9 10 11 12 Z");
    assert_eq!(
        flat(&transform_path(&src, &[1.0, 0.0, 0.0, 1.0, 10.0, 20.0])),
        flat(&parse_ok("M11 22 C13 24 15 26 17 28 Q19 30 21 32 Z"))
    );
    assert_eq!(
        flat(&transform_path(&src, &[2.0, 0.0, 0.0, 3.0, 0.0, 0.0])),
        flat(&parse_ok("M2 6 C6 12 10 18 14 24 Q18 30 22 36 Z"))
    );
}

#[test]
fn matrix_uses_svg_order() {
    let out = transform_path(
        &[PathCmd::M { x: 1.0, y: 2.0 }],
        &[0.0, 1.0, -1.0, 0.0, 5.0, 6.0],
    );
    assert_eq!(out, [PathCmd::M { x: 3.0, y: 7.0 }]);
}
