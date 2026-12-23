// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_library (see tests/differential.rs).
use std::collections::BTreeMap;

use lucid_media::creator_library::{
    AddTrackInput, CreatorTrack, LibraryIo, TrackPatch, add_track, apply_patch, extension_of,
    fold_library, library_audio_dir, library_dir, library_ledger, library_stats, lineage_of,
    normalize_tags, remove_track, track_audio, update_track,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// JSON numbers compare by value: TS writes `5`, serde may write `5.0`.
fn norm(v: Value) -> Value {
    match v {
        Value::Number(n) => serde_json::Number::from_f64(n.as_f64().expect("JSON number as f64"))
            .map(Value::Number)
            .expect("finite JSON number"),
        Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, norm(v))).collect()),
        v => v,
    }
}

fn check(name: &str, i: usize, input: &Value, got: Value, want: &Value) {
    assert_eq!(
        norm(got),
        norm(want.clone()),
        "creator_library.{name}[{i}] in={input}"
    );
}

fn de<T: for<'a> Deserialize<'a>>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("bad fixture input {v}: {e}"))
}

/// `.jsonl` files compare line by line as parsed JSON; other files compare as raw text.
fn files_value(files: &BTreeMap<String, String>) -> Value {
    Value::Object(
        files
            .iter()
            .map(|(k, v)| {
                #[expect(
                    clippy::case_sensitive_file_extension_comparisons,
                    reason = "generator matches the exact lowercase suffix"
                )]
                let val = if k.ends_with(".jsonl") {
                    Value::Array(
                        v.lines()
                            .map(|l| serde_json::from_str(l).unwrap_or(Value::String(l.into())))
                            .collect(),
                    )
                } else {
                    Value::String(v.clone())
                };
                (k.clone(), val)
            })
            .collect(),
    )
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(*c.get(1).unwrap_or(&0)) << 8
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() {
                char::from(T[usize::try_from(n >> (18 - 6 * i) & 63).expect("6-bit index")])
            } else {
                '='
            });
        }
    }
    out
}

/// Mirrors the generator's fake IO: utf8 string files, sizes are JS string lengths (UTF-16 units).
struct FakeIo {
    seq: u32,
    clock: i64,
    store: BTreeMap<String, String>,
}

impl LibraryIo for FakeIo {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn read_text(&mut self, path: &str) -> String {
        self.store.get(path).cloned().unwrap_or_default()
    }
    fn append_line(&mut self, path: &str, line: &str) -> std::io::Result<()> {
        let e = self.store.entry(path.to_string()).or_default();
        e.push_str(line);
        e.push('\n');
        Ok(())
    }
    fn copy_in(&mut self, src: &str, dest: &str) -> std::io::Result<u64> {
        let Some(data) = self.store.get(src).cloned() else {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"));
        };
        let n = u64::try_from(data.encode_utf16().count()).expect("length fits u64");
        self.store.insert(dest.to_string(), data);
        Ok(n)
    }
    fn read_base64(&mut self, path: &str) -> std::io::Result<String> {
        Ok(b64(self
            .store
            .get(path)
            .map(String::as_bytes)
            .unwrap_or_default()))
    }
    fn remove_file(&mut self, path: &str) -> std::io::Result<()> {
        self.store.remove(path);
        Ok(())
    }
    fn exists(&mut self, path: &str) -> bool {
        self.store.contains_key(path)
    }
    fn now(&mut self) -> i64 {
        self.clock += 1000;
        self.clock
    }
    fn id(&mut self) -> String {
        self.seq += 1;
        format!("trk{}", self.seq)
    }
}

fn scenario(input: &Value) -> Value {
    let base = input["base"].as_str().expect("scenario base");
    let mut io = FakeIo {
        seq: 0,
        clock: 1_700_000_000_000,
        store: de(&input["files"]),
    };
    let mut results = Vec::new();
    for op in input["ops"].as_array().expect("scenario ops") {
        let id = op["id"].as_str().unwrap_or_default();
        let r = match op["fn"].as_str().expect("op fn") {
            "addTrack" => json!(add_track(&mut io, base, &de::<AddTrackInput>(&op["input"]))),
            "updateTrack" => json!(update_track(
                &mut io,
                base,
                id,
                &de::<TrackPatch>(&op["patch"])
            )),
            "removeTrack" => json!(remove_track(&mut io, base, id)),
            "trackAudio" => json!(track_audio(&mut io, base, id)),
            "deleteFile" => {
                io.remove_file(op["path"].as_str().expect("deleteFile path"))
                    .expect("fake remove never fails");
                Value::Null
            }
            other => panic!("unknown op {other}"),
        };
        results.push(r);
    }
    json!({ "results": results, "files": io.store })
}

pub(crate) fn run(fixture: &Value) {
    let m = fixture["creator_library"]
        .as_object()
        .expect("creator_library fixture");
    for (name, cases) in m {
        for (i, c) in cases.as_array().expect("fixture cases").iter().enumerate() {
            let input = &c["in"];
            let want = &c["out"];
            if name == "scenario" {
                let got = scenario(input);
                check(name, i, input, got["results"].clone(), &want["results"]);
                let got_files: BTreeMap<String, String> = de(&got["files"]);
                let want_files: BTreeMap<String, String> = de(&want["files"]);
                check(
                    name,
                    i,
                    input,
                    files_value(&got_files),
                    &files_value(&want_files),
                );
                continue;
            }
            let got = match name.as_str() {
                "libraryDir" => json!(library_dir(input.as_str().expect("string input"))),
                "libraryLedger" => json!(library_ledger(input.as_str().expect("string input"))),
                "libraryAudioDir" => {
                    json!(library_audio_dir(input.as_str().expect("string input")))
                }
                "normalizeTags" => json!(normalize_tags(input)),
                "extensionOf" => json!(extension_of(input.as_str().expect("string input"))),
                "foldLibrary" => json!(fold_library(input.as_str().expect("string input"))),
                "applyPatch" => json!(apply_patch(
                    &de::<CreatorTrack>(&input["track"]),
                    &de::<TrackPatch>(&input["patch"]),
                    input["at"].as_i64().expect("integer at")
                )),
                "lineageOf" => json!(lineage_of(
                    &de::<Vec<CreatorTrack>>(&input["tracks"]),
                    input["id"].as_str().expect("string id")
                )),
                "libraryStats" => json!(library_stats(&de::<Vec<CreatorTrack>>(input))),
                other => panic!("creator_library: no Rust mapping for fixture fn {other}"),
            };
            check(name, i, input, got, want);
        }
    }
}
