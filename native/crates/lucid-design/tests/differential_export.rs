// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The export modules equal the TypeScript output captured in `fixtures/export.json`
//! (regenerate with `bun native/crates/lucid-design/diff/gen_export.ts`).
#![expect(clippy::as_conversions, reason = "test sizes are small")]

#[expect(
    dead_code,
    reason = "shared reader; only chunks and inflate are used here"
)]
mod export_common;

use std::sync::LazyLock;

use export_common::{chunks, inflate};
use lucid_design::doc::validate_doc;
use lucid_design::export::{
    Delays, GifDither, GifOptions, GifPaletteMode, PngOptions, PsdOptions, ResizeRequest, SvgNode,
    SvgOptions, box_blur3, encode_animated_gif, encode_apng, encode_png_tiled, export_svg,
    parse_transform, plan_resize, quantize_rgba, resample_lanczos3, svg_nodes_to_shapes, unsharp,
    write_psd,
};
use lucid_design::types::RasterData;
use serde_json::Value;

static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("fixtures/export.json")).expect("fixture parses")
});

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    let l = v[key].as_array().expect("fixture list");
    assert!(!l.is_empty(), "no cases under {key}");
    l
}

fn num(v: &Value) -> f64 {
    v.as_f64().expect("fixture number")
}

fn size(v: &Value) -> u32 {
    u32::try_from(v.as_u64().expect("fixture integer")).expect("fixture size")
}

fn unhex(v: &Value) -> Vec<u8> {
    let s = v.as_str().expect("fixture hex").as_bytes();
    s.as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            let pair = std::str::from_utf8(p).expect("ascii");
            u8::from_str_radix(pair, 16).expect("hex pair")
        })
        .collect()
}

fn raster(v: &Value) -> RasterData {
    RasterData {
        width: size(&v["width"]),
        height: size(&v["height"]),
        rgba: unhex(&v["rgba"]),
    }
}

#[test]
#[expect(
    clippy::cast_possible_truncation,
    reason = "the fixture floats are f32 values written as JSON numbers"
)]
fn resample() {
    let f = &FIXTURE["resample"];
    for (i, c) in list(f, "resize").iter().enumerate() {
        let out = resample_lanczos3(&raster(&c["src"]), size(&c["w"]), size(&c["h"]));
        assert_eq!(out.expect("resize").rgba, unhex(&c["out"]), "resize {i}");
    }
    for (i, c) in list(f, "sharpen").iter().enumerate() {
        let out = unsharp(&raster(&c["src"]), num(&c["amount"]), num(&c["radius"]));
        assert_eq!(out.expect("unsharp").rgba, unhex(&c["out"]), "unsharp {i}");
    }
    for (i, c) in list(f, "blur").iter().enumerate() {
        let floats = |key| {
            list(c, key)
                .iter()
                .map(|v| num(v) as f32)
                .collect::<Vec<_>>()
        };
        let mut plane = floats("input");
        box_blur3(
            &mut plane,
            size(&c["w"]) as usize,
            size(&c["h"]) as usize,
            num(&c["radius"]),
        );
        assert_eq!(plane, floats("out"), "blur {i}");
    }
    for c in list(f, "plan") {
        let req = ResizeRequest {
            width: c[2].as_f64(),
            height: c[3].as_f64(),
            scale: c[4].as_f64(),
            keep_aspect: c[5].as_bool().expect("flag"),
        };
        let got = plan_resize(size(&c[0]), size(&c[1]), req);
        match c[6].as_str() {
            Some(error) => assert_eq!(got.map_err(|e| e.to_string()), Err(error.to_owned()), "{c}"),
            None => assert_eq!(got, Ok((size(&c[6][0]), size(&c[6][1]))), "{c}"),
        }
    }
}

/// Chunk types and data as `cases_png.ts` writes them.
fn parts(png: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut idat = Vec::new();
    for c in chunks(png) {
        if c.kind == "IDAT" {
            idat.extend(c.data);
            continue;
        }
        if !idat.is_empty() {
            out.push(("IDAT".to_owned(), inflate(&idat)));
            idat.clear();
        }
        let data = if c.kind == "fdAT" {
            [&c.data[..4], &inflate(&c.data[4..])].concat()
        } else {
            c.data
        };
        out.push((c.kind, data));
    }
    out
}

fn expected_parts(v: &Value) -> Vec<(String, Vec<u8>)> {
    list(v, "parts")
        .iter()
        .map(|p| (p[0].as_str().expect("type").to_owned(), unhex(&p[1])))
        .collect()
}

#[test]
fn png_and_apng() {
    let f = &FIXTURE["png"];
    for (i, c) in list(f, "png").iter().enumerate() {
        let src = raster(&c["src"]);
        let rb = src.width as usize * 4;
        let png = encode_png_tiled(
            src.width,
            src.height,
            |y0, rows| &src.rgba[y0 as usize * rb..(y0 + rows) as usize * rb],
            PngOptions {
                rows_per_strip: Some(size(&c["rowsPerStrip"])),
                ..PngOptions::default()
            },
        );
        assert_eq!(parts(&png.expect("png")), expected_parts(c), "png {i}");
    }
    for (i, c) in list(f, "apng").iter().enumerate() {
        let frames: Vec<RasterData> = list(c, "frames").iter().map(raster).collect();
        let delays: Vec<f64> = list(c, "delays").iter().map(num).collect();
        let png = encode_apng(&frames, Delays::PerFrame(&delays), num(&c["loop"]));
        assert_eq!(parts(&png.expect("apng")), expected_parts(c), "apng {i}");
    }
}

#[test]
fn gif() {
    let f = &FIXTURE["gif"];
    let frames = |name: &Value| -> Vec<RasterData> {
        list(&f["frames"], name.as_str().expect("set name"))
            .iter()
            .map(raster)
            .collect()
    };
    for c in list(f, "encodes") {
        let delays: Vec<f64> = list(c, "delays").iter().map(num).collect();
        let dither = match c["dither"].as_str() {
            Some("none") => GifDither::None,
            Some("bayer4") => GifDither::Bayer4,
            _ => GifDither::FloydSteinberg,
        };
        let palette = match c["palette"].as_str() {
            Some("global") => GifPaletteMode::Global,
            _ => GifPaletteMode::PerFrame,
        };
        let options = GifOptions {
            delays: Delays::PerFrame(&delays),
            loop_count: 2.0,
            dither,
            palette,
            transparent_below: None,
        };
        let gif = encode_animated_gif(&frames(&c["name"]), options).expect("gif");
        assert!(
            gif == unhex(&c["gif"]),
            "{} {dither:?} {palette:?}: bytes differ",
            c["name"]
        );
    }
    for c in list(f, "quantize") {
        let set = frames(&c["name"]);
        let pixels: Vec<&[u8]> = set.iter().map(|r| r.rgba.as_slice()).collect();
        let max = c["maxColors"].as_u64().expect("max");
        let q = quantize_rgba(
            &pixels,
            usize::try_from(max).expect("small"),
            num(&c["below"]),
        )
        .expect("quantize");
        let what = format!("{} {max}", c["name"]);
        assert_eq!(q.palette, unhex(&c["palette"]), "{what}");
        assert_eq!(
            u64::try_from(q.colors).expect("small"),
            c["colors"].as_u64().expect("colors"),
            "{what}"
        );
        assert_eq!(
            q.transparent_index.map(u64::from),
            c["transparent"].as_u64(),
            "{what}"
        );
        assert_eq!(Some(q.exact), c["exact"].as_bool(), "{what}");
    }
}

#[test]
fn psd() {
    let f = &FIXTURE["psd"];
    let doc = validate_doc(&f["doc"]).expect("doc");
    let composite = raster(&f["composite"]);
    let rasters: std::collections::BTreeMap<&str, RasterData> = f["rasters"]
        .as_object()
        .expect("rasters")
        .iter()
        .map(|(id, r)| (id.as_str(), raster(r)))
        .collect();
    for (psb, key) in [(false, "psd"), (true, "psb")] {
        let opts = PsdOptions {
            psb,
            composite: &composite,
        };
        let bytes = write_psd(&doc, |id| rasters.get(id), opts).expect("psd");
        assert!(bytes == unhex(&f[key]), "{key}: bytes differ");
    }
}

#[test]
fn svg_export() {
    let f = &FIXTURE["svg_export"];
    let doc = validate_doc(&f["doc"]).expect("doc");
    let href = f["href"].as_str().expect("href");
    for c in list(f, "out") {
        let opts = SvgOptions {
            animate: c["animate"].as_bool().expect("flag"),
            precision: c["precision"]
                .as_u64()
                .map(|p| u32::try_from(p).expect("small")),
            id_prefix: c["prefix"].as_str(),
        };
        let svg = export_svg(&doc, |_| Some(href.to_owned()), opts).expect("svg");
        assert_eq!(svg, c["svg"].as_str().expect("svg"));
    }
}

fn node(v: &Value) -> SvgNode {
    let text = |v: &Value| v.as_str().expect("text").to_owned();
    let mut n = SvgNode::default();
    n.tag = text(&v["tag"]);
    n.attrs = v["attrs"]
        .as_object()
        .expect("attrs")
        .iter()
        .map(|(k, v)| (k.clone(), text(v)))
        .collect();
    n.children = v["children"]
        .as_array()
        .expect("children")
        .iter()
        .map(node)
        .collect();
    n.text = v["text"].as_str().map(str::to_owned);
    n
}

/// Equal JSON, numbers to 1e-9 relative: trigonometry differs in the last place between V8 and libm.
fn assert_close(got: &Value, want: &Value, path: &str) {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().expect("number"), b.as_f64().expect("number"));
            assert!(
                (a - b).abs() <= 1e-9 * b.abs().max(1.0),
                "{path}: {a} != {b}"
            );
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}: length");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                assert_close(a, b, &format!("{path}[{i}]"));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            let keys = |m: &serde_json::Map<String, Value>| {
                let mut k: Vec<String> = m.keys().cloned().collect();
                k.sort();
                k
            };
            assert_eq!(keys(a), keys(b), "{path}: keys");
            for (k, a) in a {
                assert_close(a, &b[k], &format!("{path}.{k}"));
            }
        }
        _ => assert_eq!(got, want, "{path}"),
    }
}

#[test]
fn svg_import() {
    let f = &FIXTURE["svg_import"];
    for (i, c) in list(f, "imports").iter().enumerate() {
        let result = svg_nodes_to_shapes(&node(&c["tree"]));
        let got = serde_json::json!({ "shapes": result.shapes, "warnings": result.warnings });
        assert_close(&got, &c["result"], &format!("tree {i}"));
    }
    for c in list(f, "transforms") {
        let s = c[0].as_str().expect("transform");
        let got = serde_json::to_value(parse_transform(s)).expect("matrix");
        assert_close(&got, &c[1], s);
    }
}
