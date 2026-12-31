// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported TS tests (`md_table_fit.test.ts`) and golden fixtures from `native/fixtures/lucid-ui-kit/markdown/gen.ts`.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

include!("../../../../fixtures/lucid-ui-kit/markdown/golden.rs");

// ── md_table_fit.test.ts ────────────────────────────────────────────────────

/// `md_table_fit.test.ts:9` "numbers, times, dates, durations, sizes and versions are compact".
#[test]
fn markdown_compact_numbers_times_dates_durations_sizes_versions() {
    for v in [
        "0:00",
        "3:11",
        "12:04:59",
        "9:30 AM",
        "42",
        "-3.5",
        "1,234,567",
        "$19.99",
        "87%",
        "4.2k",
        "120 ms",
        "3m 2s",
        "2026-11-21",
        "11/21/2026",
        "v2.5.4",
        "2.5.4-beta.8",
        "1.5 GB",
    ] {
        assert!(is_compact_value(v), "{v}");
    }
}

/// `md_table_fit.test.ts:14` "prose, names and long values are text".
#[test]
fn markdown_compact_prose_names_long_values_are_text() {
    for v in [
        "Office, Monday 9 A.M.",
        "Finale",
        "Close on the stapler",
        "anthropic/claude-opus-5-5",
        "12345678901234567890123456789",
        "3 agents",
    ] {
        assert!(!is_compact_value(v), "{v}");
    }
}

/// `md_table_fit.test.ts:22` "the reported table".
#[test]
fn markdown_columns_reported_table() {
    let rows = [
        [
            "0:00",
            "Office, Monday 9 A.M.",
            "Close on Milton's stapler and the TPS reports",
        ],
        [
            "0:43",
            "The boss gets an order",
            "Debate the meaning of life",
        ],
        ["3:11", "Finale", "Another live commit and bolt"],
    ];
    assert_eq!(compact_columns(&rows), [true, false, false]);
}

/// `md_table_fit.test.ts:30` "placeholders do not make a numeric column text".
#[test]
fn markdown_columns_placeholders() {
    assert_eq!(
        compact_columns(&[["12", "-"], ["n/a", ""], ["7", "--"]]),
        [true, false]
    );
}

/// `md_table_fit.test.ts:33` "one prose cell makes the column text".
#[test]
fn markdown_columns_one_prose_cell() {
    assert_eq!(compact_columns(&[["12"], ["about a dozen"]]), [false]);
}

/// `md_table_fit.test.ts:36` "ragged rows and an empty body".
#[test]
fn markdown_columns_ragged_and_empty() {
    assert_eq!(compact_columns(&[vec!["1", "a"], vec!["2"]]), [true, false]);
    assert_eq!(compact_columns::<[&str; 0], &str>(&[]), Vec::<bool>::new());
}

// ── golden fixtures ────────────────────────────────────────────────────────

#[test]
fn markdown_golden_compact_and_columns() {
    for &(v, want) in COMPACT {
        assert_eq!(is_compact_value(v), want, "{v:?}");
    }
    for &(rows, want) in COLUMNS {
        assert_eq!(compact_columns(rows), want, "{rows:?}");
    }
}

#[test]
fn markdown_golden_extract_math() {
    assert_eq!(
        SENTINELS,
        (
            math::OPEN.to_string().as_str(),
            math::CLOSE.to_string().as_str()
        )
    );
    for &(input, want, store) in MATH {
        let (out, got) = math::extract_math(input);
        assert_eq!(out, want, "{input:?}");
        let got: Vec<String> = got
            .iter()
            .map(|m| format!("{}:{}", if m.display { 'D' } else { 'I' }, m.tex))
            .collect();
        assert_eq!(got, store, "{input:?}");
    }
}

#[test]
fn markdown_golden_emojify() {
    for &(input, want) in EMOJI {
        assert_eq!(math::emojify(input), want, "{input:?}");
    }
}

#[test]
fn markdown_golden_link_hrefs() {
    for &(href, want) in LINKS {
        assert_eq!(link_href_allowed(href), want, "{href:?}");
    }
}

#[test]
fn markdown_golden_svg_tags_and_attrs() {
    for &(tag, want) in SVG_TAGS {
        assert_eq!(svg_tag_allowed(tag), want, "{tag:?}");
    }
    for &(tag, name, value, want) in SVG_ATTRS {
        assert_eq!(
            svg_attr_allowed(tag, name, value),
            want,
            "{tag} {name}={value:?}"
        );
    }
    assert!(
        svg_tag_allowed("svg")
            && svg_tag_allowed("linearGradient")
            && !svg_tag_allowed("foreignObject")
    );
}

#[test]
fn markdown_golden_dompurify_lists_match() {
    let (tags, attrs) = sanitize::LISTS;
    assert_eq!(tags, DOMPURIFY_SVG_TAGS);
    let both: Vec<&str> = DOMPURIFY_SVG_ATTRS
        .iter()
        .chain(DOMPURIFY_XML_ATTRS)
        .copied()
        .collect();
    assert_eq!(attrs, both.as_slice());
}

// ── TeX subset ─────────────────────────────────────────────────────────────

#[test]
fn markdown_tex_subset_renders() {
    for (tex, want) in [
        ("x^2", "x²"),
        ("e^{2x}+1=0", "e²ˣ + 1 = 0"),
        ("x_{n+1}", "xₙ₊₁"),
        ("\\alpha \\le \\beta", "α ≤ β"),
        ("\\frac{a+b}{2}", "(a + b)/2"),
        ("\\frac12", "1/2"),
        ("\\sqrt{x}", "√(x)"),
        ("\\sqrt[3]{8}", "∛(8)"),
        ("\\text{if } x", "if x"),
        ("\\sum_{i=1}^n i", "∑ᵢ₌₁ⁿi"),
        ("\\mathbb{R}", "ℝ"),
        ("\\left( a \\right.", "(a"),
        ("\\sin x", "sin x"),
        ("\\hat{x}", "x\u{302}"),
        ("a=-b", "a = − b"),
        ("f'(x)", "f′(x)"),
    ] {
        assert_eq!(tex_to_unicode(tex).as_deref(), Ok(want), "{tex}");
    }
}

#[test]
fn markdown_tex_subset_falls_back() {
    for tex in [
        "\\begin{pmatrix}1&2\\end{pmatrix}",
        "\\binom{n}{k}",
        "x^{q}",
        "x_{b}",
        "{a",
        "a}",
        "\\sqrt[5]{x}",
        "\\hat{xy}",
        "\\mathbb{X}",
    ] {
        assert!(tex_to_unicode(tex).is_err(), "{tex}");
    }
}

// ── parse ──────────────────────────────────────────────────────────────────

fn texts(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn markdown_parse_blocks() {
    let doc = parse(
        "# Title\n\nSome *em* and **strong** and ~~gone~~ `code`.\nNext line $x^2$.\n\n```rust\nfn main() {}\n```\n\n- [ ] task\n- two\n  1. nested\n\n> quoted\n\n---\n\n| Time | What |\n|---:|---|\n| 0:00 | start |\n| 3:11 | end |\n",
    );
    let b = &doc.blocks;
    assert!(matches!(&b[0], Block::Heading { level: 1, spans } if texts(spans) == "Title"));
    let Block::Paragraph(p) = &b[1] else {
        panic!("{:?}", b[1])
    };
    assert!(p.iter().any(|s| s.emphasis && s.text == "em"));
    assert!(p.iter().any(|s| s.strong && s.text == "strong"));
    assert!(p.iter().any(|s| s.strike && s.text == "gone"));
    assert!(
        p.iter()
            .any(|s| s.kind == SpanKind::Code && s.text == "code")
    );
    assert!(p.iter().any(|s| s.kind == SpanKind::Break), "breaks: true");
    assert!(
        p.iter()
            .any(|s| s.kind == SpanKind::Math { display: false } && s.text == "x^2")
    );
    assert_eq!(
        b[2],
        Block::Code {
            lang: "rust".into(),
            text: "fn main() {}\n".into()
        }
    );
    let Block::List {
        start: None,
        items,
        loose: false,
    } = &b[3]
    else {
        panic!("{:?}", b[3])
    };
    // The task checkbox is stripped (FORBID_TAGS input), its text stays.
    assert!(matches!(&items[0][0], Block::Paragraph(s) if texts(s) == "task"));
    assert!(matches!(&items[1][1], Block::List { start: Some(1), .. }));
    assert!(
        matches!(&b[4], Block::Quote(q) if matches!(&q[0], Block::Paragraph(s) if texts(s) == "quoted"))
    );
    assert_eq!(b[5], Block::Rule);
    let Block::Table(t) = &b[6] else {
        panic!("{:?}", b[6])
    };
    assert_eq!(t.align, [Align::Right, Align::None]);
    assert_eq!(t.compact, [true, false]);
    assert_eq!(t.rows.len(), 2);
}

#[test]
fn markdown_parse_links_are_sanitized() {
    let doc =
        parse("[ok](https://a.b) [bad](javascript:alert(1)) see https://x.y/z. and www.q.com");
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!()
    };
    assert!(
        p.iter()
            .any(|s| s.text == "ok" && s.link.as_deref() == Some("https://a.b"))
    );
    assert!(p.iter().any(|s| s.text == "bad" && s.link.is_none()));
    assert!(
        p.iter()
            .any(|s| s.text == "https://x.y/z" && s.link.as_deref() == Some("https://x.y/z"))
    );
    assert!(
        p.iter()
            .any(|s| s.text == "www.q.com" && s.link.as_deref() == Some("http://www.q.com"))
    );
}

#[test]
fn markdown_chat_document_preserves_encoded_targets_only_for_chat() {
    #[cfg(windows)]
    let files = [
        "file:///C:/Reports/next%20steps.docx",
        "file://NAS/team/Reports/next%20steps.docx",
        "C:/Reports/next%20steps.docx",
        r"C:\Reports\next%20steps.docx",
    ];
    #[cfg(not(windows))]
    let files = ["file:///Reports/next%20steps.docx"];
    for href in files {
        let src = format!("[report]({href})");
        assert!(!link_href_allowed(href));
        for (doc, expected) in [
            (parse_chat(&src), Some(href)),
            (parse(&src), None),
            (parse_document(&src), None),
        ] {
            let Block::Paragraph(p) = &doc.blocks[0] else {
                panic!()
            };
            assert_eq!(p[0].link.as_deref(), expected, "{href}");
        }
    }
}

#[test]
fn markdown_chat_document_does_not_admit_other_handlers_or_unsafe_file_urls() {
    let doc = parse_chat(
        "[report](./docs/a.pdf) [web](https://example.com/a.pdf) [app](custom:a.pdf) \
         [share](file://host/share/a.exe) [bad](file:///C:/a.exe) [bad](file:///a.exe)",
    );
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(
        p.iter()
            .filter_map(|s| s.link.as_deref())
            .collect::<Vec<_>>(),
        ["./docs/a.pdf", "https://example.com/a.pdf"]
    );
}

#[test]
fn markdown_parse_math_and_quirks() {
    let doc = parse("$$\\int_0^1 x\\,dx$$\n\ncost $5 and $10 :rocket:\n\n`$y$`\n\n<b>raw</b>");
    assert!(
        matches!(&doc.blocks[0], Block::Paragraph(s) if s[0].kind == SpanKind::Math { display: true })
    );
    assert!(matches!(&doc.blocks[1], Block::Paragraph(s) if texts(s) == "cost $5 and $10 🚀"));
    // Quirk kept: math inside a code span is still extracted (TS reinserts KaTeX into <code>).
    assert!(
        matches!(&doc.blocks[2], Block::Paragraph(s) if s[0].kind == SpanKind::Code && s[0].text == "y")
    );
    // Raw HTML is never rendered: its literal text shows.
    assert!(matches!(&doc.blocks[3], Block::Paragraph(s) if texts(s) == "<b>raw</b>"));
}

// ── egui ───────────────────────────────────────────────────────────────────

const TRANSCRIPT: &str = "## Run summary\n\nThe fit is $y = \\alpha x^2 + \\beta$ with error \\(\\epsilon \\le 0.1\\).\n\n\
| Step | Time | Note |\n|---|---:|---|\n| build | 1:02 | cached |\n| test | 3m 2s | 42 passed |\n\n\
```sh\ncargo test -p lucid-ui-kit\n```\n\n$$\\sum_{i=1}^n i = \\frac{n(n+1)}{2}$$\n\n\\begin{pmatrix}1&0\\end{pmatrix}\n\n\
- see [docs](https://example.com)\n- done\n";

#[test]
fn markdown_kittest_transcript_renders() {
    let doc = parse(TRANSCRIPT);
    let mut harness = Harness::new_ui(|ui| show(ui, &doc));
    harness.run();
    harness.get_by_label("Run summary");
    harness.get_by_label("y = αx² + β");
    // Math shows as Unicode when the fonts cover it, else as its TeX (default egui fonts lack ϵ, ∑).
    let math = |uni: &str, tex: &str| {
        harness.query_by_label(uni).is_some() || harness.query_by_label(tex).is_some()
    };
    assert!(math("ϵ ≤ 0.1", "\\epsilon \\le 0.1"));
    harness.get_by_label("1:02");
    harness.get_by_label("42 passed");
    harness.get_by_label("cargo test -p lucid-ui-kit");
    assert!(math(
        "∑ᵢ₌₁ⁿi = (n(n + 1))/2",
        "\\sum_{i=1}^n i = \\frac{n(n+1)}{2}"
    ));
    // Outside the subset: raw TeX, code-styled.
    harness.get_by_label("\\begin{pmatrix}1&0\\end{pmatrix}");
    harness.get_by_label("docs");
}

// ── Review hardening ────────────────────────────────────────────────────────

/// Run `f` on a thread with the default 2 MiB stack, so a deep recursion fails here as it would in the app.
fn on_small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn markdown_deep_tex_braces_fall_back_without_overflow() {
    on_small_stack(|| {
        let tex = format!("{}x{}", "{".repeat(10_000), "}".repeat(10_000));
        assert!(tex_to_unicode(&tex).is_err());
        assert_eq!(
            tex_to_unicode(&format!("{}x{}", "{".repeat(64), "}".repeat(64))).as_deref(),
            Ok("x")
        );
        let doc = parse(&format!("a ${tex}$ b"));
        let mut harness = Harness::new_ui(|ui| show(ui, &doc));
        harness.run();
    });
}

#[test]
fn markdown_deep_quote_and_list_render_without_overflow() {
    on_small_stack(|| {
        for src in [
            format!("{}deep", "> ".repeat(10_000)),
            format!("{}deep", "- ".repeat(10_000)),
        ] {
            let doc = parse(&src);
            let mut harness = Harness::new_ui(|ui| show(ui, &doc));
            harness.run();
            harness.get_by_label_contains("deep");
        }
    });
}

/// `DOMPurify` (text/html parser) lowercases attribute names before its allowlist lookup, so `HREF`
/// is judged exactly as `href`.
#[test]
fn markdown_svg_attr_name_case_folds() {
    assert!(svg_attr_allowed("rect", "HREF", "#a"));
    assert!(!svg_attr_allowed("rect", "HREF", "javascript:x"));
    assert!(!svg_attr_allowed("rect", "XLINK:HREF", "javascript:x"));
    assert!(!svg_attr_allowed("rect", "STYLE", "#a"));
}

/// Every recursive `TeX` path counts toward the depth cap, not just `{` groups: a chain of
/// `\sqrt` once overflowed a 1 MiB stack (the Windows main-thread default).
#[test]
fn markdown_deep_tex_commands_fall_back_without_overflow() {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            for cmd in ["\\sqrt", "\\frac1", "\\hat", "{"] {
                let tex = format!("{}x", cmd.repeat(5_000)); // a lone `{` chain also never closes
                assert!(tex_to_unicode(&tex).is_err(), "{cmd}");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn markdown_tex_space_before_closing_brace() {
    assert_eq!(tex_to_unicode("\\frac{a}{b }").as_deref(), Ok("a/b"));
    assert_eq!(tex_to_unicode("x^{2 }").as_deref(), Ok("x²"));
}

/// Trailing `)` trimming is linear: one long run must not take seconds.
#[test]
fn markdown_autolink_paren_run_is_linear() {
    let src = format!("http://a{}", ")".repeat(200_000));
    let t = std::time::Instant::now();
    let parts = autolinks(&src);
    assert!(
        // Quadratic trimming needs minutes for this input, so the limit can be generous.
        t.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(parts.first().and_then(|p| p.1.as_deref()), Some("http://a"));
    assert_eq!(
        autolinks("see http://x.y/a_(b)).")
            .first()
            .map(|p| p.0.as_str()),
        Some("see ")
    );
    assert_eq!(
        autolinks("see http://x.y/a_(b)).")
            .get(1)
            .map(|p| p.0.as_str()),
        Some("http://x.y/a_(b)")
    );
}

/// A clicked link is handed back to the caller (which applies the external-link policy);
/// `show` itself opens nothing.
#[test]
fn markdown_link_click_returns_target() {
    let doc = parse("go [docs](https://example.com/d) now");
    let clicked = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = std::rc::Rc::clone(&clicked);
    let mut harness = Harness::new_ui(move |ui| {
        if let Some(u) = show_links(ui, &doc) {
            *sink.borrow_mut() = Some(u);
        }
    });
    harness.run();
    harness.get_by_label("docs").click();
    harness.run();
    assert_eq!(clicked.borrow().as_deref(), Some("https://example.com/d"));
    assert!(
        harness.ctx.output(|o| o.commands.is_empty()),
        "show must not open the URL itself"
    );
}

#[test]
fn show_links_returns_the_clicked_url_and_opens_nothing() {
    let doc = parse("see [the docs](https://example.com/d)");
    let mut h = Harness::new_ui_state(
        |ui, got: &mut Vec<String>| got.extend(show_links(ui, &doc)),
        Vec::new(),
    );
    h.run();
    h.get_by_label("the docs").click();
    h.run();
    assert_eq!(h.state(), &["https://example.com/d".to_owned()]);
    assert!(
        !h.output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_))),
        "the caller routes the link"
    );
}
