// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_image.test.ts`.
use std::collections::{BTreeMap, VecDeque};
use std::io;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_media::creator_image::*;
use lucid_media::imaging::{GifDelay, RgbaFrame};
use serde_json::{Value, json};

#[derive(Default)]
struct FakeIo {
    files: BTreeMap<String, Vec<u8>>,
    seq: i64,
    /// Which calls fail.
    broken: &'static [&'static str],
}

impl FakeIo {
    fn fail(&self, what: &str) -> io::Result<()> {
        if self.broken.contains(&what) {
            return Err(io::Error::other("disk full"));
        }
        Ok(())
    }
    fn ledger(&self) -> String {
        self.files
            .get(&artifact_ledger("/creator"))
            .map(|b| String::from_utf8(b.clone()).expect("utf8"))
            .unwrap_or_default()
    }
}

impl ArtifactIo for FakeIo {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.fail("bytes")?;
        self.files.insert(path.to_string(), bytes.to_vec());
        Ok(())
    }
    fn write_text(&mut self, path: &str, text: &str) -> io::Result<()> {
        self.fail("text")?;
        self.files
            .insert(path.to_string(), text.as_bytes().to_vec());
        Ok(())
    }
    fn append_line(&mut self, path: &str, line: &str) -> io::Result<()> {
        self.fail("append")?;
        let file = self.files.entry(path.to_string()).or_default();
        file.extend_from_slice(line.as_bytes());
        file.push(b'\n');
        Ok(())
    }
    fn read_text(&mut self, path: &str) -> String {
        self.files
            .get(path)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default()
    }
    fn now(&mut self) -> i64 {
        self.seq += 1;
        1_700_000_000_000 + self.seq * 1000
    }
    fn id(&mut self) -> String {
        self.seq += 1;
        format!("art{}", self.seq)
    }
}

#[expect(clippy::many_single_char_names, reason = "a size and a color")]
fn frame(w: u32, h: u32, r: u8, g: u8, b: u8) -> RgbaFrame {
    RgbaFrame {
        width: w,
        height: h,
        rgba: [r, g, b, 255].repeat(usize::try_from(w * h).expect("small")),
    }
}

fn wire(w: usize, h: usize) -> Value {
    json!({"width": w, "height": h, "rgbaB64": STANDARD.encode(vec![7_u8; w * h * 4])})
}

fn input<'a>(kind: ArtifactKind, bytes: &'a [u8], mime: &'a str) -> StoreArtifactInput<'a> {
    StoreArtifactInput {
        kind,
        bytes,
        mime,
        width: 1.0,
        height: 1.0,
        source: "x",
        ..StoreArtifactInput::default()
    }
}

/// Method, URL and headers of one request.
type Seen = (ComfyMethod, String, Vec<(String, String)>);

/// Answers each request from a script; a `None` answer is a dead server.
#[derive(Default)]
struct FakeComfy {
    answers: VecDeque<Option<ComfyResponse>>,
    /// The last answer, repeated once the script runs out.
    rest: Option<ComfyResponse>,
    seen: Vec<Seen>,
}

impl ComfyTransport for FakeComfy {
    fn send(&mut self, request: &ComfyRequest<'_>) -> io::Result<ComfyResponse> {
        self.seen.push((
            request.method,
            request.url.to_string(),
            request.headers.clone(),
        ));
        self.answers
            .pop_front()
            .unwrap_or_else(|| self.rest.clone())
            .ok_or_else(|| io::Error::from(io::ErrorKind::ConnectionRefused))
    }
}

#[expect(clippy::needless_pass_by_value, reason = "json! builds an owned value")]
fn reply(body: Value) -> ComfyResponse {
    ComfyResponse {
        status: 200,
        content_type: Some("application/json".to_string()),
        content_disposition: None,
        body: body.to_string().into_bytes(),
    }
}

fn always(body: Value) -> FakeComfy {
    FakeComfy {
        rest: Some(reply(body)),
        ..FakeComfy::default()
    }
}

/// A waiter whose sleep moves its own clock.
#[derive(Default)]
struct FakeWait {
    at: u64,
}

impl Waiter for FakeWait {
    fn now_ms(&mut self) -> u64 {
        self.at
    }
    fn sleep_ms(&mut self, ms: u64) {
        self.at += ms;
    }
}

fn object_info() -> Value {
    json!({
        "CheckpointLoaderSimple": {"input": {"required": {"ckpt_name": [["sdxl_base.safetensors", "flux1-dev.safetensors"], {}]}}},
        "UNETLoader": {"input": {"required": {"unet_name": [["wan_video.safetensors"], {}]}}},
        "KSampler": {"input": {"required": {"seed": ["INT", {"default": 0}]}}}
    })
}

fn template() -> Value {
    json!({
        "3": {"class_type": "KSampler", "inputs": {"seed": "{{seed}}", "steps": 20}},
        "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "{{model}}"}},
        "6": {"class_type": "CLIPTextEncode", "inputs": {"text": "a {{prompt}}, cinematic"}},
        "7": {"class_type": "CLIPTextEncode", "inputs": {"text": "{{negative}}"}},
        "10": {"class_type": "LoadImage", "inputs": {"image": "{{image:style}}"}}
    })
}

fn role(role: &str, filename: &str) -> CompositionInput {
    CompositionInput {
        role: role.to_string(),
        filename: filename.to_string(),
    }
}

fn prompt(text: &str) -> CompositionSpec {
    CompositionSpec {
        prompt: text.to_string(),
        ..CompositionSpec::default()
    }
}

#[test]
fn ts_creator_image_the_dropdown_is_a_live_probe_with_the_node_each_name_came_from() {
    let models = parse_object_info_models(&object_info());
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "sdxl_base.safetensors",
            "flux1-dev.safetensors",
            "wan_video.safetensors"
        ]
    );
    assert_eq!(models[0].kind, ModelKind::Checkpoint);
    assert_eq!(
        (models[2].kind, models[2].node),
        (ModelKind::Diffusion, "UNETLoader")
    );
}

#[test]
fn ts_creator_image_an_unknown_empty_or_renamed_shape_yields_no_models() {
    for raw in [
        json!(null),
        json!({}),
        json!({"CheckpointLoaderSimple": {"input": {"required": {}}}}),
        json!({"CheckpointLoaderSimple": {"input": {"required": {"ckpt_name": ["STRING", {}]}}}}),
    ] {
        assert_eq!(parse_object_info_models(&raw), [], "{raw}");
    }
}

#[test]
fn ts_creator_image_duplicates_collapse_and_non_strings_are_dropped() {
    let raw = json!({"CheckpointLoaderSimple": {"input": {"required": {"ckpt_name": [["a.safetensors", "a.safetensors", 7, "", "b.safetensors"], {}]}}}});
    let ids: Vec<String> = parse_object_info_models(&raw)
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["a.safetensors", "b.safetensors"]);
}

#[test]
fn ts_creator_image_a_whole_string_numeric_placeholder_stays_a_number() {
    let spec = CompositionSpec {
        model: Some("sdxl_base.safetensors".to_string()),
        seed: Some(42.0),
        inputs: vec![role("style", "ref.png")],
        ..prompt("neon alley")
    };
    let r = apply_workflow_template(&template(), &spec);
    let w = &r.workflow;
    assert_eq!(w["3"]["inputs"]["seed"], json!(42));
    assert_eq!(w["6"]["inputs"]["text"], json!("a neon alley, cinematic"));
    assert_eq!(
        w["4"]["inputs"]["ckpt_name"],
        json!("sdxl_base.safetensors")
    );
    assert_eq!(w["10"]["inputs"]["image"], json!("ref.png"));
    assert_eq!(r.unresolved, Vec::<String>::new());
    assert_eq!(r.substitutions, 5);
}

#[test]
fn ts_creator_image_an_unsatisfied_placeholder_is_reported() {
    let r = apply_workflow_template(&template(), &prompt("x"));
    for token in ["model", "seed", "image:style"] {
        assert!(
            r.unresolved.iter().any(|t| t == token),
            "{:?}",
            r.unresolved
        );
    }
}

#[test]
fn ts_creator_image_image_roles_bind_case_insensitively_and_by_name() {
    let spec = CompositionSpec {
        inputs: vec![role("style", "s.png"), role("BACKGROUND", "bg.png")],
        ..prompt("")
    };
    let r = apply_workflow_template(
        &json!({"a": "{{image:Style}}", "b": "{{image:background}}"}),
        &spec,
    );
    assert_eq!(r.workflow, json!({"a": "s.png", "b": "bg.png"}));
}

#[test]
fn ts_creator_image_nested_arrays_and_unrelated_values_are_preserved() {
    let template =
        json!({"links": [["4", 0], ["6", 0]], "steps": 20, "cfg": 7.5, "flag": true, "none": null});
    assert_eq!(
        apply_workflow_template(&template, &prompt("p")).workflow,
        template
    );
}

fn history() -> Value {
    json!({"abc-123": {"outputs": {"9": {"images": [
        {"filename": "ComfyUI_0001_.png", "subfolder": "", "type": "output"},
        {"filename": "b.png", "subfolder": "sub", "type": "temp"}
    ]}}}})
}

fn image_ref(filename: &str, subfolder: &str, folder_type: &str) -> ComfyImageRef {
    ComfyImageRef {
        filename: filename.to_string(),
        subfolder: subfolder.to_string(),
        folder_type: folder_type.to_string(),
    }
}

#[test]
fn ts_creator_image_outputs_are_extracted_from_the_prompts_own_entry() {
    let refs = parse_history_images(&history(), "abc-123");
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0], image_ref("ComfyUI_0001_.png", "", "output"));
    assert_eq!(refs[1].folder_type, "temp");
}

#[test]
fn ts_creator_image_a_pending_prompt_is_not_finished_and_junk_yields_nothing() {
    assert!(is_prompt_finished(&history(), "abc-123"));
    assert!(!is_prompt_finished(&history(), "not-queued"));
    assert_eq!(
        parse_history_images(
            &json!({"abc-123": {"outputs": {"9": {"images": [{"nope": 1}]}}}}),
            "abc-123"
        ),
        []
    );
    assert_eq!(parse_history_images(&json!(null), "x"), []);
}

#[test]
fn ts_creator_image_the_view_url_encodes_every_component() {
    let url = view_url(
        "http://127.0.0.1:8188/",
        &image_ref("a b&c.png", "s/1", "output"),
    );
    assert!(url.starts_with("http://127.0.0.1:8188/view?"), "{url}");
    assert!(url.contains("filename=a+b%26c.png"), "{url}");
    assert!(url.contains("subfolder=s%2F1"), "{url}");
}

#[test]
fn ts_creator_image_an_artifact_lands_with_a_sha256_its_provenance_and_sidecars() {
    let mut io = FakeIo::default();
    let stored = store_artifact(
        &mut io,
        "/creator",
        &StoreArtifactInput {
            width: 64.0,
            height: 64.0,
            source: "comfyui",
            prompt: Some("neon alley"),
            model: Some("sdxl_base.safetensors"),
            sidecars: &[("json", "{}")],
            ..input(
                ArtifactKind::Image,
                &[0x89, 0x50, 0x4E, 0x47, 1, 2, 3],
                "image/png",
            )
        },
    )
    .expect("stored");
    assert_eq!(stored.artifact.sha256.len(), 64);
    assert_eq!(stored.artifact.file.rsplit('.').next(), Some("png"));
    assert_eq!(stored.artifact.sidecars.len(), 1);
    assert!(stored.path.starts_with(&artifact_dir("/creator")));
    let folded = fold_artifacts(&io.ledger());
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].prompt, "neon alley");
}

#[test]
fn ts_creator_image_the_write_path_comes_from_a_generated_id() {
    let mut io = FakeIo::default();
    let stored = store_artifact(
        &mut io,
        "/creator",
        &StoreArtifactInput {
            source: "../../etc/passwd",
            ..input(ArtifactKind::Image, &[1], "image/png")
        },
    )
    .expect("stored");
    assert_eq!(
        stored.path,
        format!("{}/art1.png", artifact_dir("/creator"))
    );
    assert!(io.files.keys().all(|p| p.starts_with("/creator/")));
}

#[test]
fn ts_creator_image_a_non_image_mime_and_an_empty_payload_are_refused() {
    let mut io = FakeIo::default();
    assert!(
        store_artifact(
            &mut io,
            "/creator",
            &input(ArtifactKind::Image, &[1], "application/zip")
        )
        .is_err()
    );
    assert!(
        store_artifact(
            &mut io,
            "/creator",
            &input(ArtifactKind::Image, &[], "image/png")
        )
        .is_err()
    );
    assert_eq!(fold_artifacts(&io.ledger()), []);
}

#[test]
fn ts_creator_image_a_torn_ledger_line_costs_one_record() {
    let mut io = FakeIo::default();
    store_artifact(
        &mut io,
        "/creator",
        &input(ArtifactKind::Gif, &[1, 2], "image/gif"),
    )
    .expect("stored");
    let mut torn = io.ledger();
    torn.push_str("{\"id\":\"x\",\"fil\n");
    assert_eq!(fold_artifacts(&torn).len(), 1);
}

#[test]
fn ts_creator_image_a_well_formed_batch_decodes() {
    let frames = decode_wire_frames(&json!([wire(2, 2), wire(2, 2)])).expect("frames");
    assert_eq!(frames[0].rgba.len(), 16);
}

#[test]
fn ts_creator_image_a_byte_count_mismatch_refuses_the_whole_request_naming_the_frame() {
    let bad = json!({"width": 4, "height": 4, "rgbaB64": STANDARD.encode([0_u8; 8])});
    let error = decode_wire_frames(&json!([wire(4, 4), bad])).expect_err("mismatch");
    assert!(error.contains("Frame 2"), "{error}");
}

#[test]
fn ts_creator_image_empty_oversize_too_many_and_non_base64_are_refused() {
    assert!(decode_wire_frames(&json!([])).is_err());
    assert!(decode_wire_frames(&json!([{"width": 4096, "height": 4, "rgbaB64": ""}])).is_err());
    assert!(decode_wire_frames(&Value::Array(vec![wire(1, 1); MAX_WIRE_FRAMES + 1])).is_err());
    assert!(
        decode_wire_frames(&json!([{"width": 1, "height": 1, "rgbaB64": "not base64!!"}])).is_err()
    );
}

#[test]
fn ts_creator_image_a_png_data_url_must_actually_be_a_png() {
    let url =
        |mime: &str, bytes: &[u8]| json!(format!("data:{mime};base64,{}", STANDARD.encode(bytes)));
    assert!(decode_png_data_url(&url("image/png", &[0x89, 0x50, 0x4E, 0x47, 0, 1])).is_ok());
    assert!(decode_png_data_url(&url("image/png", b"not a png")).is_err());
    assert!(decode_png_data_url(&json!("data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=")).is_err());
    assert!(decode_png_data_url(&json!("http://example.com/x.png")).is_err());
}

#[test]
fn ts_creator_image_a_reachable_server_yields_its_models_and_the_token_rides_a_header() {
    let mut server = always(
        json!({"CheckpointLoaderSimple": {"input": {"required": {"ckpt_name": [["sdxl.safetensors"], {}]}}}}),
    );
    let client = ComfyClient::new("http://127.0.0.1:8188/", "t0ken", None);
    let r = client.probe_models(&mut server);
    assert!(r.ok);
    assert_eq!(
        r.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["sdxl.safetensors"]
    );
    let (_, url, headers) = &server.seen[0];
    assert_eq!(url, "http://127.0.0.1:8188/object_info");
    assert_eq!(
        headers,
        &[("authorization".to_string(), "Bearer t0ken".to_string())]
    );
    assert!(!url.contains("t0ken"));
}

#[test]
fn ts_creator_image_an_unreachable_server_is_a_reason_and_yields_no_models() {
    let r =
        ComfyClient::new("http://127.0.0.1:1", "", None).probe_models(&mut FakeComfy::default());
    assert!(!r.ok);
    assert_eq!(r.models, []);
    assert!(r.note.contains("Could not reach ComfyUI"), "{}", r.note);
}

#[test]
fn ts_creator_image_a_rejected_workflow_surfaces_the_refusal() {
    let mut server = always(json!({"node_errors": {"3": "bad input"}}));
    let error = ComfyClient::new("http://x", "", None)
        .submit(&mut server, &json!({}), "")
        .expect_err("rejected");
    assert!(error.contains("rejected the workflow"), "{error}");
}

fn quick() -> WaitLimits {
    WaitLimits {
        poll_ms: Some(250.0),
        max_wait_ms: Some(250.0),
    }
}

#[test]
fn ts_creator_image_waiting_stops_at_the_deadline_and_a_finished_prompt_returns_images() {
    let client = ComfyClient::new("http://x", "", None);
    let mut pending = always(json!({}));
    let error = client
        .wait_for_images(&mut pending, "p1", quick(), &mut FakeWait::default())
        .expect_err("timeout");
    assert!(error.contains("did not finish"), "{error}");
    assert_ne!(pending.seen.len(), 0);
    let mut done = always(
        json!({"p1": {"outputs": {"9": {"images": [{"filename": "a.png", "subfolder": "", "type": "output"}]}}}}),
    );
    let limits = WaitLimits {
        max_wait_ms: Some(1000.0),
        ..quick()
    };
    let refs = client
        .wait_for_images(&mut done, "p1", limits, &mut FakeWait::default())
        .expect("finished");
    assert_eq!(refs[0].filename, "a.png");
}

#[test]
fn ts_creator_image_a_finished_prompt_with_no_image_output_says_so() {
    let mut server = always(json!({"p1": {"outputs": {}}}));
    let error = ComfyClient::new("http://x", "", None)
        .wait_for_images(&mut server, "p1", quick(), &mut FakeWait::default())
        .expect_err("no image");
    assert!(error.contains("no image output"), "{error}");
}

#[test]
fn ts_creator_image_a_sprite_sheet_writes_a_png_plus_its_manifest_and_css() {
    let mut io = FakeIo::default();
    let frames = [
        frame(4, 4, 255, 0, 0),
        frame(4, 4, 0, 255, 0),
        frame(4, 4, 0, 0, 255),
    ];
    let options = SheetOptions {
        name: Some("run cycle".to_string()),
        columns: Some(3.0),
        duration_ms: Some(300.0),
    };
    let r = build_sprite_sheet(&mut io, "/creator", &frames, &options).expect("sheet");
    assert_eq!(r.artifact.kind, "sheet");
    assert_eq!((r.artifact.width, r.artifact.height), (12.0, 4.0));
    assert!(r.css.contains(".run-cycle"));
    assert!(r.manifest.contains("\"count\": 3"));
    assert!(
        r.artifact
            .sidecars
            .iter()
            .any(|s| s.rsplit('.').next() == Some("json"))
    );
    assert_eq!(io.files[&r.path][1], 0x50);
}

#[test]
fn ts_creator_image_a_gif_is_written_with_the_header_and_stored_as_image_gif() {
    let mut io = FakeIo::default();
    let frames = [frame(4, 4, 10, 20, 30), frame(4, 4, 200, 10, 10)];
    let r = build_gif(&mut io, "/creator", &frames, GifDelay::All(120.0), 0.0).expect("gif");
    assert_eq!(r.artifact.mime, "image/gif");
    assert!(io.files[&r.path].starts_with(b"GIF89a"));
}

#[test]
fn ts_creator_image_mismatched_frames_are_refused_and_nothing_is_stored() {
    let mut io = FakeIo::default();
    let frames = [frame(4, 4, 1, 1, 1), frame(5, 4, 1, 1, 1)];
    let error =
        build_gif(&mut io, "/creator", &frames, GifDelay::All(100.0), 0.0).expect_err("sizes");
    assert!(error.contains("share one size"), "{error}");
    assert_eq!(fold_artifacts(&io.ledger()), []);
}

#[test]
fn char_creator_image_a_failed_write_refuses_and_a_missing_sidecar_does_not() {
    let png = input(ArtifactKind::Image, &[1], "image/png");
    let mut io = FakeIo {
        broken: &["bytes"],
        ..FakeIo::default()
    };
    assert_eq!(
        store_artifact(&mut io, "/c", &png).expect_err("write"),
        "Could not write that artifact."
    );
    let mut io = FakeIo {
        broken: &["append"],
        ..FakeIo::default()
    };
    assert_eq!(
        store_artifact(&mut io, "/c", &png).expect_err("ledger"),
        "Could not record that artifact in the ledger."
    );
    let mut io = FakeIo {
        broken: &["text"],
        ..FakeIo::default()
    };
    let stored = store_artifact(
        &mut io,
        "/c",
        &StoreArtifactInput {
            sidecars: &[("css", "a{}")],
            ..png
        },
    )
    .expect("stored");
    assert_eq!(stored.artifact.sidecars, Vec::<String>::new());
    let psb = StoreArtifactInput {
        ext: Some("psb"),
        ..input(ArtifactKind::Image, &[1], "image/png")
    };
    assert_eq!(
        store_artifact(&mut io, "/c", &psb).expect_err("ext"),
        ".psb is not an extension LUCID stores for image/png."
    );
}

#[test]
fn char_creator_image_upload_fetch_and_output_waits() {
    let client = ComfyClient::new("http://h:8188//", "", Some(10.0));
    let mut server = FakeComfy {
        answers: VecDeque::from([
            Some(reply(json!({"name": "stored.png"}))),
            Some(ComfyResponse {
                status: 200,
                content_type: Some("video/webm; codecs=vp9".to_string()),
                content_disposition: None,
                body: vec![1, 2],
            }),
            Some(ComfyResponse {
                status: 404,
                content_type: None,
                content_disposition: None,
                body: Vec::new(),
            }),
            None,
            Some(reply(
                json!({"a/b": {"outputs": {"9": {"images": [{"filename": "a.png"}]}}}}),
            )),
        ]),
        ..FakeComfy::default()
    };
    assert_eq!(
        client
            .upload_image(&mut server, "in.png", &[1], "image/png")
            .expect("upload"),
        "stored.png"
    );
    let got = client
        .fetch_image(&mut server, &image_ref("v.webm", "", "output"))
        .expect("fetch");
    assert_eq!(
        (got.mime.as_str(), got.bytes.as_slice()),
        ("video/webm", [1, 2].as_slice())
    );
    let refused = client.fetch_image(&mut server, &image_ref("v.webm", "", "output"));
    assert_eq!(
        refused.expect_err("404"),
        "reading the image failed with 404"
    );
    assert_eq!(
        client
            .upload_image(&mut server, "in.png", &[1], "image/png")
            .expect_err("dead"),
        "the upload did not complete"
    );
    let error = client
        .wait_for_outputs(
            &mut server,
            "a/b",
            Some(lucid_media::comfy_stream::MediaKind::Video),
            quick(),
            &mut FakeWait::default(),
        )
        .expect_err("stills only");
    assert_eq!(
        error,
        "that workflow finished but produced no video output: it produced image instead"
    );
    assert_eq!(server.seen[4].1, "http://h:8188/history/a%2Fb");
    assert_eq!(server.seen[0].0, ComfyMethod::Post);
}

#[test]
fn char_creator_image_only_a_plain_http_address_is_contacted() {
    for base in ["http://user:hunter2@h:8188", "file:///srv/x", "h:8188"] {
        let mut server = always(object_info());
        let r = ComfyClient::new(base, "tok", None).probe_models(&mut server);
        assert!(!r.ok, "{base}");
        assert_eq!(server.seen.len(), 0, "{base}");
        assert!(!r.note.contains("hunter2"), "{}", r.note);
    }
    let shown = format!(
        "{:?}",
        ComfyClient::new("http://user:hunter2@h", "s3cret", None)
    );
    assert!(
        !shown.contains("hunter2") && !shown.contains("s3cret"),
        "{shown}"
    );
}

#[test]
fn char_creator_image_half_an_emoji_does_not_hide_a_reply_or_a_ledger_row() {
    let mut info = object_info();
    info["CheckpointLoaderSimple"]["input"]["required"]["ckpt_name"] =
        json!([["a.safetensors", "cafHALF.safetensors"]]);
    let mut server = always(info.clone());
    server.rest = server.rest.map(|mut r| {
        r.body = info.to_string().replace("HALF", "\\udce9").into_bytes();
        r
    });
    let probe = ComfyClient::new("http://h", "", None).probe_models(&mut server);
    assert!(probe.ok, "{}", probe.note);
    assert!(
        probe
            .models
            .iter()
            .any(|m| m.id == "caf\u{fffd}.safetensors")
    );

    let done = br#"{"p":{"outputs":{"1":{"text":["\udce9"]},"2":{"images":[{"filename":"a.png","subfolder":"","type":"output"}]}}}}"#;
    let mut server = always(json!({}));
    server.rest = server.rest.map(|mut r| {
        r.body = done.to_vec();
        r
    });
    let found = ComfyClient::new("http://h", "", None).wait_for_images(
        &mut server,
        "p",
        WaitLimits::default(),
        &mut FakeWait::default(),
    );
    assert_eq!(found.expect("images")[0].filename, "a.png");
    assert_eq!(server.seen.len(), 1);

    let mut io = FakeIo::default();
    io.files.insert(
        artifact_ledger("/creator"),
        br#"{"id":"a1","file":"a1.png","kind":"image","prompt":"cat \ud83d"}"#.to_vec(),
    );
    let rows = fold_artifacts(&io.ledger());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].prompt, "cat \u{fffd}");
}

#[test]
fn char_creator_image_a_history_that_cannot_be_held_stops_the_wait() {
    let deep = format!("{}{}", "[".repeat(130), "]".repeat(130));
    for body in [
        format!(r#"{{"p":{{"x":{deep}}}}}"#),
        r#"{"p":{"x":1e999}}"#.to_string(),
    ] {
        let mut server = always(json!({}));
        server.rest = server.rest.map(|mut r| {
            r.body = body.clone().into_bytes();
            r
        });
        let got = ComfyClient::new("http://h", "", None).wait_for_images(
            &mut server,
            "p",
            WaitLimits::default(),
            &mut FakeWait::default(),
        );
        assert_eq!(
            got,
            Err("that server sent a reply that cannot be read".to_string())
        );
        assert_eq!(server.seen.len(), 1);
    }
}

#[test]
fn char_creator_image_an_address_without_a_scheme_is_not_repeated() {
    for base in ["admin:hunter2@10.0.0.5:8188", "ftp://admin:hunter2@h"] {
        let mut server = always(object_info());
        let r = ComfyClient::new(base, "tok", None).probe_models(&mut server);
        assert!(!r.ok, "{base}");
        assert_eq!(server.seen.len(), 0, "{base}");
        assert!(!r.note.contains("hunter2"), "{}", r.note);
    }
}

#[test]
fn char_creator_image_a_prompt_id_that_names_no_prompt_is_refused() {
    for id in ["", ".", ".."] {
        let mut server = always(json!({"prompt_id": id}));
        let submitted = ComfyClient::new("http://x", "", None).submit(&mut server, &json!({}), "");
        assert!(submitted.is_err(), "{id:?}: {submitted:?}");
    }
}
