// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_editor.test.ts`.
use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_media::creator_editor::*;
use lucid_media::creator_library::{
    AddTrackInput, CreatorTrack, LibraryIo, TrackKind, TrackOrigin, add_track, fold_library,
    library_audio_dir, library_ledger,
};
use lucid_media::timeline::{
    AlignSource, AlignedBy, DERIVED_CONFIDENCE_CEILING, MeasuredWord, ReplaceSpanInput,
    TimelineClip, TimelineDoc, doc_duration_ms, replace_span,
};
use lucid_media::tts_backend::{WavFormat, build_wav, parse_wav};
use serde_json::{Value, json};

const BASE: &str = "/data";
const MONO_8K: WavFormat = WavFormat {
    channels: 1,
    sample_rate: 8000,
    bits_per_sample: 16,
};
const STEREO_44K: WavFormat = WavFormat {
    channels: 2,
    sample_rate: 44100,
    bits_per_sample: 16,
};
const LYRIC: &str = "one two three four";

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
    fn ledger(&mut self) -> String {
        self.read_text(&library_ledger(BASE))
    }
    fn tracks(&mut self) -> Vec<CreatorTrack> {
        fold_library(&self.ledger())
    }
    fn track(&mut self, id: &str) -> CreatorTrack {
        self.tracks()
            .into_iter()
            .find(|t| t.id == id)
            .expect("track")
    }
    fn staged(&self) -> bool {
        self.files
            .keys()
            .any(|p| p.starts_with(&editor_stage_dir(BASE)))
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

/// `ms` of a 220 Hz tone at `amp`, or silence when `amp` is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a small test signal"
)]
fn pcm_ms(ms: f64, amp: f64, fmt: WavFormat) -> Vec<u8> {
    let frames = (ms / 1000.0 * f64::from(fmt.sample_rate)).round() as usize;
    let stride = usize::from(fmt.bits_per_sample >> 3);
    let channels = usize::from(fmt.channels);
    let mut out = vec![0; frames * channels * stride];
    for i in 0..frames {
        let angle = i as f64 / f64::from(fmt.sample_rate) * std::f64::consts::TAU * 220.0;
        let v = (amp * angle.sin()).round() as i16;
        for c in 0..channels {
            let o = (i * channels + c) * stride;
            out[o..o + 2].copy_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// A WAV with `bursts` speech runs of 200 ms, each followed by 150 ms of silence.
fn speech_wav(fmt: WavFormat, bursts: usize) -> Vec<u8> {
    let one = [pcm_ms(200.0, 12000.0, fmt), pcm_ms(150.0, 0.0, fmt)].concat();
    build_wav(fmt, &one.repeat(bursts))
}

fn audio_path(t: &CreatorTrack) -> String {
    format!("{}/{}", library_audio_dir(BASE), t.file)
}

fn seed_with(io: &mut FakeIo, name: &str, bytes: Vec<u8>, input: AddTrackInput) -> CreatorTrack {
    let source_path = format!("/in/{name}");
    io.files.insert(source_path.clone(), bytes);
    let r = add_track(
        io,
        BASE,
        &AddTrackInput {
            source_path,
            ..input
        },
    );
    r.track.expect("seed")
}

fn seed(io: &mut FakeIo, name: &str, bytes: Vec<u8>, title: &str) -> CreatorTrack {
    let input = AddTrackInput {
        title: Some(title.to_owned()),
        ..AddTrackInput::default()
    };
    seed_with(io, name, bytes, input)
}

fn vox(io: &mut FakeIo) -> CreatorTrack {
    seed(io, "vox.wav", speech_wav(MONO_8K, 4), "Vox")
}

fn open_input(track_id: &str, text: Option<&str>, buckets: Option<f64>) -> OpenEditorInput {
    OpenEditorInput {
        track_id: track_id.to_owned(),
        text: text.map(str::to_owned),
        buckets,
    }
}

fn open(io: &mut FakeIo, track_id: &str, text: Option<&str>) -> EditorSession {
    open_editor(io, BASE, &open_input(track_id, text, None)).expect("session")
}

fn open_err(io: &mut FakeIo, track_id: &str) -> String {
    open_editor(io, BASE, &open_input(track_id, Some(LYRIC), None)).expect_err("refused")
}

fn save(
    io: &mut FakeIo,
    track_id: &str,
    doc: &TimelineDoc,
    title: &str,
) -> Result<SavedEdit, String> {
    save_edit(
        io,
        BASE,
        &SaveEditInput {
            track_id: track_id.to_owned(),
            doc: doc.clone(),
            title: title.to_owned(),
            prompt: None,
        },
    )
}

/// The duration a render must have, from the document: whole frames per clip.
fn expected_render_ms(doc: &TimelineDoc) -> f64 {
    let rate = f64::from(doc.sample_rate);
    let frames: f64 = doc
        .clips
        .iter()
        .map(|c| ((c.end_ms - c.start_ms) / 1000.0 * rate).round())
        .sum();
    (frames / rate * 1000.0).round()
}

fn with_source(doc: &TimelineDoc, source_id: &str) -> TimelineDoc {
    let mut out = doc.clone();
    for c in &mut out.clips {
        source_id.clone_into(&mut c.source_id);
    }
    out
}

// ── opening ─────────────────────────────────────────────────────────────────

#[test]
fn ts_creator_editor_a_real_wav_yields_words_waveform_and_provenance() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let s = open(&mut io, &track.id, Some(LYRIC));
    assert_eq!(s.doc.items.len(), 4);
    assert_eq!(s.doc.clips.len(), 1);
    assert_eq!(s.doc.clips[0].source_id, track.id);
    assert_eq!(s.doc.sample_rate, 8000);
    assert_eq!(s.duration_ms, 1400.0);
    assert_eq!(s.peaks.len(), DEFAULT_PEAK_BUCKETS);
    assert!(s.peaks.iter().any(|&v| v > 0.0));
    assert_eq!(s.mime, "audio/wav");
    assert_eq!(
        STANDARD.decode(&s.audio_b64).expect("base64"),
        io.files[&audio_path(&track)]
    );
    assert!(s.note.contains("derived locally"), "{}", s.note);
    assert!(s.note.contains("4 word(s)"), "{}", s.note);
    for it in &s.doc.items {
        assert_eq!(it.source, AlignSource::Derived);
        assert!(it.confidence <= DERIVED_CONFIDENCE_CEILING);
    }
}

#[test]
fn ts_creator_editor_no_text_is_said_out_loud() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let s = open(&mut io, &track.id, None);
    assert_eq!(s.doc.items.len(), 0);
    assert_eq!(s.note, NO_TEXT_NOTE);
    assert_eq!(s.peaks.len(), DEFAULT_PEAK_BUCKETS);
}

#[test]
fn ts_creator_editor_lyrics_are_the_fallback_and_supplied_text_wins() {
    let mut io = FakeIo::default();
    let input = AddTrackInput {
        title: Some("Vox".into()),
        lyrics: Some(LYRIC.into()),
        ..AddTrackInput::default()
    };
    let track = seed_with(&mut io, "vox.wav", speech_wav(MONO_8K, 4), input);
    assert_eq!(open(&mut io, &track.id, None).doc.items.len(), 4);
    let words: Vec<String> = open(&mut io, &track.id, Some("five six"))
        .doc
        .items
        .into_iter()
        .map(|i| i.text)
        .collect();
    assert_eq!(words, ["five", "six"]);
}

#[test]
fn ts_creator_editor_an_mp3_is_refused_by_name() {
    let mut io = FakeIo::default();
    let track = seed(&mut io, "song.mp3", b"ID3-bytes".to_vec(), "Neon Skyline");
    assert_eq!(
        open_err(&mut io, &track.id),
        "the editor works on 16-bit PCM WAV; \"Neon Skyline\" is audio/mpeg"
    );
}

#[test]
fn ts_creator_editor_a_24_bit_wav_is_refused_with_its_depth() {
    let mut io = FakeIo::default();
    let fmt = WavFormat {
        bits_per_sample: 24,
        ..MONO_8K
    };
    let wav = build_wav(fmt, &pcm_ms(500.0, 9000.0, fmt));
    let track = seed(&mut io, "hires.wav", wav, "Hi-Res");
    assert_eq!(
        open_err(&mut io, &track.id),
        "the editor works on 16-bit PCM WAV; \"Hi-Res\" is 24-bit"
    );
}

#[test]
fn ts_creator_editor_an_unknown_or_missing_id_says_so() {
    let mut io = FakeIo::default();
    assert_eq!(open_err(&mut io, "trk404"), "no track trk404");
    assert_eq!(open_err(&mut io, "  "), "no track id was given");
}

#[test]
fn ts_creator_editor_the_bucket_count_is_clamped() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    for (asked, got) in [
        (1.0, 40),
        (9_999_999.0, 2000),
        (120.0, 120),
        (f64::NAN, 400),
    ] {
        let s =
            open_editor(&mut io, BASE, &open_input(&track.id, None, Some(asked))).expect("session");
        assert_eq!(s.peaks.len(), got, "{asked}");
    }
}

#[test]
fn ts_creator_editor_sources_offer_only_renderable_tracks() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let take_two = seed(&mut io, "take2.wav", speech_wav(MONO_8K, 2), "Take 2");
    seed(&mut io, "wide.wav", speech_wav(STEREO_44K, 1), "Wide");
    seed(&mut io, "other.mp3", b"ID3".to_vec(), "Other");
    let empty = seed(&mut io, "empty.wav", build_wav(MONO_8K, &[]), "Empty");
    let s = open(&mut io, &track.id, Some(LYRIC));
    let offered: Vec<(&str, Option<f64>)> = s
        .sources
        .iter()
        .map(|x| (x.id.as_str(), x.duration_ms))
        .collect();
    assert_eq!(
        offered,
        [
            (empty.id.as_str(), None),
            (take_two.id.as_str(), Some(700.0))
        ]
    );
}

// ── saving ──────────────────────────────────────────────────────────────────

#[test]
fn ts_creator_editor_the_render_is_appended_as_a_remix() {
    let mut io = FakeIo::default();
    let input = AddTrackInput {
        title: Some("Vox".into()),
        origin: Some(TrackOrigin::Elevenlabs),
        ..AddTrackInput::default()
    };
    let track = seed_with(&mut io, "vox.wav", speech_wav(MONO_8K, 4), input);
    let before = io.files[&audio_path(&track)].clone();
    let s = open(&mut io, &track.id, Some(LYRIC));
    let r = save_edit(
        &mut io,
        BASE,
        &SaveEditInput {
            track_id: track.id.clone(),
            doc: s.doc.clone(),
            title: "Vox (edit)".into(),
            prompt: Some("tighten the second line".into()),
        },
    )
    .expect("saved");
    assert_eq!(r.duration_ms, expected_render_ms(&s.doc));
    let saved = io.track(&r.track_id);
    assert_eq!(
        usize::try_from(r.bytes).expect("small"),
        io.files[&audio_path(&saved)].len()
    );
    assert_eq!(io.tracks().len(), 2);
    assert_eq!(saved.kind, TrackKind::Remix);
    assert_eq!(saved.parent_id.as_deref(), Some(track.id.as_str()));
    assert_eq!(saved.origin, TrackOrigin::Elevenlabs);
    assert_eq!(
        (saved.title.as_str(), saved.mime.as_str()),
        ("Vox (edit)", "audio/wav")
    );
    assert_eq!(saved.prompt, "tighten the second line");
    assert_eq!(saved.lyrics, LYRIC);
    let parent = io.track(&track.id);
    assert_eq!(parent.kind, TrackKind::Original);
    assert_eq!(
        (parent.parent_id.as_deref(), parent.title.as_str()),
        (None, "Vox")
    );
    assert_eq!(io.files[&audio_path(&track)], before);
    assert!(!io.staged());
}

#[test]
fn ts_creator_editor_a_span_replaced_from_another_take_renders_and_reopens() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let take_two = seed(&mut io, "take2.wav", speech_wav(MONO_8K, 2), "Take 2");
    let s = open(&mut io, &track.id, Some(LYRIC));
    let doc = replace_span(
        &s.doc,
        &[&s.doc.items[1].id],
        &ReplaceSpanInput {
            source_id: take_two.id.clone(),
            duration_ms: 500.0,
            prompt: "re-sing line two".into(),
            src_start_ms: None,
            gain: None,
        },
    )
    .expect("replace");
    assert!(
        doc.clips
            .iter()
            .any(|c| c.source_id == take_two.id && c.prompt.as_deref() == Some("re-sing line two"))
    );
    let r = save(&mut io, &track.id, &doc, "Vox (line two)").expect("saved");
    assert_eq!(r.duration_ms, expected_render_ms(&doc));
    assert_ne!(doc_duration_ms(&doc), s.duration_ms);
    let saved = io.track(&r.track_id);
    let wav = parse_wav(&io.files[&audio_path(&saved)]).expect("wav").fmt;
    assert_eq!(wav, MONO_8K);
    let reopened = open(&mut io, &r.track_id, None);
    assert_eq!(reopened.duration_ms, r.duration_ms);
    assert_eq!(reopened.doc.items.len(), 4);
    assert!(reopened.sources.iter().any(|x| x.id == track.id));
}

#[test]
fn ts_creator_editor_a_source_the_library_does_not_hold_refuses_by_id() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let s = open(&mut io, &track.id, Some(LYRIC));
    let err = save(
        &mut io,
        &track.id,
        &with_source(&s.doc, "trk-ghost"),
        "Ghost",
    )
    .expect_err("refused");
    assert_eq!(
        err,
        "the timeline needs source \"trk-ghost\", which is not in the library"
    );
    assert_eq!(io.tracks().len(), 1);
}

#[test]
fn ts_creator_editor_a_source_in_the_wrong_format_names_both() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let wide = seed(&mut io, "wide.wav", speech_wav(STEREO_44K, 1), "Wide");
    let mp3 = seed(&mut io, "other.mp3", b"ID3".to_vec(), "Other");
    let s = open(&mut io, &track.id, Some(LYRIC));
    let err = save(
        &mut io,
        &track.id,
        &with_source(&s.doc, &wide.id),
        "Wide edit",
    )
    .expect_err("refused");
    assert_eq!(
        err,
        format!(
            "source \"{}\" is 44100Hz/2ch/16-bit, the timeline is 8000Hz/1ch/16-bit",
            wide.id
        )
    );
    let err = save(
        &mut io,
        &track.id,
        &with_source(&s.doc, &mp3.id),
        "Mp3 edit",
    )
    .expect_err("refused");
    assert_eq!(
        err,
        format!(
            "the timeline needs source \"{}\", which is audio/mpeg, not 16-bit PCM WAV",
            mp3.id
        )
    );
    assert_eq!(io.tracks().len(), 3);
}

#[test]
fn ts_creator_editor_a_broken_document_refuses_with_its_first_reason() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let mut doc = open(&mut io, &track.id, Some(LYRIC)).doc;
    for c in &mut doc.clips {
        c.start_ms = 25.0;
        c.end_ms += 25.0;
    }
    let err = save(&mut io, &track.id, &doc, "Broken").expect_err("refused");
    assert!(err.contains("the timeline is not saveable:"), "{err}");
    assert!(err.contains("starts at 25, expected 0"), "{err}");
    assert_eq!(io.tracks().len(), 1);
}

#[test]
fn ts_creator_editor_untitled_and_unknown_parent_are_refused_before_writing() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let s = open(&mut io, &track.id, Some(LYRIC));
    assert_eq!(
        save(&mut io, &track.id, &s.doc, "   ").expect_err("untitled"),
        "give the edit a title before saving it"
    );
    assert_eq!(
        save(&mut io, "trk404", &s.doc, "Orphan").expect_err("orphan"),
        "no track trk404"
    );
    assert_eq!(io.tracks().len(), 1);
    assert!(!io.staged());
}

// ── the document on the wire ────────────────────────────────────────────────

fn opened() -> (FakeIo, CreatorTrack, EditorSession) {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let session = open(&mut io, &track.id, Some(LYRIC));
    (io, track, session)
}

fn wire(doc: &TimelineDoc) -> Value {
    serde_json::from_str(&serde_json::to_string(doc).expect("json")).expect("json")
}

fn with(doc: &TimelineDoc, key: &str, value: Value) -> Value {
    let mut out = wire(doc);
    out[key] = value;
    out
}

fn decode_err(raw: &Value) -> String {
    decode_timeline_doc(raw).expect_err("refused")
}

#[test]
fn ts_creator_editor_a_json_round_trip_survives_intact() {
    let (_, _, session) = opened();
    assert_eq!(
        decode_timeline_doc(&wire(&session.doc)).expect("decode"),
        session.doc
    );
}

#[test]
fn ts_creator_editor_one_malformed_word_or_clip_refuses_the_body() {
    let (_, _, session) = opened();
    let first = wire(&session.doc)["items"][0].clone();
    let bad = with(
        &session.doc,
        "items",
        json!([first, { "id": "item-2", "text": "two" }]),
    );
    assert_eq!(
        decode_err(&bad),
        "item 1 in that timeline is not a well-formed word"
    );
    let bad = with(
        &session.doc,
        "clips",
        json!([{ "id": "clip-1", "startMs": 0 }]),
    );
    assert_eq!(
        decode_err(&bad),
        "clip 0 in that timeline is not a well-formed region"
    );
}

#[test]
fn ts_creator_editor_no_timeline_no_format_or_too_much_is_named() {
    let (_, _, session) = opened();
    assert_eq!(decode_err(&Value::Null), "that request carried no timeline");
    assert_eq!(decode_err(&json!([])), "that request carried no timeline");
    assert_eq!(
        decode_err(&json!({ "items": [], "clips": [] })),
        "that timeline does not declare its audio format"
    );
    assert_eq!(
        decode_err(&json!({ "sampleRate": 8000, "channels": 1, "bitsPerSample": 16 })),
        "that timeline has no words or no clips"
    );
    let base = wire(&session.doc);
    for (key, max, noun) in [
        ("items", MAX_WIRE_ITEMS, "words"),
        ("clips", MAX_WIRE_CLIPS, "clips"),
    ] {
        let many = vec![base[key][0].clone(); max + 1];
        assert_eq!(
            decode_err(&with(&session.doc, key, Value::Array(many))),
            format!(
                "that timeline carries {} {noun}, over the {max} limit",
                max + 1
            )
        );
    }
}

#[test]
fn ts_creator_editor_a_decoded_document_is_what_save_accepts() {
    let (mut io, track, session) = opened();
    let decoded = decode_timeline_doc(&wire(&session.doc)).expect("decode");
    save(&mut io, &track.id, &decoded, "From the wire").expect("saved");
    assert_eq!(io.tracks().len(), 2);
}

#[test]
fn ts_creator_editor_a_measured_document_keeps_aligned_by_and_a_bad_one_refuses() {
    let (mut io, track, session) = opened();
    let sha = "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb";
    let mut measured = wire(&session.doc);
    measured["items"][0]["source"] = json!("measured");
    measured["items"][0]["confidence"] = json!(0.93);
    measured["alignedBy"] = json!({ "provider": "whistle", "modelSha256": sha });
    let doc = decode_timeline_doc(&measured).expect("decode");
    assert_eq!(doc.items[0].source, AlignSource::Measured);
    assert_eq!(doc.items[0].confidence, 0.93);
    assert_eq!(
        doc.aligned_by,
        Some(AlignedBy {
            provider: "whistle".into(),
            model_sha256: sha.into()
        })
    );
    save(&mut io, &track.id, &doc, "Measured").expect("saved");
    for bad in [
        json!({ "provider": "whistle", "modelSha256": "b6e02f" }),
        json!({ "provider": "whistle", "modelSha256": sha.to_uppercase() }),
        json!("whistle"),
        Value::Null,
    ] {
        measured["alignedBy"] = bad;
        assert_eq!(
            decode_err(&measured),
            "that timeline's alignedBy is not a provider plus a sha256"
        );
    }
}

// ── measured alignment through a fake transcriber ───────────────────────────

fn source(name: &str) -> AlignSource {
    serde_json::from_value(json!(name)).expect("source")
}

struct FakeTranscriber {
    words: Vec<MeasuredWord>,
    reject: Option<String>,
    calls: Vec<(usize, Vec<String>, Option<String>)>,
}

impl WhistleTranscriber for FakeTranscriber {
    fn model_sha256(&self) -> &'static str {
        "b6e02f048568"
    }
    fn transcribe(
        &mut self,
        pcm16k: &[f32],
        opts: &WhistleOptions<'_>,
    ) -> Result<WhistleTranscript, String> {
        self.calls.push((
            pcm16k.len(),
            opts.keywords.to_vec(),
            opts.language.map(str::to_owned),
        ));
        if let Some(reason) = &self.reject {
            return Err(reason.clone());
        }
        Ok(WhistleTranscript {
            text: self
                .words
                .iter()
                .map(|w| w.word.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            language: "en".into(),
            words: self.words.clone(),
            windows: 1,
        })
    }
}

fn heard() -> FakeTranscriber {
    let words = [
        ("One", 0.0, 200.0, 0.95),
        ("two", 350.0, 550.0, 0.9),
        ("three,", 700.0, 900.0, 0.85),
        ("four.", 1050.0, 1250.0, 0.8),
    ];
    FakeTranscriber {
        words: words
            .into_iter()
            .map(|(word, start_ms, end_ms, probability)| MeasuredWord {
                word: word.into(),
                start_ms,
                end_ms,
                probability,
            })
            .collect(),
        reject: None,
        calls: Vec::new(),
    }
}

fn measure(
    io: &mut FakeIo,
    track_id: &str,
    text: Option<&str>,
    language: Option<&str>,
    t: &mut FakeTranscriber,
) -> Result<MeasuredEditorAlignment, String> {
    let input = MeasureEditorInput {
        track_id: track_id.into(),
        text: text.map(str::to_owned),
        language: language.map(str::to_owned),
    };
    measure_editor_alignment(io, BASE, &input, t)
}

#[test]
fn ts_creator_editor_an_8k_track_is_resampled_for_the_model_only() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let mut t = heard();
    let r = measure(&mut io, &track.id, Some(LYRIC), Some("en"), &mut t).expect("measured");
    let keywords = ["one", "two", "three", "four"].map(str::to_owned).to_vec();
    assert_eq!(t.calls, [(1400 * 16, keywords, Some("en".to_owned()))]);
    assert_eq!(r.track_id, track.id);
    assert!(r.items.iter().all(|i| i.source == AlignSource::Measured));
    let confidences: Vec<f64> = r.items.iter().map(|i| i.confidence).collect();
    assert_eq!(confidences, [0.95, 0.9, 0.85, 0.8]);
    let second = &r.items[1];
    assert_eq!(
        (second.text.as_str(), second.start_ms, second.end_ms),
        ("two", 350.0, 550.0)
    );
    assert_eq!((r.matched, r.interpolated), (4, 0));
    assert_eq!(
        r.note,
        "measured in-process by Whistle: 4 of 4 words matched, 0 interpolated"
    );
    assert_eq!(r.aligned_by.provider, "whistle");
    assert_eq!(r.aligned_by.model_sha256, "b6e02f048568");
    assert_eq!(r.transcript, "One two three, four.");
    assert_eq!((r.language.as_str(), r.windows), ("en", 1));
    let stored = parse_wav(&io.files[&audio_path(&track)]).expect("wav").fmt;
    assert_eq!(stored.sample_rate, 8000);
}

#[test]
fn ts_creator_editor_a_44k_stereo_track_is_folded_to_mono_16k() {
    let mut io = FakeIo::default();
    let track = seed(&mut io, "wide.wav", speech_wav(STEREO_44K, 4), "Wide");
    let mut t = heard();
    measure(&mut io, &track.id, Some(LYRIC), Some(""), &mut t).expect("measured");
    // round(round(1.4 * 44100) * 16000 / 44100)
    assert_eq!(t.calls[0].0, 22400);
    assert_eq!(t.calls[0].2, None);
}

#[test]
fn ts_creator_editor_a_substituted_word_falls_back_to_derived() {
    let mut io = FakeIo::default();
    let input = AddTrackInput {
        title: Some("Vox".into()),
        lyrics: Some(LYRIC.into()),
        ..AddTrackInput::default()
    };
    let track = seed_with(&mut io, "vox.wav", speech_wav(MONO_8K, 4), input);
    let mut t = heard();
    t.words[2].word = "free".into();
    let r = measure(&mut io, &track.id, None, None, &mut t).expect("measured");
    let sources: Vec<AlignSource> = r.items.iter().map(|i| i.source).collect();
    assert_eq!(
        sources,
        ["measured", "measured", "derived", "measured"].map(source)
    );
    assert!(r.items[2].confidence <= DERIVED_CONFIDENCE_CEILING);
    assert_eq!((r.matched, r.interpolated), (3, 1));
}

#[test]
fn ts_creator_editor_keywords_are_distinct_normalized_and_capped() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let mut t = heard();
    let many: Vec<String> = (0..100).map(|i| format!("W{i}")).collect();
    let text = format!("Hello, hello! HELLO \"world\" {}", many.join(" "));
    measure(&mut io, &track.id, Some(&text), None, &mut t).expect("measured");
    let kw = &t.calls[0].1;
    assert_eq!(kw[..2], ["hello", "world"]);
    assert_eq!(kw.len(), MAX_ALIGN_KEYWORDS);
    let distinct: std::collections::HashSet<&String> = kw.iter().collect();
    assert_eq!(distinct.len(), MAX_ALIGN_KEYWORDS);
}

#[test]
fn ts_creator_editor_no_text_refuses_before_the_model_is_asked() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let mut t = heard();
    let err = measure(&mut io, &track.id, None, None, &mut t).expect_err("refused");
    assert_eq!(err, NO_TEXT_NOTE);
    assert_eq!(t.calls.len(), 0);
}

#[test]
fn ts_creator_editor_the_audio_refusals_apply_verbatim() {
    let mut io = FakeIo::default();
    let mut t = heard();
    let mp3 = seed(&mut io, "song.mp3", b"ID3-bytes".to_vec(), "Neon Skyline");
    let fmt = WavFormat {
        bits_per_sample: 24,
        ..MONO_8K
    };
    let wav = build_wav(fmt, &pcm_ms(500.0, 9000.0, fmt));
    let hires = seed(&mut io, "hires.wav", wav, "Hi-Res");
    for (id, want) in [
        (
            mp3.id.as_str(),
            "the editor works on 16-bit PCM WAV; \"Neon Skyline\" is audio/mpeg",
        ),
        (
            hires.id.as_str(),
            "the editor works on 16-bit PCM WAV; \"Hi-Res\" is 24-bit",
        ),
        ("trk404", "no track trk404"),
    ] {
        let err = measure(&mut io, id, Some(LYRIC), None, &mut t).expect_err("refused");
        assert_eq!(err, want);
    }
    assert_eq!(t.calls.len(), 0);
}

#[test]
fn ts_creator_editor_a_rejecting_worker_becomes_a_refusal() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let mut t = heard();
    t.reject = Some("Whistle worker exited (code 1)".into());
    let err = measure(&mut io, &track.id, Some(LYRIC), None, &mut t).expect_err("refused");
    assert_eq!(err, "Whistle worker exited (code 1)");
}

// ── beyond the TS tests ─────────────────────────────────────────────────────

#[test]
fn char_creator_editor_the_session_serializes_for_the_renderer_and_debug_hides_audio() {
    let (mut io, _, _) = opened();
    seed(&mut io, "empty.wav", build_wav(MONO_8K, &[]), "Empty");
    let session = open(&mut io, "trk1", None);
    let v = serde_json::to_value(&session).expect("json");
    let mut keys: Vec<&str> = v
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "audioB64",
            "doc",
            "durationMs",
            "mime",
            "note",
            "peaks",
            "sources",
            "title",
            "trackId"
        ]
    );
    assert_eq!(v["sources"][0]["durationMs"], Value::Null);
    let shown = format!("{session:?}");
    assert!(!shown.contains(&session.audio_b64[..32]), "{shown}");
}

#[test]
fn char_creator_editor_unreadable_audio_is_refused_by_name() {
    let mut io = FakeIo::default();
    let junk = seed(&mut io, "junk.wav", b"not a wav".to_vec(), "Junk");
    let zero = WavFormat {
        channels: 0,
        ..MONO_8K
    };
    let flat = seed(&mut io, "flat.wav", build_wav(zero, &[0; 4]), "Flat");
    for id in [&junk.id, &flat.id] {
        assert!(open_err(&mut io, id).ends_with("is not a readable RIFF/WAVE file"));
    }
    let gone = vox(&mut io);
    io.files.remove(&audio_path(&gone));
    assert_eq!(
        open_err(&mut io, &gone.id),
        "the audio file for \"Vox\" is missing"
    );
}

#[test]
fn char_creator_editor_a_failed_stage_write_appends_nothing() {
    let (mut io, track, session) = opened();
    io.disk_full = true;
    assert_eq!(
        save(&mut io, &track.id, &session.doc, "Edit").expect_err("full"),
        "could not stage the rendered edit for import"
    );
    assert_eq!(io.tracks().len(), 1);
}

#[test]
fn char_creator_editor_a_render_over_the_library_limit_is_refused() {
    let (mut io, track, session) = opened();
    let mut doc = session.doc;
    doc.items.clear();
    doc.clips = vec![TimelineClip {
        source_id: "silence".into(),
        end_ms: 13_200_000.0,
        ..doc.clips[0].clone()
    }];
    assert_eq!(
        save(&mut io, &track.id, &doc, "Huge").expect_err("too big"),
        "the edit renders to 201 MB, over the 200 MB library limit"
    );
    assert!(!io.staged());
}

#[test]
fn char_creator_editor_a_fractional_or_negative_audio_format_is_refused() {
    let (_, _, session) = opened();
    for (key, value) in [
        ("sampleRate", json!(8000.5)),
        ("sampleRate", json!(-1)),
        ("channels", json!(70000)),
        ("bitsPerSample", json!(16.5)),
    ] {
        assert_eq!(
            decode_err(&with(&session.doc, key, value)),
            "that timeline does not declare its audio format"
        );
    }
}

#[test]
fn char_creator_editor_an_alignment_too_large_to_compute_is_refused() {
    let mut io = FakeIo::default();
    let track = vox(&mut io);
    let mut t = heard();
    t.words = vec![t.words[0].clone(); 10_000];
    let text = "word ".repeat(10_000);
    let err = measure(&mut io, &track.id, Some(&text), None, &mut t).expect_err("refused");
    assert_eq!(err, "that text is too long to align against this recording");
}

#[test]
fn char_creator_editor_a_save_the_ledger_cannot_record_is_refused() {
    let (mut io, track, session) = opened();
    io.ledger_full = true;
    let err = save(&mut io, &track.id, &session.doc, "Edit").expect_err("unrecorded");
    assert_eq!(err, "Could not record that in the library ledger.");
    assert!(!io.staged());
    let orphans = io
        .files
        .keys()
        .filter(|p| p.starts_with(&library_audio_dir(BASE)) && **p != audio_path(&track))
        .count();
    assert_eq!(orphans, 0);
}

#[test]
fn char_creator_editor_a_low_declared_rate_is_refused_before_the_model() {
    let mut io = FakeIo::default();
    let slow = |sample_rate| WavFormat {
        sample_rate,
        ..MONO_8K
    };
    for (rate, frames, measured) in [(1, 10, false), (3999, 3999, false), (4000, 4000, true)] {
        let wav = build_wav(slow(rate), &vec![0; frames * 2]);
        let track = seed(&mut io, "slow.wav", wav, "Slow");
        let mut t = heard();
        let r = measure(&mut io, &track.id, Some(LYRIC), None, &mut t);
        if measured {
            r.expect("measured");
            assert_eq!(t.calls[0].0, frames * 4);
        } else {
            assert_eq!(
                r.expect_err("refused"),
                format!("that recording declares {rate}Hz; measuring needs at least 4000Hz")
            );
            assert_eq!(t.calls.len(), 0);
        }
    }
}

#[test]
fn char_creator_editor_a_source_with_no_audio_file_refuses_the_save_by_name() {
    let (mut io, track, session) = opened();
    io.files.remove(&audio_path(&track));
    let err = save(&mut io, &track.id, &session.doc, "Edit").expect_err("gone");
    assert_eq!(
        err,
        format!(
            "the timeline needs source \"{}\", which has no audio file any more",
            track.id
        )
    );
}

/// Give a seeded track the ledger size `bytes`.
fn resize(io: &mut FakeIo, mut track: CreatorTrack, bytes: u64) {
    track.bytes = bytes;
    let row = json!({ "op": "add", "at": 0, "track": track });
    io.append_line(&library_ledger(BASE), &row.to_string())
        .expect("ledger");
}

#[test]
fn char_creator_editor_the_source_probe_is_bounded_by_count() {
    let mut io = FakeIo::default();
    let own = vox(&mut io);
    for i in 0..MAX_SOURCE_PROBES + 2 {
        seed(
            &mut io,
            &format!("s{i}.wav"),
            speech_wav(MONO_8K, 1),
            "Source",
        );
    }
    let session = open(&mut io, &own.id, None);
    assert_eq!(session.sources.len(), MAX_SOURCE_PROBES);
}

#[test]
fn char_creator_editor_the_source_probe_is_bounded_by_bytes() {
    let mut io = FakeIo::default();
    let own = vox(&mut io);
    seed(&mut io, "old.wav", speech_wav(MONO_8K, 1), "Old");
    let new = seed(&mut io, "new.wav", speech_wav(MONO_8K, 1), "New");
    let id = new.id.clone();
    resize(&mut io, new, MAX_SOURCE_PROBE_BYTES);
    let session = open(&mut io, &own.id, None);
    let ids: Vec<&str> = session.sources.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [id.as_str()]);
}
