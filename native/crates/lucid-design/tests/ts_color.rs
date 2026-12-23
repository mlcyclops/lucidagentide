// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/color.test.ts`.

use lucid_design::color::{is_hex_color, named_color, normalize_color, parse_color, to_hex};

#[test]
fn accepts_the_hex_and_rgb_forms() {
    let ok: [(&str, [u8; 4]); 8] = [
        ("#f00", [255, 0, 0, 255]),
        ("#f008", [255, 0, 0, 136]),
        ("#12AbEf", [0x12, 0xab, 0xef, 255]),
        ("#12abef80", [0x12, 0xab, 0xef, 0x80]),
        (" rgb(1, 2, 3) ", [1, 2, 3, 255]),
        ("RGBA(10,20,30,0.5)", [10, 20, 30, 128]),
        ("rgb(100% 0% 50% / 25%)", [255, 0, 128, 64]),
        ("rgb(300, -5, 2.6)", [255, 0, 3, 255]),
    ];
    for (s, c) in ok {
        assert_eq!(parse_color(s), Some(c), "{s}");
    }
}

#[test]
fn refuses_everything_else() {
    let long = format!("#{}", "f".repeat(100));
    for s in [
        "red",
        "transparent",
        "#12",
        "#12345",
        "#1234567",
        "#ggg",
        "rgb(1,2)",
        "rgb(1,2,3,4,5)",
        "rgb(1,2,3,)",
        "rgb(1 2,3)",
        "rgb(1,2,3",
        "hsl(0,0%,0%)",
        "url(#a)",
        "url(javascript:alert(1))",
        "var(--x)",
        "rgb(1e999,0,0)",
        "rgb(1,2,3) x",
        "",
        &long,
        "rgb(1 / 2 3)",
    ] {
        assert_eq!(parse_color(s), None, "{s}");
    }
}

#[test]
fn named_colors_are_a_separate_lookup_never_accepted_by_parse_color() {
    assert_eq!(named_color("White"), Some([255, 255, 255, 255]));
    assert_eq!(
        named_color(" rebeccapurple "),
        Some([0x66, 0x33, 0x99, 255])
    );
    assert_eq!(named_color("transparent"), Some([0, 0, 0, 0]));
    for s in ["constructor", "__proto__", "redd", "url(#a)", ""] {
        assert_eq!(named_color(s), None, "{s}");
    }
    assert_eq!(parse_color("white"), None);
}

#[test]
fn normalizes_to_lowercase_hex() {
    assert_eq!(normalize_color("#ABC").as_deref(), Some("#aabbcc"));
    assert_eq!(
        normalize_color("rgba(255,255,255,0)").as_deref(),
        Some("#ffffff00")
    );
    assert_eq!(to_hex(&[255.0, 128.0, 0.0]), "#ff8000");
    assert_eq!(to_hex(&[1.4, 2.6, 300.0, 255.0]), "#0103ff");
    assert!(is_hex_color("#a1b2c3"));
    assert!(is_hex_color("#a1b2c3d4"));
    assert!(!is_hex_color("#abc"));
    assert!(!is_hex_color("rgb(0,0,0)"));
}

/// JS `trim` strips U+FEFF and keeps U+0085, the opposite of `str::trim`.
#[test]
fn trims_like_javascript() {
    assert_eq!(parse_color("\u{FEFF}#fff"), Some([255; 4]));
    assert_eq!(parse_color("\u{85}#fff"), None);
    assert_eq!(named_color("\u{3000}red\u{2028}"), Some([255, 0, 0, 255]));
}
