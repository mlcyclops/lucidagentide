// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/svg_check.test.ts`.
#![expect(
    clippy::too_many_lines,
    reason = "fixtures written as the TypeScript test writes them"
)]

use lucid_design::svg_check::{SVG_MAX_BYTES, svg_safety_check};

fn wrap_with(inner: &str, attrs: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"{attrs}>{inner}</svg>"
    )
}

fn wrap(inner: &str) -> String {
    wrap_with(inner, "")
}

const XLINK: &str = " xmlns:xlink=\"http://www.w3.org/1999/xlink\"";

#[test]
fn passes_clean_svg_with_local_references_image_data_and_css_animation() {
    let clean = [
        wrap("<rect x=\"0\" y=\"0\" width=\"5\" height=\"5\" fill=\"#ff0000\"/>"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{}",
            wrap("<path d=\"M0 0 L5 5 Z\" fill=\"none\" stroke=\"#000000\"/>")
        ),
        wrap(
            "<defs><linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"#fff\"/></linearGradient></defs><rect width=\"1\" height=\"1\" fill=\"url(#g)\"/>",
        ),
        wrap("<image width=\"1\" height=\"1\" href=\"data:image/png;base64,iVBORw0KGgo=\"/>"),
        wrap_with("<use href=\"#a\"/><g id=\"a\"><circle r=\"1\"/></g>", XLINK),
        wrap(
            "<style>@keyframes k0{0%{transform:translate(1px,2px);opacity:1}}.a0{animation:k0 1s linear infinite both}</style><g class=\"a0\"/>",
        ),
        wrap("<text x=\"1\" y=\"2\">Tom &amp; Jerry &lt;3 caf&#233;</text>"),
        wrap("<!-- a comment --><g/>"),
        format!("\u{FEFF}  {}", wrap("<g/>")),
    ];
    for svg in clean {
        assert_eq!(svg_safety_check(&svg), Ok(()), "{svg}");
    }
}

#[test]
fn refusal_table() {
    let hostile: Vec<(&str, String)> = vec![
        ("script element", wrap("<script>alert(1)</script>")),
        (
            "namespaced script",
            wrap_with(
                "<svg:script>alert(1)</svg:script>",
                " xmlns:svg=\"http://www.w3.org/2000/svg\"",
            ),
        ),
        ("uppercase script", wrap("<SCRIPT>alert(1)</SCRIPT>")),
        (
            "foreignObject",
            wrap("<foreignObject><div/></foreignObject>"),
        ),
        ("iframe", wrap("<iframe/>")),
        ("onload", wrap_with("<g/>", " onload=\"alert(1)\"")),
        ("onclick uppercase", wrap("<rect ONCLICK=\"x()\"/>")),
        ("namespaced on attr", wrap("<rect ev:onclick=\"x()\"/>")),
        (
            "javascript href",
            wrap("<a href=\"javascript:alert(1)\"><text>x</text></a>"),
        ),
        (
            "javascript split by tab",
            wrap("<a href=\"java\tscript:alert(1)\"><text>x</text></a>"),
        ),
        (
            "javascript split by newline entity",
            wrap("<a href=\"java&#10;script:alert(1)\"><text>x</text></a>"),
        ),
        (
            "numeric ref to letter",
            wrap("<a href=\"&#106;avascript:alert(1)\"><text>x</text></a>"),
        ),
        (
            "hex ref to letter",
            wrap("<a href=\"&#x6A;avascript:alert(1)\"/>"),
        ),
        (
            "data text/html",
            wrap("<a href=\"data:text/html,<script>alert(1)</script>\"/>"),
        ),
        (
            "data svg image",
            wrap("<image href=\"data:image/svg+xml;base64,PHN2Zz4=\"/>"),
        ),
        (
            "external http image",
            wrap("<image href=\"http://evil.example/x.png\"/>"),
        ),
        (
            "external https use",
            wrap("<use href=\"https://evil.example/s.svg#a\"/>"),
        ),
        (
            "protocol-relative",
            wrap("<image href=\"//evil.example/x.png\"/>"),
        ),
        (
            "file href",
            wrap_with("<image xlink:href=\"file:///etc/passwd\"/>", XLINK),
        ),
        (
            "doctype",
            format!("<!DOCTYPE svg [<!ENTITY x \"y\">]>{}", wrap("<g/>")),
        ),
        (
            "entity decl",
            format!("<!ENTITY x SYSTEM \"file:///etc/passwd\">{}", wrap("<g/>")),
        ),
        ("cdata", wrap("<style><![CDATA[g{fill:red}]]></style>")),
        (
            "xml-stylesheet PI",
            format!(
                "<?xml-stylesheet href=\"http://evil.example/x.css\"?>{}",
                wrap("<g/>")
            ),
        ),
        (
            "PI after content",
            format!("{}<?xml version=\"1.0\"?>", wrap("<g/>")),
        ),
        (
            "@import",
            wrap("<style>@import 'http://evil.example/x.css';</style>"),
        ),
        (
            "css url external",
            wrap("<rect style=\"fill:url(http://evil.example/x)\"/>"),
        ),
        (
            "css url with space",
            wrap("<rect style=\"fill:url (http://evil.example/x)\"/>"),
        ),
        ("css escape", wrap("<style>g{fill:\\75 rl(x)}</style>")),
        (
            "css expression",
            wrap("<rect style=\"width:expression(alert(1))\"/>"),
        ),
        (
            "smil href",
            wrap("<a><set attributeName=\"href\" to=\"#x\"/></a>"),
        ),
        (
            "xlink smil href",
            wrap("<a><animate attributeName=\"xlink:href\" values=\"#x\"/></a>"),
        ),
        (
            "foreign namespace",
            wrap_with("<g/>", " xmlns:h=\"http://www.w3.org/1999/xhtml\""),
        ),
        ("xml:base", wrap("<g xml:base=\"http://evil.example/\"/>")),
        ("unquoted attr", wrap("<rect width=5/>")),
        ("valueless attr", wrap("<rect hidden/>")),
        ("unknown entity", wrap("<text>&nbsp;</text>")),
        ("bare ampersand", wrap("<text>a & b</text>")),
        ("unterminated comment", format!("{}<!-- open", wrap("<g/>"))),
        ("NUL", wrap("<g/>\u{0}")),
        ("not markup", "hello <svg/>".into()),
        ("no svg", "<html/>".into()),
        (
            "oversize",
            wrap(&format!("<g>{}</g>", " ".repeat(SVG_MAX_BYTES))),
        ),
    ];
    for (name, svg) in hostile {
        let reason = svg_safety_check(&svg).expect_err(name).to_string();
        assert!(!reason.is_empty(), "{name}");
    }
}

/// A Rust string cannot hold the TypeScript test's lone surrogate or `undefined`.
#[test]
fn never_panics_on_junk() {
    for junk in [
        "",
        "<",
        "<svg",
        "<svg a=\"",
        "<svg><",
        "&",
        "&#",
        "&#x;",
        "<svg><style>",
        "<svg></",
        "<svg>é<é",
    ] {
        assert!(svg_safety_check(junk).is_err(), "{junk}");
    }
}
