// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden test of the Settings navigation data against `desktop/renderer/settings_nav.ts`
//! (fixtures from `native/fixtures/lucid-ui/settings/gen.ts`).

use lucid_ui::areas::settings::nav::{
    SETTINGS_CATEGORIES, SETTINGS_SECTIONS, parse_settings_cat, parse_settings_layout,
    resolve_settings_target, search_settings, sections_of,
};

mod golden {
    include!("../../../fixtures/lucid-ui/settings/golden.rs");
}

#[test]
fn categories_match_the_original() {
    let got: Vec<_> = SETTINGS_CATEGORIES
        .iter()
        .map(|c| (c.id, c.label, c.icon, c.blurb))
        .collect();
    assert_eq!(got, golden::CATEGORIES);
}

#[test]
fn sections_match_the_original() {
    assert_eq!(SETTINGS_SECTIONS.len(), golden::SECTIONS.len());
    for (s, &(sec, cat, title, sub, kw, unlisted)) in SETTINGS_SECTIONS.iter().zip(golden::SECTIONS)
    {
        assert_eq!(
            (s.sec, s.cat, s.title, s.sub, s.keywords, s.unlisted),
            (sec, cat, title, sub, kw, unlisted)
        );
    }
}

#[test]
fn sections_of_each_category() {
    for &(cat, want) in golden::SECTIONS_OF {
        let got: Vec<_> = sections_of(cat).map(|s| s.sec).collect();
        assert_eq!(got, want, "{cat}");
    }
}

#[test]
fn deep_link_targets_resolve_like_the_original() {
    for &(t, cat, sec) in golden::RESOLVE {
        let r = resolve_settings_target(t);
        assert_eq!((r.cat, r.sec), (cat, sec), "{t:?}");
    }
}

#[test]
fn search_ranks_like_the_original() {
    for &(q, want) in golden::SEARCH {
        let got: Vec<_> = search_settings(q).iter().map(|s| s.sec).collect();
        assert_eq!(got, want, "{q:?}");
    }
}

#[test]
fn layout_and_category_parsers() {
    for &(raw, want) in golden::LAYOUTS {
        assert_eq!(parse_settings_layout(raw).as_str(), want, "{raw:?}");
    }
    for &(raw, want) in golden::PARSE_CAT {
        assert_eq!(parse_settings_cat(raw), want, "{raw:?}");
    }
}

#[test]
fn no_long_dashes_in_any_label() {
    let all = SETTINGS_CATEGORIES
        .iter()
        .flat_map(|c| [c.label, c.blurb])
        .chain(SETTINGS_SECTIONS.iter().flat_map(|s| [s.title, s.sub]));
    for t in all {
        assert!(!t.contains(['\u{2013}', '\u{2014}']), "{t}");
    }
}
