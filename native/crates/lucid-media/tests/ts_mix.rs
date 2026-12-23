// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `harness/creator/mix.test.ts`.
use std::collections::{HashMap, HashSet};

use lucid_media::mix::*;
use lucid_media::timeline::{SILENCE_SOURCE, SourceAudio, doc_from_source};
use lucid_media::tts_backend::{WavFormat, parse_wav};

/// 1 ms = 1 frame.
const MONO: WavFormat = WavFormat {
    channels: 1,
    sample_rate: 1000,
    bits_per_sample: 16,
};
const STEREO: WavFormat = WavFormat {
    channels: 2,
    sample_rate: 1000,
    bits_per_sample: 16,
};

type Sources = HashMap<String, SourceAudio>;

/// A constant-valued source, so a summed sample is arithmetic the test can predict.
fn flat(samples: usize, value: i16) -> SourceAudio {
    SourceAudio {
        fmt: MONO,
        data: value.to_le_bytes().repeat(samples),
    }
}

fn sources<const N: usize>(list: [(&str, SourceAudio); N]) -> Sources {
    list.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn clip(id: &str, source_id: &str, duration_ms: f64) -> MixClip {
    MixClip {
        id: id.to_owned(),
        source_id: source_id.to_owned(),
        start_ms: 0.0,
        duration_ms,
        src_start_ms: 0.0,
        gain: 1.0,
        fade_in_ms: 0.0,
        fade_out_ms: 0.0,
    }
}

fn at_ms(mut c: MixClip, start_ms: f64) -> MixClip {
    c.start_ms = start_ms;
    c
}

fn input(id: &str, label: &str) -> NewTrackInput {
    NewTrackInput {
        id: id.to_owned(),
        label: label.to_owned(),
        ..NewTrackInput::default()
    }
}

fn track(id: &str, label: &str, clips: Vec<MixClip>) -> MixTrack {
    mix_track(NewTrackInput {
        clips,
        ..input(id, label)
    })
}

fn graph(tracks: Vec<MixTrack>) -> MixGraph {
    MixGraph {
        tracks,
        ..empty_mix(1000, 1)
    }
}

/// Frame `f`, channel `c` of 16-bit PCM.
fn at(pcm: &[u8], f: usize, channels: usize, c: usize) -> i16 {
    let o = (f * channels + c) * 2;
    i16::from_le_bytes([pcm[o], pcm[o + 1]])
}

fn ok(graph: &MixGraph, sources: &Sources) -> MixRenderOk {
    render_mix(graph, sources).expect("render")
}

fn rendered(graph: &MixGraph, sources: &Sources) -> Vec<u8> {
    let r = ok(graph, sources);
    parse_wav(&r.wav).expect("wav").data.to_vec()
}

fn refused(graph: &MixGraph, sources: &Sources) -> String {
    render_mix(graph, sources).expect_err("refused")
}

/// Two 100 ms tracks over the same span, at 1000 and 2000.
fn two_layers() -> (MixGraph, Sources) {
    let g = graph(vec![
        track("narration", "Narration", vec![clip("n1", "voice", 100.0)]),
        track("bed", "Music bed", vec![clip("b1", "bed", 100.0)]),
    ]);
    (
        g,
        sources([("voice", flat(100, 1000)), ("bed", flat(100, 2000))]),
    )
}

fn silent(id: &str, reason: &str) -> Vec<SilentTrack> {
    vec![SilentTrack {
        id: id.to_owned(),
        reason: reason.to_owned(),
    }]
}

fn close(a: f64, b: f64, places: i32) {
    assert!((a - b).abs() < 0.5 * 10_f64.powi(-places), "{a} != {b}");
}

// ── invariants ──────────────────────────────────────────────────────────────

#[test]
fn ts_mix_an_empty_mix_is_valid_but_refuses_to_render() {
    let g = empty_mix(48000, 2);
    assert_eq!(validate_mix(&g), Vec::<String>::new());
    assert_eq!(mix_duration_ms(&g), 0.0);
    assert!(refused(&g, &Sources::new()).contains("empty mix"));
}

#[test]
fn ts_mix_validate_names_each_structural_problem() {
    let mut c = clip("c", "s", 10.0);
    c.fade_in_ms = 8.0;
    c.fade_out_ms = 8.0;
    let mut t = track("t", "T", vec![c]);
    t.pan = 4.0;
    let g = MixGraph {
        bits_per_sample: 24,
        master_gain: -1.0,
        channels: 3,
        ..graph(vec![t])
    };
    let problems = validate_mix(&g);
    for want in [
        "a mix renders to 1 or 2 channels",
        "only 16-bit PCM is supported",
        "masterGain must be zero or greater",
        "track t has a pan outside -1..1",
    ] {
        assert!(problems.iter().any(|p| p == want), "{problems:?}");
    }
    assert!(problems.iter().any(|p| p.contains("fades overlap")));
}

#[test]
fn ts_mix_a_missing_bus_is_a_named_problem() {
    let mut t = track("t", "T", Vec::new());
    t.bus_id = Some("ghost".into());
    assert_eq!(
        validate_mix(&graph(vec![t]))[0],
        "track t names bus ghost, which does not exist"
    );
}

#[test]
fn ts_mix_duration_is_the_furthest_clip_end_and_muting_does_not_shorten_it() {
    let mut b = track("b", "B", vec![at_ms(clip("b1", "s", 100.0), 400.0)]);
    b.muted = true;
    let g = graph(vec![track("a", "A", vec![clip("a1", "s", 100.0)]), b]);
    assert_eq!(mix_duration_ms(&g), 500.0);
}

#[test]
fn ts_mix_source_ids_lists_what_render_asks_for_and_skips_silence() {
    let g = graph(vec![track(
        "t",
        "T",
        vec![
            clip("c1", "a", 10.0),
            at_ms(clip("c2", "a", 10.0), 10.0),
            at_ms(clip("c3", SILENCE_SOURCE, 10.0), 20.0),
        ],
    )]);
    assert_eq!(mix_source_ids(&g), ["a"]);
}

// ── gain stages ─────────────────────────────────────────────────────────────

fn point(at_ms: f64, gain: f64) -> EnvelopePoint {
    EnvelopePoint { at_ms, gain }
}

#[test]
fn ts_mix_envelope_is_flat_outside_its_points() {
    assert_eq!(envelope_gain_at(&[], 500.0), 1.0);
    let env = normalize_envelope(&[point(100.0, 0.5), point(300.0, 1.0)]);
    for (ms, gain) in [
        (0.0, 0.5),
        (100.0, 0.5),
        (200.0, 0.75),
        (300.0, 1.0),
        (9999.0, 1.0),
    ] {
        close(envelope_gain_at(&env, ms), gain, 6);
    }
}

#[test]
fn ts_mix_normalize_envelope_sorts_rounds_dedupes_and_drops_nonsense() {
    let env = normalize_envelope(&[
        point(300.0, 1.0),
        point(100.4, 0.5),
        point(100.0, 0.25),
        point(f64::NAN, 1.0),
        point(50.0, -3.0),
    ]);
    assert_eq!(
        env,
        [point(50.0, 0.0), point(100.0, 0.25), point(300.0, 1.0)]
    );
}

#[test]
fn ts_mix_fades_ramp_linearly_and_are_1_in_the_middle() {
    let mut c = clip("c", "s", 100.0);
    c.fade_in_ms = 20.0;
    c.fade_out_ms = 40.0;
    for (ms, gain) in [
        (0.0, 0.0),
        (10.0, 0.5),
        (20.0, 1.0),
        (50.0, 1.0),
        (60.0, 1.0),
        (80.0, 0.5),
        (100.0, 0.0),
        (101.0, 0.0),
    ] {
        close(clip_fade_gain(&c, ms), gain, 6);
    }
}

#[test]
fn ts_mix_pan_is_equal_power() {
    assert_eq!(pan_gains(0.0, 1), [1.0]);
    let center = pan_gains(0.0, 2);
    close(center[0], std::f64::consts::FRAC_1_SQRT_2, 6);
    close(center[1], std::f64::consts::FRAC_1_SQRT_2, 6);
    let power = |g: &[f64]| g[0] * g[0] + g[1] * g[1];
    for pan in [0.0, -1.0, 1.0] {
        close(power(&pan_gains(pan, 2)), 1.0, 6);
    }
    close(pan_gains(-1.0, 2)[1], 0.0, 6);
    close(pan_gains(9.0, 2)[0], 0.0, 6);
}

#[test]
fn ts_mix_headroom_gain_names_the_number() {
    assert_eq!(headroom_gain(2.0), 0.5);
    assert_eq!(headroom_gain(0.0), 1.0);
    assert_eq!(headroom_gain(0.5), 2.0);
}

#[test]
fn ts_mix_solo_is_exclusive_and_a_muted_solo_does_not_count() {
    let mut a = track("a", "A", Vec::new());
    a.solo = true;
    let mut g = graph(vec![a, track("b", "B", Vec::new())]);
    assert_eq!(soloed_track_ids(&g), Some(HashSet::from(["a"])));
    g.tracks[0].muted = true;
    assert_eq!(soloed_track_ids(&g), None);
}

#[test]
fn ts_mix_silence_has_one_reason_in_order() {
    let mut g = empty_mix(1000, 1);
    g.buses = vec![MixBus {
        id: "bus".into(),
        label: "Beds".into(),
        gain: 1.0,
        muted: true,
    }];
    let with_clip = || track("t", "T", vec![clip("c", "s", 10.0)]);
    let reason = |t: &MixTrack, soloed: Option<&HashSet<&str>>| track_silence_reason(&g, t, soloed);
    let mut muted = with_clip();
    muted.muted = true;
    assert_eq!(reason(&muted, None).as_deref(), Some("muted"));
    let empty = track("t", "T", Vec::new());
    assert_eq!(
        reason(&empty, None).as_deref(),
        Some("no clips on the track")
    );
    let mut zero = with_clip();
    zero.gain = 0.0;
    assert_eq!(
        reason(&zero, None).as_deref(),
        Some("track level is at zero")
    );
    assert_eq!(
        reason(&with_clip(), Some(&HashSet::from(["other"]))).as_deref(),
        Some("another track is soloed")
    );
    let mut on_bus = with_clip();
    on_bus.bus_id = Some("bus".into());
    assert_eq!(reason(&on_bus, None).as_deref(), Some("bus Beds is muted"));
    assert_eq!(reason(&with_clip(), None), None);
}

// ── layering ────────────────────────────────────────────────────────────────

#[test]
fn ts_mix_two_tracks_over_the_same_span_sum() {
    let (g, s) = two_layers();
    let out = rendered(&g, &s);
    assert_eq!(out.len(), 200);
    assert_eq!((at(&out, 0, 1, 0), at(&out, 99, 1, 0)), (3000, 3000));
}

#[test]
fn ts_mix_a_muted_tracks_samples_are_never_added() {
    let (g, s) = two_layers();
    let without = graph(vec![g.tracks[0].clone()]);
    let mut muted = g;
    muted.tracks[1].muted = true;
    assert_eq!(rendered(&muted, &s), rendered(&without, &s));
    assert_eq!(ok(&muted, &s).silent_tracks, silent("bed", "muted"));
}

#[test]
fn ts_mix_soloing_one_track_silences_the_other() {
    let (mut g, s) = two_layers();
    g.tracks[0].solo = true;
    assert_eq!(at(&rendered(&g, &s), 0, 1, 0), 1000);
    assert_eq!(
        ok(&g, &s).silent_tracks[0].reason,
        "another track is soloed"
    );
}

#[test]
fn ts_mix_a_muted_bus_silences_its_tracks_and_says_which() {
    let (mut g, s) = two_layers();
    g.buses = vec![MixBus {
        id: "beds".into(),
        label: "Beds".into(),
        gain: 1.0,
        muted: true,
    }];
    g.tracks[1].bus_id = Some("beds".into());
    assert_eq!(at(&rendered(&g, &s), 0, 1, 0), 1000);
    assert_eq!(ok(&g, &s).silent_tracks[0].reason, "bus Beds is muted");
}

#[test]
fn ts_mix_the_same_graph_renders_identical_audio_twice() {
    let (g, s) = two_layers();
    assert_eq!(ok(&g, &s), ok(&g, &s));
}

// ── levels ──────────────────────────────────────────────────────────────────

#[test]
fn ts_mix_track_clip_bus_and_master_gain_multiply() {
    let (_, s) = two_layers();
    let mut c = clip("c", "bed", 10.0);
    c.gain = 0.5;
    let mut t = track("t", "T", vec![c]);
    t.gain = 0.5;
    t.bus_id = Some("b".into());
    let mut g = graph(vec![t]);
    g.master_gain = 0.5;
    g.buses = vec![MixBus {
        id: "b".into(),
        label: "B".into(),
        gain: 0.5,
        muted: false,
    }];
    assert_eq!(at(&rendered(&g, &s), 0, 1, 0), 125);
}

#[test]
fn ts_mix_a_clip_lands_at_its_start_time() {
    let (_, s) = two_layers();
    let g = graph(vec![track(
        "t",
        "T",
        vec![at_ms(clip("c", "voice", 20.0), 50.0)],
    )]);
    let out = rendered(&g, &s);
    assert_eq!(out.len(), 140);
    assert_eq!(
        [at(&out, 49, 1, 0), at(&out, 50, 1, 0), at(&out, 69, 1, 0)],
        [0, 1000, 1000]
    );
}

#[test]
fn ts_mix_src_start_reads_from_inside_the_source() {
    let data: Vec<u8> = (0..100_i16).flat_map(i16::to_le_bytes).collect();
    let mut c = clip("c", "r", 10.0);
    c.src_start_ms = 40.0;
    let g = graph(vec![track("t", "T", vec![c])]);
    let out = rendered(&g, &sources([("r", SourceAudio { fmt: MONO, data })]));
    assert_eq!((at(&out, 0, 1, 0), at(&out, 9, 1, 0)), (40, 49));
}

#[test]
fn ts_mix_a_hot_mix_is_reported_not_normalized() {
    let s = sources([("loud", flat(10, 30000))]);
    let g = graph(vec![
        track("a", "A", vec![clip("a1", "loud", 10.0)]),
        track("b", "B", vec![clip("b1", "loud", 10.0)]),
    ]);
    let r = ok(&g, &s);
    close(r.peak, 60000.0 / 32768.0, 4);
    assert_eq!(r.clipped, 10);
    assert_eq!(at(parse_wav(&r.wav).expect("wav").data, 0, 1, 0), 32767);
    close(headroom_gain(r.peak), 32768.0 / 60000.0, 4);
}

#[test]
fn ts_mix_a_mix_inside_the_rails_reports_zero_clipping() {
    let (g, s) = two_layers();
    let r = ok(&g, &s);
    assert_eq!(r.clipped, 0);
    close(r.peak, 3000.0 / 32768.0, 5);
}

#[test]
fn ts_mix_an_envelope_rides_the_level() {
    let (_, s) = two_layers();
    let t = mix_track(NewTrackInput {
        envelope: vec![point(0.0, 0.0), point(100.0, 1.0)],
        clips: vec![clip("c", "bed", 100.0)],
        ..input("t", "T")
    });
    let out = rendered(&graph(vec![t]), &s);
    assert_eq!(
        [at(&out, 0, 1, 0), at(&out, 50, 1, 0), at(&out, 99, 1, 0)],
        [0, 1000, 1980]
    );
}

#[test]
fn ts_mix_fades_apply_to_the_clips_own_edges() {
    let (_, s) = two_layers();
    let mut c = at_ms(clip("c", "bed", 40.0), 20.0);
    c.fade_in_ms = 10.0;
    c.fade_out_ms = 10.0;
    let out = rendered(&graph(vec![track("t", "T", vec![c])]), &s);
    for (frame, want) in [(20, 0), (25, 1000), (40, 2000), (59, 200)] {
        assert_eq!(at(&out, frame, 1, 0), want, "{frame}");
    }
}

// ── channels ────────────────────────────────────────────────────────────────

#[test]
fn ts_mix_a_mono_source_panned_hard_left_lands_only_on_the_left() {
    let mut t = track("t", "T", vec![clip("c", "voice", 10.0)]);
    t.pan = -1.0;
    let mut g = graph(vec![t]);
    g.channels = 2;
    let out = rendered(&g, &sources([("voice", flat(10, 1000))]));
    assert_eq!(out.len(), 40);
    assert_eq!((at(&out, 0, 2, 0), at(&out, 0, 2, 1)), (1000, 0));
}

#[test]
fn ts_mix_a_stereo_source_folds_to_mono_by_averaging() {
    let data: Vec<u8> = [1000_i16, 2000]
        .repeat(4)
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect();
    let g = graph(vec![track("t", "T", vec![clip("c", "st", 4.0)])]);
    let out = rendered(&g, &sources([("st", SourceAudio { fmt: STEREO, data })]));
    assert_eq!(at(&out, 0, 1, 0), 1500);
}

#[test]
fn ts_mix_a_mono_render_says_when_it_ignored_a_pan() {
    let (_, s) = two_layers();
    let mut t = track("t", "T", vec![clip("c", "voice", 10.0)]);
    t.pan = -1.0;
    let mut g = graph(vec![t]);
    assert!(ok(&g, &s).pan_ignored);
    g.channels = 2;
    assert!(!ok(&g, &s).pan_ignored);
}

// ── fail-closed ─────────────────────────────────────────────────────────────

#[test]
fn ts_mix_a_missing_source_names_clip_track_and_source() {
    let (g, _) = two_layers();
    let err = refused(&g, &sources([("voice", flat(100, 1000))]));
    assert!(err.contains("needs source \"bed\""), "{err}");
    assert!(err.contains("track bed"), "{err}");
}

#[test]
fn ts_mix_a_sample_rate_mismatch_refuses_with_both_rates() {
    let (g, mut s) = two_layers();
    let mut wrong = flat(100, 0);
    wrong.fmt.sample_rate = 48000;
    s.insert("bed".into(), wrong);
    let err = refused(&g, &s);
    for part in ["48000Hz", "1000Hz", "no resampler"] {
        assert!(err.contains(part), "{err}");
    }
}

#[test]
fn ts_mix_a_non_16_bit_or_many_channel_source_refuses() {
    let (g, mut s) = two_layers();
    let fmt = WavFormat {
        bits_per_sample: 8,
        ..MONO
    };
    s.insert(
        "bed".into(),
        SourceAudio {
            fmt,
            data: vec![0; 100],
        },
    );
    assert!(refused(&g, &s).contains("8-bit"));
    let fmt = WavFormat {
        channels: 6,
        ..MONO
    };
    s.insert(
        "bed".into(),
        SourceAudio {
            fmt,
            data: vec![0; 1200],
        },
    );
    assert!(refused(&g, &s).contains("6 channels"));
}

#[test]
fn ts_mix_a_broken_graph_refuses_with_the_reason() {
    let (mut g, s) = two_layers();
    g.bits_per_sample = 32;
    assert!(refused(&g, &s).contains("only 16-bit PCM"));
}

#[test]
fn ts_mix_a_short_source_pads_with_silence() {
    let g = graph(vec![track("t", "T", vec![clip("c", "short", 40.0)])]);
    let out = rendered(&g, &sources([("short", flat(10, 1000))]));
    assert_eq!(out.len(), 80);
    assert_eq!(
        [at(&out, 9, 1, 0), at(&out, 10, 1, 0), at(&out, 39, 1, 0)],
        [1000, 0, 0]
    );
}

#[test]
fn ts_mix_a_silence_clip_occupies_its_span_and_adds_nothing() {
    let (_, s) = two_layers();
    let g = graph(vec![track(
        "t",
        "T",
        vec![
            clip("c1", SILENCE_SOURCE, 10.0),
            at_ms(clip("c2", "voice", 10.0), 10.0),
        ],
    )]);
    let out = rendered(&g, &s);
    assert_eq!((at(&out, 0, 1, 0), at(&out, 10, 1, 0)), (0, 1000));
}

// ── CREATOR-2 interop ───────────────────────────────────────────────────────

#[test]
fn ts_mix_a_timeline_lifts_onto_one_track() {
    let doc = doc_from_source("take-1", MONO, 100.0, Vec::new(), None);
    let t = track_from_timeline(
        &doc,
        NewTrackInput {
            gain: Some(0.5),
            pan: Some(-0.5),
            ..input("vox", "Vox")
        },
    );
    assert_eq!(t.clips, [clip("vox-c1", "take-1", 100.0)]);
    assert_eq!((t.gain, t.pan), (0.5, -0.5));
}

#[test]
fn ts_mix_the_lifted_track_renders_under_a_bed() {
    let doc = doc_from_source("voice", MONO, 100.0, Vec::new(), None);
    let (_, s) = two_layers();
    let mut bed = track("bed", "Bed", vec![clip("b1", "bed", 100.0)]);
    bed.gain = 0.25;
    let g = graph(vec![track_from_timeline(&doc, input("vox", "Vox")), bed]);
    assert_eq!(at(&rendered(&g, &s), 0, 1, 0), 1500);
    assert_eq!(validate_mix(&g), Vec::<String>::new());
}

// ── beyond the TS tests ─────────────────────────────────────────────────────

#[test]
fn char_mix_a_mix_beyond_the_limit_is_refused_before_allocating() {
    let (mut g, s) = two_layers();
    g.tracks[0].clips[0].start_ms = 1e15;
    assert_eq!(refused(&g, &s), "that mix is too long to render");
    g.tracks[0].clips[0].start_ms = f64::NAN;
    assert!(refused(&g, &s).contains("starts before zero"));
}

/// 10 s at 48 kHz under 20 000 envelope points: a scan from the start for every sample is billions of
/// steps (tens of seconds), a cursor is milliseconds.
#[test]
fn char_mix_a_dense_envelope_does_not_multiply_the_render_time() {
    let mut t = track("t", "T", vec![clip("c", "s", 10_000.0)]);
    t.envelope = (0..20_000)
        .map(|i| EnvelopePoint {
            at_ms: f64::from(i) * 0.5,
            gain: 1.0,
        })
        .collect();
    let g = MixGraph {
        tracks: vec![t],
        ..empty_mix(48_000, 1)
    };
    let src = sources([(
        "s",
        SourceAudio {
            fmt: WavFormat {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
            },
            data: vec![1; 960_000],
        },
    )]);
    let started = std::time::Instant::now();
    ok(&g, &src);
    let took = started.elapsed();
    assert!(took.as_secs() < 5, "{took:?}");
}

/// The render's cursor gives the gain [`envelope_gain_at`] gives, across clips that start mid-envelope
/// and points that share a time.
#[test]
fn char_mix_the_rendered_envelope_matches_envelope_gain_at() {
    let env: Vec<EnvelopePoint> = [
        (10.0, 0.5),
        (20.0, 1.0),
        (20.0, 0.25),
        (20.0, 0.75),
        (30.0, 0.0),
        (60.0, 1.0),
        (80.0, 0.1),
    ]
    .into_iter()
    .map(|(at_ms, gain)| EnvelopePoint { at_ms, gain })
    .collect();
    for start in [0.0, 20.0, 45.0, 90.0] {
        let mut t = track("t", "T", vec![at_ms(clip("c", "s", 100.0), start)]);
        t.envelope.clone_from(&env);
        let out = rendered(&graph(vec![t]), &sources([("s", flat(100, 10_000))]));
        for i in 0..100_u8 {
            let want = 10_000.0 * envelope_gain_at(&env, start + f64::from(i));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::as_conversions,
                reason = "a small whole time"
            )]
            let frame = start as usize + usize::from(i);
            let got = f64::from(at(&out, frame, 1, 0));
            assert!(
                (got - want).abs() <= 1.0,
                "start {start} +{i}: {got} != {want}"
            );
        }
    }
}
