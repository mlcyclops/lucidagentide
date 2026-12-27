// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/preview_tabs.test.ts`.

use lucid_ui::preview_tabs::{
    ASK_LUCID_TAB_ID, LANE_TAB_CAP, PreviewKind, PreviewTab, TabKind, is_auto_preview_path,
    is_previewable_path, lane_tab_id, plugin_tab_id, preview_kind_icon, preview_kind_label,
    preview_kind_of, preview_path_kind, remove_lane_tab, upsert_ask_lucid_tab, upsert_lane_tab,
    upsert_plugin_tab,
};

fn lanes(n: usize) -> Vec<PreviewTab> {
    (1..=n).fold(Vec::new(), |tabs, i| {
        upsert_lane_tab(
            &tabs,
            &format!("L{i}"),
            &format!("Lane {i}"),
            &format!("C:/work/app{i}.html"),
        )
    })
}

fn ids(tabs: &[PreviewTab]) -> Vec<&str> {
    tabs.iter().map(|t| t.id.as_str()).collect()
}

fn tab(id: &str, label: &str, path: &str, kind: TabKind) -> PreviewTab {
    PreviewTab {
        id: id.into(),
        label: label.into(),
        path: path.into(),
        kind,
    }
}

#[test]
fn ask_lucid_tab_is_added_once_and_repointed_in_place() {
    let one = upsert_ask_lucid_tab(&lanes(2), "a.png");
    assert_eq!(
        one[2],
        tab(ASK_LUCID_TAB_ID, "Ask Lucid", "a.png", TabKind::AskLucid)
    );
    let two = upsert_ask_lucid_tab(&one, "b.png");
    assert_eq!(two.len(), 3);
    assert_eq!(two[2].path, "b.png");
}

#[test]
fn lane_cap_never_evicts_ask_lucid_or_plugin() {
    let mut tabs = upsert_plugin_tab(&upsert_ask_lucid_tab(&[], "x.png"), "p", "P", "http://a");
    for i in 1..=LANE_TAB_CAP + 3 {
        tabs = upsert_lane_tab(&tabs, &format!("L{i}"), "n", "a.html");
    }
    assert!(tabs.iter().any(|t| t.id == ASK_LUCID_TAB_ID));
    assert!(tabs.iter().any(|t| t.id == plugin_tab_id("p")));
    assert_eq!(
        tabs.iter().filter(|t| t.kind == TabKind::Lane).count(),
        LANE_TAB_CAP
    );
}

#[test]
fn plugin_tab_refreshes_in_place() {
    let one = upsert_plugin_tab(&[], "p", "Old", "http://a");
    let two = upsert_plugin_tab(&one, "p", "New", "http://b");
    assert_eq!(
        two,
        vec![tab("plugin:p", "New", "http://b", TabKind::Plugin)]
    );
}

#[test]
fn lane_tab_has_id_kind_and_name_label() {
    let tabs = upsert_lane_tab(&[], "abc", "Checkout flow", "C:/w/index.html");
    assert_eq!(
        tabs,
        vec![tab(
            "lane:abc",
            "Checkout flow",
            "C:/w/index.html",
            TabKind::Lane
        )]
    );
}

#[test]
fn lane_label_falls_back_to_the_id() {
    assert_eq!(upsert_lane_tab(&[], "abc", "", "a.html")[0].label, "abc");
    assert_eq!(upsert_lane_tab(&[], "abc", "   ", "a.html")[0].label, "abc");
}

#[test]
fn rewrite_replaces_in_place() {
    let next = upsert_lane_tab(&lanes(3), "L2", "Lane 2 renamed", "other.html");
    assert_eq!(ids(&next), ["lane:L1", "lane:L2", "lane:L3"]);
    assert_eq!(
        next[1],
        tab("lane:L2", "Lane 2 renamed", "other.html", TabKind::Lane)
    );
}

#[test]
fn cap_evicts_the_oldest() {
    let tabs = lanes(LANE_TAB_CAP + 1);
    assert_eq!(tabs.len(), LANE_TAB_CAP);
    assert_eq!(tabs[0].id, lane_tab_id("L2"));
    assert_eq!(
        tabs[LANE_TAB_CAP - 1].id,
        lane_tab_id(&format!("L{}", LANE_TAB_CAP + 1))
    );
}

#[test]
fn rewrite_at_the_cap_evicts_nothing() {
    let full = lanes(LANE_TAB_CAP);
    let next = upsert_lane_tab(&full, "L1", "Lane 1", "rewritten.html");
    assert_eq!(ids(&next), ids(&full));
    assert_eq!(next[0].path, "rewritten.html");
}

#[test]
fn remove_drops_only_that_lane() {
    assert_eq!(
        ids(&remove_lane_tab(&lanes(3), "L2")),
        ["lane:L1", "lane:L3"]
    );
    assert_eq!(remove_lane_tab(&lanes(3), "nope"), lanes(3));
}

#[test]
fn previewable_accepts_html_and_svg_any_case() {
    for p in [
        "index.html",
        "page.htm",
        "logo.svg",
        "C:\\work\\INDEX.HTML",
        "art.SVG",
        "chart.png?v=2",
        "page.html#top",
    ] {
        assert!(is_previewable_path(p), "{p}");
    }
}

#[test]
fn previewable_rejects_near_misses() {
    for p in ["app.ts", "style.css", "", "index.html.bak", "html"] {
        assert!(!is_previewable_path(p), "{p}");
    }
}

#[test]
fn previewable_tolerates_quotes_and_padding() {
    for p in [
        "\"C:\\my work\\my page.html\"",
        "'demo.svg'",
        "`site/out.htm`",
        "  spaced name.html  ",
        " \"wrapped.htm\" ",
    ] {
        assert!(is_previewable_path(p), "{p}");
    }
    assert!(!is_previewable_path("\"app.js\""));
}

#[test]
fn previewable_accepts_every_kind() {
    for p in [
        "REPORT.md",
        "notes.markdown",
        "data.json",
        "rows.csv",
        "rows.tsv",
        "run.log",
        "conf.yaml",
        "conf.yml",
        "feed.xml",
        "app.toml",
        "app.ini",
        "readme.txt",
        "chart.png",
        "photo.jpg",
        "photo.jpeg",
        "anim.gif",
        "pic.webp",
        "pic.avif",
        "old.bmp",
        "fav.ico",
        "spec.pdf",
    ] {
        assert!(is_previewable_path(p), "{p}");
    }
}

#[test]
fn only_html_svg_pdf_auto_preview() {
    for p in [
        "index.html",
        "page.htm",
        "logo.svg",
        "spec.pdf",
        "  spaced.html  ",
        "'a.html'",
    ] {
        assert!(is_auto_preview_path(p), "{p}");
    }
    for p in [
        "REPORT.md",
        "data.json",
        "rows.csv",
        "run.log",
        "conf.yaml",
        "chart.png",
        "photo.jpg",
    ] {
        assert!(!is_auto_preview_path(p), "{p}");
        assert!(is_previewable_path(p), "{p}");
    }
    assert!(!is_auto_preview_path("app.ts"));
    assert!(!is_auto_preview_path(""));
}

#[test]
fn path_kind_reports_the_kind() {
    let cases = [
        ("index.html", Some(PreviewKind::Html)),
        ("logo.svg", Some(PreviewKind::Svg)),
        ("chart.png", Some(PreviewKind::Image)),
        ("REPORT.md", Some(PreviewKind::Markdown)),
        ("rows.csv", Some(PreviewKind::Text)),
        ("spec.pdf", Some(PreviewKind::Pdf)),
        ("app.ts", None),
        ("", None),
    ];
    for (p, kind) in cases {
        assert_eq!(preview_path_kind(p), kind, "{p}");
    }
    assert_eq!(
        preview_path_kind("  'notes.md'  "),
        Some(PreviewKind::Markdown)
    );
    assert_eq!(
        preview_path_kind("`out/report.pdf`"),
        Some(PreviewKind::Pdf)
    );
    assert_eq!(preview_kind_of("\"chart.png\""), None);
}

#[test]
fn every_kind_has_an_icon_and_a_label() {
    let cases = [
        (PreviewKind::Html, "layout", "page"),
        (PreviewKind::Svg, "pen", "vector"),
        (PreviewKind::Image, "eye", "image"),
        (PreviewKind::Markdown, "report", "markdown"),
        (PreviewKind::Text, "textT", "text"),
        (PreviewKind::Pdf, "print", "PDF"),
    ];
    for (kind, icon, label) in cases {
        assert_eq!(preview_kind_icon(kind), icon);
        assert_eq!(preview_kind_label(Some(kind)), label);
    }
    assert_eq!(preview_kind_label(None), "file");
}
