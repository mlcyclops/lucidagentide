// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/mix.ts` (CREATOR-5, ADR-0289): the mix graph and the function that sums it.
//! Nothing is automatic (the true peak and clipped count are reported), there is no resampling, and a
//! muted or unsoloed track contributes exactly nothing.

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::fmt;
use std::hash::BuildHasher;

use serde::{Deserialize, Serialize};

use crate::jsutil::{js_round, to_fixed};
use crate::timeline::{SILENCE_SOURCE, SourceAudio, TimelineDoc};
use crate::tts_backend::{WavFormat, build_wav};

/// Most tracks (and buses) in a mix.
pub const MAX_MIX_TRACKS: usize = 32;
/// Most clips on one track.
pub const MAX_MIX_CLIPS_PER_TRACK: usize = 200;
/// Largest sample buffer [`render_mix`] builds (256 MiB; the sum takes four times that while it runs).
pub const MAX_MIX_RENDER_BYTES: usize = 256 * 1024 * 1024;

/// One automation point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopePoint {
    /// Time, ms.
    pub at_ms: f64,
    /// Gain reached there.
    pub gain: f64,
}

/// A region of a source placed on a track. Clips may overlap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixClip {
    /// Id.
    pub id: String,
    /// Source buffer, or [`SILENCE_SOURCE`].
    pub source_id: String,
    /// Position, ms.
    pub start_ms: f64,
    /// Timeline and source length, ms.
    pub duration_ms: f64,
    /// Offset into the source, ms.
    pub src_start_ms: f64,
    /// Linear gain.
    pub gain: f64,
    /// Fade in from the clip's start, ms.
    pub fade_in_ms: f64,
    /// Fade out to the clip's end, ms.
    pub fade_out_ms: f64,
}

/// Clips plus level, pan, mute, solo and automation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixTrack {
    /// Id.
    pub id: String,
    /// Label.
    pub label: String,
    /// Clips.
    pub clips: Vec<MixClip>,
    /// Level.
    pub gain: f64,
    /// -1 left to 1 right; a mono render ignores it and says so.
    pub pan: f64,
    /// Muted.
    pub muted: bool,
    /// Soloed.
    pub solo: bool,
    /// Gain automation, sorted by time; empty is a flat 1.
    pub envelope: Vec<EnvelopePoint>,
    /// Submix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus_id: Option<String>,
}

/// A submix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixBus {
    /// Id.
    pub id: String,
    /// Label.
    pub label: String,
    /// Level.
    pub gain: f64,
    /// Muted.
    pub muted: bool,
}

/// The whole mix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixGraph {
    /// Frames per second.
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: u16,
    /// Only 16 renders.
    pub bits_per_sample: u16,
    /// Tracks, summed in this order.
    pub tracks: Vec<MixTrack>,
    /// Buses.
    pub buses: Vec<MixBus>,
    /// Applied last.
    pub master_gain: f64,
}

/// The furthest clip end on any track, muted ones included.
pub fn mix_duration_ms(graph: &MixGraph) -> f64 {
    graph
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| c.start_ms + c.duration_ms)
        .fold(0.0, f64::max)
}

/// The graph's audio format.
pub fn mix_format(graph: &MixGraph) -> WavFormat {
    WavFormat {
        channels: graph.channels,
        sample_rate: graph.sample_rate,
        bits_per_sample: graph.bits_per_sample,
    }
}

/// Points sorted by whole ms, the last write at an instant winning; non-finite ones dropped.
pub fn normalize_envelope(points: &[EnvelopePoint]) -> Vec<EnvelopePoint> {
    let mut clean: Vec<EnvelopePoint> = points
        .iter()
        .filter(|p| p.at_ms.is_finite() && p.gain.is_finite())
        .map(|p| EnvelopePoint {
            // Adding 0.0 folds -0.0 into 0.0.
            at_ms: js_round(p.at_ms).max(0.0) + 0.0,
            gain: p.gain.max(0.0),
        })
        .collect();
    clean.sort_by(|a, b| a.at_ms.total_cmp(&b.at_ms)); // stable: input order within an instant
    let mut out: Vec<EnvelopePoint> = Vec::with_capacity(clean.len());
    for p in clean {
        match out.last_mut() {
            #[expect(clippy::float_cmp, reason = "whole milliseconds")]
            Some(last) if last.at_ms == p.at_ms => *last = p,
            _ => out.push(p),
        }
    }
    out
}

fn non_negative(gain: f64) -> bool {
    gain >= 0.0
}

/// Every structural problem (empty means renderable).
pub fn validate_mix(graph: &MixGraph) -> Vec<String> {
    let mut problems = Vec::new();
    let mut note = |bad: bool, what: String| {
        if bad {
            problems.push(what);
        }
    };
    note(graph.sample_rate == 0, "sampleRate must be positive".into());
    note(
        graph.channels != 1 && graph.channels != 2,
        "a mix renders to 1 or 2 channels".into(),
    );
    note(
        graph.bits_per_sample != 16,
        "only 16-bit PCM is supported".into(),
    );
    note(
        !non_negative(graph.master_gain),
        "masterGain must be zero or greater".into(),
    );
    note(
        graph.tracks.len() > MAX_MIX_TRACKS,
        format!("a mix holds at most {MAX_MIX_TRACKS} tracks"),
    );
    let bus_ids: HashSet<&str> = graph.buses.iter().map(|b| b.id.as_str()).collect();
    let mut track_ids = HashSet::new();
    for t in &graph.tracks {
        let id = &t.id;
        note(
            !track_ids.insert(id.as_str()),
            format!("two tracks share the id {id}"),
        );
        note(
            !non_negative(t.gain),
            format!("track {id} has a negative gain"),
        );
        note(
            t.pan < -1.0 || t.pan > 1.0,
            format!("track {id} has a pan outside -1..1"),
        );
        if let Some(bus) = t.bus_id.as_deref().filter(|b| !b.is_empty()) {
            note(
                !bus_ids.contains(bus),
                format!("track {id} names bus {bus}, which does not exist"),
            );
        }
        note(
            t.clips.len() > MAX_MIX_CLIPS_PER_TRACK,
            format!("track {id} holds more than {MAX_MIX_CLIPS_PER_TRACK} clips"),
        );
        for c in &t.clips {
            let cid = &c.id;
            note(
                c.duration_ms.is_nan() || c.duration_ms <= 0.0,
                format!("clip {cid} has no length"),
            );
            note(
                !non_negative(c.start_ms),
                format!("clip {cid} starts before zero"),
            );
            note(
                !non_negative(c.src_start_ms),
                format!("clip {cid} has a negative source offset"),
            );
            note(
                !non_negative(c.gain),
                format!("clip {cid} has a negative gain"),
            );
            note(
                c.fade_in_ms < 0.0 || c.fade_out_ms < 0.0,
                format!("clip {cid} has a negative fade"),
            );
            note(
                c.fade_in_ms + c.fade_out_ms > c.duration_ms,
                format!(
                    "clip {cid} fades overlap: {}ms in + {}ms out exceeds {}ms",
                    c.fade_in_ms, c.fade_out_ms, c.duration_ms
                ),
            );
        }
        note(
            t.envelope.windows(2).any(|w| w[1].at_ms < w[0].at_ms),
            format!("track {id} has an unsorted envelope"),
        );
        for p in &t.envelope {
            note(
                !non_negative(p.gain),
                format!("track {id} has a negative envelope gain"),
            );
        }
    }
    problems
}

/// The envelope's gain at `ms`: held flat outside its points, linear between them.
pub fn envelope_gain_at(points: &[EnvelopePoint], ms: f64) -> f64 {
    envelope_gain_from(points, &mut 0, ms)
}

/// [`envelope_gain_at`] for a time that never goes back between calls: `segment` starts at 0 and keeps
/// the segments already passed from being scanned again.
fn envelope_gain_from(points: &[EnvelopePoint], segment: &mut usize, ms: f64) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 1.0;
    };
    if ms <= first.at_ms {
        return first.gain;
    }
    if ms >= last.at_ms {
        return last.gain;
    }
    while let Some(&[a, b]) = points.get(*segment..).and_then(|p| p.first_chunk()) {
        if ms > b.at_ms {
            *segment += 1;
            continue;
        }
        let span = b.at_ms - a.at_ms;
        if span <= 0.0 {
            return b.gain;
        }
        return a.gain + (ms - a.at_ms) / span * (b.gain - a.gain);
    }
    last.gain
}

/// A clip's linear fade multiplier `offset_ms` into it.
pub fn clip_fade_gain(clip: &MixClip, offset_ms: f64) -> f64 {
    if offset_ms < 0.0 || offset_ms > clip.duration_ms {
        return 0.0;
    }
    let mut g = 1.0_f64;
    if clip.fade_in_ms > 0.0 && offset_ms < clip.fade_in_ms {
        g = offset_ms / clip.fade_in_ms;
    }
    if clip.fade_out_ms > 0.0 {
        let from_end = clip.duration_ms - offset_ms;
        if from_end < clip.fade_out_ms {
            g = g.min((from_end / clip.fade_out_ms).max(0.0));
        }
    }
    g
}

/// Equal-power pan gains: one per output channel.
pub fn pan_gains(pan: f64, channels: u16) -> Vec<f64> {
    if channels == 1 {
        return vec![1.0];
    }
    let theta = (pan.clamp(-1.0, 1.0) + 1.0) * PI / 4.0;
    vec![theta.cos(), theta.sin()]
}

/// The soloed, unmuted tracks; `None` when nothing is soloed.
pub fn soloed_track_ids(graph: &MixGraph) -> Option<HashSet<&str>> {
    let soloed: HashSet<&str> = graph
        .tracks
        .iter()
        .filter(|t| t.solo && !t.muted)
        .map(|t| t.id.as_str())
        .collect();
    (!soloed.is_empty()).then_some(soloed)
}

fn bus_of<'a>(graph: &'a MixGraph, track: &MixTrack) -> Option<&'a MixBus> {
    let id = track.bus_id.as_deref().filter(|b| !b.is_empty())?;
    graph.buses.iter().find(|b| b.id == id)
}

/// Why a track puts no samples into the mix, or `None` when it is audible.
pub fn track_silence_reason<S: BuildHasher>(
    graph: &MixGraph,
    track: &MixTrack,
    soloed: Option<&HashSet<&str, S>>,
) -> Option<String> {
    let reason = if track.muted {
        "muted"
    } else if track.clips.is_empty() {
        "no clips on the track"
    } else if track.gain == 0.0 {
        "track level is at zero"
    } else if soloed.is_some_and(|s| !s.contains(track.id.as_str())) {
        "another track is soloed"
    } else {
        let bus = bus_of(graph, track)?;
        return if bus.muted {
            Some(format!("bus {} is muted", bus.label))
        } else {
            (bus.gain == 0.0).then(|| format!("bus {} is at zero", bus.label))
        };
    };
    Some(reason.to_owned())
}

/// The gain that lands a peak at full scale; 1 when there is nothing to recover. Never applied here.
pub fn headroom_gain(peak: f64) -> f64 {
    if peak > 0.0 { 1.0 / peak } else { 1.0 }
}

/// A track that contributed nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SilentTrack {
    /// Track id.
    pub id: String,
    /// Why.
    pub reason: String,
}

/// A rendered mix. `Debug` shows the file's size, not its audio.
#[derive(Clone, PartialEq)]
pub struct MixRenderOk {
    /// The WAV file.
    pub wav: Vec<u8>,
    /// Length, ms.
    pub duration_ms: f64,
    /// True peak as a fraction of full scale, before clamping.
    pub peak: f64,
    /// Output samples that hit the rail.
    pub clipped: u64,
    /// Silent tracks and why.
    pub silent_tracks: Vec<SilentTrack>,
    /// A pan a mono render could not honor.
    pub pan_ignored: bool,
}

impl fmt::Debug for MixRenderOk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MixRenderOk")
            .field("bytes", &self.wav.len())
            .field("duration_ms", &self.duration_ms)
            .field("peak", &self.peak)
            .field("clipped", &self.clipped)
            .finish_non_exhaustive()
    }
}

/// Frames at `ms`; `as` saturates and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "callers pass validated non-negative times"
)]
fn frames_at(ms: f64, rate: f64) -> usize {
    js_round(ms / 1000.0 * rate) as usize
}

/// Size of the file [`render_mix`] would write, known before anything is allocated.
pub(crate) fn render_bytes(graph: &MixGraph) -> u64 {
    let frames = frames_at(mix_duration_ms(graph), f64::from(graph.sample_rate));
    u64::try_from(frames)
        .unwrap_or(u64::MAX)
        .saturating_mul(2 * u64::from(graph.channels))
        .saturating_add(44)
}

/// Add one clip into the accumulator.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "frame indices of a bounded render"
)]
fn add_clip(
    acc: &mut [f64],
    clip: &MixClip,
    src: &SourceAudio,
    track_gain: f64,
    envelope: &[EnvelopePoint],
    pans: &[f64],
    rate: f64,
) {
    let channels = pans.len();
    let src_channels = usize::from(src.fmt.channels);
    let src_frames = src.data.len() / (2 * src_channels);
    let offset = frames_at(clip.src_start_ms, rate);
    let start = frames_at(clip.start_ms, rate);
    let slot = acc
        .get_mut(start.saturating_mul(channels)..)
        .unwrap_or(&mut []);
    let ms_per_frame = 1000.0 / rate;
    // The shortest of the clip, the room left in the mix and what the source still has.
    let outputs = slot
        .chunks_exact_mut(channels)
        .take(frames_at(clip.duration_ms, rate));
    let inputs = src
        .data
        .chunks_exact(2 * src_channels)
        .skip(offset.min(src_frames));
    let mut segment = 0;
    for (i, (out, frame)) in outputs.zip(inputs).enumerate() {
        let offset_ms = i as f64 * ms_per_frame;
        let gain = clip.gain
            * clip_fade_gain(clip, offset_ms)
            * envelope_gain_from(envelope, &mut segment, clip.start_ms + offset_ms)
            * track_gain;
        if gain == 0.0 {
            continue;
        }
        let sample = |c: usize| f64::from(i16::from_le_bytes([frame[2 * c], frame[2 * c + 1]]));
        let left = sample(0);
        let right = if src_channels == 2 { sample(1) } else { left };
        if let [mono] = out {
            let folded = if src_channels == 2 {
                f64::midpoint(left, right)
            } else {
                left
            };
            *mono += folded * gain;
        } else {
            out[0] += left * gain * pans[0];
            out[1] += right * gain * pans[1];
        }
    }
}

/// Sum the graph to one WAV. Deterministic; quantized once, at the end.
///
/// # Errors
/// An invalid, empty or over-long graph, or a source that is absent or in an unusable format.
pub fn render_mix<S: BuildHasher>(
    graph: &MixGraph,
    sources: &HashMap<String, SourceAudio, S>,
) -> Result<MixRenderOk, String> {
    if let Some(first) = validate_mix(graph).first() {
        return Err(format!("mix is not renderable: {first}"));
    }
    let fmt = mix_format(graph);
    let rate = f64::from(fmt.sample_rate);
    let channels = usize::from(fmt.channels);
    let duration_ms = mix_duration_ms(graph);
    let total_frames = frames_at(duration_ms, rate);
    if total_frames == 0 {
        return Err("an empty mix has nothing to render".to_owned());
    }
    if total_frames > MAX_MIX_RENDER_BYTES / (2 * channels) {
        return Err("that mix is too long to render".to_owned());
    }

    let soloed = soloed_track_ids(graph);
    let mut silent_tracks = Vec::new();
    let mut acc = vec![0.0_f64; total_frames * channels];
    let mut pan_ignored = false;

    for track in &graph.tracks {
        if let Some(reason) = track_silence_reason(graph, track, soloed.as_ref()) {
            silent_tracks.push(SilentTrack {
                id: track.id.clone(),
                reason,
            });
            continue;
        }
        if track.pan != 0.0 && channels == 1 {
            pan_ignored = true;
        }
        let bus_gain = bus_of(graph, track).map_or(1.0, |b| b.gain);
        let track_gain = track.gain * bus_gain * graph.master_gain;
        let pans = pan_gains(track.pan, fmt.channels);

        for clip in &track.clips {
            if clip.gain == 0.0 || clip.source_id == SILENCE_SOURCE {
                continue;
            }
            let id = &clip.source_id;
            let src = sources.get(id).ok_or_else(|| {
                format!(
                    "clip {} on track {} needs source \"{id}\", which was not supplied",
                    clip.id, track.id
                )
            })?;
            if src.fmt.sample_rate != fmt.sample_rate {
                return Err(format!(
                    "source \"{id}\" is {}Hz and the mix is {}Hz; this build has no resampler",
                    src.fmt.sample_rate, fmt.sample_rate
                ));
            }
            if src.fmt.bits_per_sample != 16 {
                return Err(format!(
                    "source \"{id}\" is {}-bit; only 16-bit PCM is supported",
                    src.fmt.bits_per_sample
                ));
            }
            if src.fmt.channels != 1 && src.fmt.channels != 2 {
                return Err(format!(
                    "source \"{id}\" has {} channels; a mix takes mono or stereo",
                    src.fmt.channels
                ));
            }
            add_clip(
                &mut acc,
                clip,
                src,
                track_gain,
                &track.envelope,
                &pans,
                rate,
            );
        }
    }

    // Measure the true peak, clamp, and count what hit the rail.
    let mut peak = 0.0_f64;
    let mut clipped = 0;
    let mut out = Vec::with_capacity(acc.len() * 2);
    for v in acc {
        peak = peak.max(v.abs());
        let q = js_round(v);
        if !(-32768.0..=32767.0).contains(&q) && !q.is_nan() {
            clipped += 1;
        }
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "`as` clamps to i16 and makes NaN 0, as the TS clamp does"
        )]
        let sample = q as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(MixRenderOk {
        wav: build_wav(fmt, &out),
        duration_ms,
        peak: to_fixed(peak / 32768.0, 6),
        clipped,
        silent_tracks,
        pan_ignored,
    })
}

/// What [`mix_track`] starts from; unset fields are unity gain, centred and audible.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewTrackInput {
    /// Id.
    pub id: String,
    /// Label.
    pub label: String,
    /// Clips.
    pub clips: Vec<MixClip>,
    /// Level (default 1).
    pub gain: Option<f64>,
    /// Pan (default 0).
    pub pan: Option<f64>,
    /// Muted.
    pub muted: bool,
    /// Soloed.
    pub solo: bool,
    /// Automation, normalized on build.
    pub envelope: Vec<EnvelopePoint>,
    /// Submix.
    pub bus_id: Option<String>,
}

/// A track with the defaults spelled out.
pub fn mix_track(input: NewTrackInput) -> MixTrack {
    MixTrack {
        id: input.id,
        label: input.label,
        clips: input.clips,
        gain: input.gain.unwrap_or(1.0),
        pan: input.pan.unwrap_or(0.0),
        muted: input.muted,
        solo: input.solo,
        envelope: normalize_envelope(&input.envelope),
        bus_id: input.bus_id.filter(|b| !b.is_empty()),
    }
}

/// A mix with no tracks.
pub fn empty_mix(sample_rate: u32, channels: u16) -> MixGraph {
    MixGraph {
        sample_rate,
        channels,
        bits_per_sample: 16,
        tracks: Vec::new(),
        buses: Vec::new(),
        master_gain: 1.0,
    }
}

/// Lift an edited timeline onto one mix track, keeping each clip's position and source region.
pub fn track_from_timeline(doc: &TimelineDoc, input: NewTrackInput) -> MixTrack {
    let clips = doc
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| MixClip {
            id: format!("{}-c{}", input.id, i + 1),
            source_id: c.source_id.clone(),
            start_ms: c.start_ms,
            duration_ms: c.end_ms - c.start_ms,
            src_start_ms: c.src_start_ms,
            gain: c.gain,
            fade_in_ms: 0.0,
            fade_out_ms: 0.0,
        })
        .collect();
    mix_track(NewTrackInput { clips, ..input })
}

/// Every distinct source the graph asks for, in first-use order.
pub fn mix_source_ids(graph: &MixGraph) -> Vec<String> {
    let mut seen = HashSet::new();
    graph
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| c.source_id.as_str())
        .filter(|&id| id != SILENCE_SOURCE && seen.insert(id))
        .map(str::to_owned)
        .collect()
}
