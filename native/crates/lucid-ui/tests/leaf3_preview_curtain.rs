// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `preview_curtain.test.ts`, the gate half.

use lucid_ui::preview_curtain::{
    CanvasSample, CurtainInput, CurtainProbe, CurtainVerdict, LOAD_TIMEOUT_MS, PROBE_RETRIES,
    PaintStats, PixelVerdict, SAMPLE_EDGE, canvas_shows, canvas_verdict, classify_curtain,
    paint_applies, paint_command, paint_contentful, parse_paint, should_reprobe, thumb_for,
};
use serde_json::json;

fn grid(at: impl Fn(u32, u32) -> [u8; 4]) -> CanvasSample {
    let at = &at;
    let px = (0..SAMPLE_EDGE)
        .flat_map(|y| (0..SAMPLE_EDGE).flat_map(move |x| at(x, y)))
        .collect();
    CanvasSample {
        w: 800.0,
        h: 600.0,
        px: Some(px),
    }
}

fn solid(r: u8, g: u8, b: u8, a: u8) -> CanvasSample {
    grid(|_, _| [r, g, b, a])
}

fn checker() -> CanvasSample {
    grid(|x, _| {
        if x % 2 == 1 {
            [0, 0, 0, 255]
        } else {
            [255, 0, 0, 255]
        }
    })
}

fn html() -> CurtainProbe {
    CurtainProbe {
        resolves: true,
        kind: Some("html".into()),
        bytes: Some(2048),
        ..CurtainProbe::default()
    }
}

fn refused(error: &str) -> CurtainProbe {
    CurtainProbe {
        error: Some(error.into()),
        ..CurtainProbe::default()
    }
}

fn verdict(probe: Option<&CurtainProbe>, paint: Option<&PaintStats>, looks: u32) -> CurtainVerdict {
    classify_curtain(&CurtainInput {
        probe,
        paint,
        looks,
        loaded: true,
        elapsed_ms: 0,
    })
    .verdict
}

fn unloaded(probe: &CurtainProbe, elapsed_ms: u64) -> CurtainVerdict {
    classify_curtain(&CurtainInput {
        probe: Some(probe),
        paint: None,
        looks: 0,
        loaded: false,
        elapsed_ms,
    })
    .verdict
}

#[test]
fn solid_canvases_are_uniform() {
    let white = canvas_verdict(&solid(255, 255, 255, 255));
    assert_eq!(
        (white.verdict, white.near_white, white.share),
        (PixelVerdict::Uniform, true, 1.0)
    );
    let dark = canvas_verdict(&solid(12, 14, 30, 255));
    assert_eq!(
        (dark.verdict, dark.near_white),
        (PixelVerdict::Uniform, false)
    );
    let noise = grid(|x, _| {
        if x % 2 == 1 {
            [127, 127, 127, 255]
        } else {
            [129, 129, 129, 255]
        }
    });
    assert_eq!(canvas_verdict(&noise).verdict, PixelVerdict::Uniform);
}

#[test]
fn drawings_are_content() {
    let scene = grid(|x, y| {
        if (x + y) % 7 == 0 {
            [240, 30, 30, 255]
        } else {
            [10, 10, 10, 255]
        }
    });
    assert_eq!(canvas_verdict(&scene).verdict, PixelVerdict::Content);
    let tiny = grid(|x, y| {
        if x == 0 && y < 10 {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        }
    });
    assert_eq!(canvas_verdict(&tiny).verdict, PixelVerdict::Uniform);
    let drawn = grid(|x, y| {
        if x < 3 && y < 20 {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        }
    });
    assert_eq!(canvas_verdict(&drawn).verdict, PixelVerdict::Content);
    let half = grid(|x, _| {
        if x < SAMPLE_EDGE / 2 {
            [0; 4]
        } else {
            [200, 0, 0, 255]
        }
    });
    assert_eq!(canvas_verdict(&half).verdict, PixelVerdict::Content);
}

#[test]
fn clear_refused_and_zero_sized_are_named() {
    assert_eq!(
        canvas_verdict(&solid(0, 0, 0, 0)).verdict,
        PixelVerdict::Transparent
    );
    let tainted = CanvasSample {
        w: 300.0,
        h: 150.0,
        px: None,
    };
    assert_eq!(canvas_verdict(&tainted).verdict, PixelVerdict::Unreadable);
    let zero = CanvasSample {
        w: 0.0,
        h: 150.0,
        px: Some(Vec::new()),
    };
    assert_eq!(canvas_verdict(&zero).verdict, PixelVerdict::Empty);
    let short = CanvasSample {
        w: 3.0,
        h: 3.0,
        px: Some(vec![1, 2, 3]),
    };
    assert_eq!(canvas_verdict(&short).verdict, PixelVerdict::Empty);
}

#[test]
fn canvas_shows_gives_a_clear_buffer_the_benefit_only_without_errors() {
    assert!(canvas_shows(&solid(0, 0, 0, 0), 0.0));
    assert!(!canvas_shows(&solid(0, 0, 0, 0), 1.0));
    assert!(canvas_shows(
        &CanvasSample {
            w: 10.0,
            h: 10.0,
            px: None
        },
        0.0
    ));
    assert!(!canvas_shows(&solid(255, 255, 255, 255), 0.0));
}

#[test]
fn content_means_text_media_boxes_or_a_drawn_canvas() {
    let empty = PaintStats::default();
    assert!(!paint_contentful(&empty));
    assert!(!paint_contentful(&PaintStats {
        text_chars: 2.0,
        ..empty.clone()
    }));
    assert!(paint_contentful(&PaintStats {
        text_chars: 3.0,
        ..empty.clone()
    }));
    assert!(paint_contentful(&PaintStats {
        media: 1.0,
        ..empty.clone()
    }));
    assert!(paint_contentful(&PaintStats {
        boxes: 1.0,
        ..empty.clone()
    }));
    assert!(!paint_contentful(&PaintStats {
        canvases: vec![solid(0, 0, 0, 255)],
        ..empty.clone()
    }));
    let dead = PaintStats {
        canvases: vec![solid(0, 0, 0, 0)],
        script_error: true,
        ..empty
    };
    assert!(!paint_contentful(&dead));
}

#[test]
fn classify_probe_states() {
    assert_eq!(verdict(None, None, 0), CurtainVerdict::Loading);
    let missing = classify_curtain(&CurtainInput {
        probe: Some(&refused("file not found or unreadable")),
        paint: None,
        looks: 0,
        loaded: true,
        elapsed_ms: 0,
    });
    assert_eq!(
        (missing.verdict, missing.reason.as_str()),
        (CurtainVerdict::Error, "file not found or unreadable")
    );
    let gateway = CurtainProbe {
        status: Some(502),
        ..CurtainProbe::default()
    };
    let d = classify_curtain(&CurtainInput {
        probe: Some(&gateway),
        paint: None,
        looks: 0,
        loaded: true,
        elapsed_ms: 0,
    });
    assert_eq!(d.reason, "HTTP 502");
    let bare = CurtainProbe::default();
    let d = classify_curtain(&CurtainInput {
        probe: Some(&bare),
        paint: None,
        looks: 0,
        loaded: true,
        elapsed_ms: 0,
    });
    assert_eq!(d.reason, "the target does not resolve");
    let empty = CurtainProbe {
        bytes: Some(0),
        ..html()
    };
    assert_eq!(unloaded(&empty, 0), CurtainVerdict::Blank);
    for kind in ["svg", "image", "pdf", "markdown", "text", "remote"] {
        let p = CurtainProbe {
            kind: Some(kind.into()),
            bytes: Some(10),
            ..html()
        };
        let d = classify_curtain(&CurtainInput {
            probe: Some(&p),
            paint: None,
            looks: 0,
            loaded: false,
            elapsed_ms: 0,
        });
        assert_eq!(d.verdict, CurtainVerdict::Ready);
        assert_eq!(d.reason, format!("{kind} resolves and is not empty"));
    }
}

#[test]
fn classify_load_and_looks() {
    let h = html();
    let none = PaintStats::default();
    let text = PaintStats {
        text_chars: 40.0,
        ..PaintStats::default()
    };
    assert_eq!(unloaded(&h, 100), CurtainVerdict::Loading);
    assert_eq!(unloaded(&h, LOAD_TIMEOUT_MS), CurtainVerdict::Error);
    assert_eq!(verdict(Some(&h), Some(&text), 1), CurtainVerdict::Ready);
    assert_eq!(verdict(Some(&h), Some(&none), 1), CurtainVerdict::Loading);
    assert_eq!(verdict(Some(&h), None, 1), CurtainVerdict::Loading);
    assert_eq!(verdict(Some(&h), Some(&none), 2), CurtainVerdict::Blank);
    let thrown = PaintStats {
        script_error: true,
        errors: 1.0,
        ..PaintStats::default()
    };
    assert_eq!(verdict(Some(&h), Some(&thrown), 2), CurtainVerdict::Error);
    let blocked = PaintStats {
        blocked_refs: true,
        ..PaintStats::default()
    };
    assert_eq!(verdict(Some(&h), Some(&blocked), 2), CurtainVerdict::Error);
    assert_eq!(verdict(Some(&h), None, 2), CurtainVerdict::Error);
    let dead = PaintStats {
        canvases: vec![solid(0, 0, 0, 0)],
        errors: 1.0,
        script_error: true,
        ..PaintStats::default()
    };
    assert_eq!(verdict(Some(&h), Some(&dead), 2), CurtainVerdict::Error);
}

#[test]
fn reprobe_only_what_a_write_in_flight_can_change() {
    assert!(should_reprobe(&refused("file not found or unreadable"), 0));
    assert!(should_reprobe(
        &CurtainProbe {
            bytes: Some(0),
            ..html()
        },
        2
    ));
    assert!(should_reprobe(
        &refused("connection refused or timed out"),
        1
    ));
    assert!(should_reprobe(
        &CurtainProbe {
            status: Some(503),
            ..refused("HTTP 503")
        },
        1
    ));
    assert!(!should_reprobe(
        &refused("file not found or unreadable"),
        PROBE_RETRIES
    ));
    for error in [
        "the site is not approved for preview",
        "not a previewable file (html, svg, image, markdown, text, or pdf)",
        "file too large to preview (over 5 MB)",
        "Not a Local file path",
    ] {
        assert!(!should_reprobe(&refused(error), 0), "{error}");
    }
    assert!(!should_reprobe(&html(), 0));
}

#[test]
fn a_wrong_shape_is_no_answer() {
    for raw in [
        json!({ "error": "the preview didn't respond" }),
        json!(null),
        json!([1, 2]),
        json!({ "textChars": "lots", "canvases": [] }),
    ] {
        assert_eq!(parse_paint(&raw), None, "{raw}");
    }
}

#[test]
fn counts_are_clamped_and_bad_pixels_read_as_refused() {
    let huge = vec![0; 4 * 96 * 96 + 4];
    let p = parse_paint(&json!({
        "textChars": -5, "boxes": 2, "errors": 1, "scriptError": "yes", "title": 7,
        "canvases": [{ "w": 10, "h": 10, "px": huge }, { "w": 1, "h": 1, "px": [0, 0, 300, 0] }, 7, {}],
    }))
    .expect("shaped");
    let refused = |w: f64| CanvasSample { w, h: w, px: None };
    assert_eq!(
        p,
        PaintStats {
            boxes: 2.0,
            errors: 1.0,
            canvases: vec![refused(10.0), refused(1.0), refused(0.0)],
            ..PaintStats::default()
        }
    );
}

#[test]
fn a_well_formed_look_survives() {
    let p = parse_paint(&json!({
        "title": "é".repeat(130), "textChars": 12, "media": 0, "boxes": 3, "errors": 0, "scriptError": false,
        "blockedRefs": true, "thumb": "data:image/png;base64,AA", "canvases": [{ "w": 2, "h": 1, "px": [1, 2, 3, 255] }],
    }))
    .expect("shaped");
    assert_eq!(p.title.chars().count(), 120);
    assert_eq!((p.text_chars, p.boxes, p.blocked_refs), (12.0, 3.0, true));
    assert_eq!(
        p.canvases,
        vec![CanvasSample {
            w: 2.0,
            h: 1.0,
            px: Some(vec![1, 2, 3, 255])
        }]
    );
    assert_eq!(p.thumb.as_deref(), Some("data:image/png;base64,AA"));
    let long =
        parse_paint(&json!({ "textChars": 0, "canvases": [], "thumb": "x".repeat(200_001) }))
            .expect("shaped");
    assert_eq!(long.thumb, None);
}

#[test]
fn thumbnail_only_from_a_drawn_canvas_and_only_png() {
    let png = "data:image/png;base64,AAAA";
    let with = |thumb: &str, c: CanvasSample| PaintStats {
        thumb: Some(thumb.into()),
        canvases: vec![c],
        ..PaintStats::default()
    };
    assert_eq!(thumb_for(Some(&with(png, checker()))), png);
    assert_eq!(thumb_for(Some(&with(png, solid(0, 0, 0, 0)))), "");
    assert_eq!(thumb_for(Some(&with("javascript:alert(1)", checker()))), "");
    assert_eq!(thumb_for(None), "");
}

#[test]
fn the_command_carries_the_thresholds() {
    assert_eq!(
        paint_command(),
        json!({ "what": "paint", "minBoxPx": 64, "fullFrac": 0.9, "sampleEdge": 48, "thumbW": 112, "thumbH": 70 })
    );
    assert!(paint_applies(Some("html")));
    assert!(!paint_applies(Some("svg")));
    assert!(!paint_applies(None));
}
