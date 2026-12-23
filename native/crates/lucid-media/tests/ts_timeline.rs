// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `harness/creator/timeline.test.ts`.
use std::collections::HashMap;

use lucid_media::timeline::*;
use lucid_media::tts_backend::{WavFormat, build_wav, parse_wav};

/// 1000 Hz keeps 1 ms = 1 sample.
const FMT: WavFormat = WavFormat {
    channels: 1,
    sample_rate: 1000,
    bits_per_sample: 16,
};
const FRAME: usize = 2;

/// Sample values are `base + i`, so a byte range identifies the source region it came from.
fn ramp_wav(samples: u16, base: u16) -> Vec<u8> {
    let data: Vec<u8> = (0..samples)
        .flat_map(|i| base.wrapping_add(i).to_le_bytes())
        .collect();
    build_wav(FMT, &data)
}

fn source(wav: &[u8]) -> SourceAudio {
    let w = parse_wav(wav).expect("wav");
    SourceAudio {
        fmt: w.fmt,
        data: w.data.to_vec(),
    }
}

/// Tone bursts separated by silence, `(loud, ms)`.
fn burst_data(pattern: &[(bool, u16)]) -> Vec<u8> {
    pattern
        .iter()
        .flat_map(|&(loud, ms)| {
            (0..ms).map(move |i| {
                if !loud {
                    0_i16
                } else if i % 2 == 0 {
                    12000
                } else {
                    -12000
                }
            })
        })
        .flat_map(i16::to_le_bytes)
        .collect()
}

fn items(spec: &[(&str, f64, f64)]) -> Vec<TimelineItem> {
    spec.iter()
        .enumerate()
        .map(|(i, &(text, start_ms, end_ms))| TimelineItem {
            id: format!("item-{}", i + 1),
            text: text.to_owned(),
            start_ms,
            end_ms,
            confidence: 1.0,
            source: AlignSource::Vendor,
            locked: false,
        })
        .collect()
}

fn doc_of(source_id: &str, duration_ms: f64, items: Vec<TimelineItem>) -> TimelineDoc {
    doc_from_source(source_id, FMT, duration_ms, items, None)
}

/// Four words over 400 ms of ramp audio.
fn fixture() -> (TimelineDoc, HashMap<String, SourceAudio>) {
    let doc = doc_of(
        "take-1",
        400.0,
        items(&[
            ("Ship", 0.0, 100.0),
            ("it", 100.0, 200.0),
            ("on", 200.0, 300.0),
            ("Friday", 300.0, 400.0),
        ]),
    );
    let sources = HashMap::from([("take-1".to_owned(), source(&ramp_wav(400, 1000)))]);
    (doc, sources)
}

fn rendered(doc: &TimelineDoc, sources: &HashMap<String, SourceAudio>) -> Vec<u8> {
    let wav = render_timeline(doc, sources).expect("render");
    parse_wav(&wav).expect("wav").data.to_vec()
}

/// Sample `i` of 16-bit PCM.
fn at(data: &[u8], i: usize) -> i16 {
    i16::from_le_bytes([data[i * FRAME], data[i * FRAME + 1]])
}

fn replace(
    doc: &TimelineDoc,
    ids: &[&str],
    source_id: &str,
    duration_ms: f64,
    prompt: &str,
) -> OpResult {
    replace_span(
        doc,
        ids,
        &ReplaceSpanInput {
            source_id: source_id.to_owned(),
            duration_ms,
            prompt: prompt.to_owned(),
            src_start_ms: None,
            gain: None,
        },
    )
}

fn texts_by_time(doc: &TimelineDoc) -> Vec<&str> {
    let mut sorted: Vec<&TimelineItem> = doc.items.iter().collect();
    sorted.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    sorted.iter().map(|i| i.text.as_str()).collect()
}

fn texts(items: &[TimelineItem]) -> Vec<&str> {
    items.iter().map(|i| i.text.as_str()).collect()
}

fn times(items: &[TimelineItem]) -> Vec<(f64, f64)> {
    items.iter().map(|i| (i.start_ms, i.end_ms)).collect()
}

fn sources_of(items: &[TimelineItem]) -> Vec<AlignSource> {
    items.iter().map(|i| i.source).collect()
}

fn refused<T: std::fmt::Debug>(r: Result<T, String>) -> String {
    r.expect_err("expected a refusal")
}

// ── the document's invariants ───────────────────────────────────────────────

#[test]
fn ts_timeline_a_fresh_document_is_valid_and_one_clip_long() {
    let (doc, _) = fixture();
    assert_eq!(validate_doc(&doc), Vec::<String>::new());
    assert_eq!(doc_duration_ms(&doc), 400.0);
    assert_eq!(doc.clips.len(), 1);
}

#[test]
fn ts_timeline_validate_doc_names_a_gap_between_clips() {
    let (mut doc, _) = fixture();
    doc.clips.push(TimelineClip {
        id: "clip-2".into(),
        start_ms: 500.0,
        end_ms: 600.0,
        ..doc.clips[0].clone()
    });
    assert!(validate_doc(&doc)[0].contains("starts at 500, expected 400"));
}

#[test]
fn ts_timeline_validate_doc_refuses_a_derived_item_wearing_vendor_confidence() {
    let (mut doc, _) = fixture();
    doc.items.truncate(1);
    doc.items[0].source = AlignSource::Derived;
    assert!(validate_doc(&doc)[0].contains("claims vendor-grade confidence"));
}

#[test]
fn ts_timeline_item_at_and_clip_at_answer_what_the_user_tapped() {
    let (doc, _) = fixture();
    assert_eq!(item_at(&doc, 150.0).map(|i| i.text.as_str()), Some("it"));
    assert!(item_at(&doc, 400.0).is_none());
    assert_eq!(clip_at(&doc, 399.0).map(|c| c.id.as_str()), Some("clip-1"));
    assert!(clip_at(&doc, 400.0).is_none());
}

#[test]
fn ts_timeline_span_of_spans_the_selection_and_ignores_unknown_ids() {
    let (doc, _) = fixture();
    let span = span_of(&doc, &["item-2", "item-3", "nope"]).expect("span");
    assert_eq!((span.start_ms, span.end_ms), (100.0, 300.0));
    assert_eq!(span.item_ids, ["item-2", "item-3"]);
    assert!(span_of(&doc, &["nope"]).is_none());
}

// ── alignment provenance ────────────────────────────────────────────────────

fn char_timings(n: u32) -> Vec<CharTiming> {
    (0..n)
        .map(|i| CharTiming {
            start_ms: f64::from(i * 10),
            end_ms: f64::from(i * 10 + 10),
        })
        .collect()
}

#[test]
fn ts_timeline_vendor_character_timings_produce_word_items_at_confidence_1() {
    let out = align_from_vendor("hi there", &char_timings(8));
    assert_eq!(texts(&out), ["hi", "there"]);
    assert_eq!(times(&out), [(0.0, 20.0), (30.0, 80.0)]);
    assert_eq!(out[0].confidence, 1.0);
    assert_eq!(out[0].source, AlignSource::Vendor);
}

#[test]
fn ts_timeline_a_word_with_no_timed_character_is_dropped() {
    assert_eq!(
        texts(&align_from_vendor("hi there", &char_timings(2))),
        ["hi"]
    );
}

#[test]
fn ts_timeline_derived_alignment_is_labeled_derived_and_capped() {
    let data = burst_data(&[(true, 200), (false, 120), (true, 200)]);
    let a = derive_alignment("two words", &data, FMT, EnergyOptions::default());
    assert_eq!(a.items.len(), 2);
    for it in &a.items {
        assert_eq!(it.source, AlignSource::Derived);
        assert!(it.confidence <= DERIVED_CONFIDENCE_CEILING);
    }
    assert_eq!(a.runs.len(), 2);
    assert!(a.note.contains("2 measured speech run(s)"), "{}", a.note);
}

#[test]
fn ts_timeline_silent_audio_says_so() {
    let data = burst_data(&[(false, 300)]);
    let a = derive_alignment("one two", &data, FMT, EnergyOptions::default());
    assert_eq!(a.runs, Vec::<SpeechRun>::new());
    assert!(a.note.contains("proportional only"));
    assert!(
        a.items
            .iter()
            .all(|i| i.confidence <= DERIVED_CONFIDENCE_CEILING)
    );
}

#[test]
fn ts_timeline_derived_items_stay_inside_the_audio_and_in_order() {
    let data = burst_data(&[(true, 300), (false, 100), (true, 300)]);
    let a = derive_alignment(
        "alpha beta gamma delta",
        &data,
        FMT,
        EnergyOptions::default(),
    );
    let mut prev = -1.0;
    for it in &a.items {
        assert!(it.start_ms >= prev);
        assert!(it.end_ms > it.start_ms);
        assert!(it.end_ms <= 700.0);
        prev = it.start_ms;
    }
}

#[test]
fn ts_timeline_no_text_to_align_is_a_note() {
    let wav = ramp_wav(100, 0);
    let w = parse_wav(&wav).expect("wav");
    let a = derive_alignment("   ", w.data, w.fmt, EnergyOptions::default());
    assert_eq!(a.note, "no text to align");
}

#[test]
fn ts_timeline_tokenize_words_keeps_punctuation_and_reports_offsets() {
    let got: Vec<(String, usize, usize)> = tokenize_words("Ship it, now")
        .into_iter()
        .map(|w| (w.text, w.start, w.end))
        .collect();
    let want = [("Ship", 0, 4), ("it,", 5, 8), ("now", 9, 12)];
    assert_eq!(got, want.map(|(t, s, e)| (t.to_owned(), s, e)));
}

#[test]
fn ts_timeline_energy_finds_the_bursts_and_merges_a_stop_consonant_gap() {
    let data = burst_data(&[(true, 100), (false, 40), (true, 100)]);
    let e = frame_energy(&data, FMT, 20.0);
    assert!(e.len() > 5);
    assert_eq!(speech_runs(&e, EnergyOptions::default()).len(), 1);
    let opts = EnergyOptions {
        min_gap_ms: 20.0,
        ..EnergyOptions::default()
    };
    assert_eq!(speech_runs(&e, opts).len(), 2);
}

// ── measured alignment (ADR-0432) ───────────────────────────────────────────

fn heard(spec: &[(&str, f64, f64, f64)]) -> Vec<MeasuredWord> {
    spec.iter()
        .map(|&(word, start_ms, end_ms, probability)| MeasuredWord {
            word: word.to_owned(),
            start_ms,
            end_ms,
            probability,
        })
        .collect()
}

fn four() -> Vec<MeasuredWord> {
    heard(&[
        ("the", 0.0, 100.0, 0.9),
        ("quick", 100.0, 250.0, 0.8),
        ("brown", 250.0, 400.0, 0.95),
        ("fox", 400.0, 500.0, 0.7),
    ])
}

use AlignSource::{Derived, Measured};

#[test]
fn ts_timeline_an_exact_match_is_all_measured() {
    let a = align_from_measured("the quick brown fox", &four(), 600.0, "Whistle");
    assert_eq!(sources_of(&a.items), [Measured; 4]);
    let confidences: Vec<f64> = a.items.iter().map(|i| i.confidence).collect();
    assert_eq!(confidences, [0.9, 0.8, 0.95, 0.7]);
    assert_eq!(
        times(&a.items),
        [(0.0, 100.0), (100.0, 250.0), (250.0, 400.0), (400.0, 500.0)]
    );
    let ids: Vec<&str> = a.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["item-1", "item-2", "item-3", "item-4"]);
    assert!(a.items.iter().all(|i| !i.locked));
    assert_eq!((a.matched, a.interpolated), (4, 0));
}

#[test]
fn ts_timeline_a_substituted_word_is_interpolated_between_its_neighbours() {
    let mut words = four();
    words[1].word = "thick".into();
    words[1].probability = 0.6;
    let a = align_from_measured("the quick brown fox", &words, 600.0, "Whistle");
    assert_eq!(
        sources_of(&a.items),
        [Measured, Derived, Measured, Measured]
    );
    let quick = &a.items[1];
    assert_eq!(quick.text, "quick");
    assert!(quick.confidence <= DERIVED_CONFIDENCE_CEILING);
    assert!(quick.start_ms >= 100.0 && quick.end_ms <= 250.0 && quick.end_ms > quick.start_ms);
    assert_eq!((a.matched, a.interpolated), (3, 1));
}

#[test]
fn ts_timeline_a_word_missed_at_the_tail_is_bounded_by_the_clip_end() {
    let a = align_from_measured("the quick brown fox jumps", &four(), 600.0, "Whistle");
    let tail = &a.items[4];
    assert_eq!((tail.text.as_str(), tail.source), ("jumps", Derived));
    assert!(tail.start_ms >= 500.0);
    assert_eq!(tail.end_ms, 600.0);
    assert!(tail.confidence <= DERIVED_CONFIDENCE_CEILING);
}

#[test]
fn ts_timeline_an_extra_heard_word_creates_no_item() {
    let a = align_from_measured("the brown fox", &four(), 600.0, "Whistle");
    assert_eq!(texts(&a.items), ["the", "brown", "fox"]);
    assert!(a.items.iter().all(|i| i.source == Measured));
    let starts: Vec<f64> = a.items.iter().map(|i| i.start_ms).collect();
    assert_eq!(starts, [0.0, 250.0, 400.0]);
    assert_eq!((a.matched, a.interpolated), (3, 0));
}

#[test]
fn ts_timeline_case_and_punctuation_differences_still_match() {
    let a = align_from_measured("The quick, brown... \"Fox\"!", &four(), 600.0, "Whistle");
    assert!(a.items.iter().all(|i| i.source == Measured));
    assert_eq!(texts(&a.items), ["The", "quick,", "brown...", "\"Fox\"!"]);
    assert_eq!(a.matched, 4);
}

#[test]
fn ts_timeline_unmatched_words_share_the_gap_by_length_and_the_doc_validates() {
    let words = heard(&[("the", 0.0, 100.0, 0.9), ("fox", 400.0, 500.0, 0.7)]);
    let a = align_from_measured("the a bb ccc fox", &words, 600.0, "Whistle");
    assert_eq!(
        sources_of(&a.items),
        [Measured, Derived, Derived, Derived, Measured]
    );
    assert_eq!(
        times(&a.items),
        [
            (0.0, 100.0),
            (100.0, 150.0),
            (150.0, 250.0),
            (250.0, 400.0),
            (400.0, 500.0)
        ]
    );
    assert_eq!(
        validate_doc(&doc_of("take-1", 600.0, a.items)),
        Vec::<String>::new()
    );
}

#[test]
fn ts_timeline_the_note_names_the_provider_and_the_counts() {
    let a = align_from_measured("the quick brown fox jumps", &four(), 600.0, "Whistle");
    assert_eq!(
        a.note,
        "measured in-process by Whistle: 4 of 5 words matched, 1 interpolated"
    );
}

#[test]
fn ts_timeline_validate_doc_rejects_confidence_above_1_and_out_of_order_items() {
    let (doc, _) = fixture();
    let mut over = doc.clone();
    over.items.truncate(1);
    over.items[0].source = Measured;
    over.items[0].confidence = 1.2;
    assert!(validate_doc(&over)[0].contains("out-of-range confidence"));
    let mut shuffled = doc;
    shuffled.items.swap(0, 1);
    assert!(validate_doc(&shuffled)[0].contains("before the item preceding it"));
}

#[test]
fn ts_timeline_doc_from_source_carries_aligned_by_only_when_given() {
    let aligned_by = AlignedBy {
        provider: "whistle".into(),
        model_sha256: "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb".into(),
    };
    let doc = doc_from_source("take-1", FMT, 600.0, Vec::new(), Some(aligned_by.clone()));
    assert_eq!(doc.aligned_by, Some(aligned_by));
    assert_eq!(validate_doc(&doc), Vec::<String>::new());
    let bare = serde_json::to_value(doc_of("take-1", 600.0, Vec::new())).expect("json");
    assert!(bare.get("alignedBy").is_none(), "{bare}");
}

// ── editing operations ──────────────────────────────────────────────────────

#[test]
fn ts_timeline_split_item_cuts_text_and_time_and_refuses() {
    let (doc, _) = fixture();
    let split = split_item(&doc, "item-4", 350.0).expect("split");
    assert_eq!(texts(&split.items), ["Ship", "it", "on", "Fri", "day"]);
    assert_eq!(times(&split.items)[3..], [(300.0, 350.0), (350.0, 400.0)]);
    assert!(split_item(&doc, "item-4", 400.0).is_err());
    let locked = set_item_lock(&doc, "item-4", true).expect("lock");
    assert!(refused(split_item(&locked, "item-4", 350.0)).contains("locked"));
}

#[test]
fn ts_timeline_trim_clip_drops_the_head_and_reflows() {
    let (doc, sources) = fixture();
    let trimmed = trim_clip(&doc, "clip-1", 50.0, 0.0).expect("trim");
    assert_eq!(validate_doc(&trimmed), Vec::<String>::new());
    assert_eq!(doc_duration_ms(&trimmed), 350.0);
    let c = &trimmed.clips[0];
    assert_eq!((c.start_ms, c.end_ms, c.src_start_ms), (0.0, 350.0, 50.0));
    assert_eq!(at(&rendered(&trimmed, &sources), 0), 1050);
    assert!(refused(trim_clip(&doc, "clip-1", 200.0, 200.0)).contains("no length"));
    assert!(refused(trim_clip(&doc, "nope", 1.0, 0.0)).contains("no clip"));
}

#[test]
fn ts_timeline_delete_span_removes_words_closes_the_gap_and_shifts() {
    let (doc, sources) = fixture();
    let cut = delete_span(&doc, &["item-2"]).expect("delete");
    assert_eq!(validate_doc(&cut), Vec::<String>::new());
    assert_eq!(texts(&cut.items), ["Ship", "on", "Friday"]);
    assert_eq!(times(&cut.items)[1], (100.0, 200.0));
    assert_eq!(doc_duration_ms(&cut), 300.0);
    let out = rendered(&cut, &sources);
    assert_eq!(out.len(), 300 * FRAME);
    assert_eq!(at(&out, 100), 1200);
}

#[test]
fn ts_timeline_delete_span_refuses_locked_and_emptying() {
    let (doc, _) = fixture();
    let locked = set_item_lock(&doc, "item-2", true).expect("lock");
    assert!(refused(delete_span(&locked, &["item-2"])).contains("locked"));
    let all = ["item-1", "item-2", "item-3", "item-4"];
    assert!(refused(delete_span(&doc, &all)).contains("whole timeline"));
    assert!(refused(delete_span(&doc, &[])).contains("nothing selected"));
}

// ── the keystone ────────────────────────────────────────────────────────────

#[test]
fn ts_timeline_replace_span_swaps_only_the_spans_audio() {
    let (doc, mut sources) = fixture();
    let before = rendered(&doc, &sources);
    sources.insert("retake".into(), source(&ramp_wav(150, 50000)));
    let next = replace(&doc, &["item-2"], "retake", 150.0, "say it warmer").expect("replace");
    assert_eq!(validate_doc(&next), Vec::<String>::new());
    let after = rendered(&next, &sources);
    assert_eq!(after[..100 * FRAME], before[..100 * FRAME]);
    assert_eq!(after[250 * FRAME..], before[200 * FRAME..]);
    assert_eq!(
        &after[100 * FRAME..100 * FRAME + 2],
        50000_u16.to_le_bytes()
    );
    assert_eq!(after.len(), 450 * FRAME);
}

#[test]
fn ts_timeline_the_replacement_clip_records_parent_and_prompt() {
    let (doc, _) = fixture();
    let next = replace(&doc, &["item-3"], "retake", 100.0, "  brighter  ").expect("replace");
    let fresh = next
        .clips
        .iter()
        .find(|c| c.source_id == "retake")
        .expect("clip");
    assert_eq!(fresh.prompt.as_deref(), Some("brighter"));
    assert!(fresh.parent_clip_id.is_some());
    assert!(next.clips.iter().all(|c| c.end_ms > c.start_ms));
}

#[test]
fn ts_timeline_the_word_map_follows_a_re_render_of_a_different_length() {
    let (doc, _) = fixture();
    let next = replace(&doc, &["item-2"], "retake", 300.0, "slower").expect("replace");
    assert_eq!(texts(&next.items), ["Ship", "it", "on", "Friday"]);
    assert_eq!(
        times(&next.items)[1..],
        [(100.0, 400.0), (400.0, 500.0), (500.0, 600.0)]
    );
    assert_eq!(doc_duration_ms(&next), 600.0);
    for pair in next.items.windows(2) {
        assert_eq!(pair[1].start_ms, pair[0].end_ms);
    }
}

#[test]
fn ts_timeline_a_re_render_refuses_without_prompt_duration_or_selection() {
    let (doc, _) = fixture();
    assert!(refused(replace(&doc, &["item-2"], "retake", 100.0, "  ")).contains("prompt"));
    assert!(refused(replace(&doc, &["item-2"], "retake", 0.0, "x")).contains("duration"));
    assert!(refused(replace(&doc, &["item-2"], "", 10.0, "x")).contains("source id"));
    assert!(refused(replace(&doc, &[], "retake", 10.0, "x")).contains("nothing selected"));
    let locked = set_item_lock(&doc, "item-2", true).expect("lock");
    assert!(refused(replace(&locked, &["item-2"], "r", 10.0, "x")).contains("locked"));
}

// ── dragging a span ─────────────────────────────────────────────────────────

#[test]
fn ts_timeline_move_span_reorders_the_audio_and_carries_its_words() {
    let (doc, sources) = fixture();
    let moved = move_span(&doc, &["item-4"], 0.0).expect("move");
    assert_eq!(validate_doc(&moved), Vec::<String>::new());
    assert_eq!(doc_duration_ms(&moved), 400.0);
    let out = rendered(&moved, &sources);
    assert_eq!(at(&out, 0), 1300);
    assert_eq!(at(&out, 100), 1000);
    assert_eq!(texts_by_time(&moved), ["Friday", "Ship", "it", "on"]);
}

#[test]
fn ts_timeline_moving_a_span_later_shifts_what_it_passed_earlier() {
    let (doc, _) = fixture();
    let moved = move_span(&doc, &["item-1"], 400.0).expect("move");
    assert_eq!(texts_by_time(&moved), ["it", "on", "Friday", "Ship"]);
    let ship = moved.items.iter().find(|i| i.text == "Ship").expect("Ship");
    assert_eq!((ship.start_ms, ship.end_ms), (300.0, 400.0));
}

#[test]
fn ts_timeline_a_span_refuses_to_drop_inside_itself_and_locked_words_stay() {
    let (doc, _) = fixture();
    assert!(refused(move_span(&doc, &["item-2", "item-3"], 150.0)).contains("inside itself"));
    let locked = set_item_lock(&doc, "item-2", true).expect("lock");
    assert!(refused(move_span(&locked, &["item-2"], 0.0)).contains("locked"));
    assert!(refused(move_span(&doc, &[], 0.0)).contains("nothing selected"));
}

#[test]
fn ts_timeline_a_move_is_length_preserving() {
    let (doc, sources) = fixture();
    let before = rendered(&doc, &sources);
    let after = rendered(
        &move_span(&doc, &["item-2"], 400.0).expect("move"),
        &sources,
    );
    assert_eq!(after.len(), before.len());
    let sum = |b: &[u8]| b.iter().map(|&v| u64::from(v)).sum::<u64>();
    assert_eq!(sum(&after), sum(&before));
}

// ── lockToText ──────────────────────────────────────────────────────────────

#[test]
fn ts_timeline_words_are_redistributed_weighted_by_length() {
    let (doc, _) = fixture();
    let shrunk = trim_clip(&doc, "clip-1", 0.0, 200.0).expect("trim");
    let bound = lock_to_text(&shrunk).expect("bind");
    assert_eq!(bound.items[0].start_ms, 0.0);
    assert!(bound.items.last().expect("items").end_ms <= doc_duration_ms(&bound));
    for pair in bound.items.windows(2) {
        assert_eq!(pair[1].start_ms, pair[0].end_ms);
    }
    let span = |t: &str| {
        let it = bound.items.iter().find(|i| i.text == t).expect("word");
        it.end_ms - it.start_ms
    };
    assert!(span("Friday") > span("it"));
}

#[test]
fn ts_timeline_a_locked_word_keeps_its_own_timing() {
    let (doc, _) = fixture();
    let locked = set_item_lock(&doc, "item-3", true).expect("lock");
    let bound = lock_to_text(&locked).expect("bind");
    let third = bound
        .items
        .iter()
        .find(|i| i.id == "item-3")
        .expect("item-3");
    assert_eq!((third.start_ms, third.end_ms), (200.0, 300.0));
}

#[test]
fn ts_timeline_provenance_survives_the_rebind() {
    let data = burst_data(&[(true, 200), (false, 120), (true, 200)]);
    let a = derive_alignment("two words", &data, FMT, EnergyOptions::default());
    let bound = lock_to_text(&doc_of("s", 520.0, a.items)).expect("bind");
    assert!(bound.items.iter().all(|i| i.source == Derived));
    assert_eq!(validate_doc(&bound), Vec::<String>::new());
}

// ── history ─────────────────────────────────────────────────────────────────

#[test]
fn ts_timeline_undo_restores_the_previous_document_and_redo_returns() {
    let (doc, _) = fixture();
    let h = new_history(doc.clone());
    assert!(!can_undo(&h));
    let edited = delete_span(&doc, &["item-2"]).expect("delete");
    let h = commit(h, edited.clone());
    assert!(can_undo(&h));
    let h = undo(h);
    assert_eq!(h.present, doc);
    assert!(can_redo(&h));
    assert_eq!(redo(h).present, edited);
}

#[test]
fn ts_timeline_undo_restores_the_replaced_clip_byte_for_byte() {
    let (doc, mut sources) = fixture();
    sources.insert("retake".into(), source(&ramp_wav(150, 50000)));
    let before = rendered(&doc, &sources);
    let next = replace(&doc, &["item-2"], "retake", 150.0, "warmer").expect("replace");
    let h = commit(new_history(doc), next);
    assert_ne!(rendered(&h.present, &sources), before);
    assert_eq!(rendered(&undo(h).present, &sources), before);
}

#[test]
fn ts_timeline_a_new_edit_drops_the_future_and_the_past_is_bounded() {
    let (doc, _) = fixture();
    let h = commit(
        new_history(doc.clone()),
        delete_span(&doc, &["item-2"]).expect("delete"),
    );
    let h = undo(h);
    let mut h = commit(h, delete_span(&doc, &["item-3"]).expect("delete"));
    assert!(!can_redo(&h));
    for _ in 0..80 {
        let present = h.present.clone();
        h = commit(h, present);
    }
    assert!(h.past.len() <= MAX_HISTORY);
    let empty = new_history(doc);
    assert_eq!(undo(empty.clone()), empty);
    assert_eq!(redo(empty.clone()), empty);
}

// ── render ──────────────────────────────────────────────────────────────────

#[test]
fn ts_timeline_the_same_document_renders_identical_audio_twice() {
    let (doc, sources) = fixture();
    assert_eq!(
        render_timeline(&doc, &sources).expect("a"),
        render_timeline(&doc, &sources).expect("b")
    );
}

#[test]
fn ts_timeline_a_missing_source_refuses_the_render() {
    let (doc, _) = fixture();
    let err = refused(render_timeline(&doc, &HashMap::new()));
    assert!(err.contains("needs source \"take-1\""), "{err}");
}

#[test]
fn ts_timeline_a_format_mismatch_is_named_with_both_formats() {
    let (doc, _) = fixture();
    let wrong = build_wav(
        WavFormat {
            channels: 2,
            sample_rate: 48000,
            bits_per_sample: 16,
        },
        &[0; 800],
    );
    let sources = HashMap::from([("take-1".to_owned(), source(&wrong))]);
    assert!(refused(render_timeline(&doc, &sources)).contains("48000Hz/2ch"));
}

#[test]
fn ts_timeline_a_silence_clip_renders_zeroed_frames() {
    let (mut doc, sources) = fixture();
    doc.clips.push(TimelineClip {
        id: "clip-2".into(),
        start_ms: 400.0,
        end_ms: 500.0,
        source_id: SILENCE_SOURCE.into(),
        ..doc.clips[0].clone()
    });
    let out = rendered(&doc, &sources);
    assert_eq!(out.len(), 500 * FRAME);
    assert!(out[400 * FRAME..].iter().all(|&b| b == 0));
}

#[test]
fn ts_timeline_gain_scales_the_samples_and_clamps_at_full_scale() {
    let mut doc = doc_of("s", 4.0, Vec::new());
    doc.clips[0].gain = 2.0;
    let data: Vec<u8> = [1000_i16, -1000, 20000, -20000]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect();
    let sources = HashMap::from([("s".to_owned(), SourceAudio { fmt: FMT, data })]);
    let out = rendered(&doc, &sources);
    assert_eq!(
        [at(&out, 0), at(&out, 1), at(&out, 2), at(&out, 3)],
        [2000, -2000, 32767, -32768]
    );
}

#[test]
fn ts_timeline_a_source_shorter_than_its_clip_pads_with_silence() {
    let doc = doc_of("s", 100.0, Vec::new());
    let sources = HashMap::from([("s".to_owned(), source(&ramp_wav(40, 7)))]);
    let out = rendered(&doc, &sources);
    assert_eq!(out.len(), 100 * FRAME);
    assert!(out[40 * FRAME..].iter().all(|&b| b == 0));
}

#[test]
fn ts_timeline_an_unrenderable_document_is_refused_with_the_reason() {
    let (mut doc, sources) = fixture();
    doc.bits_per_sample = 24;
    assert!(refused(render_timeline(&doc, &sources)).contains("only 16-bit PCM"));
}

#[test]
fn ts_timeline_duration_of_wav_reads_the_length_from_the_header() {
    let wav = ramp_wav(1500, 0);
    let d = duration_of_wav(&wav).expect("wav");
    assert_eq!(d.duration_ms, 1500.0);
    assert_eq!(d.fmt, FMT);
}

// ── waveform ────────────────────────────────────────────────────────────────

#[test]
fn ts_timeline_peaks_are_bucketed_and_follow_the_shape() {
    let data = burst_data(&[(false, 100), (true, 100)]);
    let peaks = waveform_peaks(&data, FMT, 4);
    assert_eq!(peaks.len(), 4);
    assert_eq!(peaks[0], 0.0);
    assert!(peaks[3] > 0.3);
    assert!(peaks.iter().all(|&p| p <= 1.0));
}

#[test]
fn ts_timeline_empty_audio_yields_a_flat_strip() {
    assert_eq!(waveform_peaks(&[], FMT, 3), [0.0, 0.0, 0.0]);
}

// ── beyond the TS tests: hostile input ──────────────────────────────────────

#[test]
fn char_timeline_a_wav_with_a_zero_format_field_has_no_duration() {
    for fmt in [
        WavFormat { channels: 0, ..FMT },
        WavFormat {
            sample_rate: 0,
            ..FMT
        },
        WavFormat {
            bits_per_sample: 4,
            ..FMT
        },
    ] {
        let wav = build_wav(fmt, &[0; 8]);
        assert!(duration_of_wav(&wav).is_err(), "{fmt:?}");
        let w = parse_wav(&wav).expect("wav");
        if fmt.sample_rate != 0 {
            // Stricter than the original: a zero-byte frame gives nothing and zeros.
            assert_eq!(frame_energy(w.data, w.fmt, 20.0), Vec::<f64>::new());
            assert_eq!(waveform_peaks(w.data, w.fmt, 2), [0.0, 0.0]);
        }
    }
}

#[test]
fn char_timeline_a_render_beyond_the_limit_is_refused_before_allocating() {
    let (mut doc, sources) = fixture();
    doc.clips[0].end_ms = 1e15;
    assert!(refused(render_timeline(&doc, &sources)).contains("too long to render"));
    doc.clips[0].end_ms = f64::NAN;
    assert!(refused(render_timeline(&doc, &sources)).contains("no length"));
}

#[test]
fn char_timeline_eight_bit_pcm_reads_past_the_last_sample_as_zero() {
    let fmt = WavFormat {
        bits_per_sample: 8,
        ..FMT
    };
    assert_eq!(frame_energy(&[1], fmt, 20.0), [1.0 / 32768.0]);
    assert_eq!(waveform_peaks(&[0, 1, 0], fmt, 1), [0.0078]);
}

#[test]
fn char_timeline_peaks_round_ties_like_to_fixed() {
    // 1024 / 32768 = 0.03125: JS toFixed(4) says 0.0313, round-half-even would say 0.0312.
    assert_eq!(waveform_peaks(&1024_i16.to_le_bytes(), FMT, 1), [0.0313]);
}

#[test]
fn char_timeline_split_item_never_cuts_an_emoji_in_half() {
    let mut doc = doc_of("s", 100.0, items(&[("a\u{1f600}", 0.0, 100.0)]));
    // UTF-16 length 3, cut at 2: inside the surrogate pair, so the whole emoji goes right.
    doc = split_item(&doc, "item-1", 60.0).expect("split");
    assert_eq!(texts(&doc.items), ["a", "\u{1f600}"]);
}

#[test]
fn char_timeline_validate_doc_refuses_a_negative_or_nan_source_offset() {
    for offset in [-1.0, f64::NAN] {
        let (mut doc, sources) = fixture();
        doc.clips[0].src_start_ms = offset;
        assert_eq!(
            validate_doc(&doc),
            ["clip clip-1 has a negative source offset"]
        );
        assert!(render_timeline(&doc, &sources).is_err());
    }
}
