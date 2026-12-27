// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_image, imaging and parseHistoryOutputs (see tests/differential.rs).
#![expect(
    clippy::missing_assert_message,
    reason = "each assert compares one named field of the fixture"
)]
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Read};

use flate2::read::ZlibDecoder;
use lucid_media::comfy_stream::parse_history_outputs;
use lucid_media::creator_image::*;
use lucid_media::imaging::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_image"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").expect("writing to a String cannot fail");
        out
    })
}

fn text(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

fn spec(v: &Value) -> CompositionSpec {
    CompositionSpec {
        prompt: text(&v["prompt"]),
        negative: v["negative"].as_str().map(str::to_string),
        model: v["model"].as_str().map(str::to_string),
        seed: v["seed"].as_f64(),
        width: v["width"].as_f64(),
        height: v["height"].as_f64(),
        inputs: v["inputs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| CompositionInput {
                role: text(&i["role"]),
                filename: text(&i["filename"]),
            })
            .collect(),
    }
}

#[derive(Default)]
struct Io {
    files: BTreeMap<String, String>,
    n: i64,
}

impl ArtifactIo for Io {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.files.insert(path.to_string(), hex(bytes));
        Ok(())
    }
    fn write_text(&mut self, path: &str, text: &str) -> io::Result<()> {
        self.files.insert(path.to_string(), text.to_string());
        Ok(())
    }
    fn append_line(&mut self, path: &str, line: &str) -> io::Result<()> {
        let file = self.files.entry(path.to_string()).or_default();
        file.push_str(line);
        file.push('\n');
        Ok(())
    }
    fn read_text(&mut self, path: &str) -> String {
        self.files.get(path).cloned().unwrap_or_default()
    }
    fn now(&mut self) -> i64 {
        self.n += 1;
        1000 + self.n
    }
    fn id(&mut self) -> String {
        self.n += 1;
        format!("id{}", self.n)
    }
}

fn frames(v: &Value) -> Vec<RgbaFrame> {
    decode_wire_frames(v).expect("frames")
}

fn check_encoders(fixture: &Value) {
    for c in cases(fixture, "encoded") {
        let (input, want) = (&c["in"], &c["out"]);
        let frames = frames(&input["frames"]);
        let max_colors = input["maxColors"]
            .as_u64()
            .map_or(256, |n| usize::try_from(n).expect("small"));
        let q = quantize(&frames, max_colors, 128).expect("quantized");
        let got = json!({
            "palette": hex(&q.palette), "colors": q.colors,
            "indices": q.indices.iter().map(|i| hex(i)).collect::<Vec<_>>(),
            "transparentIndex": q.transparent_index, "exact": q.exact,
        });
        assert_eq!(got, want["quantized"]);
        let delay = match &input["delayMs"] {
            Value::Array(each) => {
                GifDelay::PerFrame(each.iter().filter_map(Value::as_f64).collect())
            }
            one => GifDelay::All(one.as_f64().unwrap_or(100.0)),
        };
        let options = GifOptions {
            delay,
            loop_count: input["loop"].as_f64().unwrap_or(0.0),
            max_colors,
        };
        assert_eq!(
            hex(&encode_gif(&frames, &options).expect("gif")),
            want["gif"]
        );
        let (sheet, layout) =
            compose_sprite_sheet(&frames, input["columns"].as_f64()).expect("sheet");
        assert_eq!(serde_json::to_value(&layout).expect("json"), want["layout"]);
        // zlib and miniz compress differently, so the PNG is compared by its scanlines.
        let png = encode_png(&sheet).expect("png");
        let len = u32::from_be_bytes(png[33..37].try_into().expect("length"));
        let mut raw = Vec::new();
        ZlibDecoder::new(&png[41..41 + usize::try_from(len).expect("small")])
            .read_to_end(&mut raw)
            .expect("inflate");
        assert_eq!(hex(&raw), want["scanlines"]);
        assert_eq!(sprite_css("é x😀", &layout, 1234.5), text(&want["css"]));
        assert_eq!(
            sheet_manifest("n\"\u{1}", &layout, 1000.0),
            text(&want["manifest"])
        );
    }
}

fn check_builds(fixture: &Value) {
    for c in cases(fixture, "builds") {
        let input = &c["in"];
        let frames = frames(&input["frames"]);
        let options = SheetOptions {
            name: input["name"].as_str().map(str::to_string),
            columns: input["columns"].as_f64(),
            duration_ms: input["durationMs"].as_f64(),
        };
        let sheet =
            build_sprite_sheet(&mut Io::default(), "/c//", &frames, &options).expect("sheet");
        let mut got = serde_json::to_value(sheet).expect("json");
        let artifact = got["artifact"].as_object_mut().expect("artifact");
        // Both follow the PNG's compressed bytes.
        artifact.shift_remove("sha256");
        artifact.shift_remove("bytes");
        assert_eq!(got, c["out"]["sheet"], "{}", input["name"]);
        let gif =
            build_gif(&mut Io::default(), "/c", &frames, GifDelay::All(100.0), 0.0).expect("gif");
        let mut got = serde_json::to_value(gif).expect("json");
        got["ok"] = json!(true);
        assert_eq!(got, c["out"]["gif"], "{}", input["name"]);
    }
}

fn check_store(fixture: &Value) {
    for c in cases(fixture, "storeArtifact") {
        let s = &c["in"];
        let bytes: Vec<u8> = serde_json::from_value(s["bytes"].clone()).expect("bytes");
        let sidecars: Vec<(&str, &str)> = s["sidecars"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.as_str(), v.as_str().expect("text")))
            .collect();
        let kind = [
            ArtifactKind::Image,
            ArtifactKind::Vector,
            ArtifactKind::Model3d,
            ArtifactKind::Design,
        ]
        .into_iter()
        .find(|k| s["kind"] == k.as_str())
        .expect("kind");
        let input = StoreArtifactInput {
            kind,
            bytes: &bytes,
            mime: s["mime"].as_str().expect("mime"),
            width: s["width"].as_f64().expect("width"),
            height: s["height"].as_f64().expect("height"),
            source: s["source"].as_str().expect("source"),
            prompt: s["prompt"].as_str(),
            model: s["model"].as_str(),
            sidecars: &sidecars,
            ext: s["ext"].as_str(),
        };
        let mut io = Io::default();
        let result = match store_artifact(&mut io, "/c", &input) {
            Ok(stored) => {
                let mut v = serde_json::to_value(stored).expect("json");
                v["ok"] = json!(true);
                v
            }
            Err(error) => json!({"ok": false, "error": error}),
        };
        assert_eq!(
            json!({"result": result, "files": io.files}),
            c["out"],
            "{s}"
        );
    }
}

#[derive(Default)]
struct Recorder(Vec<Value>);

impl ComfyTransport for Recorder {
    fn send(&mut self, request: &ComfyRequest<'_>) -> io::Result<ComfyResponse> {
        let body = match request.body {
            ComfyBody::Json(text) => json!(text),
            _ => Value::Null,
        };
        let headers: serde_json::Map<String, Value> = request
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        self.0
            .push(json!({"url": request.url, "body": body, "headers": headers}));
        Ok(ComfyResponse {
            status: 200,
            content_type: None,
            content_disposition: None,
            body: r#"{"prompt_id":"p","a b/é?#%'":{}}"#.as_bytes().to_vec(),
        })
    }
}

fn check_requests(fixture: &Value) {
    let client = ComfyClient::new("http://h:8188/base//", "t", None);
    let mut seen = Recorder::default();
    let workflow = json!({"10": {"cfg": 7, "seed": 3, "t": "é\u{2028}"}, "9": []});
    client.submit(&mut seen, &workflow, "c").expect("submit");
    client.submit(&mut seen, &json!(1.5), "").expect("submit");
    client
        .wait_for_images(
            &mut seen,
            "a b/é?#%'",
            WaitLimits::default(),
            &mut SystemWaiter::default(),
        )
        .expect_err("no image");
    let image = ComfyImageRef {
        filename: "a b&c=d+e.png".to_string(),
        subfolder: "s/1 é*-._~!'()".to_string(),
        folder_type: "output".to_string(),
    };
    client.fetch_image(&mut seen, &image).expect("fetch");
    // TS builds the workflow object in JS order, "9" before "10".
    let want = cases(fixture, "requests")[0]["out"]
        .as_array()
        .expect("requests");
    assert_eq!(seen.0.len(), want.len());
    for (got, want) in seen.0.iter().zip(want) {
        assert_eq!(got["url"], want["url"]);
        assert_eq!(got["headers"], want["headers"]);
        let parsed = |v: &Value| {
            v["body"]
                .as_str()
                .map(|b| serde_json::from_str::<Value>(b).expect("body"))
        };
        assert_eq!(parsed(got), parsed(want));
    }
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "parseObjectInfoModels") {
        let got = serde_json::to_value(parse_object_info_models(&c["in"])).expect("json");
        assert_eq!(got, c["out"], "{}", c["in"]);
    }
    for c in cases(fixture, "applyWorkflowTemplate") {
        let got = apply_workflow_template(&c["in"]["template"], &spec(&c["in"]["spec"]));
        let got = serde_json::to_value(got).expect("json");
        assert_eq!(got.to_string(), c["out"].to_string(), "{}", c["in"]);
    }
    for c in cases(fixture, "parseHistory") {
        let got = json!({
            "images": parse_history_images(&c["in"], "p"),
            "outputs": parse_history_outputs(&c["in"], "p"),
        });
        assert_eq!(got, c["out"], "{}", c["in"]);
    }
    for c in cases(fixture, "viewUrl") {
        let image = ComfyImageRef {
            filename: text(&c["in"]["filename"]),
            subfolder: text(&c["in"]["subfolder"]),
            folder_type: text(&c["in"]["type"]),
        };
        assert_eq!(view_url("http://h//", &image), text(&c["out"]));
    }
    for c in cases(fixture, "foldArtifacts") {
        let got: Vec<Value> = fold_artifacts(c["in"].as_str().expect("text"))
            .into_iter()
            .map(|a| json!({"id": a.id, "file": a.file, "createdAt": a.created_at, "sidecars": a.sidecars}))
            .collect();
        let want = c["out"].as_array().expect("rows");
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(
                (&g["id"], &g["file"], &g["sidecars"]),
                (&w["id"], &w["file"], &w["sidecars"])
            );
            assert_eq!(g["createdAt"].as_f64(), w["createdAt"].as_f64());
        }
    }
    check_store(fixture);
    for c in cases(fixture, "decodeWireFrames") {
        let got = match decode_wire_frames(&c["in"]) {
            Ok(frames) => json!({"frames": frames.iter()
                .map(|f| json!({"width": f.width, "height": f.height, "rgba": hex(&f.rgba)}))
                .collect::<Vec<_>>()}),
            Err(error) => json!({"error": error}),
        };
        assert_eq!(got, c["out"], "{}", c["in"]);
    }
    for c in cases(fixture, "decodePngDataUrl") {
        let got = match decode_png_data_url(&c["in"]) {
            Ok(url) => json!({"mime": url.mime, "bytes": hex(&url.bytes)}),
            Err(error) => json!({"error": error}),
        };
        assert_eq!(got, c["out"], "{}", c["in"]);
    }
    check_encoders(fixture);
    check_builds(fixture);
    check_requests(fixture);
}
