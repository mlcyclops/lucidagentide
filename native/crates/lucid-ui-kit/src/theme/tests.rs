// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use super::css::{self, ParsedCss, ParsedPalette};
use super::*;
use serde_json::Value;

const STYLES: &str = include_str!("../../../../../desktop/renderer/styles.css");
const GOLDEN: &str = include_str!("../../../../fixtures/lucid-ui-kit/theme/theme_ts.json");

fn owned(ts: &[(&str, &str)]) -> Vec<(String, String)> {
    ts.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The generated tables as the parser would see them.
fn generated() -> ParsedCss {
    ParsedCss {
        palettes: palettes()
            .iter()
            .map(|p| ParsedPalette {
                id: p.id.to_owned(),
                dark: p.dark,
                tokens: owned(p.tokens),
            })
            .collect(),
        derived: owned(tokens::DERIVED),
        shape: owned(tokens::SHAPE),
    }
}

/// Every difference between `styles.css` (as `css`) and the generated tables, one line each.
fn drift(css: &str) -> Vec<String> {
    let parsed = css::parse(css).expect("styles.css parses");
    let table = generated();
    let mut out = Vec::new();
    let ids = |p: &ParsedCss| p.palettes.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
    if ids(&parsed) != ids(&table) {
        out.push(format!(
            "palette ids: css {:?} vs generated {:?}",
            ids(&parsed),
            ids(&table)
        ));
    }
    for p in &parsed.palettes {
        let Some(g) = table.palettes.iter().find(|g| g.id == p.id) else {
            continue;
        };
        if p.dark != g.dark {
            out.push(format!("{}: dark {} vs {}", p.id, p.dark, g.dark));
        }
        diff_decls(&p.id, &p.tokens, &g.tokens, &mut out);
    }
    diff_decls("@derived", &parsed.derived, &table.derived, &mut out);
    diff_decls("@shape", &parsed.shape, &table.shape, &mut out);
    out
}

fn diff_decls(
    scope: &str,
    css: &[(String, String)],
    table: &[(String, String)],
    out: &mut Vec<String>,
) {
    for (k, v) in css {
        match table.iter().find(|(gk, _)| gk == k) {
            None => out.push(format!("{scope}: --{k} missing from tokens.rs")),
            Some((_, gv)) if gv != v => {
                out.push(format!("{scope}: --{k} css {v:?} vs tokens.rs {gv:?}"));
            }
            Some(_) => {}
        }
    }
    for (k, _) in table {
        if !css.iter().any(|(ck, _)| ck == k) {
            out.push(format!("{scope}: --{k} in tokens.rs but not styles.css"));
        }
    }
}

#[test]
fn generated_tokens_match_styles_css() {
    let d = drift(STYLES);
    assert!(
        d.is_empty(),
        "rerun native/fixtures/lucid-ui-kit/theme/gen_tokens.ts:\n{}",
        d.join("\n")
    );
    assert_eq!(palettes().len(), 23);
}

#[test]
fn drift_check_catches_added_token_and_palette() {
    let marker = "/* @palette lucid-light */\n:root[data-theme=\"lucid-light\"] {";
    assert!(STYLES.contains(marker));
    let extra_token = STYLES.replacen(marker, &format!("{marker}\n  --fake-token:#123456;"), 1);
    assert_eq!(
        drift(&extra_token),
        ["lucid-light: --fake-token missing from tokens.rs"]
    );

    let extra_palette = format!(
        "{STYLES}\n/* @palette fake */\n:root[data-theme=\"fake\"] {{ --bg-0:#000; color-scheme:dark; }}\n"
    );
    assert_eq!(
        drift(&extra_palette).len(),
        1,
        "{:?}",
        drift(&extra_palette)
    );

    let changed = STYLES.replacen("--r-md:9px", "--r-md:10px", 1);
    assert_eq!(
        drift(&changed),
        ["@shape: --r-md css \"10px\" vs tokens.rs \"9px\""]
    );

    let dropped = STYLES.replacen("--bg-0:#f6f7fb;", "", 1);
    assert_eq!(
        drift(&dropped),
        ["lucid-light: --bg-0 in tokens.rs but not styles.css"]
    );
}

#[test]
fn every_palette_has_lucid_dark_tokens_and_registry_entry() {
    let base: Vec<&str> = lucid_dark().tokens.iter().map(|(k, _)| *k).collect();
    for p in palettes() {
        let keys: Vec<&str> = p.tokens.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, base, "{} token set", p.id);
        let def = THEMES
            .iter()
            .find(|t| t.id == p.id)
            .expect("palette has a ThemeDef");
        assert_eq!(def.scheme == Scheme::Dark, p.dark, "{} scheme", p.id);
    }
    assert_eq!(THEMES.len(), palettes().len());
}

#[test]
fn every_palette_color_token_parses() {
    // Every palette token except the `color-scheme` keyword-free ones is a hex or triplet.
    for p in palettes() {
        for (k, v) in p.tokens {
            assert!(p.color(k).is_some(), "{}: --{k}:{v}", p.id);
        }
        for (k, _) in tokens::DERIVED.iter().filter(|(k, _)| k.ends_with("-dim")) {
            assert!(p.color(k).is_some(), "{}: derived --{k}", p.id);
        }
    }
}

#[test]
fn swatches_match_palettes() {
    // theme.ts keeps the swatch in sync by hand; this would surface a cosmetic lie.
    for t in THEMES {
        let p = palette(t.id).expect("palette");
        assert_eq!(
            t.swatch,
            [p.raw("bg-0"), p.raw("accent"), p.raw("txt")].map(Option::unwrap_or_default),
            "{}",
            t.id
        );
    }
}

#[test]
fn color_parsing() {
    let rgba = Color32::from_rgba_unmultiplied;
    assert_eq!(parse_color("#fff"), Some(Color32::WHITE));
    assert_eq!(parse_color("#0a0b0f"), Some(Color32::from_rgb(10, 11, 15)));
    assert_eq!(parse_color("#11223380"), Some(rgba(0x11, 0x22, 0x33, 0x80)));
    assert_eq!(parse_color("#1238"), Some(rgba(0x11, 0x22, 0x33, 0x88)));
    assert_eq!(
        parse_color("rgb(1, 2, 3)"),
        Some(Color32::from_rgb(1, 2, 3))
    );
    assert_eq!(parse_color("rgba(1,2,3,.5)"), Some(rgba(1, 2, 3, 128)));
    assert_eq!(
        parse_color("rgb(198 75 214 / .14)"),
        Some(rgba(198, 75, 214, 36))
    );
    assert_eq!(parse_color("rgb(0 0 0 / 50%)"), Some(rgba(0, 0, 0, 128)));
    assert_eq!(
        parse_color("hsl(0 100% 50%)"),
        Some(Color32::from_rgb(255, 0, 0))
    );
    assert_eq!(
        parse_color("hsl(120, 100%, 25%)"),
        Some(Color32::from_rgb(0, 128, 0))
    );
    assert_eq!(
        parse_color("hsl(240 100% 50% / .5)"),
        Some(rgba(0, 0, 255, 128))
    );
    assert_eq!(parse_color("transparent"), Some(Color32::TRANSPARENT));
    for bad in [
        "#12",
        "#ggg",
        "rgb(300 0 0)",
        "color-mix(in srgb,red 5%,blue)",
        "var(--x)",
        "",
        "12px",
    ] {
        assert_eq!(parse_color(bad), None, "{bad}");
    }
}

#[test]
fn var_resolution_and_lengths() {
    let d = lucid_dark();
    assert_eq!(
        d.resolve("accent-dim").as_deref(),
        Some("rgb(198 75 214 / .14)")
    );
    assert_eq!(
        d.color("accent-dim"),
        Some(Color32::from_rgba_unmultiplied(198, 75, 214, 36))
    );
    assert_eq!(d.color("accent-rgb"), Some(Color32::from_rgb(198, 75, 214)));
    assert_eq!(
        lucid_light().color("accent-dim"),
        Some(Color32::from_rgba_unmultiplied(163, 36, 180, 36))
    );
    assert_eq!(d.color("ring"), None, "color-mix shadow list");
    assert_eq!(d.color("nope"), None);
    assert_eq!(d.spacing("r-md"), Some(9.0));
    assert_eq!(d.spacing("t-fast"), None, "ms is not a length");
    assert_eq!(d.radius("r-lg"), Some(CornerRadius::same(12)));
}

#[test]
fn apply_sets_visuals_from_tokens() {
    let ctx = egui::Context::default();
    let light = lucid_light();
    apply(&ctx, light);
    let v = ctx.style_of(ctx.theme()).visuals.clone();
    assert!(!v.dark_mode);
    assert_eq!(v.panel_fill, Color32::WHITE);
    assert_eq!(v.window_fill, light.color("bg-2").expect("bg-2"));
    assert_eq!(
        v.widgets.noninteractive.fg_stroke.color,
        light.color("txt").expect("txt")
    );
    assert_eq!(
        v.widgets.hovered.weak_bg_fill,
        light.color("bg-4").expect("bg-4")
    );
    assert_eq!(
        v.selection.bg_fill,
        light.color("accent").expect("accent").gamma_multiply(0.34)
    );
    assert_eq!(v.window_corner_radius, CornerRadius::same(12));

    apply(&ctx, lucid_dark());
    let v = ctx.style_of(ctx.theme()).visuals.clone();
    assert!(v.dark_mode);
    assert_eq!(v.panel_fill, Color32::from_rgb(0x0f, 0x11, 0x17));
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().expect(k)
}

#[test]
fn theme_ts_golden() {
    let g: Value = serde_json::from_str(GOLDEN).expect("golden json");
    assert_eq!(s(&g, "default_theme_id"), DEFAULT_THEME_ID);
    assert_eq!(s(&g, "system_theme_id"), SYSTEM_THEME_ID);

    let themes = g["themes"].as_array().expect("themes");
    assert_eq!(themes.len(), THEMES.len());
    for (j, t) in themes.iter().zip(THEMES) {
        assert_eq!(s(j, "id"), t.id);
        assert_eq!(
            s(j, "scheme") == "dark",
            t.scheme == Scheme::Dark,
            "{}",
            t.id
        );
        assert_eq!(j["special"].as_bool(), Some(t.special), "{}", t.id);
        let sw: Vec<&str> = j["swatch"]
            .as_array()
            .expect("swatch")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(sw, t.swatch);
    }
    for c in g["resolve"].as_array().expect("resolve") {
        let id = c["id"].as_str();
        let pl = c["prefers_light"].as_bool().expect("prefers_light");
        let os = if pl { Scheme::Light } else { Scheme::Dark };
        assert_eq!(
            resolve_theme(id, os).id,
            s(c, "out"),
            "resolve({id:?}, {pl})"
        );
    }
    for c in g["theme_attr"].as_array().expect("theme_attr") {
        assert_eq!(theme_attr(s(c, "id")), s(c, "out"));
    }
    for c in g["monaco"].as_array().expect("monaco") {
        assert_eq!(monaco_theme_for(s(c, "id")), s(c, "out"));
    }
    let groups: Vec<(bool, Vec<&str>)> = theme_groups()
        .into_iter()
        .map(|(sc, ts)| (sc == Scheme::Dark, ts.iter().map(|t| t.id).collect()))
        .collect();
    let want: Vec<(bool, Vec<&str>)> = g["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|j| {
            (
                s(j, "scheme") == "dark",
                j["ids"]
                    .as_array()
                    .expect("ids")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect(),
            )
        })
        .collect();
    assert_eq!(groups, want);
}

const THEME_TS: &str = include_str!("../../../../../desktop/renderer/theme.ts");

fn quoted<'a>(chunk: &'a str, key: &str) -> Option<&'a str> {
    let rest = &chunk[chunk.find(key)? + key.len()..];
    rest.split('"').next()
}

/// `(id, label, scheme, special)` per theme.ts `THEMES` entry, in order.
fn ts_themes(ts: &str) -> Vec<(String, String, String, bool)> {
    let start = ts.find("export const THEMES").expect("THEMES in theme.ts");
    let body = &ts[start..];
    let body = &body[..body.find("\n];").expect("THEMES end")];
    body.split("id: \"")
        .skip(1)
        .map(|chunk| {
            let get = |k| quoted(chunk, k).unwrap_or_default().to_owned();
            (
                chunk.split('"').next().unwrap_or_default().to_owned(),
                get("label: \""),
                get("scheme: \""),
                chunk.contains("special: true"),
            )
        })
        .collect()
}

fn themes_drift(ts: &str) -> Option<String> {
    let rust: Vec<_> = THEMES
        .iter()
        .map(|t| {
            let scheme = match t.scheme {
                Scheme::Dark => "dark",
                Scheme::Light => "light",
            };
            (
                t.id.to_owned(),
                t.label.to_owned(),
                scheme.to_owned(),
                t.special,
            )
        })
        .collect();
    let parsed = ts_themes(ts);
    (rust != parsed).then(|| {
        format!(
            "tokens.rs THEMES differs from desktop/renderer/theme.ts; rerun \
             native/fixtures/lucid-ui-kit/theme/gen_tokens.ts\n rust: {rust:?}\n ts:   {parsed:?}"
        )
    })
}

#[test]
fn themes_match_theme_ts() {
    assert_eq!(ts_themes(THEME_TS).len(), THEMES.len());
    if let Some(msg) = themes_drift(THEME_TS) {
        panic!("{msg}");
    }
}

#[test]
fn themes_check_catches_renamed_label() {
    let mutated = THEME_TS.replacen("label: \"Midnight\"", "label: \"Midnite\"", 1);
    assert_ne!(mutated, THEME_TS);
    assert!(themes_drift(&mutated).is_some_and(|m| m.contains("gen_tokens.ts")));
}

/// Every component rule whose declarations in `css` differ from the generated ones.
fn rules_drift(css: &str) -> Vec<&'static str> {
    let top = css::rules(css);
    tokens::RULES
        .iter()
        .filter(|(selector, want)| {
            let have: Vec<_> = top
                .iter()
                .filter(|(selectors, _)| selectors.iter().any(|s| s == selector))
                .flat_map(|(_, decls)| decls.clone())
                .collect();
            have != owned(want)
        })
        .map(|(selector, _)| *selector)
        .collect()
}

#[test]
fn generated_rules_match_styles_css() {
    let d = rules_drift(STYLES);
    assert!(
        d.is_empty(),
        "rerun native/fixtures/lucid-ui-kit/theme/gen_tokens.ts: {d:?}"
    );
}

#[test]
fn rules_drift_check_catches_a_changed_padding() {
    let edited = STYLES.replacen(
        "font-size:11.5px;font-weight:600;padding:4px 8px",
        "font-size:11.5px;font-weight:600;padding:5px 8px",
        1,
    );
    assert_ne!(edited, STYLES);
    assert_eq!(rules_drift(&edited), [".btn-mini"]);
}
