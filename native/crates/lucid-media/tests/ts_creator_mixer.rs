// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_mixer.test.ts`.
use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_media::creator_editor::EditorIo;
use lucid_media::creator_library::{
    AddTrackInput, CreatorTrack, LibraryIo, TrackKind, TrackOrigin, add_track, fold_library,
    library_audio_dir, library_ledger,
};
use lucid_media::creator_mixer::*;
use lucid_media::mix::{
    MAX_MIX_CLIPS_PER_TRACK, MAX_MIX_TRACKS, MixClip, MixGraph, MixTrack, NewTrackInput,
    SilentTrack, empty_mix, headroom_gain, mix_track, validate_mix,
};
use lucid_media::tts_backend::{WavFormat, build_wav, parse_wav};
use serde_json::{Value, json};

const BASE: &str = "/data";
const MONO_8K: WavFormat = WavFormat {
    channels: 1,
    sample_rate: 8000,
    bits_per_sample: 16,
};
const STEREO_8K: WavFormat = WavFormat {
    channels: 2,
    sample_rate: 8000,
    bits_per_sample: 16,
};
const STEREO_44K: WavFormat = WavFormat {
    channels: 2,
    sample_rate: 44100,
    bits_per_sample: 16,
};

/// An in-memory disk of bytes.
#[derive(Default)]
struct FakeIo {
    seq: u32,
    clock: i64,
    files: BTreeMap<String, Vec<u8>>,
    disk_full: bool,
    ledger_full: bool,
}

impl FakeIo {
    fn tracks(&mut self) -> Vec<CreatorTrack> {
        fold_library(&self.read_text(&library_ledger(BASE)))
    }
    fn track(&mut self, id: &str) -> CreatorTrack {
        self.tracks()
            .into_iter()
            .find(|t| t.id == id)
            .expect("track")
    }
    fn audio(&mut self, id: &str) -> Vec<u8> {
        let path = audio_path(&self.track(id));
        self.files[&path].clone()
    }
    fn staged(&self) -> bool {
        self.files
            .keys()
            .any(|p| p.starts_with(&mixer_stage_dir(BASE)))
    }
}

fn missing() -> std::io::Error {
    std::io::ErrorKind::NotFound.into()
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
        if self.ledger_full {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        let file = self.files.entry(path.to_owned()).or_default();
        file.extend_from_slice(line.as_bytes());
        file.push(b'\n');
        Ok(())
    }
    fn copy_in(&mut self, src: &str, dest: &str) -> std::io::Result<u64> {
        let bytes = self.files.get(src).ok_or_else(missing)?.clone();
        let n = u64::try_from(bytes.len()).expect("small");
        self.files.insert(dest.to_owned(), bytes);
        Ok(n)
    }
    fn read_base64(&mut self, path: &str) -> std::io::Result<String> {
        Ok(STANDARD.encode(self.files.get(path).ok_or_else(missing)?))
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
        if self.disk_full {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        self.files.insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }
}

/// `frames` of a constant sample, so a sum of layers has an exact peak.
fn flat_wav(frames: usize, value: i16, fmt: WavFormat) -> Vec<u8> {
    build_wav(
        fmt,
        &value
            .to_le_bytes()
            .repeat(frames * usize::from(fmt.channels)),
    )
}

/// One second at `fmt`'s rate.
fn second(value: i16, fmt: WavFormat) -> Vec<u8> {
    flat_wav(usize::try_from(fmt.sample_rate).expect("rate"), value, fmt)
}

fn audio_path(t: &CreatorTrack) -> String {
    format!("{}/{}", library_audio_dir(BASE), t.file)
}

fn seed_as(
    io: &mut FakeIo,
    name: &str,
    bytes: Vec<u8>,
    title: &str,
    origin: Option<TrackOrigin>,
) -> CreatorTrack {
    let source_path = format!("/in/{name}");
    io.files.insert(source_path.clone(), bytes);
    let input = AddTrackInput {
        source_path,
        title: Some(title.to_owned()),
        origin,
        ..AddTrackInput::default()
    };
    add_track(io, BASE, &input).track.expect("seed")
}

fn seed(io: &mut FakeIo, name: &str, bytes: Vec<u8>, title: &str) -> CreatorTrack {
    seed_as(io, name, bytes, title, None)
}

fn clip_of(id: &str, source_id: &str, start_ms: f64, duration_ms: f64) -> MixClip {
    MixClip {
        id: id.to_owned(),
        source_id: source_id.to_owned(),
        start_ms,
        duration_ms,
        src_start_ms: 0.0,
        gain: 1.0,
        fade_in_ms: 0.0,
        fade_out_ms: 0.0,
    }
}

/// A track holding one second of `source_id`.
fn layer(id: &str, label: &str, source_id: &str) -> MixTrack {
    let clip_id = id.replace('t', "c");
    mix_track(NewTrackInput {
        id: id.to_owned(),
        label: label.to_owned(),
        clips: vec![clip_of(&clip_id, source_id, 0.0, 1000.0)],
        ..NewTrackInput::default()
    })
}

fn mono_graph(tracks: Vec<MixTrack>) -> MixGraph {
    MixGraph {
        tracks,
        ..empty_mix(8000, 1)
    }
}

/// A narration over a bed at half level.
fn two_layers(vox_id: &str, bed_id: &str) -> MixGraph {
    let mut bed = layer("t2", "Bed", bed_id);
    bed.gain = 0.5;
    mono_graph(vec![layer("t1", "Narration", vox_id), bed])
}

struct Lib {
    io: FakeIo,
    vox: CreatorTrack,
    bed: CreatorTrack,
    graph: MixGraph,
}

fn two_layer_library() -> Lib {
    let mut io = FakeIo::default();
    let vox = seed_as(
        &mut io,
        "vox.wav",
        second(-12000, MONO_8K),
        "Vox",
        Some(TrackOrigin::Elevenlabs),
    );
    let bed = seed(&mut io, "bed.wav", second(-8000, MONO_8K), "Bed");
    let graph = two_layers(&vox.id, &bed.id);
    Lib {
        io,
        vox,
        bed,
        graph,
    }
}

/// Two layers at -20480: the sum clips at exactly 1.25 of full scale.
fn hot_library() -> (FakeIo, CreatorTrack, MixGraph) {
    let mut io = FakeIo::default();
    let a = seed(&mut io, "a.wav", second(-20480, MONO_8K), "A");
    let b = seed(&mut io, "b.wav", second(-20480, MONO_8K), "B");
    let graph = mono_graph(vec![layer("t1", "A", &a.id), layer("t2", "B", &b.id)]);
    (io, a, graph)
}

fn input(graph: &MixGraph, title: &str, primary: &str) -> RenderMixInput {
    RenderMixInput {
        graph: graph.clone(),
        title: title.to_owned(),
        prompt: None,
        primary_track_id: primary.to_owned(),
        apply_headroom: false,
    }
}

fn save(io: &mut FakeIo, graph: &MixGraph, title: &str, primary: &str) -> SavedMix {
    render_and_save_mix(io, BASE, &input(graph, title, primary)).expect("saved")
}

fn save_recovered(io: &mut FakeIo, graph: &MixGraph, title: &str, primary: &str) -> SavedMix {
    let input = RenderMixInput {
        apply_headroom: true,
        ..input(graph, title, primary)
    };
    render_and_save_mix(io, BASE, &input).expect("saved")
}

fn refused(io: &mut FakeIo, graph: &MixGraph, title: &str, primary: &str) -> String {
    render_and_save_mix(io, BASE, &input(graph, title, primary)).expect_err("refused")
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 5e-6, "{a} != {b}");
}

fn view(r: &MixerTracks, id: &str) -> MixerTrackView {
    r.tracks.iter().find(|t| t.id == id).expect("view").clone()
}

fn unknown(v: &MixerTrackView) -> bool {
    v.duration_ms.is_none() && v.sample_rate.is_none() && v.channels.is_none()
}

// ── the tracks a mix can be built from ──────────────────────────────────────

#[test]
fn ts_creator_mixer_the_majority_format_wins_and_every_wav_reports_its_own() {
    let mut io = FakeIo::default();
    let a = seed(&mut io, "a.wav", flat_wav(4000, 1000, MONO_8K), "A");
    let b = seed(&mut io, "b.wav", flat_wav(2000, 1000, MONO_8K), "B");
    let wide = seed(
        &mut io,
        "wide.wav",
        flat_wav(22050, 1000, STEREO_44K),
        "Wide",
    );
    let r = mixer_tracks(&mut io, BASE);
    assert_eq!((r.sample_rate, r.channels), (Some(8000), Some(1)));
    assert_eq!(r.tracks.len(), 3);
    let want = |id: &str, title: &str, rate, channels| MixerTrackView {
        id: id.to_owned(),
        title: title.to_owned(),
        mime: "audio/wav".to_owned(),
        duration_ms: Some(500.0),
        sample_rate: Some(rate),
        channels: Some(channels),
    };
    assert_eq!(view(&r, &a.id), want(&a.id, "A", 8000, 1));
    assert_eq!(view(&r, &b.id).duration_ms, Some(250.0));
    assert_eq!(view(&r, &wide.id), want(&wide.id, "Wide", 44100, 2));
}

#[test]
fn ts_creator_mixer_a_tie_goes_to_the_newest_track() {
    let mut io = FakeIo::default();
    seed(&mut io, "old.wav", flat_wav(4000, 1000, MONO_8K), "Old");
    seed(&mut io, "new.wav", flat_wav(100, 1000, STEREO_44K), "New");
    let r = mixer_tracks(&mut io, BASE);
    assert_eq!((r.sample_rate, r.channels), (Some(44100), Some(2)));
    let titles: Vec<&str> = r.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["New", "Old"]);
}

#[test]
fn ts_creator_mixer_an_mp3_is_never_offered() {
    let mut io = FakeIo::default();
    let wav = seed(&mut io, "vox.wav", flat_wav(4000, 1000, MONO_8K), "Vox");
    seed(
        &mut io,
        "song.mp3",
        b"ID3 not decodable here".to_vec(),
        "Song",
    );
    let r = mixer_tracks(&mut io, BASE);
    let ids: Vec<&str> = r.tracks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, [wav.id.as_str()]);
    assert_eq!(r.sample_rate, Some(8000));
}

#[test]
fn ts_creator_mixer_an_empty_library_claims_no_format() {
    let r = mixer_tracks(&mut FakeIo::default(), BASE);
    assert_eq!(
        serde_json::to_value(&r).expect("json"),
        json!({ "tracks": [] })
    );
}

#[test]
fn ts_creator_mixer_an_undecodable_wav_has_an_unknown_format() {
    let mut io = FakeIo::default();
    let good = seed(&mut io, "good.wav", flat_wav(4000, 1000, MONO_8K), "Good");
    let deep = WavFormat {
        bits_per_sample: 24,
        ..MONO_8K
    };
    let deep = seed(&mut io, "deep.wav", build_wav(deep, &[0; 300]), "Deep");
    let junk = seed(
        &mut io,
        "junk.wav",
        b"not a RIFF file at all".to_vec(),
        "Junk",
    );
    let zero = WavFormat {
        sample_rate: 0,
        ..MONO_8K
    };
    let zero = seed(&mut io, "zero.wav", build_wav(zero, &[0; 200]), "Zero");
    let r = mixer_tracks(&mut io, BASE);
    for id in [&deep.id, &junk.id, &zero.id] {
        assert!(unknown(&view(&r, id)), "{id}");
    }
    assert_eq!((r.sample_rate, r.channels), (Some(8000), Some(1)));
    assert_eq!(view(&r, &good.id).sample_rate, Some(8000));
}

#[test]
fn ts_creator_mixer_a_track_with_no_frames_has_an_unknown_duration() {
    let mut io = FakeIo::default();
    let empty = seed(&mut io, "empty.wav", build_wav(MONO_8K, &[]), "Empty");
    let v = view(&mixer_tracks(&mut io, BASE), &empty.id);
    assert_eq!((v.duration_ms, v.sample_rate), (None, Some(8000)));
}

#[test]
fn ts_creator_mixer_a_missing_audio_file_is_listed_unknown() {
    let mut io = FakeIo::default();
    let good = seed(&mut io, "good.wav", flat_wav(4000, 1000, MONO_8K), "Good");
    let gone = seed(&mut io, "gone.wav", flat_wav(100, 1000, STEREO_44K), "Gone");
    io.files.remove(&audio_path(&gone));
    let r = mixer_tracks(&mut io, BASE);
    assert!(unknown(&view(&r, &gone.id)));
    assert_eq!(view(&r, &good.id).sample_rate, Some(8000));
    assert_eq!(r.sample_rate, Some(8000));
}

#[test]
fn ts_creator_mixer_the_probe_is_bounded_to_the_newest_tracks() {
    let mut io = FakeIo::default();
    let mut newest = String::new();
    for i in 0..MAX_MIX_PROBES + 2 {
        let name = format!("t{i}.wav");
        newest = seed(&mut io, &name, flat_wav(80, 500, MONO_8K), "T").id;
    }
    let r = mixer_tracks(&mut io, BASE);
    assert_eq!(r.tracks.len(), MAX_MIX_PROBES);
    assert_eq!(r.tracks[0].id, newest);
}

// ── rendering and saving ────────────────────────────────────────────────────

#[test]
fn ts_creator_mixer_two_layers_save_as_a_remix_naming_every_input() {
    let Lib {
        mut io,
        vox,
        bed,
        graph,
    } = two_layer_library();
    let input = RenderMixInput {
        prompt: Some("warmer bed".into()),
        ..input(&graph, "Vox over bed", &vox.id)
    };
    let r = render_and_save_mix(&mut io, BASE, &input).expect("saved");
    assert_eq!((r.duration_ms, r.clipped), (1000.0, 0));
    close(r.peak, 16000.0 / 32768.0);
    assert!(!r.pan_ignored);
    assert_eq!(r.silent_tracks, Vec::<SilentTrack>::new());
    assert_eq!(r.headroom_applied, None);
    assert_eq!(io.tracks().len(), 3);
    let saved = io.track(&r.track_id);
    assert_eq!(saved.kind, TrackKind::Remix);
    assert_eq!(saved.parent_id.as_deref(), Some(vox.id.as_str()));
    assert_eq!(saved.origin, TrackOrigin::Elevenlabs);
    assert_eq!(
        (saved.title.as_str(), saved.mime.as_str()),
        ("Vox over bed", "audio/wav")
    );
    assert_eq!(
        saved.prompt,
        format!(
            "mixed from: {} (Narration), {} (Bed)\nwarmer bed",
            vox.id, bed.id
        )
    );
    assert_eq!(saved.lyrics, "");
}

#[test]
fn ts_creator_mixer_a_clean_renders_zeroes_survive_the_wire() {
    let Lib {
        mut io, vox, graph, ..
    } = two_layer_library();
    let r = save(&mut io, &graph, "Clean", &vox.id);
    let wire = serde_json::to_value(&r).expect("json");
    assert_eq!(wire["peak"], json!(r.peak));
    assert_eq!(wire["clipped"], json!(0));
    assert_eq!(wire["panIgnored"], json!(false));
    assert_eq!(wire["silentTracks"], json!([]));
    assert_eq!(wire.get("headroomApplied"), None);
}

fn keys(r: &SavedMix) -> Vec<String> {
    let mut keys: Vec<String> = serde_json::to_value(r)
        .expect("json")
        .as_object()
        .expect("object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

#[test]
fn ts_creator_mixer_a_success_carries_exactly_the_wire_fields() {
    let Lib {
        mut io, vox, graph, ..
    } = two_layer_library();
    let clean = save(&mut io, &graph, "Clean", &vox.id);
    let base = [
        "bytes",
        "clipped",
        "durationMs",
        "panIgnored",
        "peak",
        "silentTracks",
        "trackId",
    ];
    assert_eq!(keys(&clean), base);
    let recovered = save_recovered(&mut io, &graph, "Recovered", &vox.id);
    let mut with_headroom = base.to_vec();
    with_headroom.insert(3, "headroomApplied");
    assert_eq!(keys(&recovered), with_headroom);
}

#[test]
fn ts_creator_mixer_inputs_keep_their_bytes_and_staging_is_empty() {
    let Lib {
        mut io,
        vox,
        bed,
        graph,
    } = two_layer_library();
    let before = [
        io.files[&audio_path(&vox)].clone(),
        io.files[&audio_path(&bed)].clone(),
    ];
    save(&mut io, &graph, "Mix", &vox.id);
    assert_eq!(io.files[&audio_path(&vox)], before[0]);
    assert_eq!(io.files[&audio_path(&bed)], before[1]);
    for (id, title) in [(&vox.id, "Vox"), (&bed.id, "Bed")] {
        let row = io.track(id);
        assert_eq!(
            (row.kind, row.parent_id, row.title.as_str()),
            (TrackKind::Original, None, title)
        );
    }
    assert!(!io.staged());
}

#[test]
fn ts_creator_mixer_the_saved_bytes_reparse_at_the_reported_duration() {
    let Lib {
        mut io, vox, graph, ..
    } = two_layer_library();
    let r = save(&mut io, &graph, "Mix", &vox.id);
    let bytes = io.audio(&r.track_id);
    let parsed = parse_wav(&bytes).expect("wav");
    assert_eq!(parsed.fmt, MONO_8K);
    assert_eq!(parsed.data.len(), 16000);
    assert_eq!(r.duration_ms, 1000.0);
    assert_eq!(io.track(&r.track_id).bytes, r.bytes);
}

#[test]
fn ts_creator_mixer_a_source_used_twice_is_named_once_with_both_roles() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    let mut echo = layer("t3", "Echo", &vox.id);
    echo.clips = vec![clip_of("c3", &vox.id, 500.0, 500.0)];
    echo.gain = 0.25;
    graph.tracks[1] = echo;
    let want = format!("mixed from: {} (Narration, Echo)", vox.id);
    assert_eq!(mix_provenance(&graph), want);
    let r = save(&mut io, &graph, "Echoed", &vox.id);
    assert_eq!(io.track(&r.track_id).prompt, want);
}

#[test]
fn ts_creator_mixer_an_unknown_source_refuses_by_id_and_appends_nothing() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    graph.tracks[1] = layer("t2", "Bed", "trk-ghost");
    assert_eq!(
        refused(&mut io, &graph, "Ghost", &vox.id),
        "the mix needs source \"trk-ghost\", which is not in the library"
    );
    assert_eq!(io.tracks().len(), 2);
    assert!(!io.staged());
}

#[test]
fn ts_creator_mixer_another_sample_rate_refuses_naming_both() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    let wide = seed(&mut io, "wide.wav", second(1000, STEREO_44K), "Wide");
    graph.tracks[1] = layer("t2", "Bed", &wide.id);
    assert_eq!(
        refused(&mut io, &graph, "Mismatch", &vox.id),
        format!(
            "source \"{}\" is 44100Hz and the mix is 8000Hz; this build has no resampler",
            wide.id
        )
    );
    assert_eq!(io.tracks().len(), 3);
}

#[test]
fn ts_creator_mixer_a_stereo_source_under_a_mono_mix_is_folded() {
    let mut io = FakeIo::default();
    let vox = seed(&mut io, "vox.wav", second(-12000, MONO_8K), "Vox");
    let bed = seed(&mut io, "bed.wav", second(-8000, STEREO_8K), "Bed");
    let r = save(&mut io, &two_layers(&vox.id, &bed.id), "Folded", &vox.id);
    close(r.peak, 16000.0 / 32768.0);
}

#[test]
fn ts_creator_mixer_a_non_wav_and_an_unreadable_wav_refuse_by_id() {
    let Lib { mut io, vox, .. } = two_layer_library();
    let mp3 = seed(&mut io, "song.mp3", b"ID3".to_vec(), "Song");
    let junk = seed(&mut io, "junk.wav", b"not a RIFF file".to_vec(), "Junk");
    for (id, which) in [
        (&mp3.id, "is audio/mpeg, not 16-bit PCM WAV"),
        (&junk.id, "is not a readable RIFF/WAVE file"),
    ] {
        let graph = mono_graph(vec![layer("t1", "Narration", id)]);
        assert_eq!(
            refused(&mut io, &graph, "Bad", &vox.id),
            format!("the mix needs source \"{id}\", which {which}")
        );
    }
    assert_eq!(io.tracks().len(), 4);
}

#[test]
fn ts_creator_mixer_the_wrong_depth_or_channel_count_refuses() {
    let Lib { mut io, vox, .. } = two_layer_library();
    let fmt = WavFormat {
        bits_per_sample: 24,
        ..MONO_8K
    };
    let deep = seed(&mut io, "deep.wav", build_wav(fmt, &[0; 300]), "Deep");
    let fmt = WavFormat {
        channels: 3,
        ..MONO_8K
    };
    let wide = seed(&mut io, "wide.wav", build_wav(fmt, &[0; 600]), "Wide");
    for (id, what) in [
        (&deep.id, "is 24-bit; only 16-bit PCM is supported"),
        (&wide.id, "has 3 channels; a mix takes mono or stereo"),
    ] {
        let graph = mono_graph(vec![layer("t1", "Narration", id)]);
        assert_eq!(
            refused(&mut io, &graph, "Bad", &vox.id),
            format!("source \"{id}\" {what}")
        );
    }
    assert_eq!(io.tracks().len(), 4);
}

#[test]
fn ts_creator_mixer_a_missing_audio_file_refuses_rather_than_mixing_silence() {
    let Lib {
        mut io,
        vox,
        bed,
        graph,
    } = two_layer_library();
    io.files.remove(&audio_path(&bed));
    assert_eq!(
        refused(&mut io, &graph, "Gone", &vox.id),
        format!(
            "the mix needs source \"{}\", which has no audio file any more",
            bed.id
        )
    );
    assert_eq!(io.tracks().len(), 2);
}

#[test]
fn ts_creator_mixer_a_broken_graph_refuses_with_the_structural_reason() {
    let Lib {
        mut io, vox, bed, ..
    } = two_layer_library();
    let mut t = layer("t1", "Narration", &vox.id);
    t.clips = vec![
        clip_of("c1", &vox.id, 0.0, 0.0),
        clip_of("c2", &bed.id, 0.0, 500.0),
    ];
    assert_eq!(
        refused(&mut io, &mono_graph(vec![t]), "Broken", &vox.id),
        "mix is not renderable: clip c1 has no length"
    );
    assert_eq!(io.tracks().len(), 2);
}

#[test]
fn ts_creator_mixer_a_mix_with_no_layers_is_refused() {
    let Lib { mut io, vox, .. } = two_layer_library();
    assert_eq!(
        refused(&mut io, &empty_mix(8000, 1), "Nothing", &vox.id),
        "an empty mix has nothing to render"
    );
    assert_eq!(io.tracks().len(), 2);
}

#[test]
fn ts_creator_mixer_untitled_and_unknown_primary_are_refused_before_writing() {
    let Lib {
        mut io, vox, graph, ..
    } = two_layer_library();
    assert_eq!(
        refused(&mut io, &graph, "   ", &vox.id),
        "give the mix a title before saving it"
    );
    assert_eq!(
        refused(&mut io, &graph, "Orphan", "trk404"),
        "no track trk404"
    );
    assert_eq!(
        refused(&mut io, &graph, "Orphan", ""),
        "no track id was given"
    );
    assert_eq!(io.tracks().len(), 2);
    assert!(!io.staged());
}

#[test]
fn ts_creator_mixer_a_muted_layer_is_reported_and_contributes_nothing() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    graph.tracks[1].muted = true;
    let r = save(&mut io, &graph, "Muted bed", &vox.id);
    assert_eq!(
        r.silent_tracks,
        [SilentTrack {
            id: "t2".into(),
            reason: "muted".into()
        }]
    );
    close(r.peak, 12000.0 / 32768.0);
}

#[test]
fn ts_creator_mixer_a_mono_mix_says_it_ignored_a_pan() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    graph.tracks[0].pan = -0.8;
    let r = save(&mut io, &graph, "Panned", &vox.id);
    assert!(r.pan_ignored);
    close(r.peak, 16000.0 / 32768.0);
}

#[test]
fn ts_creator_mixer_a_hot_mix_keeps_its_clipping_and_reports_it() {
    let (mut io, a, graph) = hot_library();
    let r = save(&mut io, &graph, "Hot", &a.id);
    assert_eq!((r.peak, r.clipped), (1.25, 8000));
    assert_eq!(r.headroom_applied, None);
}

#[test]
fn ts_creator_mixer_apply_headroom_rerenders_at_the_factor_it_reports() {
    let (mut io, a, hot) = hot_library();
    let r = save_recovered(&mut io, &hot, "Hot, recovered", &a.id);
    assert_eq!(r.headroom_applied, Some(0.8));
    assert!(r.peak <= 1.0 && r.peak >= 0.999_999, "{}", r.peak);
    assert_eq!(r.clipped, 0);
    assert_eq!(hot.master_gain, 1.0);
    let bytes = io.audio(&r.track_id);
    let pcm = parse_wav(&bytes).expect("wav").data;
    assert_eq!(i16::from_le_bytes([pcm[0], pcm[1]]), i16::MIN);
}

#[test]
fn ts_creator_mixer_the_factor_comes_from_the_pre_headroom_peak() {
    let (mut io, a, graph) = hot_library();
    let plain = save(&mut io, &graph, "Plain", &a.id);
    let recovered = save_recovered(&mut io, &graph, "Recovered", &a.id);
    assert_eq!(recovered.headroom_applied, Some(headroom_gain(plain.peak)));
    assert_ne!(recovered.peak, plain.peak);
    assert_ne!(
        Some(headroom_gain(recovered.peak)),
        recovered.headroom_applied
    );
}

#[test]
fn ts_creator_mixer_headroom_at_full_scale_reports_1_and_changes_nothing() {
    let mut io = FakeIo::default();
    let rail = seed(&mut io, "rail.wav", second(i16::MIN, MONO_8K), "Rail");
    let graph = mono_graph(vec![layer("t1", "Rail", &rail.id)]);
    let plain = save(&mut io, &graph, "Rail plain", &rail.id);
    let asked = save_recovered(&mut io, &graph, "Rail asked", &rail.id);
    assert_eq!((plain.peak, plain.clipped), (1.0, 0));
    assert_eq!(plain.headroom_applied, None);
    assert_eq!((asked.peak, asked.headroom_applied), (1.0, Some(1.0)));
    assert_eq!(io.audio(&asked.track_id), io.audio(&plain.track_id));
}

#[test]
fn ts_creator_mixer_headroom_on_a_silent_mix_applies_nothing() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    graph.tracks.truncate(1);
    graph.tracks[0].gain = 0.0;
    let r = save_recovered(&mut io, &graph, "Zeroed", &vox.id);
    assert_eq!((r.peak, r.clipped), (0.0, 0));
    assert_eq!(
        r.silent_tracks,
        [SilentTrack {
            id: "t1".into(),
            reason: "track level is at zero".into()
        }]
    );
    assert!(!keys(&r).iter().any(|k| k == "headroomApplied"));
}

// ── the mix on the wire ─────────────────────────────────────────────────────

fn wire(graph: &MixGraph) -> Value {
    serde_json::from_str(&serde_json::to_string(graph).expect("json")).expect("json")
}

fn decode_err(raw: &Value) -> String {
    decode_mix_graph(raw).expect_err("refused")
}

#[test]
fn ts_creator_mixer_a_json_round_trip_survives_intact() {
    let Lib { graph, .. } = two_layer_library();
    assert_eq!(decode_mix_graph(&wire(&graph)).expect("decode"), graph);
}

#[test]
fn ts_creator_mixer_one_malformed_part_refuses_the_whole_body() {
    let Lib { graph, .. } = two_layer_library();
    let base = wire(&graph);
    let t0 = base["tracks"][0].clone();
    let mut three = base.clone();
    three["tracks"]
        .as_array_mut()
        .expect("tracks")
        .push(json!({ "id": "t3" }));
    assert_eq!(
        decode_err(&three),
        "track 2 in that mix is not a well-formed track"
    );
    let with = |key: &str, value: Value| {
        let mut track = t0.clone();
        track[key] = value;
        let mut out = base.clone();
        out["tracks"] = json!([track]);
        out
    };
    assert_eq!(
        decode_err(&with("clips", json!([{ "id": "c1", "sourceId": "x" }]))),
        "clip 0 on track 0 in that mix is not a well-formed clip"
    );
    assert_eq!(
        decode_err(&with("envelope", json!([{ "atMs": 0 }]))),
        "envelope point 0 on track 0 in that mix is not a well-formed point"
    );
    let mut bad_bus = base.clone();
    bad_bus["buses"] = json!([{ "id": "b1", "label": "Music" }]);
    assert_eq!(
        decode_err(&bad_bus),
        "bus 0 in that mix is not a well-formed bus"
    );
}

#[test]
fn ts_creator_mixer_no_mix_no_format_or_too_much_is_named() {
    let Lib { graph, .. } = two_layer_library();
    let base = wire(&graph);
    assert_eq!(decode_err(&Value::Null), "that request carried no mix");
    assert_eq!(decode_err(&json!([])), "that request carried no mix");
    assert_eq!(
        decode_err(&json!({})),
        "that mix does not declare its audio format"
    );
    let mut partial = json!({ "sampleRate": 8000, "channels": 1, "bitsPerSample": 16 });
    assert_eq!(
        decode_err(&partial),
        "that mix does not declare a master gain"
    );
    partial["masterGain"] = json!(1);
    assert_eq!(decode_err(&partial), "that mix has no tracks or no buses");

    let t0 = base["tracks"][0].clone();
    let many = |key: &str, item: &Value, n: usize| {
        let mut out = base.clone();
        out[key] = Value::Array(vec![item.clone(); n]);
        out
    };
    let bus = json!({ "id": "b", "label": "B", "gain": 1, "muted": false });
    for (key, item, noun) in [("tracks", &t0, "tracks"), ("buses", &bus, "buses")] {
        assert_eq!(
            decode_err(&many(key, item, MAX_MIX_TRACKS + 1)),
            format!(
                "that mix carries {} {noun}, over the {MAX_MIX_TRACKS} limit",
                MAX_MIX_TRACKS + 1
            )
        );
    }
    for (key, item, max, noun) in [
        (
            "clips",
            t0["clips"][0].clone(),
            MAX_MIX_CLIPS_PER_TRACK,
            "clips",
        ),
        (
            "envelope",
            json!({ "atMs": 0, "gain": 1 }),
            MAX_WIRE_ENVELOPE,
            "envelope points",
        ),
    ] {
        let mut track = t0.clone();
        track[key] = Value::Array(vec![item; max + 1]);
        assert_eq!(
            decode_err(&many("tracks", &track, 1)),
            format!(
                "track 0 in that mix carries {} {noun}, over the {max} limit",
                max + 1
            )
        );
    }
}

#[test]
fn ts_creator_mixer_a_decoded_graph_is_what_save_accepts() {
    let Lib {
        mut io, vox, graph, ..
    } = two_layer_library();
    let decoded = decode_mix_graph(&wire(&graph)).expect("decode");
    save(&mut io, &decoded, "From the wire", &vox.id);
    assert_eq!(io.tracks().len(), 3);
}

// ── beyond the TS tests ─────────────────────────────────────────────────────

#[test]
fn char_creator_mixer_a_mix_over_the_library_limit_is_refused() {
    let Lib {
        mut io,
        vox,
        mut graph,
        ..
    } = two_layer_library();
    // 13,200 s at 16,000 bytes per second.
    graph.tracks.truncate(1);
    graph.tracks[0].clips = vec![clip_of("c1", "silence", 0.0, 13_200_000.0)];
    assert_eq!(
        refused(&mut io, &graph, "Huge", &vox.id),
        "the mix renders to 201 MB, over the 200 MB library limit"
    );
    assert!(!io.staged());
}

#[test]
fn char_creator_mixer_a_save_the_ledger_cannot_record_is_refused() {
    let mut lib = two_layer_library();
    lib.io.ledger_full = true;
    let err = refused(&mut lib.io, &lib.graph, "Mix", &lib.vox.id);
    assert_eq!(err, "Could not record that in the library ledger.");
    assert!(!lib.io.staged());
    assert_eq!(lib.io.tracks().len(), 2);
}

#[test]
fn char_creator_mixer_a_failed_stage_write_refuses_the_save() {
    let mut lib = two_layer_library();
    lib.io.disk_full = true;
    let err = refused(&mut lib.io, &lib.graph, "Mix", &lib.vox.id);
    assert_eq!(err, "could not stage the rendered mix for import");
    assert_eq!(lib.io.tracks().len(), 2);
}

#[test]
fn char_creator_mixer_the_probe_is_bounded_by_bytes() {
    let mut io = FakeIo::default();
    seed(&mut io, "old.wav", flat_wav(100, 1, MONO_8K), "Old");
    let mut new = seed(&mut io, "new.wav", flat_wav(100, 1, MONO_8K), "New");
    let id = new.id.clone();
    new.bytes = MAX_MIX_PROBE_BYTES;
    let row = json!({ "op": "add", "at": 0, "track": new });
    io.append_line(&library_ledger(BASE), &row.to_string())
        .expect("ledger");
    let r = mixer_tracks(&mut io, BASE);
    let ids: Vec<&str> = r.tracks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, [id.as_str()]);
}

#[test]
fn char_creator_mixer_a_sample_rate_past_i32_has_no_format_and_no_vote() {
    let mut io = FakeIo::default();
    seed(&mut io, "real.wav", flat_wav(100, 1, MONO_8K), "Real");
    let fmt = WavFormat {
        sample_rate: 0x8000_0001,
        ..MONO_8K
    };
    let huge = seed(&mut io, "huge.wav", flat_wav(100, 1, fmt), "Huge");
    let r = mixer_tracks(&mut io, BASE);
    assert!(unknown(&view(&r, &huge.id)));
    assert_eq!((r.sample_rate, r.channels), (Some(8000), Some(1)));
}

#[test]
fn char_creator_mixer_fractional_times_are_decoded_exactly() {
    // `durationMs` is exactly `fadeInMs + fadeOutMs`; one ulp off refuses the graph.
    let raw: Value = serde_json::from_str(
        r#"{"sampleRate":8000,"channels":1,"bitsPerSample":16,"masterGain":1,"buses":[],
            "tracks":[{"id":"t1","label":"T","gain":1,"pan":0,"muted":false,"solo":false,
            "envelope":[],"clips":[{"id":"c","sourceId":"silence","startMs":0,
            "durationMs":224.44141265924824,"srcStartMs":0,"gain":1,
            "fadeInMs":118.77191735484698,"fadeOutMs":105.66949530440127}]}]}"#,
    )
    .expect("json");
    let graph = decode_mix_graph(&raw).expect("decode");
    assert_eq!(validate_mix(&graph), Vec::<String>::new());
    let c = &graph.tracks[0].clips[0];
    assert_eq!(
        [c.duration_ms, c.fade_in_ms, c.fade_out_ms],
        [
            224.441_412_659_248_24,
            118.771_917_354_846_98,
            105.669_495_304_401_27
        ]
    );
}
