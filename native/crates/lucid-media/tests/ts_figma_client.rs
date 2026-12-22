// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/figma_client.test.ts` (7 tests) plus `char_` tests.
use lucid_media::figma_client::*;

fn node(id: &str, name: &str, t: &str) -> FigmaNode {
    FigmaNode {
        id: Some(id.into()),
        name: Some(name.into()),
        node_type: Some(t.into()),
        children: None,
    }
}
fn page(name: &str, children: Vec<FigmaNode>) -> FigmaNode {
    FigmaNode {
        name: Some(name.into()),
        children: Some(children),
        ..Default::default()
    }
}
fn doc() -> FigmaNode {
    FigmaNode {
        children: Some(vec![
            page(
                "Page 1",
                vec![
                    node("1:1", "Home", "FRAME"),
                    node("1:2", "vector", "VECTOR"),
                    node("1:3", "Card", "COMPONENT"),
                ],
            ),
            page("Page 2", vec![node("2:1", "Settings", "FRAME")]),
        ]),
        ..Default::default()
    }
}
fn bf(name: &str, page: &str, data_url: &str) -> BoardFrame {
    BoardFrame {
        name: name.into(),
        page: page.into(),
        data_url: data_url.into(),
    }
}
const PNG: &str = "data:image/png;base64,iVBORw0KGgo=";

#[test]
fn ts_figma_client_extracts_the_key_from_file_design_proto_urls_and_bare_keys() {
    assert_eq!(
        parse_figma_file_key("https://www.figma.com/file/abcDEF123456/My-App?node-id=1-2")
            .as_deref(),
        Some("abcDEF123456")
    );
    assert_eq!(
        parse_figma_file_key("https://figma.com/design/XyZ9876543210/Board").as_deref(),
        Some("XyZ9876543210")
    );
    assert_eq!(
        parse_figma_file_key("Q1w2E3r4T5y6").as_deref(),
        Some("Q1w2E3r4T5y6")
    );
}

#[test]
fn ts_figma_client_rejects_non_figma_too_short_input() {
    assert_eq!(parse_figma_file_key("https://example.com/x"), None);
    assert_eq!(parse_figma_file_key("short"), None);
    assert_eq!(parse_figma_file_key(""), None);
}

#[test]
fn ts_figma_client_collects_frame_component_section_nodes_across_pages_with_their_page_name() {
    let f = collect_top_frames(Some(&doc()), MAX_FRAMES);
    assert_eq!(
        f.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
        ["Home", "Card", "Settings"]
    );
    assert_eq!(
        f[0],
        FrameRef {
            id: "1:1".into(),
            name: "Home".into(),
            page: "Page 1".into()
        }
    );
    assert_eq!(f[2].page, "Page 2");
}

#[test]
fn ts_figma_client_caps_the_number_of_frames_tolerates_an_empty_missing_document() {
    let many = FigmaNode {
        children: Some(vec![page(
            "P",
            (0..50)
                .map(|i| node(&i.to_string(), &format!("F{i}"), "FRAME"))
                .collect(),
        )]),
        ..Default::default()
    };
    assert_eq!(
        collect_top_frames(Some(&many), MAX_FRAMES).len(),
        MAX_FRAMES
    );
    assert_eq!(collect_top_frames(None, MAX_FRAMES), vec![]);
    assert_eq!(
        collect_top_frames(Some(&FigmaNode::default()), MAX_FRAMES),
        vec![]
    );
}

#[test]
fn ts_figma_client_renders_a_labeled_card_per_frame_with_the_png_inlined_escapes_names() {
    let h = figma_board_html("My App", &[bf("<b>Home</b>", "Page 1", PNG)]);
    assert!(h.contains("1 frame"));
    assert!(h.contains(PNG));
    assert!(h.contains("&lt;b&gt;Home&lt;/b&gt;"));
    assert!(!h.contains("<b>Home</b>"));
}

#[test]
fn ts_figma_client_a_non_image_data_url_becomes_a_placeholder_only_data_image_is_ever_set_as_a_src()
{
    let h = figma_board_html("X", &[bf("F", "P", "javascript:alert(1)")]);
    assert!(h.contains("Couldn't render this frame"));
    assert!(!h.contains("javascript:alert(1)"));
}

#[test]
fn ts_figma_client_empty_board_shows_a_friendly_message() {
    assert!(figma_board_html("Empty", &[]).contains("No frames were found"));
}

#[test]
fn char_figma_client_parse_proto_case_insensitive_and_trim() {
    assert_eq!(
        parse_figma_file_key("  HTTPS://FIGMA.COM/PROTO/abcdefghij12/x  ").as_deref(),
        Some("abcdefghij12")
    );
    // bare key with whitespace is trimmed; 9 chars is too short
    assert_eq!(
        parse_figma_file_key("  abcdefghij  ").as_deref(),
        Some("abcdefghij")
    );
    assert_eq!(parse_figma_file_key("abcdefghi"), None);
    // unicode / dashes are not a bare key
    assert_eq!(parse_figma_file_key("abcdé fghijk"), None);
}

#[test]
fn char_figma_client_frame_types_defaults_and_cap_zero() {
    let d = FigmaNode {
        children: Some(vec![FigmaNode {
            name: Some("  ".into()),
            children: Some(vec![
                node("a", "  Sec  ", "section"),
                node("b", "", "INSTANCE"),
                node("c", "x", "COMPONENT_SET"),
                FigmaNode {
                    id: None,
                    name: Some("noid".into()),
                    node_type: Some("FRAME".into()),
                    children: None,
                },
                FigmaNode {
                    id: Some("e".into()),
                    name: None,
                    node_type: None,
                    children: None,
                },
            ]),
            ..Default::default()
        }]),
        ..Default::default()
    };
    let f = collect_top_frames(Some(&d), MAX_FRAMES);
    // blank page name trims to "" (TS: ("  " || "Page").trim()), empty frame name defaults to "Frame"
    assert_eq!(
        f,
        vec![
            FrameRef {
                id: "a".into(),
                name: "Sec".into(),
                page: String::new()
            },
            FrameRef {
                id: "b".into(),
                name: "Frame".into(),
                page: String::new()
            },
            FrameRef {
                id: "c".into(),
                name: "x".into(),
                page: String::new()
            },
        ]
    );
    let unnamed = FigmaNode {
        children: Some(vec![FigmaNode {
            children: Some(vec![node("z", "z", "FRAME")]),
            ..Default::default()
        }]),
        ..Default::default()
    };
    assert_eq!(
        collect_top_frames(Some(&unnamed), MAX_FRAMES)[0].page,
        "Page"
    );
    assert_eq!(collect_top_frames(Some(&doc()), 0), vec![]);
}

#[test]
fn char_figma_client_board_plural_and_title_escaping() {
    let h = figma_board_html(
        "A&B 'q\"",
        &[bf("a", "p", PNG), bf("b", "p", "DATA:IMAGE/png;x")],
    );
    assert!(h.contains("2 frames"));
    assert!(h.contains("<title>A&amp;B &#39;q&quot; - Figma</title>"));
    assert!(h.contains("src=\"DATA:IMAGE/png;x\""));
    assert!(h.starts_with("<!doctype html>"));
    assert!(figma_board_html("E", &[]).contains("0 frames"));
}
