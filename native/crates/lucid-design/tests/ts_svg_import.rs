// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `svg_import.test.ts`: tree to shapes, caps and hostile input.

use lucid_design::export::{SVG_IMPORT_MAX_DEPTH, SvgNode, parse_transform, svg_nodes_to_shapes};
use lucid_design::limits::MAX_TEXT;
use lucid_design::types::{FontFamily, LineCap, PathCmd, Rect, ShapeKind, VPaint, VShape};

fn el(tag: &str, attrs: &[(&str, &str)], children: Vec<SvgNode>) -> SvgNode {
    let mut node = SvgNode::default();
    tag.clone_into(&mut node.tag);
    node.attrs = attrs
        .iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    node.children = children;
    node
}

fn leaf(tag: &str, attrs: &[(&str, &str)]) -> SvgNode {
    el(tag, attrs, Vec::new())
}

fn words(tag: &str, attrs: &[(&str, &str)], text: &str, children: Vec<SvgNode>) -> SvgNode {
    let mut node = el(tag, attrs, children);
    node.text = Some(text.to_owned());
    node
}

fn svg(children: Vec<SvgNode>) -> SvgNode {
    el("svg", &[], children)
}

fn one(node: SvgNode) -> VShape {
    let mut shapes = svg_nodes_to_shapes(&svg(vec![node])).shapes;
    assert_eq!(shapes.len(), 1, "one shape");
    shapes.remove(0)
}

fn paint(fill: Option<&str>, stroke: Option<&str>, stroke_width: f64, opacity: f64) -> VPaint {
    VPaint {
        fill: fill.map(str::to_owned),
        stroke: stroke.map(str::to_owned),
        stroke_width,
        opacity,
        line_cap: None,
        line_join: None,
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

const M: fn(f64, f64) -> PathCmd = |x, y| PathCmd::M { x, y };
const L: fn(f64, f64) -> PathCmd = |x, y| PathCmd::L { x, y };

#[test]
fn rect_with_rx_and_fill() {
    let attrs = [
        ("x", "1"),
        ("y", "2"),
        ("width", "30"),
        ("height", "40"),
        ("rx", "5"),
        ("fill", "#f00"),
    ];
    let s = one(leaf("rect", &attrs));
    assert_eq!((s.id.as_str(), s.kind), ("s0", ShapeKind::Rect));
    assert_eq!(
        (s.rect, s.rx),
        (Some(rect(1.0, 2.0, 30.0, 40.0)), Some(5.0))
    );
    assert_eq!(s.paint, paint(Some("#ff0000"), None, 1.0, 1.0));
    assert_eq!((s.d, s.text, s.transform), (None, None, None));
}

#[test]
fn css_named_colors_resolve() {
    let attrs = [
        ("width", "1"),
        ("height", "1"),
        ("fill", "White"),
        ("stroke", "rebeccapurple"),
    ];
    let r = svg_nodes_to_shapes(&svg(vec![leaf("rect", &attrs)]));
    assert_eq!(r.shapes[0].paint.fill.as_deref(), Some("#ffffff"));
    assert_eq!(r.shapes[0].paint.stroke.as_deref(), Some("#663399"));
    assert_eq!(r.warnings, Vec::<String>::new());
}

#[test]
fn circle_and_ellipse_become_ellipse_shapes_with_their_box() {
    let c = one(leaf("circle", &[("cx", "10"), ("cy", "20"), ("r", "5")]));
    assert_eq!(c.rect, Some(rect(5.0, 15.0, 10.0, 10.0)));
    let attrs = [("cx", "10"), ("cy", "20"), ("rx", "4"), ("ry", "2")];
    let e = one(leaf("ellipse", &attrs));
    assert_eq!(
        (e.kind, e.rect),
        (ShapeKind::Ellipse, Some(rect(6.0, 18.0, 8.0, 4.0)))
    );
    let auto = one(leaf("ellipse", &[("ry", "3")]));
    assert_eq!(auto.rect, Some(rect(-3.0, -3.0, 6.0, 6.0)));
}

#[test]
fn path_uses_the_default_black_fill_and_parsed_commands() {
    let attrs = [
        ("d", "M0 0 L10 10 z"),
        ("stroke", "rgb(0, 0, 255)"),
        ("stroke-width", "2px"),
        ("stroke-linecap", "round"),
    ];
    let s = one(leaf("path", &attrs));
    assert_eq!(s.kind, ShapeKind::Path);
    assert_eq!(s.d, Some(vec![M(0.0, 0.0), L(10.0, 10.0), PathCmd::Z]));
    let wanted = VPaint {
        line_cap: Some(LineCap::Round),
        ..paint(Some("#000000"), Some("#0000ff"), 2.0, 1.0)
    };
    assert_eq!(s.paint, wanted);
}

#[test]
fn polygon_closes_polyline_does_not_and_a_line_has_no_fill() {
    let pg = one(leaf("polygon", &[("points", "0,0 10,0 10,10")]));
    let closed = vec![M(0.0, 0.0), L(10.0, 0.0), L(10.0, 10.0), PathCmd::Z];
    assert_eq!(pg.d, Some(closed));
    let pl = one(leaf("polyline", &[("points", "0 0, 5 5 9,1")]));
    assert_eq!(pl.d, Some(vec![M(0.0, 0.0), L(5.0, 5.0), L(9.0, 1.0)]));
    let attrs = [
        ("x1", "1"),
        ("y1", "2"),
        ("x2", "3"),
        ("y2", "4"),
        ("stroke", "#000"),
    ];
    let ln = one(leaf("line", &attrs));
    assert_eq!(ln.d, Some(vec![M(1.0, 2.0), L(3.0, 4.0)]));
    assert_eq!(ln.paint.fill, None);
}

#[test]
fn text_joins_content_and_maps_size_family_and_anchor() {
    let attrs = [
        ("x", "5"),
        ("y", "6 7"),
        ("font-size", "12"),
        ("font-family", "'Courier New', monospace"),
    ];
    let tspan = words("tspan", &[], " world", Vec::new());
    let s = one(words("text", &attrs, "Hello", vec![tspan]));
    let text = s.text.expect("text");
    assert_eq!(
        (s.kind, text.content.as_str(), text.size, text.family),
        (ShapeKind::Text, "Hello world", 12.0, FontFamily::Monospace)
    );
    assert_eq!(s.rect, Some(rect(5.0, 6.0, 0.0, 0.0)));
    let family = |name| {
        let node = words("text", &[("font-family", name)], "a", Vec::new());
        one(node).text.expect("text").family
    };
    assert_eq!(family("Times New Roman"), FontFamily::Serif);
    assert_eq!(family("Arial"), FontFamily::SansSerif);
    assert_eq!(family("Open Sans"), FontFamily::SansSerif);
}

#[test]
fn text_content_is_stripped_and_capped() {
    let s = one(words(
        "text",
        &[],
        "Hi\0\u{202e} there\u{7}\n  !",
        Vec::new(),
    ));
    assert_eq!(s.text.expect("text").content, "Hi there !");
    let long = one(words("text", &[], &"x".repeat(MAX_TEXT * 3), Vec::new()));
    assert_eq!(long.text.expect("text").content.len(), MAX_TEXT);
    // Surrogate pairs straddling either cap are dropped whole.
    let astral = one(words(
        "text",
        &[],
        &"\u{1f600}".repeat(MAX_TEXT * 3),
        Vec::new(),
    ));
    let content = astral.text.expect("text").content;
    assert_eq!(content.encode_utf16().count(), MAX_TEXT);
}

#[test]
fn paint_inherits_opacity_multiplies_and_fill_opacity_folds_into_the_color() {
    let outer = [
        ("fill", "#00ff00"),
        ("opacity", "0.5"),
        ("stroke", "#123456"),
    ];
    let r = svg_nodes_to_shapes(&svg(vec![el(
        "g",
        &outer,
        vec![
            leaf(
                "rect",
                &[("width", "1"), ("height", "1"), ("opacity", "0.5")],
            ),
            leaf(
                "rect",
                &[
                    ("width", "1"),
                    ("height", "1"),
                    ("fill", "#ff0000"),
                    ("fill-opacity", "0.5"),
                    ("stroke", "none"),
                ],
            ),
        ],
    )]));
    let paints: Vec<VPaint> = r.shapes.iter().map(|s| s.paint.clone()).collect();
    assert_eq!(
        paints,
        [
            paint(Some("#00ff00"), Some("#123456"), 1.0, 0.25),
            paint(Some("#ff000080"), None, 1.0, 0.5)
        ]
    );
    let ids: Vec<&str> = r.shapes.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s0", "s1"]);
}

#[test]
fn nested_group_transforms_compose() {
    let unit = leaf("rect", &[("width", "1"), ("height", "1")]);
    let inner = el("g", &[("transform", "scale(2)")], vec![unit]);
    let outer = el("g", &[("transform", "translate(10,20)")], vec![inner]);
    let r = svg_nodes_to_shapes(&svg(vec![outer]));
    assert_eq!(
        r.shapes[0].transform,
        Some([2.0, 0.0, 0.0, 2.0, 10.0, 20.0])
    );
}

#[test]
fn identity_transforms_are_omitted() {
    let attrs = [
        ("width", "1"),
        ("height", "1"),
        ("transform", "translate(0)"),
    ];
    assert_eq!(one(leaf("rect", &attrs)).transform, None);
}

#[test]
fn transform_lists_compose_left_to_right() {
    // translate then rotate about (5, 5): the point itself only moves by the translation.
    let m = parse_transform("translate(1 1) rotate(90 5 5)").expect("matrix");
    let x = m[0] * 5.0 + m[2] * 5.0 + m[4];
    let y = m[1] * 5.0 + m[3] * 5.0 + m[5];
    assert!(
        (x - 6.0).abs() < 1e-12 && (y - 6.0).abs() < 1e-12,
        "{x} {y}"
    );
    assert_eq!(
        parse_transform("matrix(1,2,3,4,5,6) skewX(0)"),
        Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
    );
    assert_eq!(
        parse_transform("scale(2 3)"),
        Some([2.0, 0.0, 0.0, 3.0, 0.0, 0.0])
    );
    for bad in [
        "matrix(1 2 3)",
        "rotate(1 2)",
        "translate(1",
        "evil(1)",
        "scale()",
        "translate(1e999)",
        "scale(,1)",
        "matrix(1 2 3 4 5 6 7)",
        "scale(1e200) scale(1e200)",
    ] {
        assert_eq!(parse_transform(bad), None, "{bad}");
    }
}

#[test]
fn unsupported_elements_are_dropped_with_one_warning_per_tag() {
    let unit = leaf("rect", &[("width", "5"), ("height", "5")]);
    let r = svg_nodes_to_shapes(&svg(vec![
        words("script", &[], "alert(1)", Vec::new()),
        leaf("script", &[]),
        el("foreignObject", &[], vec![unit]),
        leaf("image", &[("href", "http://x/y.png")]),
        leaf("use", &[("href", "#a")]),
        leaf("#comment", &[]),
        leaf("rect", &[("width", "2"), ("height", "2")]),
    ]));
    assert_eq!(r.shapes.len(), 1);
    assert_eq!(r.shapes[0].rect, Some(rect(0.0, 0.0, 2.0, 2.0)));
    let wanted = ["script", "foreignobject", "image", "use"]
        .map(|tag| format!("unsupported element <{tag}> dropped"));
    assert_eq!(r.warnings, wanted);
}

fn numbers(s: &VShape) -> Vec<f64> {
    let mut out = vec![s.paint.stroke_width, s.paint.opacity];
    if let Some(r) = s.rect {
        out.extend([r.x, r.y, r.w, r.h]);
    }
    out.extend(s.rx);
    out.extend(s.text.iter().map(|t| t.size));
    out.extend(s.transform.into_iter().flatten());
    for cmd in s.d.iter().flatten() {
        match *cmd {
            PathCmd::M { x, y } | PathCmd::L { x, y } => out.extend([x, y]),
            PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => out.extend([x1, y1, x2, y2, x, y]),
            PathCmd::Q { x1, y1, x, y } => out.extend([x1, y1, x, y]),
            PathCmd::Z => {}
        }
    }
    out
}

#[test]
fn hostile_attribute_values_never_produce_non_finite_numbers() {
    let ten = [("width", "10"), ("height", "10")];
    let with = |extra: (&'static str, &'static str)| leaf("rect", &[ten[0], ten[1], extra]);
    let r = svg_nodes_to_shapes(&svg(vec![
        with(("fill", "url(javascript:x)")),
        with(("transform", "matrix(1e999 0 0 1 0 0)")),
        leaf(
            "rect",
            &[
                ("width", "1e308"),
                ("height", "10"),
                ("x", "1e308"),
                ("transform", "scale(1e200) scale(1e200)"),
            ],
        ),
        leaf("path", &[("d", "M 0 0 L garbage")]),
        leaf("path", &[("d", "M1e308 0 l1e308 0")]),
        leaf("polygon", &[("points", "0,0 1e999,5 3,3")]),
        leaf("circle", &[("r", "NaN")]),
        leaf(
            "rect",
            &[
                ("width", "5"),
                ("height", "5"),
                ("stroke-width", "1e999"),
                ("opacity", "-Infinity"),
                ("stroke", "url(#g)"),
            ],
        ),
        words(
            "text",
            &[("font-size", "1e999"), ("x", "Infinity")],
            "t",
            Vec::new(),
        ),
    ]));
    assert!(
        r.shapes.iter().flat_map(numbers).all(f64::is_finite),
        "{r:?}"
    );
    assert_eq!(r.shapes[0].paint.fill.as_deref(), Some("#000000"));
    assert_eq!(r.shapes[1].transform, None);
    let last = r.shapes.last().expect("text");
    assert_eq!(last.text.as_ref().map(|t| t.size), Some(16.0));
    let stroked = r
        .shapes
        .iter()
        .find(|s| s.rect.is_some_and(|r| (r.w - 5.0).abs() < f64::EPSILON))
        .expect("stroked");
    assert_eq!(
        (stroked.paint.stroke_width, &stroked.paint.stroke),
        (1.0, &None)
    );
    assert!(!r.warnings.is_empty(), "no warnings");
    for (i, s) in r.shapes.iter().enumerate() {
        assert_eq!(s.id, format!("s{i}"));
    }
}

#[test]
fn deep_nesting_is_capped_without_recursion() {
    let nest = |mut node: SvgNode, levels: usize| {
        for _ in 0..levels {
            node = el("g", &[], vec![node]);
        }
        node
    };
    let unit = || leaf("rect", &[("width", "1"), ("height", "1")]);
    // 100 000 levels: the walk and the drop must both be iterative.
    let r = svg_nodes_to_shapes(&svg(vec![
        nest(unit(), 100_000),
        leaf("rect", &[("width", "3"), ("height", "3")]),
    ]));
    assert_eq!(r.shapes.len(), 1);
    assert_eq!(r.shapes[0].rect, Some(rect(0.0, 0.0, 3.0, 3.0)));
    assert_eq!(
        r.warnings,
        [format!(
            "nesting deeper than {SVG_IMPORT_MAX_DEPTH} dropped"
        )]
    );
    let ok = svg(vec![nest(unit(), SVG_IMPORT_MAX_DEPTH - 1)]);
    assert_eq!(svg_nodes_to_shapes(&ok).shapes.len(), 1);
}

#[test]
fn warnings_are_deduplicated_and_capped() {
    let kids = (0..500).map(|i| leaf(&format!("x-{i}"), &[])).collect();
    assert_eq!(svg_nodes_to_shapes(&svg(kids)).warnings.len(), 50);
}

#[test]
fn debug_of_a_deep_tree_does_not_recurse() {
    let mut node = leaf("rect", &[("width", "1")]);
    for _ in 0..100_000 {
        node = el("g", &[("id", "a")], vec![node]);
    }
    assert_eq!(
        format!("{node:?}"),
        r#"SvgNode { tag: "g", attrs: 1, children: 1, .. }"#
    );
}
