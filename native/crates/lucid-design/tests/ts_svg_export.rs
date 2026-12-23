// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `svg_export.test.ts`, on documents built without validation so the exporter's own escaping is what is
//! under test.

use lucid_design::doc::create_doc;
use lucid_design::export::{SvgOptions, export_svg};
use lucid_design::svg_check::svg_safety_check;
use lucid_design::types::{
    AnimProp, BlendMode, Doc, Ease, FontFamily, Keyframe, LabelSource, Layer, LayerData, LayerMeta,
    LineCap, PathCmd, Rect, ShapeKind, ShapeText, Timeline, Track, VPaint, VShape,
};

const HOSTILE: &str = "\"><script>alert(1)</script><foreignObject onload='x()'> javascript:alert(1) url(http://evil.example/x)";

fn layer(id: &str, name: &str, data: LayerData) -> Layer {
    Layer {
        id: id.to_owned(),
        name: name.to_owned(),
        visible: true,
        locked: false,
        opacity: 1.0,
        blend: BlendMode::Normal,
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        rotation: 0.0,
        anchor_x: 0.0,
        anchor_y: 0.0,
        mask_id: None,
        parent_id: None,
        meta: None,
        data,
    }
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

fn shape(id: &str, kind: ShapeKind, paint: VPaint) -> VShape {
    VShape {
        id: id.to_owned(),
        kind,
        paint,
        d: None,
        rect: None,
        rx: None,
        text: None,
        transform: None,
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

fn hostile_doc() -> Doc {
    let mut doc = create_doc("x", 100, 50, Some("#123456")).expect("doc");
    let shapes = vec![
        VShape {
            rect: Some(rect(1.0, 2.0, 3.0, 4.0)),
            rx: Some(1.0),
            ..shape(
                "s1",
                ShapeKind::Rect,
                paint(
                    Some("url(javascript:alert(1))"),
                    Some("\" onload=\"x()"),
                    2.0,
                    1.0,
                ),
            )
        },
        VShape {
            rect: Some(rect(5.0, 20.0, 0.0, 0.0)),
            text: Some(ShapeText {
                content: HOSTILE.to_owned(),
                size: 12.0,
                family: FontFamily::Serif,
            }),
            ..shape(
                "s2",
                ShapeKind::Text,
                paint(Some("#00ff0080"), None, 0.0, 0.25),
            )
        },
        VShape {
            d: Some(vec![
                PathCmd::M { x: 0.0, y: 0.0 },
                PathCmd::L {
                    x: f64::NAN,
                    y: 1e300,
                },
                PathCmd::Z,
            ]),
            paint: VPaint {
                line_cap: Some(LineCap::Round),
                ..paint(None, Some("#000"), 1.0, 1.0)
            },
            ..shape("s3", ShapeKind::Path, paint(None, None, 0.0, 1.0))
        },
        VShape {
            rect: Some(rect(10.0, 10.0, 20.0, 10.0)),
            ..shape(
                "s4",
                ShapeKind::Ellipse,
                paint(Some("rgb(255, 0, 0)"), None, 0.0, 1.0),
            )
        },
    ];
    let vector = Layer {
        opacity: 0.5,
        blend: BlendMode::Multiply,
        meta: Some(LayerMeta {
            label: Some(HOSTILE.to_owned()),
            label_source: Some(LabelSource::Model),
            ..LayerMeta::default()
        }),
        ..layer("v1", HOSTILE, LayerData::Vector { shapes })
    };
    let pixels = || LayerData::Raster {
        width: 2,
        height: 2,
    };
    let layers = [
        vector,
        Layer {
            x: 3.0,
            y: 4.0,
            parent_id: Some("g1".to_owned()),
            ..layer("r1", HOSTILE, pixels())
        },
        Layer {
            x: 10.0,
            ..layer(
                "g1",
                HOSTILE,
                LayerData::Group {
                    children: vec!["r1".to_owned()],
                },
            )
        },
        layer("a\"b", "bad id", pixels()),
        Layer {
            visible: false,
            ..layer("h1", "hidden", pixels())
        },
    ];
    doc.layers = layers.into_iter().map(|l| (l.id.clone(), l)).collect();
    doc.order = ["g1", "v1", "a\"b", "h1"].map(str::to_owned).to_vec();
    doc
}

fn export(doc: &Doc, href: Option<&str>, opts: SvgOptions<'_>) -> String {
    export_svg(doc, |_| href.map(str::to_owned), opts).expect("svg")
}

/// Constructs, not words: escaped prose may still spell `onload` or `foreignObject` harmlessly.
fn assert_safe(svg: &str) {
    let lower = svg.to_ascii_lowercase();
    for construct in [
        "<script",
        "<foreignobject",
        "javascript:",
        "onload=\"",
        "onload='",
        "onclick=",
        "http://evil",
        "url(http",
        "<!doctype",
        "<!entity",
    ] {
        assert!(!lower.contains(construct), "emitted {construct}");
    }
    assert_eq!(svg_safety_check(svg), Ok(()), "safety check");
}

#[test]
fn hostile_names_labels_colors_and_text_never_produce_forbidden_constructs() {
    let svg = export(
        &hostile_doc(),
        Some("data:image/png;base64,iVBORw0KGgo="),
        SvgOptions::default(),
    );
    assert_safe(&svg);
    for wanted in [
        "<rect x=\"1\" y=\"2\" width=\"3\" height=\"4\" rx=\"1\" fill=\"none\" stroke=\"none\"",
        "fill=\"#00ff00\" fill-opacity=\"0.502\"",
        "<ellipse cx=\"20\" cy=\"15\" rx=\"10\" ry=\"5\" fill=\"#ff0000\"",
        "&quot;&gt;&lt;script&gt;",
        "style=\"mix-blend-mode:multiply\"",
        "<rect width=\"100\" height=\"50\" fill=\"#123456\"/>",
    ] {
        assert!(svg.contains(wanted), "missing {wanted}\n{svg}");
    }
    assert!(!svg.contains("NaN") && !svg.contains("inf"), "{svg}");
}

#[test]
fn invalid_ids_and_hidden_layers_are_omitted_and_groups_nest() {
    let svg = export(
        &hostile_doc(),
        Some("data:image/png;base64,AAAA"),
        SvgOptions::default(),
    );
    assert!(!svg.contains("bad id") && !svg.contains("lc-h1"), "{svg}");
    assert!(
        svg.contains(
            "<g id=\"lc-g1\" transform=\"matrix(1 0 0 1 10 0)\"><g id=\"lc-r1\" transform=\"matrix(1 0 0 1 3 4)\"><image "
        ),
        "{svg}"
    );
}

#[test]
fn raster_hrefs_other_than_clean_png_data_urls_are_dropped() {
    for href in [
        Some("http://evil.example/x.png"),
        Some("data:image/svg+xml;base64,AAAA"),
        Some("data:image/png;base64,AA\"onload=\"x"),
        Some("data:image/png;base64,"),
        Some("javascript:alert(1)"),
        Some(""),
        None,
    ] {
        let svg = export(&hostile_doc(), href, SvgOptions::default());
        assert!(!svg.contains("<image"), "{href:?}");
        assert_safe(&svg);
    }
}

#[test]
fn animation_is_css_keyframes_over_transform_and_opacity_with_generated_names() {
    let key = |t, v, ease| Keyframe { t, v, ease };
    let mut doc = hostile_doc();
    doc.timeline = Timeline {
        fps: 10.0,
        duration_ms: 1000.0,
        looping: true,
        tracks: vec![
            Track {
                layer_id: "v1".to_owned(),
                prop: AnimProp::X,
                keys: vec![key(0.0, 0.0, Ease::Linear), key(1000.0, 50.0, Ease::Linear)],
            },
            Track {
                layer_id: "v1".to_owned(),
                prop: AnimProp::Opacity,
                keys: vec![key(0.0, 1.0, Ease::Linear), key(500.0, 0.0, Ease::EaseIn)],
            },
        ],
    };
    let animate = SvgOptions {
        animate: true,
        ..SvgOptions::default()
    };
    let svg = export(&doc, None, animate);
    assert_safe(&svg);
    let style = svg
        .split_once("<style>")
        .and_then(|(_, rest)| rest.split_once("</style>"))
        .expect("style")
        .0;
    assert!(style.contains("@keyframes lc-k0{0%{transform:translate(0px,0px) rotate(0deg) scale(1) translate(0px,0px);opacity:1}"), "{style}");
    assert!(
        style.contains(".lc-a0{animation:lc-k0 1s linear infinite both}"),
        "{style}"
    );
    // Only transform, opacity and animation declarations appear.
    for (before, _) in style.match_indices(':').map(|(i, _)| style.split_at(i)) {
        let name = before
            .rsplit(|c: char| !(c.is_ascii_lowercase() || c == '-'))
            .next()
            .expect("a split");
        assert!(
            ["transform", "opacity", "animation"].contains(&name),
            "{name}"
        );
    }
    assert!(svg.contains("<g id=\"lc-v1\" class=\"lc-a0\""), "{svg}");
    assert!(!export(&doc, None, SvgOptions::default()).contains("<style>"));
}

#[test]
fn a_hostile_id_prefix_falls_back_to_the_default() {
    for prefix in ["\"><script>", "1a", "", "abcdefghijklmnopq"] {
        let opts = SvgOptions {
            id_prefix: Some(prefix),
            ..SvgOptions::default()
        };
        let svg = export(&hostile_doc(), None, opts);
        assert!(svg.contains("id=\"lc-v1\""), "{prefix:?}");
        assert_safe(&svg);
    }
    let own = SvgOptions {
        id_prefix: Some("my-"),
        ..SvgOptions::default()
    };
    assert!(export(&hostile_doc(), None, own).contains("id=\"my-v1\""));
}

#[test]
fn an_svg_over_the_safety_cap_is_refused() {
    let href = format!("data:image/png;base64,{}", "A".repeat(21 * 1024 * 1024));
    let err = export_svg(
        &hostile_doc(),
        |_| Some(href.clone()),
        SvgOptions::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("refusing to emit") && err.len() < 200, "{err}");
}
