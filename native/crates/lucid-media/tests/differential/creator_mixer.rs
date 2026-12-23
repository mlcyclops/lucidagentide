// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_mixer (see tests/differential.rs).
use lucid_media::creator_library::{
    AddTrackInput, LibraryIo, add_track, fold_library, library_audio_dir, library_ledger,
};
use lucid_media::creator_mixer::*;
use serde_json::{Value, json};

use super::creator_editor::{BASE, FakeIo, flat, shape};
use super::timeline::{check, unhex};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_mixer"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn seeded(fixture: &Value) -> FakeIo {
    let mut io = FakeIo::default();
    for s in cases(fixture, "seeds") {
        let source_path = format!("/in/{}", s["name"].as_str().expect("name"));
        io.files.insert(source_path.clone(), unhex(&s["bytes"]));
        let input = AddTrackInput {
            source_path,
            title: s["title"].as_str().map(str::to_owned),
            ..AddTrackInput::default()
        };
        assert!(add_track(&mut io, BASE, &input).ok, "{s}");
    }
    io
}

pub(crate) fn run(fixture: &Value) {
    let listed = cases(fixture, "mixerTracks");
    for (c, mut io) in listed.iter().zip([seeded(fixture), FakeIo::default()]) {
        let mut got = json!(mixer_tracks(&mut io, BASE));
        got["ok"] = json!(true);
        check(&got, &c["out"], &c["in"]);
    }
    for c in cases(fixture, "renderAndSaveMix") {
        let i = &c["in"];
        let input = RenderMixInput {
            graph: serde_json::from_value(i["graph"].clone()).expect("graph"),
            title: i["title"].as_str().expect("title").to_owned(),
            prompt: i["prompt"].as_str().map(str::to_owned),
            primary_track_id: i["primaryTrackId"].as_str().expect("id").to_owned(),
            apply_headroom: i["applyHeadroom"] == true,
        };
        assert_eq!(mix_provenance(&input.graph), c["provenance"], "{i}");
        let mut io = seeded(fixture);
        let got = render_and_save_mix(&mut io, BASE, &input);
        let id = got.as_ref().map(|s| s.track_id.clone()).unwrap_or_default();
        let track = fold_library(&io.read_text(&library_ledger(BASE)))
            .into_iter()
            .find(|t| t.id == id);
        let file = track.as_ref().map(|t| {
            let bytes = &io.files[&format!("{}/{}", library_audio_dir(BASE), t.file)];
            bytes
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .concat()
        });
        check(
            &json!({ "result": flat(got), "track": track, "file": file }),
            &c["out"],
            &i["title"],
        );
    }
    for c in cases(fixture, "decodeMixGraph") {
        let got = decode_mix_graph(&c["in"]);
        check(&shape(got, "graph"), &c["out"], &c["in"]);
    }
}
