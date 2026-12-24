// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_editor (see tests/differential.rs).
use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_media::creator_editor::*;
use lucid_media::creator_library::{
    AddTrackInput, LibraryIo, add_track, fold_library, library_audio_dir, library_ledger,
};
use lucid_media::timeline::MeasuredWord;
use serde_json::{Value, json};

use super::timeline::{check, unhex};

pub(crate) const BASE: &str = "/data";

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_editor"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn text(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(str::to_owned)
}

#[derive(Default)]
pub(crate) struct FakeIo {
    seq: u32,
    clock: i64,
    pub(crate) files: BTreeMap<String, Vec<u8>>,
}

impl LibraryIo for FakeIo {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn read_text(&mut self, path: &str) -> String {
        self.files
            .get(path)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default()
    }
    fn append_line(&mut self, path: &str, line: &str) -> std::io::Result<()> {
        let file = self.files.entry(path.to_owned()).or_default();
        file.extend_from_slice(line.as_bytes());
        file.push(b'\n');
        Ok(())
    }
    fn copy_in(&mut self, src: &str, dest: &str) -> std::io::Result<u64> {
        let bytes = self
            .files
            .get(src)
            .ok_or(std::io::ErrorKind::NotFound)?
            .clone();
        let n = u64::try_from(bytes.len()).expect("small");
        self.files.insert(dest.to_owned(), bytes);
        Ok(n)
    }
    fn read_base64(&mut self, path: &str) -> std::io::Result<String> {
        let bytes = self.files.get(path).ok_or(std::io::ErrorKind::NotFound)?;
        Ok(STANDARD.encode(bytes))
    }
    fn remove_file(&mut self, path: &str) -> std::io::Result<()> {
        self.files.remove(path);
        Ok(())
    }
    fn exists(&mut self, path: &str) -> bool {
        self.files.contains_key(path)
    }
    fn now(&mut self) -> i64 {
        self.clock += 1000;
        1_700_000_000_000 + self.clock
    }
    fn id(&mut self) -> String {
        self.seq += 1;
        format!("trk{}", self.seq)
    }
}

impl EditorIo for FakeIo {
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.files.insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }
}

fn seeded(fixture: &Value) -> FakeIo {
    seeded_from(fixture, "seeds")
}

fn seeded_from(fixture: &Value, list: &str) -> FakeIo {
    let mut io = FakeIo::default();
    for s in cases(fixture, list) {
        let source_path = format!("/in/{}", s["name"].as_str().expect("name"));
        io.files.insert(source_path.clone(), unhex(&s["bytes"]));
        let mut input = s["input"].clone();
        input["sourcePath"] = json!(source_path);
        let input: AddTrackInput = serde_json::from_value(input).expect("input");
        assert!(add_track(&mut io, BASE, &input).ok, "{s}");
    }
    io
}

/// The TS `{ ok, ... }` shape of a result.
pub(crate) fn shape<T: serde::Serialize>(r: Result<T, String>, key: &str) -> Value {
    match r {
        Ok(v) => json!({ "ok": true, key: v }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

struct Heard {
    words: Vec<MeasuredWord>,
    call: Value,
}

impl WhistleTranscriber for Heard {
    fn model_sha256(&self) -> &'static str {
        "abc"
    }
    fn transcribe(
        &mut self,
        pcm16k: &[f32],
        opts: &WhistleOptions<'_>,
    ) -> Result<WhistleTranscript, String> {
        self.call = json!({ "samples": pcm16k.len(), "keywords": opts.keywords, "language": opts.language });
        Ok(WhistleTranscript {
            text: "heard".into(),
            language: "en".into(),
            words: self.words.clone(),
            windows: 2,
        })
    }
}

/// `{ ok, ...fields }`, the TS shape where the fields sit beside `ok`.
pub(crate) fn flat<T: serde::Serialize>(r: Result<T, String>) -> Value {
    match r {
        Ok(v) => {
            let mut out = json!(v);
            out["ok"] = json!(true);
            out
        }
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "openEditor") {
        let i = &c["in"];
        let input = OpenEditorInput {
            track_id: text(i, "trackId").expect("id"),
            text: text(i, "text"),
            buckets: i["buckets"].as_f64(),
        };
        let got = open_editor(&mut seeded(fixture), BASE, &input);
        check(&shape(got, "session"), &c["out"], i);
    }
    for c in cases(fixture, "measureEditorAlignment") {
        let i = &c["in"]["input"];
        let input = MeasureEditorInput {
            track_id: text(i, "trackId").expect("id"),
            text: text(i, "text"),
            language: text(i, "language"),
        };
        let mut heard = Heard {
            words: serde_json::from_value(c["in"]["words"].clone()).expect("words"),
            call: Value::Null,
        };
        let got = measure_editor_alignment(
            &mut seeded_from(fixture, "measureSeeds"),
            BASE,
            &input,
            &mut heard,
        );
        check(
            &json!({ "result": flat(got), "call": heard.call }),
            &c["out"],
            i,
        );
    }
    for c in cases(fixture, "saveEdit") {
        let i = &c["in"];
        let input = SaveEditInput {
            track_id: text(i, "trackId").expect("id"),
            doc: serde_json::from_value(i["doc"].clone()).expect("doc"),
            title: text(i, "title").expect("title"),
            prompt: text(i, "prompt"),
        };
        let mut io = seeded(fixture);
        let got = save_edit(&mut io, BASE, &input);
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
    for c in cases(fixture, "decodeTimelineDoc") {
        let got = decode_timeline_doc(&c["in"]);
        check(&shape(got, "doc"), &c["out"], &c["in"]);
    }
}
