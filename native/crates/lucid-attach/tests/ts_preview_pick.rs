// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/preview_pick.test.ts`. The in-frame half is JavaScript, so those tests run the embedded strings
//! with `bun` on the DOM model of `tests/support/pick_dom.js`; the renderer half is plain Rust.

#[path = "support/bun.rs"]
mod bun;

use bun::frame_js;
use lucid_attach::preview_pick::{
    FrameBox, LayerBox, PICK_FRAME_JS, PICK_HTML_MAX, PickContext, PickKey, PickRect, WinRect,
    intersect_rect, is_pick_shortcut, map_frame_rect, parse_pick_rect, parse_pick_result,
    pick_context_doc, pick_file_name, pick_shot_name, to_layer_rect,
};
use serde_json::{Value, json};

// ── selector generation ──────────────────────────────────────────────────────

/// Every element of the page built by `page` gets a selector that matches it and nothing else.
fn every_element_is_unique(page: &str) {
    let out = frame_js(&format!(
        "const root = {page}; return all(root).map((el) => {{ const sel = selectorOf(el, root); const hits = query(root, sel); return {{ sel, hits: hits.length, self: hits[0] === el }}; }});"
    ));
    let rows = out.as_array().expect("rows");
    assert!(rows.len() > 5, "the fixture has elements");
    for row in rows {
        assert_eq!(
            *row,
            json!({"sel": row["sel"], "hits": 1, "self": true}),
            "selector {}",
            row["sel"]
        );
    }
}

#[test]
fn ts_preview_pick_selector_every_element_of_pricing_gets_a_selector_that_matches_it_and_nothing_else()
 {
    every_element_is_unique("pricingPage().root");
}

#[test]
fn ts_preview_pick_selector_every_element_of_duplicate_ids_and_repeated_cards_is_unique() {
    every_element_is_unique(
        r#"h("html", {}, h("body", {},
      h("div", { id: "dup", class: "row" }, h("span", { class: "x" }, "a"), h("span", { class: "x" }, "b")),
      h("div", { id: "dup", class: "row" }, h("span", { class: "x" }, "c"), h("span", { class: "x y" }, "d")),
      h("div", { class: "row" }, h("p", {}, "e"), h("span", {}, "f"), h("p", {}, "g"), h("span", {}, "h"))))"#,
    );
}

#[test]
fn ts_preview_pick_selector_every_element_of_a_table_of_identical_rows_is_unique() {
    every_element_is_unique(
        r#"h("html", {}, h("body", {}, h("table", {}, h("tbody", {},
      ...[1, 2, 3, 4].map((r) => h("tr", {}, h("td", {}, `r${r}c1`), h("td", {}, `r${r}c2`), h("td", {}, h("a", { class: "edit" }, "Edit"))))))))"#,
    );
}

#[test]
fn ts_preview_pick_selector_every_element_of_awkward_ids_test_ids_and_generated_classes_is_unique()
{
    every_element_is_unique(
        r#"h("html", {}, h("body", {},
      h("div", { id: "a:b" }, h("i", {}, "1")), h("div", { id: "1st" }, h("i", {}, "2")), h("div", { id: "has space" }, h("i", {}, "3")),
      h("button", { "data-testid": "save \"now\"" }, "Save"), h("button", { "data-testid": "save \"now\"" }, "Save again"),
      h("button", { class: "css-1x2y3z" }, "One"), h("button", { class: "sc-abcdef btn" }, "Two"),
      h("svg", {}, h("foreignObject", {}, h("p", {}, "inside")))))"#,
    );
}

#[test]
fn ts_preview_pick_selector_prefers_a_unique_id_then_a_test_id_then_a_unique_class_then_the_shortest_path()
 {
    let out = frame_js(
        r#"const { root, buy, secondLi, basicH2, top } = pricingPage();
    const saver = h("button", { "data-testid": "save" }, "Save");
    const page = h("html", {}, h("body", {}, saver, h("button", {}, "Other")));
    return [selectorOf(top, root), selectorOf(buy, root), selectorOf(secondLi, root), selectorOf(basicH2, root), selectorOf(saver, page)];"#,
    );
    assert_eq!(
        out,
        json!([
            "#top",
            "button.buy-now",
            "li:nth-of-type(2)",
            "section:nth-of-type(1) > h2",
            "button[data-testid=\"save\"]"
        ])
    );
}

#[test]
fn ts_preview_pick_selector_a_duplicated_id_is_never_used_bare_and_an_ancestors_unique_id_anchors()
{
    let out = frame_js(
        r#"const a = h("span", {}, "a");
    const b = h("span", {}, "b");
    const root = h("html", {}, h("body", {}, h("div", { id: "dup" }, a), h("div", { id: "dup" }, h("span", {}, "x")),
      h("ul", {}, h("li", {}, h("span", {}, "z"))),
      h("nav", { id: "menu" }, h("ul", {}, h("li", {}, b), h("li", {}, h("span", {}, "y"))))));
    return [selectorOf(a, root), selectorOf(b, root)];"#,
    );
    assert!(!out[0].as_str().expect("selector").contains("#dup"));
    assert_eq!(out[1], "#menu > ul > li:nth-of-type(1) > span");
}

#[test]
fn ts_preview_pick_selector_generated_class_names_are_not_used_as_anchors() {
    let out = frame_js(
        r#"const gen = h("button", { class: "css-1x2y3z" }, "One");
    const root = h("html", {}, h("body", {}, gen, h("button", { class: "btn-20240101" }, "Two")));
    return selectorOf(gen, root);"#,
    );
    assert_eq!(out, "button:nth-of-type(1)");
}

#[test]
fn ts_preview_pick_selector_identifiers_are_css_escaped() {
    let out = frame_js(
        r#"const root = h("html", {}, h("body", {}, h("p", { id: "a:b" }), h("p", { id: "1st" }), h("p", { id: "has space" })));
    return root.children[0].children.map((p) => selectorOf(p, root));"#,
    );
    assert_eq!(out, json!(["#a\\:b", "#\\31 st", "#has\\ space"]));
}

#[test]
fn ts_preview_pick_selector_the_hover_label_is_tag_id_and_two_classes_clipped() {
    let out = frame_js(
        r#"return [core.pickLabel(h("button", { id: "go", class: "a b c" })), core.pickLabel(h("div", { class: "x".repeat(80) })).length];"#,
    );
    assert_eq!(out, json!(["button#go.a.b", 61]));
}

// ── outerHTML cap ────────────────────────────────────────────────────────────

#[test]
fn ts_preview_pick_html_cap_short_html_passes_through_untouched() {
    let out = frame_js(r#"return core.pickCapHtml("<b>hi</b>", 100);"#);
    assert_eq!(out, json!({"html": "<b>hi</b>", "truncated": false}));
}

#[test]
fn ts_preview_pick_html_cap_long_html_is_cut_at_the_cap_never_inside_a_tag() {
    let out = frame_js(&format!(
        r#"const html = `<div>${{"<span class=\"x\">word</span>".repeat(400)}}</div>`;
    return {{ html, r: core.pickCapHtml(html, {PICK_HTML_MAX}) }};"#
    ));
    let cut = out["r"]["html"].as_str().expect("html");
    assert_eq!(out["r"]["truncated"], true);
    assert!(cut.len() <= PICK_HTML_MAX);
    assert!(cut.rfind('<') < cut.rfind('>'));
    assert!(out["html"].as_str().expect("html").starts_with(cut));
}

#[test]
fn ts_preview_pick_html_cap_a_surrogate_pair_at_the_cut_is_not_split() {
    let out = frame_js(r#"return core.pickCapHtml(`${"a".repeat(9)}\u{1F600}tail`, 10);"#);
    assert_eq!(out["html"], "a".repeat(9));
}

// ── computed-style subset ────────────────────────────────────────────────────

const SIDES_JS: &str = r#"const cs = (m) => ({ getPropertyValue: (p) => m[p] ?? "" });
    const sides = (prefix, suffix, v) => Object.fromEntries(["top", "right", "bottom", "left"].map((s, i) => [`${prefix}-${s}${suffix}`, v[i]]));"#;

#[test]
fn ts_preview_pick_styles_keeps_layout_box_typography_and_colors_drops_defaults_collapses_sides() {
    let out = frame_js(&format!(
        r#"{SIDES_JS}
    return core.pickStyles(cs({{
      display: "flex", position: "static", "justify-content": "center", "z-index": "auto", transform: "none", "flex-shrink": "1",
      width: "120px", height: "32px", "min-width": "0px", ...sides("margin", "", ["0px", "0px", "0px", "0px"]), ...sides("padding", "", ["8px", "14px", "8px", "14px"]),
      ...sides("border", "-width", ["0px", "0px", "0px", "0px"]), ...sides("border", "-color", ["rgb(1, 2, 3)", "rgb(1, 2, 3)", "rgb(1, 2, 3)", "rgb(1, 2, 3)"]),
      "border-top-left-radius": "6px", "border-top-right-radius": "6px", "border-bottom-right-radius": "6px", "border-bottom-left-radius": "6px",
      "font-family": "Inter, sans-serif", "font-size": "14px", "font-weight": "600", "line-height": "20px", "font-style": "normal", "text-align": "center",
      color: "rgb(255, 255, 255)", "background-color": "rgb(36, 87, 255)", opacity: "1", "box-shadow": "none",
    }}));"#
    ));
    assert_eq!(
        out,
        json!({
            "layout": {"display": "flex", "position": "static", "justify-content": "center"},
            "box": {"width": "120px", "height": "32px", "padding": "8px 14px", "border-radius": "6px"},
            "typography": {"font-family": "Inter, sans-serif", "font-size": "14px", "font-weight": "600", "line-height": "20px", "text-align": "center"},
            "colors": {"color": "rgb(255, 255, 255)", "background-color": "rgb(36, 87, 255)"},
        })
    );
}

#[test]
fn ts_preview_pick_styles_a_visible_border_reports_its_color_long_values_clip_empty_groups_are_left_out()
 {
    let out = frame_js(&format!(
        r#"{SIDES_JS}
    return core.pickStyles(cs({{
      ...sides("border", "-width", ["1px", "1px", "1px", "1px"]), ...sides("border", "-style", ["solid", "solid", "solid", "solid"]),
      ...sides("border", "-color", ["red", "blue", "red", "blue"]), "font-family": "x".repeat(300),
    }}));"#
    ));
    assert_eq!(
        out["box"],
        json!({"border-width": "1px", "border-style": "solid", "border-color": "red blue"})
    );
    let family = out["typography"]["font-family"].as_str().expect("family");
    assert_eq!(family.chars().count(), 161);
    assert!(out.get("layout").is_none() && out.get("colors").is_none());
}

// ── pick mode inside the frame ───────────────────────────────────────────────

const ARMED_FRAME_JS: &str = r"const { root, buy } = pricingPage();
    buy.box = { left: 300, top: 220, width: 90, height: 34 };
    const f = frame(root);";

#[test]
fn ts_preview_pick_mode_off_by_default_the_pages_own_clicks_and_hovers_pass_untouched() {
    let out = frame_js(&format!(
        r#"{ARMED_FRAME_JS}
    const click = f.fire("click", buy);
    f.fire("mousemove", buy);
    return {{ click, posted: f.posted }};"#
    ));
    assert_eq!(out, json!({"click": [], "posted": []}));
}

#[test]
fn ts_preview_pick_mode_armed_hover_reports_a_click_is_swallowed_and_picked_esc_reports_exit() {
    let out = frame_js(&format!(
        r#"{ARMED_FRAME_JS}
    const start = f.run("pick({{ pick: 'start' }})");
    f.fire("mousemove", buy);
    const hover = f.posted.at(-1);
    const down = f.fire("mousedown", buy);
    const click = f.fire("click", buy);
    const selected = f.posted.at(-1);
    f.fire("keydown", buy, {{ key: "Escape" }});
    const exit = f.posted.at(-1);
    const stop = f.run("pick({{ pick: 'stop' }})");
    return {{ start, hover, down, click, selected, exit, stop, after: f.fire("click", buy) }};"#
    ));
    let swallowed = json!([
        "preventDefault",
        "stopPropagation",
        "stopImmediatePropagation"
    ]);
    assert_eq!(out["start"], json!({"ok": true, "picking": true}));
    assert_eq!(
        out["hover"],
        json!({"__lucid": "pick-hover", "rect": {"x": 300, "y": 220, "w": 90, "h": 34}, "label": "button.cta.buy-now"})
    );
    assert_eq!(out["down"], swallowed);
    assert_eq!(out["click"], swallowed);
    assert_eq!(out["selected"]["__lucid"], "pick-select");
    let d = &out["selected"]["detail"];
    assert_eq!(d["selector"], "button.buy-now");
    assert_eq!(d["unique"], true);
    assert_eq!(d["tag"], "button");
    assert_eq!(d["rect"], json!({"x": 300, "y": 220, "w": 90, "h": 34}));
    assert_eq!(d["scroll"], json!({"x": 0, "y": 40}));
    assert_eq!(d["hash"], "#plans");
    assert_eq!(d["htmlTruncated"], false);
    assert_eq!(d["styles"], json!({"layout": {"display": "inline-block"}}));
    assert_eq!(out["exit"], json!({"__lucid": "pick-exit"}));
    assert_eq!(out["stop"], json!({"ok": true, "picking": false}));
    assert_eq!(out["after"], json!([]));
}

#[test]
fn ts_preview_pick_mode_keyboard_arrows_move_the_highlight_enter_picks_move_and_choose_do_the_same()
{
    let out = frame_js(
        r#"const { root, buy } = pricingPage();
    const body = root.children[1];
    for (const e of all(root)) {
      Object.assign(e, { firstElementChild: e.children[0] ?? null });
      e.children.forEach((k, i) => Object.assign(k, { nextElementSibling: e.children[i + 1] ?? null }));
    }
    body.children.at(-1).box = { left: 0, top: 0, width: 0, height: 0 };
    buy.box = { left: 300, top: 220, width: 90, height: 34 };
    const f = frame(root, (s) => (s === "body *" ? all(body).slice(1) : query(root, s)), () => "", 0, "");
    const key = (k, mods = {}) => f.fire("keydown", null, { key: k, ctrlKey: false, metaKey: false, altKey: false, ...mods });
    const label = () => f.posted.at(-1)?.label;
    const r = {};
    r.off = key("ArrowDown");
    r.offPosted = f.posted.length;
    f.run("pick({ pick: 'start' })");
    r.earlyEnter = key("Enter");
    r.down = key("ArrowDown");
    const labels = [label()];
    for (const k of ["ArrowRight", "ArrowLeft", "ArrowUp"]) { key(k); labels.push(label()); }
    r.labels = labels;
    r.ctrl = key("ArrowDown", { ctrlKey: true });
    r.proto = key("toString");
    for (let i = 0; i < 20 && label() !== "button.cta.buy-now"; i++) f.run("pick({ pick: 'move', dir: 'next' })");
    r.reached = label();
    r.enter = key("Enter");
    r.picked = f.posted.at(-1);
    f.posted.length = 0;
    r.choose = f.run("pick({ pick: 'choose' })");
    r.chosen = f.posted.at(-1);
    f.run("pick({ pick: 'stop' })");
    r.stopped = f.run("pick({ pick: 'move', dir: 'next' })");
    r.stoppedKey = key("ArrowDown");
    return r;"#,
    );
    let swallowed = json!([
        "preventDefault",
        "stopPropagation",
        "stopImmediatePropagation"
    ]);
    assert_eq!(out["off"], json!([]));
    assert_eq!(out["offPosted"], 0);
    assert_eq!(out["earlyEnter"], json!([]));
    assert_eq!(out["down"], swallowed);
    assert_eq!(
        out["labels"],
        json!(["header#top", "h1", "header#top", "li"])
    );
    assert_eq!(out["ctrl"], json!([]));
    assert_eq!(out["proto"], json!([]));
    assert_eq!(out["reached"], "button.cta.buy-now");
    assert_eq!(out["enter"], swallowed);
    assert_eq!(out["picked"]["__lucid"], "pick-select");
    assert_eq!(out["picked"]["detail"]["selector"], "button.buy-now");
    assert_eq!(out["picked"]["detail"]["unique"], true);
    assert_eq!(
        out["picked"]["detail"]["rect"],
        json!({"x": 300, "y": 220, "w": 90, "h": 34})
    );
    assert_eq!(out["choose"], json!({"ok": true}));
    assert_eq!(out["chosen"]["detail"]["selector"], "button.buy-now");
    assert_eq!(out["stopped"], json!({"error": "not picking"}));
    assert_eq!(out["stoppedKey"], json!([]));
}

/// The bridge itself (`preview_bridge.ts`) is not in this crate; what it embeds is checked here.
#[test]
fn ts_preview_pick_mode_the_frame_script_parses_as_one_script_and_is_read_only() {
    let out = frame_js(
        r"new Script(PICK_FRAME_JS);
    return /innerHTML\s*=|outerHTML\s*=|insertAdjacentHTML|setAttribute\s*\(|appendChild|\.style\.|document\.write|\beval\s*\(|new\s+Function/.test(PICK_FRAME_JS);",
    );
    assert_eq!(out, false);
    assert!(PICK_FRAME_JS.contains(&format!("var PICK_HTML_MAX={PICK_HTML_MAX},")));
}

// ── the renderer side ────────────────────────────────────────────────────────

fn detail(over: &Value) -> Value {
    let mut d = json!({
        "selector": "button.buy-now", "unique": true, "tag": "button", "label": "button.cta.buy-now", "text": "Choose",
        "html": "<button class=\"cta buy-now\">Choose</button>", "htmlChars": 40, "htmlTruncated": false,
        "styles": {"layout": {"display": "flex"}, "box": {"width": "90px"}},
        "rect": {"x": 300.4, "y": 220, "w": 90, "h": 34}, "scroll": {"x": 0, "y": 40}, "viewport": {"w": 800, "h": 600}, "hash": "",
    });
    let fields = d.as_object_mut().expect("object");
    for (k, v) in over.as_object().expect("object") {
        fields.insert(k.clone(), v.clone());
    }
    d
}

#[test]
fn ts_preview_pick_renderer_parse_pick_result_narrows_what_the_frame_sends() {
    assert!(parse_pick_result(&Value::Null).is_none());
    assert!(parse_pick_result(&json!({"error": "boom", "selector": "x"})).is_none());
    assert!(parse_pick_result(&detail(&json!({"selector": "  "}))).is_none());
    let p = parse_pick_result(&detail(&json!({
        "html": "x".repeat(PICK_HTML_MAX + 500), "htmlChars": 12,
        "styles": {"layout": {"display": "flex", "Bad Prop": "x", "width": 5}, "evil": {"color": "red"}},
    })))
    .expect("a pick");
    assert_eq!(p.html.len(), PICK_HTML_MAX);
    assert_eq!(p.html_chars.to_string(), PICK_HTML_MAX.to_string());
    let styles: Vec<_> = p
        .styles
        .iter()
        .map(|(g, props)| (g.as_str(), props.clone()))
        .collect();
    assert_eq!(
        styles,
        [("layout", vec![("display".to_owned(), "flex".to_owned())])]
    );
    assert_eq!(p.rect, rect(300.0, 220.0, 90.0, 34.0));
    assert_eq!(
        parse_pick_rect(&json!({"x": "1", "y": null, "w": -4, "h": 9.6})),
        rect(0.0, 0.0, 0.0, 10.0)
    );
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> PickRect {
    PickRect { x, y, w, h }
}

#[test]
fn ts_preview_pick_renderer_the_context_document_carries_every_part_with_a_fence_html_cannot_close()
{
    let p = parse_pick_result(&detail(&json!({
        "html": "<pre>````code````</pre>", "htmlChars": 9000, "htmlTruncated": true,
    })))
    .expect("a pick");
    let doc = pick_context_doc(
        &p,
        &PickContext {
            page: "C:/work/site/index.html",
            note: "  make it bigger  ",
            shot: "attached as an image (picked-element-1.png)",
        },
    );
    for part in [
        "Page: C:/work/site/index.html",
        "Selector: `button.buy-now`",
        "Bounding box: x 300, y 220, 90 x 34 px (viewport 800 x 600, scrolled 0, 40)",
        "Screenshot: attached as an image (picked-element-1.png)",
        "Note from the user:\nmake it bigger",
        "Layout:\n- display: flex",
        "Box model:\n- width: 90px",
        "## HTML (first 23 of 9,000 characters)",
        "`````html\n<pre>````code````</pre>\n`````",
    ] {
        assert!(doc.contains(part), "missing {part:?} in {doc}");
    }
    let p = parse_pick_result(&detail(&json!({"unique": false}))).expect("a pick");
    let bare = pick_context_doc(
        &p,
        &PickContext {
            page: "",
            note: " ",
            shot: "not captured",
        },
    );
    assert!(!bare.contains("Note from the user"));
    assert!(bare.contains("(could not be confirmed unique on the page)"));
}

#[test]
fn ts_preview_pick_renderer_file_names_are_lucids_own_words_never_page_text() {
    assert_eq!(pick_file_name(3), "picked-element-3.md");
    assert_eq!(pick_shot_name(3), "picked-element-3.png");
}

fn win(x: f64, y: f64, width: f64, height: f64) -> WinRect {
    WinRect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn ts_preview_pick_renderer_frame_rects_map_through_scale_and_border_and_clip_to_what_is_visible() {
    let frame = |left, top, width, offset_width, border| FrameBox {
        left,
        top,
        width,
        offset_width,
        client_left: border,
        client_top: border,
    };
    assert_eq!(
        map_frame_rect(
            &rect(200.0, 100.0, 100.0, 40.0),
            &frame(100.0, 50.0, 400.0, 800.0, 0.0)
        ),
        win(200.0, 100.0, 50.0, 20.0)
    );
    assert_eq!(
        map_frame_rect(
            &rect(10.0, 10.0, 10.0, 10.0),
            &frame(0.0, 0.0, 300.0, 300.0, 1.0)
        ),
        win(11.0, 11.0, 10.0, 10.0)
    );
    assert_eq!(
        intersect_rect(win(0.0, 0.0, 100.0, 100.0), win(50.0, 80.0, 100.0, 100.0)),
        win(50.0, 80.0, 50.0, 20.0)
    );
    let apart = intersect_rect(win(0.0, 0.0, 10.0, 10.0), win(20.0, 20.0, 5.0, 5.0));
    assert!(apart.width.abs() < f64::EPSILON);
}

#[test]
fn ts_preview_pick_renderer_window_rects_convert_into_a_css_zoomed_overlay_layers_own_px() {
    let layer = LayerBox {
        left: 800.0,
        top: 130.0,
        width: 864.0,
        offset_width: 800.0,
    };
    let at = win(824.4, 546.9, 83.16, 33.48);
    let r = to_layer_rect(at, &layer);
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} != {b}");
    close(layer.left + r.x * 1.08, at.x);
    close(layer.top + r.y * 1.08, at.y);
    close(r.width * 1.08, at.width);
    close(r.height * 1.08, at.height);
    let flat = to_layer_rect(
        at,
        &LayerBox {
            width: 800.0,
            ..layer
        },
    );
    close(flat.x, 24.4);
    close(flat.y, 416.9);
    close(flat.width, 83.16);
    close(flat.height, 33.48);
}

#[test]
fn ts_preview_pick_renderer_ctrl_or_cmd_shift_c_toggles_pick_plain_ctrl_c_does_not() {
    let plain = PickKey {
        key: "C",
        ctrl: false,
        meta: false,
        alt: false,
        shift: false,
    };
    let ctrl_shift = PickKey {
        ctrl: true,
        shift: true,
        ..plain
    };
    assert!(is_pick_shortcut(&ctrl_shift));
    assert!(is_pick_shortcut(&PickKey {
        key: "c",
        meta: true,
        shift: true,
        ..plain
    }));
    assert!(!is_pick_shortcut(&PickKey {
        key: "c",
        ctrl: true,
        ..plain
    }));
    assert!(!is_pick_shortcut(&PickKey {
        alt: true,
        ..ctrl_shift
    }));
}
