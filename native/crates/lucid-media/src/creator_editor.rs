// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_editor.ts` (CREATOR-2, ADR-0286): library track to timeline document and an
//! edited document back to a new library track. It decodes 16-bit PCM WAV only, passes alignment
//! provenance through verbatim, and a save appends; it never overwrites.

use std::collections::{HashMap, HashSet};
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::creator_library::{
    AddTrackInput, CreatorTrack, LibraryIo, MAX_TRACK_BYTES, TrackKind, add_track, fold_library,
    library_audio_dir, library_ledger,
};
use crate::jsutil::{is_js_ws, join, js_round, js_trim, slice_utf16};
use crate::resample::{pcm16_to_mono_float, resample_linear_pcm};
use crate::timeline::{
    AlignSource, AlignedBy, EnergyOptions, MeasuredWord, SILENCE_SOURCE, SourceAudio, TimelineClip,
    TimelineDoc, TimelineItem, align_from_measured, derive_alignment, doc_from_source,
    duration_of_wav, normalize_word, render_timeline, tokenize_words, validate_doc, waveform_peaks,
};
use crate::tts_backend::{WavFormat, parse_wav};

/// The library's IO plus the one thing a render needs: writing bytes. Implementations bound what
/// `read_base64` returns; the library refuses imports over [`MAX_TRACK_BYTES`].
pub trait EditorIo: LibraryIo {
    /// Write `bytes` to `path`.
    ///
    /// # Errors
    /// Any IO failure.
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> std::io::Result<()>;
}

/// The one container the editor decodes.
const WAV_MIME: &str = "audio/wav";
/// Said when neither the caller nor the track has text.
pub const NO_TEXT_NOTE: &str =
    "no text supplied, so there is nothing to follow along; paste the words to align them";
/// Waveform buckets when unasked.
pub const DEFAULT_PEAK_BUCKETS: usize = 400;
const MIN_PEAK_BUCKETS: f64 = 40.0;
const MAX_PEAK_BUCKETS: f64 = 2000.0;
/// Newest tracks probed for replacement sources.
pub const MAX_SOURCE_PROBES: usize = 40;
/// Audio bytes probed for replacement sources.
pub const MAX_SOURCE_PROBE_BYTES: u64 = 256 * 1024 * 1024;
/// Longest saved title, UTF-16 units.
pub const MAX_EDIT_TITLE: usize = 200;
/// Most words a wire document may carry.
pub const MAX_WIRE_ITEMS: usize = 20_000;
/// Most clips a wire document may carry.
pub const MAX_WIRE_CLIPS: usize = 4_000;
const MAX_WIRE_TEXT: usize = 400;
/// Most distinct words passed to the model as bias.
pub const MAX_ALIGN_KEYWORDS: usize = 64;
/// Text words times heard words the alignment may compare (a 256 MiB table).
const MAX_ALIGN_CELLS: usize = 1 << 26;
/// The rate the speech model hears.
pub const WHISTLE_SAMPLE_RATE: u32 = 16_000;
/// Lowest source rate measured: below it, a small file becomes hours of audio for the model.
const MIN_MEASURE_RATE: u32 = WHISTLE_SAMPLE_RATE / 4;

/// Where a render waits between rendering and import, outside the audio directory.
pub fn editor_stage_dir(base: &str) -> String {
    join(&[base, "editor-staging"])
}

/// A track offered as a replacement source.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSourceView {
    /// Track id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Length, `None` when unknown.
    pub duration_ms: Option<f64>,
}

/// Everything one editing session needs. `Debug` shows the audio's size only.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSession {
    /// Track id.
    pub track_id: String,
    /// Title.
    pub title: String,
    /// The editable document.
    pub doc: TimelineDoc,
    /// Alignment provenance, shown verbatim.
    pub note: String,
    /// Waveform.
    pub peaks: Vec<f64>,
    /// The WAV file, base64.
    pub audio_b64: String,
    /// Its mime type.
    pub mime: String,
    /// Length, ms.
    pub duration_ms: f64,
    /// Replacement sources, newest first.
    pub sources: Vec<EditorSourceView>,
}

impl fmt::Debug for EditorSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EditorSession")
            .field("track_id", &self.track_id)
            .field("duration_ms", &self.duration_ms)
            .field("items", &self.doc.items.len())
            .field("audio_b64_len", &self.audio_b64.len())
            .finish_non_exhaustive()
    }
}

/// Which track to open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenEditorInput {
    /// Track id.
    pub track_id: String,
    /// Words to follow; the track's lyrics otherwise.
    pub text: Option<String>,
    /// Waveform buckets, clamped to 40..=2000.
    pub buckets: Option<f64>,
}

/// One decoded library file.
struct TrackWav {
    b64: String,
    bytes: Vec<u8>,
    fmt: WavFormat,
    duration_ms: f64,
}

impl TrackWav {
    /// The sample bytes; `bytes` parsed once already.
    fn data(&self) -> &[u8] {
        parse_wav(&self.bytes).map_or(&[], |w| w.data)
    }
}

const UNREADABLE: &str = "not a readable RIFF/WAVE file";

/// A library file's base64 and bytes; the error says what is wrong with it.
fn read_library_file(io: &mut impl LibraryIo, path: &str) -> Result<(String, Vec<u8>), String> {
    let b64 = io
        .read_base64(path)
        .map_err(|_| "a file LUCID could not read".to_owned())?;
    let bytes = STANDARD.decode(&b64).map_err(|_| UNREADABLE.to_owned())?;
    Ok((b64, bytes))
}

/// The bytes alone, for the mixer.
pub(crate) fn read_wav_bytes(io: &mut impl LibraryIo, path: &str) -> Result<Vec<u8>, String> {
    read_library_file(io, path).map(|(_, bytes)| bytes)
}

/// Read and decode one library file.
fn read_track_wav(io: &mut impl LibraryIo, path: &str) -> Result<TrackWav, String> {
    let unreadable = || UNREADABLE.to_owned();
    let (b64, bytes) = read_library_file(io, path)?;
    let bits = parse_wav(&bytes)
        .map_err(|_| unreadable())?
        .fmt
        .bits_per_sample;
    if bits != 16 {
        return Err(format!("{bits}-bit"));
    }
    let measured = duration_of_wav(&bytes).map_err(|_| unreadable())?;
    let (fmt, duration_ms) = (measured.fmt, measured.duration_ms);
    Ok(TrackWav {
        b64,
        bytes,
        fmt,
        duration_ms,
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 40..=2000"
)]
fn clamp_buckets(raw: Option<f64>) -> usize {
    match raw {
        Some(n) if n.is_finite() => js_round(n).clamp(MIN_PEAK_BUCKETS, MAX_PEAK_BUCKETS) as usize,
        _ => DEFAULT_PEAK_BUCKETS,
    }
}

/// Other WAV tracks in the same format, within the probe budget.
fn renderable_sources(
    io: &mut impl LibraryIo,
    base: &str,
    tracks: &[CreatorTrack],
    self_id: &str,
    fmt: WavFormat,
) -> Vec<EditorSourceView> {
    let mut out = Vec::new();
    let mut probed = 0;
    let mut budget = MAX_SOURCE_PROBE_BYTES;
    for t in tracks {
        if t.id == self_id || t.mime != WAV_MIME {
            continue;
        }
        if probed >= MAX_SOURCE_PROBES || t.bytes > budget {
            break;
        }
        probed += 1;
        budget -= t.bytes;
        let path = join(&[&library_audio_dir(base), &t.file]);
        if !io.exists(&path) {
            continue;
        }
        let Ok(wav) = read_track_wav(io, &path) else {
            continue;
        };
        if wav.fmt != fmt {
            continue;
        }
        out.push(EditorSourceView {
            id: t.id.clone(),
            title: t.title.clone(),
            duration_ms: (wav.duration_ms > 0.0).then_some(wav.duration_ms),
        });
    }
    out
}

struct TrackLoad {
    tracks: Vec<CreatorTrack>,
    track: CreatorTrack,
    wav: TrackWav,
}

/// Resolve a track id to its row and audio, with one phrasing for every refusal.
fn load_track_wav(io: &mut impl LibraryIo, base: &str, raw_id: &str) -> Result<TrackLoad, String> {
    let track_id = js_trim(raw_id);
    if track_id.is_empty() {
        return Err("no track id was given".to_owned());
    }
    let tracks = fold_library(&io.read_text(&library_ledger(base)));
    let track = tracks
        .iter()
        .find(|t| t.id == track_id)
        .cloned()
        .ok_or_else(|| format!("no track {track_id}"))?;
    let refuse = |what: &str| {
        format!(
            "the editor works on 16-bit PCM WAV; \"{}\" is {what}",
            track.title
        )
    };
    if track.mime != WAV_MIME {
        return Err(refuse(&track.mime));
    }
    let path = join(&[&library_audio_dir(base), &track.file]);
    if !io.exists(&path) {
        return Err(format!("the audio file for \"{}\" is missing", track.title));
    }
    let wav = read_track_wav(io, &path).map_err(|reason| refuse(&reason))?;
    Ok(TrackLoad { tracks, track, wav })
}

/// The caller's text, else the track's lyrics.
fn editor_text<'a>(supplied: Option<&'a str>, track: &'a CreatorTrack) -> &'a str {
    let given = js_trim(supplied.unwrap_or(""));
    if given.is_empty() {
        js_trim(&track.lyrics)
    } else {
        given
    }
}

/// Open a library track as a timeline: audio, waveform, words and their provenance.
///
/// # Errors
/// A refusal naming the track and the property that caused it.
pub fn open_editor(
    io: &mut impl LibraryIo,
    base: &str,
    input: &OpenEditorInput,
) -> Result<EditorSession, String> {
    let TrackLoad { tracks, track, wav } = load_track_wav(io, base, &input.track_id)?;
    let data = wav.data();
    let text = editor_text(input.text.as_deref(), &track);
    let (items, note) = if text.is_empty() {
        (Vec::new(), NO_TEXT_NOTE.to_owned())
    } else {
        let aligned = derive_alignment(text, data, wav.fmt, EnergyOptions::default());
        (aligned.items, aligned.note)
    };
    let doc = doc_from_source(&track.id, wav.fmt, wav.duration_ms, items, None);
    let peaks = waveform_peaks(data, wav.fmt, clamp_buckets(input.buckets));
    let sources = renderable_sources(io, base, &tracks, &track.id, wav.fmt);
    Ok(EditorSession {
        track_id: track.id,
        title: track.title,
        doc,
        note,
        peaks,
        audio_b64: wav.b64,
        mime: track.mime,
        duration_ms: wav.duration_ms,
        sources,
    })
}

// ── measured alignment (ADR-0432) ───────────────────────────────────────────

/// What the model is told. Word timestamps are always wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhistleOptions<'a> {
    /// Words of the followed text, to bias recognition.
    pub keywords: &'a [String],
    /// Language code, `None` to detect.
    pub language: Option<&'a str>,
}

/// What the model heard.
#[derive(Debug, Clone, PartialEq)]
pub struct WhistleTranscript {
    /// Verbatim text.
    pub text: String,
    /// Detected or requested language.
    pub language: String,
    /// Words with times.
    pub words: Vec<MeasuredWord>,
    /// Windows decoded.
    pub windows: u32,
}

/// The on-device speech model, supplied by the caller.
pub trait WhistleTranscriber {
    /// SHA-256 of the loaded model file.
    fn model_sha256(&self) -> &str;

    /// Transcribe 16 kHz mono audio with word timestamps.
    ///
    /// # Errors
    /// Why the measurement did not happen, shown to the user.
    fn transcribe(
        &mut self,
        pcm16k: &[f32],
        opts: &WhistleOptions<'_>,
    ) -> Result<WhistleTranscript, String>;
}

/// Which track to measure.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeasureEditorInput {
    /// Track id.
    pub track_id: String,
    /// Words to align; the track's lyrics otherwise.
    pub text: Option<String>,
    /// Language code.
    pub language: Option<String>,
}

/// A measured alignment of one track.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasuredEditorAlignment {
    /// Track id.
    pub track_id: String,
    /// Items replacing the derived ones.
    pub items: Vec<TimelineItem>,
    /// Provenance line.
    pub note: String,
    /// Which model measured.
    pub aligned_by: AlignedBy,
    /// Words matched.
    pub matched: usize,
    /// Words interpolated.
    pub interpolated: usize,
    /// What the model heard, verbatim.
    pub transcript: String,
    /// Language.
    pub language: String,
    /// Windows decoded.
    pub windows: u32,
}

/// The distinct normalized words of the text, at most [`MAX_ALIGN_KEYWORDS`].
fn align_keywords(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split(is_js_ws)
        .map(normalize_word)
        .filter(|w| !w.is_empty() && seen.insert(w.clone()))
        .take(MAX_ALIGN_KEYWORDS)
        .collect()
}

/// Measure word timing with the model. The stored samples are untouched; the 16 kHz buffer is the model's.
/// Synchronous for the whole transcription (tens of seconds of CPU): call it on a blocking thread with its
/// own IO value.
///
/// # Errors
/// The audio refusals of [`open_editor`], no text, a rate under 4 kHz, the model's own reason, or an
/// alignment too large.
pub fn measure_editor_alignment(
    io: &mut impl LibraryIo,
    base: &str,
    input: &MeasureEditorInput,
    transcriber: &mut (impl WhistleTranscriber + ?Sized),
) -> Result<MeasuredEditorAlignment, String> {
    let TrackLoad { track, wav, .. } = load_track_wav(io, base, &input.track_id)?;
    let text = editor_text(input.text.as_deref(), &track);
    if text.is_empty() {
        return Err(NO_TEXT_NOTE.to_owned());
    }
    let language = input.language.as_deref().filter(|l| !l.is_empty());
    if wav.fmt.sample_rate < MIN_MEASURE_RATE {
        return Err(format!(
            "that recording declares {}Hz; measuring needs at least {MIN_MEASURE_RATE}Hz",
            wav.fmt.sample_rate
        ));
    }

    let mut pcm = pcm16_to_mono_float(wav.data(), wav.fmt.channels).map_err(|e| e.to_string())?;
    if wav.fmt.sample_rate != WHISTLE_SAMPLE_RATE {
        pcm = resample_linear_pcm(
            &pcm,
            f64::from(wav.fmt.sample_rate),
            f64::from(WHISTLE_SAMPLE_RATE),
        )
        .map_err(|e| e.to_string())?;
    }
    let keywords = align_keywords(text);
    let opts = WhistleOptions {
        keywords: &keywords,
        language,
    };
    let transcript = transcriber.transcribe(&pcm, &opts)?;
    if tokenize_words(text)
        .len()
        .saturating_mul(transcript.words.len())
        > MAX_ALIGN_CELLS
    {
        return Err("that text is too long to align against this recording".to_owned());
    }
    let aligned = align_from_measured(text, &transcript.words, wav.duration_ms, "Whistle");
    Ok(MeasuredEditorAlignment {
        track_id: track.id,
        items: aligned.items,
        note: aligned.note,
        aligned_by: AlignedBy {
            provider: "whistle".to_owned(),
            model_sha256: transcriber.model_sha256().to_owned(),
        },
        matched: aligned.matched,
        interpolated: aligned.interpolated,
        transcript: transcript.text,
        language: transcript.language,
        windows: transcript.windows,
    })
}

// ── saving an edit ──────────────────────────────────────────────────────────

/// An edited document to keep.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveEditInput {
    /// The track it was opened from.
    pub track_id: String,
    /// The edited document.
    pub doc: TimelineDoc,
    /// Title of the new track.
    pub title: String,
    /// What the edit was, stored as the prompt.
    pub prompt: Option<String>,
}

/// The new library track.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedEdit {
    /// Its id.
    pub track_id: String,
    /// File size.
    pub bytes: u64,
    /// Length, ms.
    pub duration_ms: f64,
}

/// Load every source the document names, refusing by id.
fn collect_sources(
    io: &mut impl LibraryIo,
    base: &str,
    tracks: &[CreatorTrack],
    doc: &TimelineDoc,
) -> Result<HashMap<String, SourceAudio>, String> {
    let by_id: HashMap<&str, &CreatorTrack> = tracks.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut sources = HashMap::new();
    for clip in &doc.clips {
        let id = &clip.source_id;
        if id == SILENCE_SOURCE || sources.contains_key(id) {
            continue;
        }
        let needs = |which: &str| format!("the timeline needs source \"{id}\", which {which}");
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
        let wav = read_track_wav(io, &path).map_err(|reason| needs(&format!("is {reason}")))?;
        let f = wav.fmt;
        if f.sample_rate != doc.sample_rate
            || f.channels != doc.channels
            || f.bits_per_sample != doc.bits_per_sample
        {
            return Err(format!(
                "source \"{id}\" is {}Hz/{}ch/{}-bit, the timeline is {}Hz/{}ch/{}-bit",
                f.sample_rate,
                f.channels,
                f.bits_per_sample,
                doc.sample_rate,
                doc.channels,
                doc.bits_per_sample
            ));
        }
        sources.insert(id.clone(), SourceAudio::from_wav(wav.bytes));
    }
    Ok(sources)
}

/// Render an edited document and append it as a remix of the track it came from. The parent is untouched.
///
/// # Errors
/// An invalid document, unknown parent, empty title, unusable source, over-limit render or failed import.
pub fn save_edit(
    io: &mut impl EditorIo,
    base: &str,
    input: &SaveEditInput,
) -> Result<SavedEdit, String> {
    if let Some(first) = validate_doc(&input.doc).first() {
        return Err(format!("the timeline is not saveable: {first}"));
    }
    let tracks = fold_library(&io.read_text(&library_ledger(base)));
    let parent = tracks
        .iter()
        .find(|t| t.id == input.track_id)
        .ok_or_else(|| {
            let id = if input.track_id.is_empty() {
                "id was given"
            } else {
                &input.track_id
            };
            format!("no track {id}")
        })?;
    let title = slice_utf16(js_trim(&input.title), MAX_EDIT_TITLE);
    if title.is_empty() {
        return Err("give the edit a title before saving it".to_owned());
    }

    let sources = collect_sources(io, base, &tracks, &input.doc)?;
    let wav = render_timeline(&input.doc, &sources)?;
    let bytes = u64::try_from(wav.len()).unwrap_or(u64::MAX);
    if bytes > MAX_TRACK_BYTES {
        const MB: u64 = 1024 * 1024;
        return Err(format!(
            "the edit renders to {} MB, over the {} MB library limit",
            bytes.saturating_add(MB / 2) / MB,
            MAX_TRACK_BYTES / MB
        ));
    }
    let duration_ms = duration_of_wav(&wav)
        .map_err(|e| e.to_string())?
        .duration_ms;

    let stage = join(&[&editor_stage_dir(base), &format!("{}.wav", io.id())]);
    io.ensure_dir(&editor_stage_dir(base));
    io.write_bytes(&stage, &wav)
        .map_err(|_| "could not stage the rendered edit for import".to_owned())?;
    drop(wav);

    // The words travel with the audio, so reopening the edit follows along.
    let words: Vec<&str> = input.doc.items.iter().map(|it| it.text.as_str()).collect();
    let added = add_track(
        io,
        base,
        &AddTrackInput {
            source_path: stage.clone(),
            title: Some(title),
            origin: Some(parent.origin),
            prompt: input.prompt.clone().filter(|p| !js_trim(p).is_empty()),
            lyrics: Some(words.join(" ")),
            tags: Some(parent.tags.clone()),
            parent_id: Some(parent.id.clone()),
            kind: Some(TrackKind::Remix),
        },
    );
    // A stray stage file is outside the audio directory, so it never looks like a track.
    let _ = io.remove_file(&stage);
    match added.track {
        Some(track) => Ok(SavedEdit {
            track_id: track.id,
            bytes,
            duration_ms,
        }),
        None => Err(added
            .error
            .unwrap_or_else(|| "the library refused the rendered edit".to_owned())),
    }
}

// ── the document on the wire ────────────────────────────────────────────────

pub(crate) fn number(o: &Map<String, Value>, key: &str) -> Option<f64> {
    o.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
}

pub(crate) fn text(o: &Map<String, Value>, key: &str, max: usize) -> Option<String> {
    o.get(key)
        .and_then(Value::as_str)
        .map(|s| slice_utf16(s, max))
}

/// A string that is present and not empty.
pub(crate) fn name(o: &Map<String, Value>, key: &str, max: usize) -> Option<String> {
    text(o, key, max).filter(|s| !s.is_empty())
}

/// A whole number that fits `T`.
pub(crate) fn whole<T: TryFrom<u64>>(o: &Map<String, Value>, key: &str) -> Option<T> {
    let n = number(o, key)?;
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked whole and non-negative; `as` saturates and `try_from` then refuses"
    )]
    let int = (n >= 0.0 && n.fract() == 0.0).then_some(n as u64)?;
    T::try_from(int).ok()
}

fn decode_item(raw: &Value) -> Option<TimelineItem> {
    let o = raw.as_object()?;
    let source = match o.get("source").and_then(Value::as_str)? {
        "vendor" => AlignSource::Vendor,
        "derived" => AlignSource::Derived,
        "measured" => AlignSource::Measured,
        _ => return None,
    };
    Some(TimelineItem {
        id: name(o, "id", 120)?,
        text: text(o, "text", MAX_WIRE_TEXT)?,
        start_ms: number(o, "startMs")?,
        end_ms: number(o, "endMs")?,
        confidence: number(o, "confidence")?,
        source,
        locked: o.get("locked").and_then(Value::as_bool)?,
    })
}

fn decode_clip(raw: &Value) -> Option<TimelineClip> {
    let o = raw.as_object()?;
    Some(TimelineClip {
        id: name(o, "id", 120)?,
        source_id: name(o, "sourceId", 120)?,
        start_ms: number(o, "startMs")?,
        end_ms: number(o, "endMs")?,
        src_start_ms: number(o, "srcStartMs")?,
        gain: number(o, "gain")?,
        parent_clip_id: name(o, "parentClipId", 120),
        prompt: name(o, "prompt", 4000),
    })
}

fn decode_aligned_by(raw: &Value) -> Option<AlignedBy> {
    let o = raw.as_object()?;
    let sha = o.get("modelSha256").and_then(Value::as_str)?;
    let hex = sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    Some(AlignedBy {
        provider: name(o, "provider", 60)?,
        model_sha256: hex.then(|| sha.to_owned())?,
    })
}

/// Gate an untrusted timeline off the wire: one malformed word or region refuses the whole body.
///
/// # Errors
/// What is wrong with the document.
pub fn decode_timeline_doc(raw: &Value) -> Result<TimelineDoc, String> {
    let o = raw.as_object().ok_or("that request carried no timeline")?;
    let (Some(sample_rate), Some(channels), Some(bits_per_sample)) = (
        whole::<u32>(o, "sampleRate"),
        whole::<u16>(o, "channels"),
        whole::<u16>(o, "bitsPerSample"),
    ) else {
        return Err("that timeline does not declare its audio format".to_owned());
    };
    let (Some(raw_items), Some(raw_clips)) = (
        o.get("items").and_then(Value::as_array),
        o.get("clips").and_then(Value::as_array),
    ) else {
        return Err("that timeline has no words or no clips".to_owned());
    };
    for (len, max, noun) in [
        (raw_items.len(), MAX_WIRE_ITEMS, "words"),
        (raw_clips.len(), MAX_WIRE_CLIPS, "clips"),
    ] {
        if len > max {
            return Err(format!(
                "that timeline carries {len} {noun}, over the {max} limit"
            ));
        }
    }
    let items = raw_items
        .iter()
        .enumerate()
        .map(|(at, raw)| {
            decode_item(raw)
                .ok_or_else(|| format!("item {at} in that timeline is not a well-formed word"))
        })
        .collect::<Result<_, _>>()?;
    let clips = raw_clips
        .iter()
        .enumerate()
        .map(|(at, raw)| {
            decode_clip(raw)
                .ok_or_else(|| format!("clip {at} in that timeline is not a well-formed region"))
        })
        .collect::<Result<_, _>>()?;
    // Present but malformed refuses: measured words never lose which model measured them.
    let aligned_by = match o.get("alignedBy") {
        None => None,
        Some(raw) => Some(
            decode_aligned_by(raw)
                .ok_or("that timeline's alignedBy is not a provider plus a sha256")?,
        ),
    };
    Ok(TimelineDoc {
        sample_rate,
        channels,
        bits_per_sample,
        items,
        clips,
        aligned_by,
    })
}
