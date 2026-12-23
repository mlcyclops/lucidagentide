// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_mixer.ts` (CREATOR-5, ADR-0289): library tracks to mix sources and a rendered
//! mix back to a library track. The mix format is discovered, nothing is automatic, a source that cannot
//! be resolved refuses the whole render by id, and a save appends.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::creator_editor::{EditorIo, name, number, read_wav_bytes, text, whole};
use crate::creator_library::{
    AddTrackInput, CreatorTrack, LibraryIo, MAX_TRACK_BYTES, TrackKind, add_track, fold_library,
    library_audio_dir, library_ledger,
};
use crate::jsutil::{join, js_trim, slice_utf16};
use crate::mix::{
    EnvelopePoint, MAX_MIX_CLIPS_PER_TRACK, MAX_MIX_TRACKS, MixBus, MixClip, MixGraph, MixTrack,
    SilentTrack, headroom_gain, mix_source_ids, render_bytes, render_mix, validate_mix,
};
use crate::timeline::{SILENCE_SOURCE, SourceAudio, duration_of_wav};

/// The one container the mixer decodes.
const WAV_MIME: &str = "audio/wav";
/// Newest tracks probed for their format.
pub const MAX_MIX_PROBES: usize = 40;
/// Audio bytes probed.
pub const MAX_MIX_PROBE_BYTES: u64 = 256 * 1024 * 1024;
/// Longest saved title, UTF-16 units.
pub const MAX_MIX_TITLE: usize = 200;
/// Longest track label in the provenance line.
const MAX_ROLE_LABEL: usize = 60;
/// Most envelope points a wire track may carry.
pub const MAX_WIRE_ENVELOPE: usize = 2_000;

/// Where a render waits between rendering and import, outside the audio directory.
pub fn mixer_stage_dir(base: &str) -> String {
    join(&[base, "mixer-staging"])
}

/// One library WAV and its real format; `None` fields are unknown, never 0.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixerTrackView {
    /// Track id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Mime type.
    pub mime: String,
    /// Length, ms.
    pub duration_ms: Option<f64>,
    /// Sample rate.
    pub sample_rate: Option<u32>,
    /// Channels.
    pub channels: Option<u16>,
}

/// The WAV tracks and the format a mix will run at, if any track has one.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixerTracks {
    /// Newest first.
    pub tracks: Vec<MixerTrackView>,
    /// Majority sample rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// Majority channel count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
}

/// A decodable 16-bit mono or stereo file at a real rate: (length, rate, channels).
fn probe(io: &mut impl LibraryIo, path: &str) -> Option<(f64, u32, u16)> {
    if !io.exists(path) {
        return None;
    }
    let bytes = read_wav_bytes(io, path).ok()?;
    let wav = duration_of_wav(&bytes).ok()?;
    let f = wav.fmt;
    (f.bits_per_sample == 16 && (f.channels == 1 || f.channels == 2)).then_some((
        wav.duration_ms,
        f.sample_rate,
        f.channels,
    ))
}

/// Every probed WAV, plus the majority (rate, channels) pair; ties go to the newest track.
pub fn mixer_tracks(io: &mut impl LibraryIo, base: &str) -> MixerTracks {
    let library = fold_library(&io.read_text(&library_ledger(base)));
    let mut tracks = Vec::new();
    // In first-seen order, which is newest first: the tie-break of the vote.
    let mut tally: Vec<((u32, u16), usize)> = Vec::new();
    let mut probed = 0;
    let mut budget = MAX_MIX_PROBE_BYTES;
    for t in library {
        if t.mime != WAV_MIME {
            continue;
        }
        if probed >= MAX_MIX_PROBES || t.bytes > budget {
            break;
        }
        probed += 1;
        budget -= t.bytes;
        let found = probe(io, &join(&[&library_audio_dir(base), &t.file]));
        if let Some((_, rate, channels)) = found {
            match tally.iter_mut().find(|(k, _)| *k == (rate, channels)) {
                Some((_, count)) => *count += 1,
                None => tally.push(((rate, channels), 1)),
            }
        }
        tracks.push(MixerTrackView {
            id: t.id,
            title: t.title,
            mime: t.mime,
            duration_ms: found.map(|f| f.0).filter(|&ms| ms > 0.0),
            sample_rate: found.map(|f| f.1),
            channels: found.map(|f| f.2),
        });
    }
    let mut best: Option<((u32, u16), usize)> = None;
    for entry in tally {
        if best.is_none_or(|(_, count)| entry.1 > count) {
            best = Some(entry);
        }
    }
    MixerTracks {
        tracks,
        sample_rate: best.map(|((rate, _), _)| rate),
        channels: best.map(|((_, channels), _)| channels),
    }
}

/// A mix to render and keep.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderMixInput {
    /// The graph.
    pub graph: MixGraph,
    /// Title of the new track.
    pub title: String,
    /// The caller's note, stored after the input list.
    pub prompt: Option<String>,
    /// The track recorded as the mix's parent.
    pub primary_track_id: String,
    /// Scale by [`headroom_gain`] of the peak.
    pub apply_headroom: bool,
}

/// The new library track and the render's measurements. A 0 is a measurement and is always sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMix {
    /// Its id.
    pub track_id: String,
    /// File size.
    pub bytes: u64,
    /// Length, ms.
    pub duration_ms: f64,
    /// True peak of the saved render.
    pub peak: f64,
    /// Samples at the rail.
    pub clipped: u64,
    /// Silent tracks and why.
    pub silent_tracks: Vec<SilentTrack>,
    /// A pan was ignored.
    pub pan_ignored: bool,
    /// The exact gain applied; absent when none was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headroom_applied: Option<f64>,
}

/// Load every source the graph names, refusing by id.
fn collect_sources(
    io: &mut impl LibraryIo,
    base: &str,
    tracks: &[CreatorTrack],
    graph: &MixGraph,
) -> Result<HashMap<String, SourceAudio>, String> {
    let by_id: HashMap<&str, &CreatorTrack> = tracks.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut sources = HashMap::new();
    for id in mix_source_ids(graph) {
        let needs = |which: &str| format!("the mix needs source \"{id}\", which {which}");
        let track = by_id
            .get(id.as_str())
            .ok_or_else(|| needs("is not in the library"))?;
        if track.mime != WAV_MIME {
            return Err(needs(&format!("is {}, not 16-bit PCM WAV", track.mime)));
        }
        let path = join(&[&library_audio_dir(base), &track.file]);
        if !io.exists(&path) {
            return Err(needs("has no audio file any more"));
        }
        let bytes = read_wav_bytes(io, &path).map_err(|reason| needs(&format!("is {reason}")))?;
        let f = duration_of_wav(&bytes)
            .map_err(|_| needs("is not a readable RIFF/WAVE file"))?
            .fmt;
        // Channels may differ (the mix folds or duplicates); the rate may not.
        if f.sample_rate != graph.sample_rate {
            return Err(format!(
                "source \"{id}\" is {}Hz and the mix is {}Hz; this build has no resampler",
                f.sample_rate, graph.sample_rate
            ));
        }
        if f.bits_per_sample != 16 {
            return Err(format!(
                "source \"{id}\" is {}-bit; only 16-bit PCM is supported",
                f.bits_per_sample
            ));
        }
        if f.channels != 1 && f.channels != 2 {
            return Err(format!(
                "source \"{id}\" has {} channels; a mix takes mono or stereo",
                f.channels
            ));
        }
        sources.insert(id, SourceAudio::from_wav(bytes));
    }
    Ok(sources)
}

/// `mixed from: <id> (<labels>), ...` in graph order, silence left out.
pub fn mix_provenance(graph: &MixGraph) -> String {
    let mut roles: Vec<(&str, Vec<String>)> = Vec::new();
    for t in &graph.tracks {
        let label = if t.label.is_empty() { &t.id } else { &t.label };
        let role = slice_utf16(label, MAX_ROLE_LABEL);
        for c in &t.clips {
            if c.source_id == SILENCE_SOURCE {
                continue;
            }
            match roles.iter_mut().find(|(id, _)| *id == c.source_id) {
                Some((_, labels)) if labels.contains(&role) => {}
                Some((_, labels)) => labels.push(role.clone()),
                None => roles.push((&c.source_id, vec![role.clone()])),
            }
        }
    }
    if roles.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = roles
        .iter()
        .map(|(id, labels)| format!("{id} ({})", labels.join(", ")))
        .collect();
    format!("mixed from: {}", parts.join(", "))
}

/// Render the graph and append the file as a remix of the primary track.
///
/// # Errors
/// An invalid graph, unknown primary track, empty title, unusable source, over-limit render or failed
/// import.
pub fn render_and_save_mix(
    io: &mut impl EditorIo,
    base: &str,
    input: &RenderMixInput,
) -> Result<SavedMix, String> {
    if let Some(first) = validate_mix(&input.graph).first() {
        return Err(format!("mix is not renderable: {first}"));
    }
    let tracks = fold_library(&io.read_text(&library_ledger(base)));
    let primary = js_trim(&input.primary_track_id);
    let parent = tracks.iter().find(|t| t.id == primary).ok_or_else(|| {
        let id = if primary.is_empty() {
            "id was given"
        } else {
            primary
        };
        format!("no track {id}")
    })?;
    let title = slice_utf16(js_trim(&input.title), MAX_MIX_TITLE);
    if title.is_empty() {
        return Err("give the mix a title before saving it".to_owned());
    }

    let sources = collect_sources(io, base, &tracks, &input.graph)?;
    // Refused before rendering: the sum takes four times the file's size in memory.
    let bytes = render_bytes(&input.graph);
    if bytes > MAX_TRACK_BYTES {
        const MB: u64 = 1024 * 1024;
        return Err(format!(
            "the mix renders to {} MB, over the {} MB library limit",
            bytes.saturating_add(MB / 2) / MB,
            MAX_TRACK_BYTES / MB
        ));
    }
    let mut rendered = render_mix(&input.graph, &sources)?;

    // Headroom is opt-in: render once more with the factor in the master gain, so the file and the
    // numbers describe the same audio. A factor of 1 changes no sample.
    let mut headroom_applied = None;
    if input.apply_headroom && rendered.peak > 0.0 {
        let gain = headroom_gain(rendered.peak);
        headroom_applied = Some(gain);
        #[expect(clippy::float_cmp, reason = "exactly 1 changes nothing")]
        if gain != 1.0 {
            let mut graph = input.graph.clone();
            graph.master_gain *= gain;
            drop(rendered);
            rendered = render_mix(&graph, &sources)?;
        }
    }

    let stage = join(&[&mixer_stage_dir(base), &format!("{}.wav", io.id())]);
    io.ensure_dir(&mixer_stage_dir(base));
    io.write_bytes(&stage, &rendered.wav)
        .map_err(|_| "could not stage the rendered mix for import".to_owned())?;

    // The input list first: the library clamps the prompt, and the prose is what may be lost. No lyrics:
    // a mix has one word stream per layer.
    let note = mix_provenance(&input.graph);
    let extra = js_trim(input.prompt.as_deref().unwrap_or(""));
    let prompt = [note.as_str(), extra]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let added = add_track(
        io,
        base,
        &AddTrackInput {
            source_path: stage.clone(),
            title: Some(title),
            origin: Some(parent.origin),
            prompt: Some(prompt),
            lyrics: None,
            tags: Some(parent.tags.clone()),
            parent_id: Some(parent.id.clone()),
            kind: Some(TrackKind::Remix),
        },
    );
    // A stray stage file is outside the audio directory, so it never looks like a track.
    let _ = io.remove_file(&stage);
    let Some(track) = added.track else {
        return Err(added
            .error
            .unwrap_or_else(|| "the library refused the rendered mix".to_owned()));
    };
    Ok(SavedMix {
        track_id: track.id,
        bytes,
        duration_ms: rendered.duration_ms,
        peak: rendered.peak,
        clipped: rendered.clipped,
        silent_tracks: rendered.silent_tracks,
        pan_ignored: rendered.pan_ignored,
        headroom_applied,
    })
}

// ── the graph on the wire ───────────────────────────────────────────────────

fn boolean(o: &Map<String, Value>, key: &str) -> Option<bool> {
    o.get(key).and_then(Value::as_bool)
}

fn array<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Vec<Value>> {
    o.get(key).and_then(Value::as_array)
}

fn decode_clip(raw: &Value) -> Option<MixClip> {
    let o = raw.as_object()?;
    Some(MixClip {
        id: name(o, "id", 120)?,
        source_id: name(o, "sourceId", 120)?,
        start_ms: number(o, "startMs")?,
        duration_ms: number(o, "durationMs")?,
        src_start_ms: number(o, "srcStartMs")?,
        gain: number(o, "gain")?,
        fade_in_ms: number(o, "fadeInMs")?,
        fade_out_ms: number(o, "fadeOutMs")?,
    })
}

fn decode_point(raw: &Value) -> Option<EnvelopePoint> {
    let o = raw.as_object()?;
    Some(EnvelopePoint {
        at_ms: number(o, "atMs")?,
        gain: number(o, "gain")?,
    })
}

/// Shape only; `validate_mix` judges meaning.
fn decode_track(raw: &Value, at: usize) -> Result<MixTrack, String> {
    let broken = || format!("track {at} in that mix is not a well-formed track");
    let shape = |o: &Map<String, Value>| {
        Some(MixTrack {
            id: name(o, "id", 120)?,
            label: text(o, "label", 200)?,
            clips: Vec::new(),
            gain: number(o, "gain")?,
            pan: number(o, "pan")?,
            muted: boolean(o, "muted")?,
            solo: boolean(o, "solo")?,
            envelope: Vec::new(),
            bus_id: name(o, "busId", 120),
        })
    };
    let o = raw.as_object().ok_or_else(broken)?;
    let mut track = shape(o).ok_or_else(broken)?;
    let (Some(clips), Some(envelope)) = (array(o, "clips"), array(o, "envelope")) else {
        return Err(broken());
    };
    for (len, max, noun) in [
        (clips.len(), MAX_MIX_CLIPS_PER_TRACK, "clips"),
        (envelope.len(), MAX_WIRE_ENVELOPE, "envelope points"),
    ] {
        if len > max {
            return Err(format!(
                "track {at} in that mix carries {len} {noun}, over the {max} limit"
            ));
        }
    }
    for (i, raw) in clips.iter().enumerate() {
        track.clips.push(decode_clip(raw).ok_or_else(|| {
            format!("clip {i} on track {at} in that mix is not a well-formed clip")
        })?);
    }
    for (i, raw) in envelope.iter().enumerate() {
        track.envelope.push(decode_point(raw).ok_or_else(|| {
            format!("envelope point {i} on track {at} in that mix is not a well-formed point")
        })?);
    }
    Ok(track)
}

fn decode_bus(raw: &Value) -> Option<MixBus> {
    let o = raw.as_object()?;
    Some(MixBus {
        id: name(o, "id", 120)?,
        label: text(o, "label", 200)?,
        gain: number(o, "gain")?,
        muted: boolean(o, "muted")?,
    })
}

/// Gate an untrusted mix graph off the wire: one malformed part refuses the whole body.
///
/// # Errors
/// What is wrong with the graph.
pub fn decode_mix_graph(raw: &Value) -> Result<MixGraph, String> {
    let o = raw.as_object().ok_or("that request carried no mix")?;
    let (Some(sample_rate), Some(channels), Some(bits_per_sample)) = (
        whole::<u32>(o, "sampleRate"),
        whole::<u16>(o, "channels"),
        whole::<u16>(o, "bitsPerSample"),
    ) else {
        return Err("that mix does not declare its audio format".to_owned());
    };
    // No default: a gain the body never stated would render at a level the user never set.
    let master_gain = number(o, "masterGain").ok_or("that mix does not declare a master gain")?;
    let (Some(raw_tracks), Some(raw_buses)) = (array(o, "tracks"), array(o, "buses")) else {
        return Err("that mix has no tracks or no buses".to_owned());
    };
    for (len, noun) in [(raw_tracks.len(), "tracks"), (raw_buses.len(), "buses")] {
        if len > MAX_MIX_TRACKS {
            return Err(format!(
                "that mix carries {len} {noun}, over the {MAX_MIX_TRACKS} limit"
            ));
        }
    }
    let tracks = raw_tracks
        .iter()
        .enumerate()
        .map(|(at, raw)| decode_track(raw, at))
        .collect::<Result<_, _>>()?;
    let buses = raw_buses
        .iter()
        .enumerate()
        .map(|(at, raw)| {
            decode_bus(raw).ok_or_else(|| format!("bus {at} in that mix is not a well-formed bus"))
        })
        .collect::<Result<_, _>>()?;
    Ok(MixGraph {
        sample_rate,
        channels,
        bits_per_sample,
        tracks,
        buses,
        master_gain,
    })
}
