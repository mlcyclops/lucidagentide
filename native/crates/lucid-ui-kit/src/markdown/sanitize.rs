// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `DOMPurify` 3.4.16 rules the TS display paths rely on, as pure predicates.
//!
//! * [`link_href_allowed`]: an `<a href>` under `markdown.ts`'s `SANITIZE` config (default URI allowlist).
//! * [`svg_tag_allowed`] / [`svg_attr_allowed`]: `svg_sanitize.ts`'s config (SVG profile, no filters,
//!   forbidden tags, no `style`, `ALLOWED_URI_REGEXP: /^#/`).
//!
//! The lists are `DOMPurify's` own (`purify.es.mjs`); the golden test checks them against the dist file.

use super::js_trim;

/// `DOMPurify` `svg$1`: the SVG profile's element allowlist.
const SVG_TAGS: &[&str] = &[
    "svg",
    "a",
    "altglyph",
    "altglyphdef",
    "altglyphitem",
    "animatecolor",
    "animatemotion",
    "animatetransform",
    "circle",
    "clippath",
    "defs",
    "desc",
    "ellipse",
    "enterkeyhint",
    "exportparts",
    "filter",
    "font",
    "g",
    "glyph",
    "glyphref",
    "hkern",
    "image",
    "inputmode",
    "line",
    "lineargradient",
    "marker",
    "mask",
    "metadata",
    "mpath",
    "part",
    "path",
    "pattern",
    "polygon",
    "polyline",
    "radialgradient",
    "rect",
    "stop",
    "style",
    "switch",
    "symbol",
    "text",
    "textpath",
    "title",
    "tref",
    "tspan",
    "view",
    "vkern",
];

/// `svg_sanitize.ts` `SVG_FORBID_TAGS`, lowercased as `DOMPurify` does.
const SVG_FORBID_TAGS: &[&str] = &[
    "style",
    "image",
    "a",
    "animate",
    "set",
    "animatemotion",
    "animatetransform",
    "animatecolor",
    "use",
    "foreignobject",
    "script",
];

/// `DOMPurify` `svg` (attributes) plus `xml`.
const SVG_ATTRS: &[&str] = &[
    "accent-height",
    "accumulate",
    "additive",
    "alignment-baseline",
    "amplitude",
    "ascent",
    "attributename",
    "attributetype",
    "azimuth",
    "basefrequency",
    "baseline-shift",
    "begin",
    "bias",
    "by",
    "class",
    "clip",
    "clippathunits",
    "clip-path",
    "clip-rule",
    "color",
    "color-interpolation",
    "color-interpolation-filters",
    "color-profile",
    "color-rendering",
    "cx",
    "cy",
    "d",
    "dx",
    "dy",
    "diffuseconstant",
    "direction",
    "display",
    "divisor",
    "dominant-baseline",
    "dur",
    "edgemode",
    "elevation",
    "end",
    "exponent",
    "fill",
    "fill-opacity",
    "fill-rule",
    "filter",
    "filterunits",
    "flood-color",
    "flood-opacity",
    "font-family",
    "font-size",
    "font-size-adjust",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-weight",
    "fx",
    "fy",
    "g1",
    "g2",
    "glyph-name",
    "glyphref",
    "gradientunits",
    "gradienttransform",
    "height",
    "href",
    "id",
    "image-rendering",
    "in",
    "in2",
    "intercept",
    "k",
    "k1",
    "k2",
    "k3",
    "k4",
    "kerning",
    "keypoints",
    "keysplines",
    "keytimes",
    "lang",
    "lengthadjust",
    "letter-spacing",
    "kernelmatrix",
    "kernelunitlength",
    "lighting-color",
    "local",
    "marker-end",
    "marker-mid",
    "marker-start",
    "markerheight",
    "markerunits",
    "markerwidth",
    "maskcontentunits",
    "maskunits",
    "max",
    "mask",
    "mask-type",
    "media",
    "method",
    "mode",
    "min",
    "name",
    "numoctaves",
    "offset",
    "operator",
    "opacity",
    "order",
    "orient",
    "orientation",
    "origin",
    "overflow",
    "paint-order",
    "path",
    "pathlength",
    "patterncontentunits",
    "patterntransform",
    "patternunits",
    "pointer-events",
    "points",
    "preservealpha",
    "preserveaspectratio",
    "primitiveunits",
    "r",
    "rx",
    "ry",
    "radius",
    "refx",
    "refy",
    "repeatcount",
    "repeatdur",
    "restart",
    "result",
    "rotate",
    "scale",
    "seed",
    "shape-rendering",
    "slope",
    "specularconstant",
    "specularexponent",
    "spreadmethod",
    "startoffset",
    "stddeviation",
    "stitchtiles",
    "stop-color",
    "stop-opacity",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke",
    "stroke-width",
    "style",
    "surfacescale",
    "systemlanguage",
    "tabindex",
    "tablevalues",
    "targetx",
    "targety",
    "transform",
    "transform-origin",
    "text-anchor",
    "text-decoration",
    "text-orientation",
    "text-rendering",
    "textlength",
    "type",
    "u1",
    "u2",
    "unicode",
    "values",
    "vector-effect",
    "viewbox",
    "visibility",
    "version",
    "vert-adv-y",
    "vert-origin-x",
    "vert-origin-y",
    "width",
    "word-spacing",
    "wrap",
    "writing-mode",
    "xchannelselector",
    "ychannelselector",
    "x",
    "x1",
    "x2",
    "xmlns",
    "y",
    "y1",
    "y2",
    "z",
    "zoomandpan",
    // xml
    "xlink:href",
    "xml:id",
    "xlink:title",
    "xml:space",
    "xmlns:xlink",
];

/// `DOMPurify` `DEFAULT_URI_SAFE_ATTRIBUTES`: names whose value is never URI-checked.
const URI_SAFE_ATTRS: &[&str] = &[
    "alt",
    "class",
    "for",
    "id",
    "label",
    "name",
    "pattern",
    "placeholder",
    "role",
    "summary",
    "title",
    "value",
    "style",
    "xmlns",
];

/// `DOMPurify` `ATTR_WHITESPACE`: stripped before a value is URI-checked.
fn attr_ws(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{20}' | '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'..='\u{2029}' | '\u{205f}' | '\u{3000}')
}

/// `DOMPurify's` `SAFE_FOR_XML` attribute probe:
/// `/((--!?|])>)|<\/(style|script|title|xmp|textarea|noscript|iframe|noembed|noframes)/i`.
fn breaks_xml(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if lower.contains("-->") || lower.contains("--!>") || lower.contains("]>") {
        return true;
    }
    [
        "style", "script", "title", "xmp", "textarea", "noscript", "iframe", "noembed", "noframes",
    ]
    .iter()
    .any(|t| lower.contains(&format!("</{t}")))
}

/// `DOMPurify` `IS_ALLOWED_URI`:
/// `/^(?:(?:(?:f|ht)tps?|mailto|tel|callto|sms|cid|xmpp|matrix):|[^a-z]|[a-z+.\-]+(?:[^a-z+.\-:]|$))/i`.
fn default_uri_allowed(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    let schemes = [
        "ftp:", "ftps:", "http:", "https:", "mailto:", "tel:", "callto:", "sms:", "cid:", "xmpp:",
        "matrix:",
    ];
    if schemes.iter().any(|s| lower.starts_with(s)) {
        return true;
    }
    let scheme_char = |c: &char| c.is_ascii_lowercase() || matches!(c, '+' | '.' | '-');
    let mut chars = lower.chars().peekable();
    match chars.peek() {
        None => false,
        Some(c) if !c.is_ascii_lowercase() => true,
        Some(_) => {
            let run = chars
                .by_ref()
                .take_while(|c| scheme_char(c) || *c == ':')
                .collect::<String>();
            // `[a-z+.\-]+` then a char outside `[a-z+.\-:]` or the end: fails only when the run hits a ':'.
            !run.contains(':')
        }
    }
}

/// The value as `DOMPurify` checks it: JS-trimmed (every attribute but `value`).
fn checked_value(name: &str, value: &str) -> String {
    if name == "value" {
        value.to_owned()
    } else {
        js_trim(value).to_owned()
    }
}

/// Would `DOMPurify` keep `href` on an `<a>` under `markdown.ts`'s `SANITIZE` config?
/// A dropped href leaves the link text as plain text, which is what the egui renderer shows.
#[must_use]
pub fn link_href_allowed(href: &str) -> bool {
    let v = checked_value("href", href);
    if breaks_xml(&v) {
        return false;
    }
    let stripped: String = v.chars().filter(|c| !attr_ws(*c)).collect();
    // `<a>` is not a DATA_URI_TAG, so `data:` gets no exception; an empty value is kept.
    default_uri_allowed(&stripped) || v.is_empty()
}

/// Would an element named `tag` survive `svg_sanitize.ts`? Case-insensitive, as `DOMPurify` lowercases.
#[must_use]
pub fn svg_tag_allowed(tag: &str) -> bool {
    let t = tag.to_ascii_lowercase();
    SVG_TAGS.contains(&t.as_str()) && !SVG_FORBID_TAGS.contains(&t.as_str())
}

/// Would attribute `name="value"` on an allowed `tag` survive `svg_sanitize.ts`?
///
/// Ports `_sanitizeAttributes` + `_isValidAttribute` for that config, except the DOM-clobbering check on
/// `id`/`name` (needs a live `document`; see PORTING.md).
#[must_use]
pub fn svg_attr_allowed(tag: &str, name: &str, value: &str) -> bool {
    let tag = tag.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let v = checked_value(&name, value);
    if breaks_xml(&v) || (name == "attributename" && v.contains("href")) {
        return false;
    }
    // FORBID_ATTR, then the SAFE_FOR_XML patch-linkage names.
    if name == "style" || name == "patchsrc" || (name == "for" && tag != "label" && tag != "output")
    {
        return false;
    }
    if is_data_attr(&name) || is_aria_attr(&name) {
        return true;
    }
    if !SVG_ATTRS.contains(&name.as_str()) {
        return false;
    }
    if URI_SAFE_ATTRS.contains(&name.as_str()) {
        return true;
    }
    // ALLOWED_URI_REGEXP /^#/ on the whitespace-stripped value. (The data: exception needs a DATA_URI_TAG;
    // the only SVG one, <image>, is forbidden.)
    v.chars().find(|c| !attr_ws(*c)) == Some('#') || v.is_empty()
}

/// `/^data-[\-\w.\u00B7-\uFFFF]+$/`
fn is_data_attr(name: &str) -> bool {
    name.strip_prefix("data-").is_some_and(|r| {
        !r.is_empty()
            && r.chars().all(|c| {
                c == '-'
                    || c == '_'
                    || c == '.'
                    || c.is_ascii_alphanumeric()
                    || ('\u{b7}'..='\u{ffff}').contains(&c)
            })
    })
}

/// `/^aria-[\-\w]+$/`
fn is_aria_attr(name: &str) -> bool {
    name.strip_prefix("aria-").is_some_and(|r| {
        !r.is_empty()
            && r.chars()
                .all(|c| c == '-' || c == '_' || c.is_ascii_alphanumeric())
    })
}

#[cfg(test)]
pub(super) const LISTS: (&[&str], &[&str]) = (SVG_TAGS, SVG_ATTRS);
