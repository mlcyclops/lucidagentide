// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from the `parseHistoryOutputs` cases of `harness/creator/comfy_stream.test.ts`.
use lucid_media::comfy_stream::*;
use serde_json::{Value, json};

#[expect(clippy::needless_pass_by_value, reason = "json! builds an owned value")]
fn history(outputs: Value) -> Value {
    json!({"p1": {"outputs": outputs}})
}

fn refs(outputs: Value) -> Vec<ComfyOutputRef> {
    parse_history_outputs(&history(outputs), "p1")
}

fn kinds(refs: &[ComfyOutputRef]) -> Vec<MediaKind> {
    refs.iter().map(|r| r.kind).collect()
}

fn mimes(refs: &[ComfyOutputRef]) -> Vec<&str> {
    refs.iter().map(|r| r.mime).collect()
}

fn names(refs: &[ComfyOutputRef]) -> Vec<&str> {
    refs.iter().map(|r| r.filename.as_str()).collect()
}

#[test]
fn ts_comfy_stream_a_still_under_images_is_kind_image() {
    let got = refs(
        json!({"9": {"images": [{"filename": "ComfyUI_00001_.png", "subfolder": "", "type": "output"}]}}),
    );
    assert_eq!(
        serde_json::to_value(got).expect("json"),
        json!([{"filename": "ComfyUI_00001_.png", "subfolder": "", "type": "output", "key": "images", "kind": "image", "mime": "image/png"}])
    );
}

#[test]
fn ts_comfy_stream_a_missing_subfolder_or_type_falls_back() {
    let got = refs(json!({"9": {"images": [{"filename": "a.jpg"}]}}));
    assert_eq!(
        (
            got[0].subfolder.as_str(),
            got[0].folder_type.as_str(),
            got[0].mime
        ),
        ("", "output", "image/jpeg")
    );
}

#[test]
fn ts_comfy_stream_the_gifs_and_animated_keys_yield_video() {
    let got = refs(
        json!({"10": {"gifs": [{"filename": "loop.gif", "subfolder": "vid", "type": "output"}]}, "11": {"animated": [{"filename": "anim.webp"}]}}),
    );
    assert_eq!(kinds(&got), [MediaKind::Video, MediaKind::Video]);
    assert_eq!(mimes(&got), ["image/gif", "image/webp"]);
}

#[test]
fn ts_comfy_stream_an_animated_png_is_video() {
    let got = refs(json!({"12": {"animated": [{"filename": "walk.png"}]}}));
    assert_eq!((got[0].kind, got[0].mime), (MediaKind::Video, "image/png"));
}

#[test]
fn ts_comfy_stream_an_animated_flag_beside_images_promotes_them_to_video() {
    let got =
        refs(json!({"12": {"images": [{"filename": "walk_00001_.webp"}], "animated": [true]}}));
    assert_eq!(
        (got[0].kind, got[0].key, got[0].mime),
        (MediaKind::Video, "images", "image/webp")
    );
}

#[test]
fn ts_comfy_stream_a_false_animated_flag_leaves_images() {
    let got = refs(json!({"12": {"images": [{"filename": "still.png"}], "animated": [false]}}));
    assert_eq!(got[0].kind, MediaKind::Image);
}

#[test]
fn ts_comfy_stream_videos_keep_the_extensions_mime() {
    let got =
        refs(json!({"13": {"videos": [{"filename": "clip.webm"}, {"filename": "clip.mp4"}]}}));
    assert_eq!(mimes(&got), ["video/webm", "video/mp4"]);
    assert_eq!(kinds(&got), [MediaKind::Video, MediaKind::Video]);
}

#[test]
fn ts_comfy_stream_a_glb_under_images_is_reported_by_extension() {
    let got = refs(json!({"14": {"images": [{"filename": "mesh.glb"}]}}));
    assert_eq!(
        (got[0].kind, got[0].mime, got[0].key),
        (MediaKind::Model3d, "model/gltf-binary", "images")
    );
}

#[test]
fn ts_comfy_stream_the_model_keys_carry_3d_files() {
    let got = refs(
        json!({"15": {"model_file": [{"filename": "scene.glb"}]}, "16": {"3d": [{"filename": "scene.gltf"}]}, "17": {"glb": [{"filename": "scene.glb", "subfolder": "3d"}]}}),
    );
    assert_eq!(kinds(&got), [MediaKind::Model3d; 3]);
    assert_eq!(
        mimes(&got),
        ["model/gltf-binary", "model/gltf+json", "model/gltf-binary"]
    );
}

#[test]
fn ts_comfy_stream_a_jpeg_under_videos_stays_an_image() {
    let got = refs(json!({"18": {"videos": [{"filename": "thumb.jpeg"}]}}));
    assert_eq!((got[0].kind, got[0].mime), (MediaKind::Image, "image/jpeg"));
}

#[test]
fn ts_comfy_stream_an_unnamed_format_leaves_the_mime_empty() {
    let got = refs(
        json!({"19": {"model_file": [{"filename": "mesh.obj"}]}, "20": {"images": [{"filename": "noextension"}]}}),
    );
    assert_eq!(mimes(&got), ["", ""]);
    assert_eq!(kinds(&got), [MediaKind::Model3d, MediaKind::Image]);
}

#[test]
fn ts_comfy_stream_an_extension_is_read_case_insensitively() {
    assert_eq!(
        mimes(&refs(
            json!({"21": {"images": [{"filename": "SHOUT.PNG"}]}})
        )),
        ["image/png"]
    );
}

#[test]
fn ts_comfy_stream_an_entry_with_no_usable_filename_is_dropped() {
    let got = refs(
        json!({"9": {"images": [{"subfolder": "x"}, {"filename": ""}, {"filename": "   "}, {"filename": 5}, null, "nope"]}}),
    );
    assert_eq!(got, []);
}

#[test]
fn ts_comfy_stream_a_parent_directory_segment_is_dropped() {
    let got = refs(
        json!({"9": {"images": [{"filename": "../../../etc/passwd.png"}, {"filename": "ok.png", "subfolder": "../.."}]}}),
    );
    assert_eq!(got, []);
}

#[test]
fn ts_comfy_stream_a_control_character_is_dropped() {
    let got =
        refs(json!({"9": {"images": [{"filename": "bad\u{0}.png"}, {"filename": "line\n.png"}]}}));
    assert_eq!(got, []);
}

#[test]
fn ts_comfy_stream_a_filename_past_the_length_cap_is_dropped() {
    let long = format!("{}.png", "a".repeat(260));
    assert_eq!(refs(json!({"9": {"images": [{"filename": long}]}})), []);
}

#[test]
fn ts_comfy_stream_both_history_shapes_parse() {
    let outputs = json!({"9": {"images": [{"filename": "a.png"}]}});
    assert_eq!(
        parse_history_outputs(&json!({"p1": {"outputs": outputs}}), "p1").len(),
        1
    );
    assert_eq!(
        parse_history_outputs(&json!({"outputs": outputs}), "p1").len(),
        1
    );
}

#[test]
fn ts_comfy_stream_outputs_of_a_different_prompt_are_not_returned() {
    let raw = history(json!({"9": {"images": [{"filename": "a.png"}]}}));
    assert_eq!(parse_history_outputs(&raw, "p2"), []);
}

#[test]
fn ts_comfy_stream_a_malformed_payload_yields_an_empty_list() {
    for raw in [
        json!(null),
        json!(42),
        json!("history"),
        json!([]),
        json!({}),
        json!({"p1": {}}),
        json!({"p1": {"outputs": "nope"}}),
        json!({"p1": {"outputs": {"9": 7}}}),
    ] {
        assert_eq!(parse_history_outputs(&raw, "p1"), [], "{raw}");
    }
}

#[test]
fn ts_comfy_stream_output_keys_are_visited_in_a_fixed_order() {
    let got =
        refs(json!({"9": {"videos": [{"filename": "v.webm"}], "images": [{"filename": "i.png"}]}}));
    assert_eq!(names(&got), ["i.png", "v.webm"]);
}

#[test]
fn ts_comfy_stream_the_list_is_capped_at_24() {
    let images: Vec<Value> = (0..30)
        .map(|i| json!({"filename": format!("frame_{i}.png")}))
        .collect();
    let got = refs(json!({"9": {"images": images}}));
    assert_eq!(got.len(), 24);
    assert_eq!(got[23].filename, "frame_23.png");
}
