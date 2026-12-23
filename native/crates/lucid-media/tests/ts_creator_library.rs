// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_library.test.ts`.
use std::collections::HashMap;

use lucid_media::creator_library::{
    AddTrackInput, CreatorTrack, LibraryIo, MAX_TRACK_BYTES, TRACK_MIME, TrackKind, TrackOrigin,
    TrackPatch, add_track, apply_patch, extension_of, fold_library, library_audio_dir, library_dir,
    library_ledger, library_stats, lineage_of, normalize_tags, remove_track, track_audio,
    update_track,
};
use serde_json::json;

const B: &str = "/data";

/// Fake IO matching the TS test's `fakeIo`. `big` holds synthetic files known only by size, so the
/// oversized-file test does not allocate 200 MB (TS used `"x".repeat(MAX_TRACK_BYTES + 1)`).
struct FakeIo {
    seq: u32,
    clock: i64,
    files: HashMap<String, String>,
    big: HashMap<String, u64>,
    ledger_full: bool,
}

impl FakeIo {
    fn new(files: &[(&str, &str)]) -> Self {
        FakeIo {
            seq: 0,
            clock: 1_700_000_000_000,
            files: files
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            big: HashMap::new(),
            ledger_full: false,
        }
    }
    fn ledger(&self) -> String {
        self.files
            .get(&library_ledger(B))
            .cloned()
            .unwrap_or_default()
    }
    fn paths(&self) -> Vec<String> {
        self.files.keys().chain(self.big.keys()).cloned().collect()
    }
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(*c.get(1).unwrap_or(&0)) << 8
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(
                    T[usize::try_from(n >> (18 - 6 * i) & 63).expect("6-bit index")],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl LibraryIo for FakeIo {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn read_text(&mut self, path: &str) -> String {
        self.files.get(path).cloned().unwrap_or_default()
    }
    fn append_line(&mut self, path: &str, line: &str) -> std::io::Result<()> {
        if self.ledger_full {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        let e = self.files.entry(path.to_string()).or_default();
        e.push_str(line);
        e.push('\n');
        Ok(())
    }
    fn copy_in(&mut self, src: &str, dest: &str) -> std::io::Result<u64> {
        if let Some(n) = self.big.get(src).copied() {
            self.big.insert(dest.to_string(), n);
            return Ok(n);
        }
        let Some(data) = self.files.get(src).cloned() else {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"));
        };
        let n = u64::try_from(data.encode_utf16().count()).expect("length fits u64"); // JS string .length
        self.files.insert(dest.to_string(), data);
        Ok(n)
    }
    fn read_base64(&mut self, path: &str) -> std::io::Result<String> {
        Ok(b64(self
            .files
            .get(path)
            .map(String::as_bytes)
            .unwrap_or_default()))
    }
    fn remove_file(&mut self, path: &str) -> std::io::Result<()> {
        self.files.remove(path);
        self.big.remove(path);
        Ok(())
    }
    fn exists(&mut self, path: &str) -> bool {
        self.files.contains_key(path) || self.big.contains_key(path)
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

fn with_song() -> FakeIo {
    FakeIo::new(&[
        ("/downloads/Neon Skyline.mp3", "ID3-bytes"),
        ("/downloads/notes.txt", "nope"),
    ])
}

fn src(path: &str) -> AddTrackInput {
    AddTrackInput {
        source_path: path.into(),
        ..Default::default()
    }
}

fn tags(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

// ---- track import (CREATOR-0, ADR-0281) ----

#[test]
fn ts_creator_library_an_mp3_lands_in_the_library_with_its_prompt_tags_and_derived_title() {
    let mut io = with_song();
    let r = add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/downloads/Neon Skyline.mp3".into(),
            origin: Some(TrackOrigin::Suno),
            prompt: Some("synthwave, 100 bpm".into()),
            tags: Some(tags(&["Synthwave", " synthwave ", "demo"])),
            ..Default::default()
        },
    );
    assert!(r.ok);
    let t = r.track.unwrap();
    assert_eq!(t.title, "Neon Skyline");
    assert_eq!(t.origin, TrackOrigin::Suno);
    assert_eq!(t.mime, "audio/mpeg");
    assert_eq!(t.kind, TrackKind::Original);
    assert_eq!(t.parent_id, None);
    assert_eq!(t.rating, None);
    assert_eq!(t.tags, tags(&["synthwave", "demo"])); // trimmed, lowercased, deduped
    assert_eq!(
        io.files
            .get(&format!("{}/{}", library_audio_dir(B), t.file))
            .map(String::as_str),
        Some("ID3-bytes")
    );
    assert_eq!(fold_library(&io.ledger()).len(), 1);
}

#[test]
fn ts_creator_library_the_destination_comes_from_a_generated_id_so_a_hostile_source_name_cannot_steer_the_write()
 {
    let mut io = FakeIo::new(&[("/x/../../etc/evil.wav", "bytes")]);
    let r = add_track(&mut io, B, &src("/x/../../etc/evil.wav"));
    assert!(r.ok);
    assert_eq!(r.track.unwrap().file, "trk1.wav");
    assert!(
        !io.paths()
            .iter()
            .any(|p| p.contains("etc/evil.wav") && p.starts_with("/data"))
    );
}

#[test]
fn ts_creator_library_a_non_audio_file_is_refused_by_extension_and_a_missing_file_is_refused_honestly()
 {
    let mut io = with_song();
    assert!(
        add_track(&mut io, B, &src("/downloads/notes.txt"))
            .error
            .unwrap()
            .contains("not an audio container")
    );
    assert!(
        add_track(&mut io, B, &src("/downloads/gone.wav"))
            .error
            .unwrap()
            .contains("not there any more")
    );
    assert!(
        add_track(&mut io, B, &src(""))
            .error
            .unwrap()
            .contains("Pick an audio file")
    );
    assert_eq!(fold_library(&io.ledger()).len(), 0);
}

#[test]
fn ts_creator_library_an_oversized_file_is_rolled_back_rather_than_half_imported() {
    let mut io = FakeIo::new(&[]);
    io.big.insert("/big.wav".into(), MAX_TRACK_BYTES + 1);
    let r = add_track(&mut io, B, &src("/big.wav"));
    assert!(!r.ok);
    assert!(r.error.unwrap().contains("library limit"));
    assert!(
        !io.paths()
            .iter()
            .any(|p| p.starts_with(&library_audio_dir(B)))
    );
    assert_eq!(fold_library(&io.ledger()).len(), 0);
}

#[test]
fn ts_creator_library_a_remix_or_re_prompt_without_a_parent_is_refused() {
    let mut io = with_song();
    let r = add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/downloads/Neon Skyline.mp3".into(),
            kind: Some(TrackKind::Remix),
            ..Default::default()
        },
    );
    assert!(r.error.unwrap().contains("needs the track it came from"));
}

#[test]
fn ts_creator_library_extensionof_handles_windows_paths_and_dotless_names() {
    assert_eq!(extension_of("C:\\Users\\me\\Song.FLAC"), "flac");
    assert_eq!(extension_of("/music/song"), "");
    assert_eq!(
        normalize_tags(&json!(["A", "a", 7, "  b  "])),
        tags(&["a", "b"])
    );
}

// ---- review, remix, and lineage ----

#[test]
fn ts_creator_library_review_rating_and_tags_are_editable_identity_and_bytes_are_not() {
    let mut io = with_song();
    let id = add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/downloads/Neon Skyline.mp3".into(),
            origin: Some(TrackOrigin::Suno),
            ..Default::default()
        },
    )
    .track
    .unwrap()
    .id;
    let up = update_track(
        &mut io,
        B,
        &id,
        &TrackPatch {
            review: Some("chorus is too loud".into()),
            rating: Some(Some(9.0)),
            tags: Some(tags(&["keep"])),
            title: Some("Neon Skyline v1".into()),
            ..Default::default()
        },
    );
    assert!(up.ok);
    let t = up.track.unwrap();
    assert_eq!(t.review, "chorus is too loud");
    assert_eq!(t.rating, Some(5.0)); // rating clamped to 1-5
    assert_eq!(t.title, "Neon Skyline v1");
    let folded = fold_library(&io.ledger());
    assert_eq!(folded[0].id, id);
    assert_eq!(folded[0].review, "chorus is too loud");
    assert_eq!(folded[0].rating, Some(5.0));
    assert_eq!(folded[0].bytes, 9);
    assert!(
        update_track(
            &mut io,
            B,
            "nope",
            &TrackPatch {
                review: Some("x".into()),
                ..Default::default()
            }
        )
        .error
        .unwrap()
        .contains("not in the library")
    );
}

#[test]
fn ts_creator_library_rating_null_clears_it_and_an_empty_title_keeps_the_old_one() {
    let mut io = with_song();
    let id = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap()
        .id;
    update_track(
        &mut io,
        B,
        &id,
        &TrackPatch {
            rating: Some(Some(4.0)),
            ..Default::default()
        },
    );
    let cleared = update_track(
        &mut io,
        B,
        &id,
        &TrackPatch {
            rating: Some(None),
            title: Some("   ".into()),
            ..Default::default()
        },
    );
    let t = cleared.track.unwrap();
    assert_eq!(t.rating, None);
    assert_eq!(t.title, "Neon Skyline");
}

#[test]
fn ts_creator_library_a_remix_chain_keeps_its_lineage_oldest_first_and_is_cycle_safe() {
    let mut io = FakeIo::new(&[("/a.wav", "a"), ("/b.wav", "b"), ("/c.wav", "c")]);
    let mk =
        |p: &str, title: &str, kind: Option<TrackKind>, parent: Option<String>| AddTrackInput {
            source_path: p.into(),
            origin: Some(TrackOrigin::Suno),
            title: Some(title.into()),
            kind,
            parent_id: parent,
            ..Default::default()
        };
    let a = add_track(&mut io, B, &mk("/a.wav", "Take 1", None, None))
        .track
        .unwrap();
    let b = add_track(
        &mut io,
        B,
        &mk(
            "/b.wav",
            "Take 2",
            Some(TrackKind::Remix),
            Some(a.id.clone()),
        ),
    )
    .track
    .unwrap();
    let c = add_track(
        &mut io,
        B,
        &mk("/c.wav", "Take 3", Some(TrackKind::Reprompt), Some(b.id)),
    )
    .track
    .unwrap();
    let chain = lineage_of(&fold_library(&io.ledger()), &c.id);
    let titles: Vec<_> = chain.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, vec!["Take 1", "Take 2", "Take 3"]);
    let selfish = CreatorTrack {
        parent_id: Some(a.id.clone()),
        ..a.clone()
    };
    assert_eq!(lineage_of(&[selfish], &a.id).len(), 1); // self-parent cannot loop
}

#[test]
fn ts_creator_library_remove_drops_the_row_and_the_file_and_the_ledger_keeps_folding() {
    let mut io = with_song();
    let t = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap();
    assert!(remove_track(&mut io, B, &t.id).ok);
    assert_eq!(fold_library(&io.ledger()).len(), 0);
    assert!(
        !io.files
            .contains_key(&format!("{}/{}", library_audio_dir(B), t.file))
    );
    assert!(
        remove_track(&mut io, B, &t.id)
            .error
            .unwrap()
            .contains("not in the library")
    );
}

#[test]
fn ts_creator_library_playback_returns_base64_plus_the_mime_and_a_missing_file_says_so_instead_of_throwing()
 {
    let mut io = with_song();
    let t = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap();
    let audio = track_audio(&mut io, B, &t.id);
    assert!(audio.ok);
    assert_eq!(audio.mime.as_deref(), Some("audio/mpeg"));
    // base64 of "ID3-bytes"
    assert_eq!(audio.audio_b64.as_deref(), Some("SUQzLWJ5dGVz"));
    assert_eq!(b64(b"ID3-bytes"), "SUQzLWJ5dGVz");
    io.remove_file(&format!("{}/{}", library_audio_dir(B), t.file))
        .unwrap();
    assert!(
        track_audio(&mut io, B, &t.id)
            .error
            .unwrap()
            .contains("missing")
    );
}

// ---- the ledger is append-only and torn-tail safe ----

#[test]
fn ts_creator_library_a_torn_or_unknown_line_costs_one_record_never_the_library() {
    let mut io = with_song();
    let t = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap();
    let ledger = format!(
        "{}{}{}{}",
        io.ledger(),
        "{\"op\":\"add\",\"at\":1,\"trac\n",
        "{\"op\":\"frobnicate\",\"at\":2}\n",
        "not json at all\n"
    );
    let folded = fold_library(&ledger);
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].id, t.id);
}

#[test]
fn ts_creator_library_an_update_for_an_unknown_id_is_ignored_and_a_fresh_library_folds_to_empty() {
    assert_eq!(
        fold_library("{\"op\":\"update\",\"at\":1,\"id\":\"ghost\",\"patch\":{\"review\":\"x\"}}"),
        vec![]
    );
    assert_eq!(fold_library(""), vec![]);
}

#[test]
fn ts_creator_library_stats_count_remixes_reviews_bytes_and_origins() {
    let mut io = FakeIo::new(&[("/a.wav", "aaaa"), ("/b.wav", "bb")]);
    let a = add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/a.wav".into(),
            origin: Some(TrackOrigin::Suno),
            ..Default::default()
        },
    )
    .track
    .unwrap();
    add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/b.wav".into(),
            origin: Some(TrackOrigin::Elevenlabs),
            kind: Some(TrackKind::Remix),
            parent_id: Some(a.id.clone()),
            ..Default::default()
        },
    );
    update_track(
        &mut io,
        B,
        &a.id,
        &TrackPatch {
            rating: Some(Some(5.0)),
            ..Default::default()
        },
    );
    let s = library_stats(&fold_library(&io.ledger()));
    assert_eq!((s.tracks, s.remixes, s.reviewed, s.bytes), (2, 1, 1, 6));
    assert_eq!(s.origins.get("suno"), Some(&1));
    assert_eq!(s.origins.get("elevenlabs"), Some(&1));
}

// ---- characterization: observable behavior without a TS test ----

#[test]
fn char_creator_library_paths_and_mime_table() {
    assert_eq!(library_dir("/data"), "/data/library");
    assert_eq!(library_ledger("/data"), "/data/library/tracks.jsonl");
    assert_eq!(library_audio_dir("/data/"), "/data/library/audio");
    assert_eq!(library_dir(""), "/library");
    assert_eq!(
        TRACK_MIME
            .iter()
            .find(|(e, _)| *e == "opus")
            .map(|(_, m)| *m),
        Some("audio/ogg")
    );
    assert_eq!(MAX_TRACK_BYTES, 209_715_200);
}

#[test]
fn char_creator_library_extension_of_edge_cases() {
    assert_eq!(extension_of(".mp3"), ""); // leading dot only: no extension
    assert_eq!(extension_of("a.tar.GZ"), "gz");
    assert_eq!(extension_of("dir.d/name"), "");
    assert_eq!(extension_of("C:\\x.y\\song"), "");
    assert_eq!(extension_of("song."), "");
    assert_eq!(extension_of(""), "");
}

#[test]
fn char_creator_library_normalize_tags_bounds_and_whitespace() {
    assert_eq!(normalize_tags(&json!("not an array")), Vec::<String>::new());
    assert_eq!(normalize_tags(&json!(null)), Vec::<String>::new());
    let many: Vec<String> = (0..20).map(|i| format!("t{i}")).collect();
    assert_eq!(normalize_tags(&json!(many)).len(), 12);
    assert_eq!(normalize_tags(&json!(["a\t\n  b"])), tags(&["a b"]));
    assert_eq!(
        normalize_tags(&json!(["x".repeat(50)])),
        tags(&[&"x".repeat(40)])
    );
    assert_eq!(normalize_tags(&json!(["", "   ", "ok"])), tags(&["ok"]));
}

#[test]
fn char_creator_library_add_error_messages_are_exact() {
    let mut io = FakeIo::new(&[("/x/readme", "r")]);
    assert_eq!(
        add_track(&mut io, B, &src("/a/b.TXT")).error.as_deref(),
        Some(".txt is not an audio container LUCID takes (mp3, wav, flac, ogg, opus, m4a, aac).")
    );
    assert_eq!(
        add_track(&mut io, B, &src("/x/readme")).error.as_deref(),
        Some(
            "That file is not an audio container LUCID takes (mp3, wav, flac, ogg, opus, m4a, aac)."
        )
    );
    assert_eq!(
        add_track(&mut io, B, &src("   ")).error.as_deref(),
        Some("Pick an audio file to add.")
    );
    let mut big = FakeIo::new(&[]);
    big.big.insert("/big.wav".into(), MAX_TRACK_BYTES + 1);
    assert_eq!(
        add_track(&mut big, B, &src("/big.wav")).error.as_deref(),
        Some("That file is larger than the 200 MB library limit.")
    );
}

#[test]
fn char_creator_library_add_copy_failure_and_exact_limit() {
    struct FailCopy(FakeIo);
    impl LibraryIo for FailCopy {
        fn ensure_dir(&mut self, d: &str) {
            self.0.ensure_dir(d);
        }
        fn read_text(&mut self, p: &str) -> String {
            self.0.read_text(p)
        }
        fn append_line(&mut self, p: &str, l: &str) -> std::io::Result<()> {
            self.0.append_line(p, l)
        }
        fn copy_in(&mut self, _s: &str, _d: &str) -> std::io::Result<u64> {
            Err(std::io::Error::other("denied"))
        }
        fn read_base64(&mut self, _p: &str) -> std::io::Result<String> {
            Err(std::io::Error::other("denied"))
        }
        fn remove_file(&mut self, p: &str) -> std::io::Result<()> {
            self.0.remove_file(p)
        }
        fn exists(&mut self, p: &str) -> bool {
            self.0.exists(p)
        }
        fn now(&mut self) -> i64 {
            self.0.now()
        }
        fn id(&mut self) -> String {
            self.0.id()
        }
    }
    // exists() true but copy fails -> refused, no ledger row.
    let mut io = FakeIo::new(&[]);
    io.big.insert("/edge.wav".into(), MAX_TRACK_BYTES);
    let ok = add_track(&mut io, B, &src("/edge.wav"));
    assert!(ok.ok, "exactly MAX_TRACK_BYTES is allowed");
    assert_eq!(ok.track.unwrap().bytes, MAX_TRACK_BYTES);

    let mut f = FailCopy(FakeIo::new(&[("/s.wav", "s")]));
    assert_eq!(
        add_track(&mut f, B, &src("/s.wav")).error.as_deref(),
        Some("Could not copy that file into the library.")
    );
    assert_eq!(f.0.ledger(), "");

    // read_base64 failure is reported, not thrown.
    let mut g = FailCopy(with_song());
    let t = add_track(&mut g.0, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap();
    let r = track_audio(&mut g, B, &t.id);
    assert_eq!(r.error.as_deref(), Some("Could not read that track."));
    assert_eq!(
        track_audio(&mut g, B, "ghost").error.as_deref(),
        Some("That track is not in the library.")
    );
}

#[test]
fn char_creator_library_add_defaults_and_lineage_fields() {
    let mut io = FakeIo::new(&[("C:\\m\\a..b.ogg", "o"), ("/r.wav", "r")]);
    let t = add_track(&mut io, B, &src("  C:\\m\\a..b.ogg  "))
        .track
        .unwrap();
    assert_eq!(t.title, "a..b"); // fallback from basename minus last extension
    assert_eq!(t.origin, TrackOrigin::Local);
    assert_eq!(t.mime, "audio/ogg");
    assert_eq!(t.created_at, t.updated_at);
    assert_eq!(t.review, "");
    assert_eq!(t.prompt, "");
    // An original ignores parentId; empty parentId on a remix is refused.
    let o = add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/r.wav".into(),
            parent_id: Some("trk1".into()),
            ..Default::default()
        },
    )
    .track
    .unwrap();
    assert_eq!(o.parent_id, None);
    let r = add_track(
        &mut io,
        B,
        &AddTrackInput {
            source_path: "/r.wav".into(),
            kind: Some(TrackKind::Reprompt),
            parent_id: Some(String::new()),
            ..Default::default()
        },
    );
    assert!(!r.ok);
    // The ledger record is {op, at, track}.
    let first = io.ledger().lines().next().unwrap().to_string();
    let rec: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(rec["op"], "add");
    assert_eq!(rec["track"]["kind"], "original");
    assert!(rec["track"]["parentId"].is_null());
    assert!(rec["track"]["rating"].is_null());
}

#[test]
fn char_creator_library_apply_patch_clamps_and_rounds() {
    let base = CreatorTrack {
        id: "t".into(),
        title: "T".into(),
        origin: TrackOrigin::Local,
        file: "t.wav".into(),
        mime: "audio/wav".into(),
        bytes: 1,
        created_at: 1,
        updated_at: 1,
        prompt: "p".into(),
        lyrics: "l".into(),
        tags: vec![],
        rating: Some(3.0),
        review: "r".into(),
        parent_id: None,
        kind: TrackKind::Original,
    };
    let p = |r: f64| {
        apply_patch(
            &base,
            &TrackPatch {
                rating: Some(Some(r)),
                ..Default::default()
            },
            7,
        )
        .rating
    };
    assert_eq!(p(0.0), Some(1.0));
    assert_eq!(p(-3.0), Some(1.0));
    assert_eq!(p(2.5), Some(3.0));
    assert_eq!(p(4.49), Some(4.0));
    assert_eq!(p(f64::NAN), Some(3.0)); // non-finite keeps the old rating
    assert_eq!(p(f64::INFINITY), Some(3.0));
    let none = apply_patch(&base, &TrackPatch::default(), 9);
    assert_eq!(
        none,
        CreatorTrack {
            updated_at: 9,
            ..base.clone()
        }
    );
    let long = apply_patch(
        &base,
        &TrackPatch {
            title: Some(format!("  {}  ", "x".repeat(300))),
            prompt: Some("p".repeat(5000)),
            lyrics: Some("l".repeat(25_000)),
            review: Some(String::new()),
            ..Default::default()
        },
        9,
    );
    assert_eq!(long.title, "x".repeat(198)); // slice(0, 200) then trim
    assert_eq!(long.prompt.len(), 4000);
    assert_eq!(long.lyrics.len(), 20_000);
    assert_eq!(long.review, ""); // empty strings are applied
}

#[test]
fn char_creator_library_update_ledger_stores_the_raw_patch_and_fold_reclamps() {
    let mut io = with_song();
    let id = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap()
        .id;
    update_track(
        &mut io,
        B,
        &id,
        &TrackPatch {
            rating: Some(Some(9.0)),
            ..Default::default()
        },
    );
    let last = io.ledger().lines().last().unwrap().to_string();
    let rec: serde_json::Value = serde_json::from_str(&last).unwrap();
    assert_eq!(rec["op"], "update");
    assert_eq!(rec["id"], id.as_str());
    assert_eq!(rec["patch"]["rating"].as_f64(), Some(9.0));
    assert!(rec["patch"].get("title").is_none());
    assert_eq!(fold_library(&io.ledger())[0].rating, Some(5.0));
}

#[test]
fn char_creator_library_fold_remove_then_readd_and_stats_review_whitespace() {
    let t = json!({"id": "a", "title": "A", "origin": "dots-tts", "file": "a.wav", "mime": "audio/wav", "bytes": 3,
        "createdAt": 5, "updatedAt": 5, "prompt": "", "lyrics": "", "tags": ["X", "x"], "rating": null,
        "review": "  ", "parentId": null, "kind": "original"});
    let text = [
        json!({"op": "add", "at": 1, "track": t}),
        json!({"op": "remove", "at": 2, "id": "a"}),
        json!({"op": "add", "at": 3, "track": t}),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let lib = fold_library(&text);
    assert_eq!(lib.len(), 1);
    assert_eq!(lib[0].tags, tags(&["x"])); // tags renormalized on fold
    assert_eq!(lib[0].origin, TrackOrigin::DotsTts);
    let s = library_stats(&lib);
    assert_eq!(s.reviewed, 0); // whitespace review and null rating do not count
    assert_eq!(s.origins.get("dots-tts"), Some(&1));
}

#[test]
#[expect(
    clippy::assert_is_empty,
    reason = "assertion kept verbatim from the TS port"
)]
fn char_creator_library_lineage_bounded_to_twenty_and_missing_id_is_empty() {
    let mk = |i: usize| CreatorTrack {
        id: format!("t{i}"),
        title: format!("{i}"),
        origin: TrackOrigin::Local,
        file: format!("t{i}.wav"),
        mime: "audio/wav".into(),
        bytes: 1,
        created_at: i64::try_from(i).expect("small index"),
        updated_at: i64::try_from(i).expect("small index"),
        prompt: String::new(),
        lyrics: String::new(),
        tags: vec![],
        rating: None,
        review: String::new(),
        parent_id: if i == 0 {
            None
        } else {
            Some(format!("t{}", i - 1))
        },
        kind: if i == 0 {
            TrackKind::Original
        } else {
            TrackKind::Remix
        },
    };
    let chain: Vec<_> = (0..30).map(mk).collect();
    let l = lineage_of(&chain, "t29");
    assert_eq!(l.len(), 20);
    assert_eq!(l[0].id, "t10");
    assert_eq!(l[19].id, "t29");
    assert!(lineage_of(&chain, "nope").is_empty());
}

#[test]
fn char_creator_library_an_add_the_ledger_cannot_record_fails_and_leaves_no_copy() {
    let mut io = with_song();
    io.ledger_full = true;
    let r = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"));
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("Could not record that in the library ledger."))
    );
    assert!(r.track.is_none());
    assert!(!io.exists(&format!("{}/trk1.mp3", library_audio_dir(B))));
    assert!(io.exists("/downloads/Neon Skyline.mp3"));
}

#[test]
fn char_creator_library_an_update_or_remove_the_ledger_cannot_record_fails() {
    let mut io = with_song();
    let t = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .expect("seed");
    io.ledger_full = true;
    let patch = TrackPatch {
        title: Some("New".into()),
        ..TrackPatch::default()
    };
    let r = update_track(&mut io, B, &t.id, &patch);
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("Could not record that in the library ledger."))
    );
    let r = remove_track(&mut io, B, &t.id);
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("Could not record that in the library ledger."))
    );
    // The track stays listed, so its audio stays too.
    assert!(io.exists(&format!("{}/{}", library_audio_dir(B), t.file)));
}

#[test]
fn char_creator_library_a_title_cut_through_an_emoji_keeps_the_track() {
    // JSON.stringify writes half an emoji as a lone surrogate escape; JSON.parse reads it back.
    let mut io = with_song();
    let t = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
        .track
        .unwrap();
    let ledger = format!(
        "{}{}\n",
        io.ledger(),
        format_args!(
            r#"{{"op":"update","at":2,"id":"{}","patch":{{"title":"Neon \ud83d"}}}}"#,
            t.id
        )
    );
    let folded = fold_library(&ledger);
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].title, "Neon \u{fffd}");
}

#[test]
fn char_creator_library_a_ledger_file_that_is_not_a_plain_name_is_neither_read_nor_deleted() {
    for file in [
        "../../secret",
        "a/b.mp3",
        r"..\secret",
        "C:x.mp3",
        "..",
        ". ",
        "",
    ] {
        let mut io = with_song();
        let t = add_track(&mut io, B, &src("/downloads/Neon Skyline.mp3"))
            .track
            .unwrap();
        let ledger = io.ledger().replace(
            &format!("\"file\":\"{}\"", t.file),
            &format!("\"file\":{}", serde_json::Value::from(file)),
        );
        io.files.insert(library_ledger(B), ledger);
        // Whatever the joined path names is there.
        let joined = format!("{}/{file}", library_audio_dir(B)).replace("//", "/");
        io.files.insert(joined.clone(), "other".to_string());
        assert!(!track_audio(&mut io, B, &t.id).ok, "{file:?}");
        assert!(remove_track(&mut io, B, &t.id).ok, "{file:?}");
        assert!(io.files.contains_key(&joined), "{file:?}");
    }
}
