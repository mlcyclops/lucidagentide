// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/timeline.ts` (CREATOR-2, ADR-0286): the timeline document behind the
//! follow-along audio editor, an edit decision list of contiguous clips plus the words mapped onto them.
//! Pure: no IO, no clock, no randomness. Times are milliseconds as `f64`, the JS number the wire carries.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::BuildHasher;
use std::sync::LazyLock;

use icu_normalizer::ComposingNormalizerBorrowed;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::jsutil::{is_js_ws, js_round, js_trim, slice_utf16, to_fixed, utf16_len};
use crate::tts_backend::{Wav, WavError, WavFormat, build_wav, parse_wav};

/// A derived alignment is a measurement plus a distribution, so its confidence is capped here.
pub const DERIVED_CONFIDENCE_CEILING: f64 = 0.7;
/// Reserved clip source for explicit silence.
pub const SILENCE_SOURCE: &str = "silence";
/// Undo depth.
pub const MAX_HISTORY: usize = 50;
/// Largest sample buffer [`render_timeline`] builds (512 MiB). Clip lengths come from the wire.
pub const MAX_RENDER_BYTES: usize = 512 * 1024 * 1024;

/// Where an item's timing came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AlignSource {
    /// The engine reported it.
    Vendor,
    /// Words distributed over measured speech runs.
    Derived,
    /// A speech model recognized it with timestamps.
    Measured,
}

/// One recognized word with its times and the decoder's probability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasuredWord {
    /// The word as recognized.
    pub word: String,
    /// Start, ms.
    pub start_ms: f64,
    /// End, ms.
    pub end_ms: f64,
    /// Decoder probability.
    pub probability: f64,
}

/// Which model measured the `measured` items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignedBy {
    /// Provider name.
    pub provider: String,
    /// SHA-256 of the model file.
    pub model_sha256: String,
}

/// One text unit bound to a time span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineItem {
    /// Stable id.
    pub id: String,
    /// The word.
    pub text: String,
    /// Start, ms.
    pub start_ms: f64,
    /// End, ms.
    pub end_ms: f64,
    /// 0..1. Vendor alignment is 1; derived is at most [`DERIVED_CONFIDENCE_CEILING`].
    pub confidence: f64,
    /// Provenance of the timing.
    pub source: AlignSource,
    /// Pinned: span operations refuse to retime it.
    pub locked: bool,
}

/// A contiguous audio region. `end_ms - start_ms` is both its timeline and source length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineClip {
    /// Stable id.
    pub id: String,
    /// Timeline start, ms.
    pub start_ms: f64,
    /// Timeline end, ms.
    pub end_ms: f64,
    /// Source buffer, or [`SILENCE_SOURCE`].
    pub source_id: String,
    /// Offset into the source where the region begins, ms.
    pub src_start_ms: f64,
    /// Linear gain; 1 copies the samples.
    pub gain: f64,
    /// The clip this one replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_clip_id: Option<String>,
    /// The prompt that produced this clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// The editable document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineDoc {
    /// Frames per second.
    pub sample_rate: u32,
    /// Interleaved channels.
    pub channels: u16,
    /// Bits per sample; only 16 renders.
    pub bits_per_sample: u16,
    /// Words, in time order.
    pub items: Vec<TimelineItem>,
    /// Contiguous regions, in time order.
    pub clips: Vec<TimelineClip>,
    /// Present when the items were measured by a model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aligned_by: Option<AlignedBy>,
}

/// An edit: the new document, or why it was refused.
pub type OpResult = Result<TimelineDoc, String>;

/// A clip's length in ms.
pub fn clip_length_ms(c: &TimelineClip) -> f64 {
    c.end_ms - c.start_ms
}

/// The last clip's end, or 0.
pub fn doc_duration_ms(doc: &TimelineDoc) -> f64 {
    doc.clips.last().map_or(0.0, |c| c.end_ms)
}

/// The document's audio format.
pub fn doc_format(doc: &TimelineDoc) -> WavFormat {
    WavFormat {
        channels: doc.channels,
        sample_rate: doc.sample_rate,
        bits_per_sample: doc.bits_per_sample,
    }
}

/// `<prefix>-<n>` above every `<letters>-<n>` id already taken, so the same edits give the same ids.
fn next_id<'a>(prefix: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let max = taken
        .filter_map(|id| {
            let (head, digits) = id.split_once('-')?;
            let shaped = !head.is_empty()
                && head.bytes().all(|b| b.is_ascii_lowercase())
                && digits.bytes().all(|b| b.is_ascii_digit());
            digits
                .parse::<u64>()
                .ok()
                .filter(|&n| shaped && n < u64::MAX)
        })
        .max()
        .unwrap_or(0);
    format!("{prefix}-{}", max + 1)
}

/// Re-lay clips end to end from 0, keeping order and lengths.
fn reflow(mut clips: Vec<TimelineClip>) -> Vec<TimelineClip> {
    let mut at = 0.0;
    for c in &mut clips {
        let len = clip_length_ms(c);
        c.start_ms = at;
        at += len;
        c.end_ms = at;
    }
    clips
}

/// Every structural problem (empty means valid).
pub fn validate_doc(doc: &TimelineDoc) -> Vec<String> {
    let mut problems = Vec::new();
    if doc.sample_rate == 0 {
        problems.push("sampleRate must be positive".to_owned());
    }
    if doc.channels == 0 {
        problems.push("channels must be positive".to_owned());
    }
    if doc.bits_per_sample != 16 {
        problems.push("only 16-bit PCM is supported".to_owned());
    }
    let mut at = 0.0;
    for c in &doc.clips {
        #[expect(clippy::float_cmp, reason = "contiguity is exact, as in TS")]
        if c.start_ms != at {
            problems.push(format!(
                "clip {} starts at {}, expected {at}",
                c.id, c.start_ms
            ));
        }
        if c.end_ms.partial_cmp(&c.start_ms) != Some(Ordering::Greater) {
            problems.push(format!("clip {} has no length", c.id));
        }
        if c.src_start_ms.is_nan() || c.src_start_ms < 0.0 {
            problems.push(format!("clip {} has a negative source offset", c.id));
        }
        at = c.end_ms;
    }
    let mut prev_start = f64::NEG_INFINITY;
    for it in &doc.items {
        if it.end_ms < it.start_ms {
            problems.push(format!("item {} ends before it starts", it.id));
        }
        if it.start_ms < prev_start {
            problems.push(format!(
                "item {} starts at {}, before the item preceding it",
                it.id, it.start_ms
            ));
        }
        prev_start = it.start_ms;
        if !(0.0..=1.0).contains(&it.confidence) {
            problems.push(format!("item {} has an out-of-range confidence", it.id));
        }
        if it.source == AlignSource::Derived && it.confidence > DERIVED_CONFIDENCE_CEILING {
            problems.push(format!(
                "item {} is derived but claims vendor-grade confidence",
                it.id
            ));
        }
    }
    problems
}

/// The item playing at `ms`.
pub fn item_at(doc: &TimelineDoc, ms: f64) -> Option<&TimelineItem> {
    doc.items
        .iter()
        .find(|it| ms >= it.start_ms && ms < it.end_ms)
}

/// The clip covering `ms`.
pub fn clip_at(doc: &TimelineDoc, ms: f64) -> Option<&TimelineClip> {
    doc.clips.iter().find(|c| ms >= c.start_ms && ms < c.end_ms)
}

/// The time a selection of items covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    /// Start, ms.
    pub start_ms: f64,
    /// End, ms.
    pub end_ms: f64,
    /// Selected ids, in document order.
    pub item_ids: Vec<String>,
}

/// The span of the known ids in `item_ids`; `None` when there are none.
pub fn span_of(doc: &TimelineDoc, item_ids: &[&str]) -> Option<Span> {
    let wanted: HashSet<&str> = item_ids.iter().copied().collect();
    let mut span = Span {
        start_ms: f64::INFINITY,
        end_ms: f64::NEG_INFINITY,
        item_ids: Vec::new(),
    };
    for it in doc
        .items
        .iter()
        .filter(|it| wanted.contains(it.id.as_str()))
    {
        span.start_ms = span.start_ms.min(it.start_ms);
        span.end_ms = span.end_ms.max(it.end_ms);
        span.item_ids.push(it.id.clone());
    }
    (!span.item_ids.is_empty()).then_some(span)
}

/// Whether any item of the span is locked.
pub fn span_has_lock(doc: &TimelineDoc, span: &Span) -> bool {
    let wanted: HashSet<&str> = span.item_ids.iter().map(String::as_str).collect();
    doc.items
        .iter()
        .any(|it| it.locked && wanted.contains(it.id.as_str()))
}

/// Split the clip straddling `at_ms`, if one does.
fn split_clips_at(clips: Vec<TimelineClip>, at_ms: f64) -> Vec<TimelineClip> {
    let mut out = Vec::with_capacity(clips.len() + 1);
    for mut c in clips {
        if at_ms <= c.start_ms || at_ms >= c.end_ms {
            out.push(c);
            continue;
        }
        let mut tail = c.clone();
        tail.id.push('b');
        tail.start_ms = at_ms;
        tail.src_start_ms += at_ms - c.start_ms;
        c.end_ms = at_ms;
        out.push(c);
        out.push(tail);
    }
    out
}

/// Make the ids derived by splitting unique.
fn renumber(mut clips: Vec<TimelineClip>) -> Vec<TimelineClip> {
    let mut seen = HashSet::new();
    for c in &mut clips {
        if !seen.insert(c.id.clone()) {
            let mut n = 2;
            while seen.contains(&format!("{}-{n}", c.id)) {
                n += 1;
            }
            c.id = format!("{}-{n}", c.id);
            seen.insert(c.id.clone());
        }
    }
    clips
}

/// The clips of `doc`, split so that none straddles the span's edges.
fn cut_at(doc: &TimelineDoc, span: &Span) -> Vec<TimelineClip> {
    split_clips_at(
        split_clips_at(doc.clips.clone(), span.start_ms),
        span.end_ms,
    )
}

fn inside(c: &TimelineClip, span: &Span) -> bool {
    c.start_ms >= span.start_ms && c.end_ms <= span.end_ms
}

/// The span of `item_ids`, refused when empty or holding a locked item.
fn editable_span(doc: &TimelineDoc, item_ids: &[&str], verb: &str) -> Result<Span, String> {
    let span = span_of(doc, item_ids).ok_or_else(|| format!("nothing selected to {verb}"))?;
    if span_has_lock(doc, &span) {
        return Err("that span contains an item locked to the text".to_owned());
    }
    Ok(span)
}

const NO_AUDIO: &str = "the selected span covers no audio";

/// Cut one item in two at `at_ms`; the audio is untouched.
///
/// # Errors
/// Unknown or locked item, or a split point outside it.
pub fn split_item(doc: &TimelineDoc, item_id: &str, at_ms: f64) -> OpResult {
    let idx = doc
        .items
        .iter()
        .position(|it| it.id == item_id)
        .ok_or_else(|| format!("no item {item_id}"))?;
    let it = &doc.items[idx];
    if it.locked {
        return Err(format!("item {item_id} is locked to the text"));
    }
    if at_ms.is_nan() || at_ms <= it.start_ms || at_ms >= it.end_ms {
        return Err("the split point must fall inside the item".to_owned());
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a positive fraction of a word's length"
    )]
    let cut =
        js_round((at_ms - it.start_ms) / (it.end_ms - it.start_ms) * utf16_len(&it.text) as f64)
            .max(1.0) as usize;
    // An emoji the cut would halve goes wholly to the right part.
    let head = slice_utf16(&it.text, cut);
    let right = TimelineItem {
        id: next_id("item", doc.items.iter().map(|i| i.id.as_str())),
        start_ms: at_ms,
        text: it.text[head.len()..].to_owned(),
        ..it.clone()
    };
    let mut out = doc.clone();
    out.items[idx].end_ms = at_ms;
    out.items[idx].text = head;
    out.items.insert(idx + 1, right);
    Ok(out)
}

/// Pin or release an item.
///
/// # Errors
/// Unknown item.
#[expect(clippy::fn_params_excessive_bools, reason = "the TS signature")]
pub fn set_item_lock(doc: &TimelineDoc, item_id: &str, locked: bool) -> OpResult {
    let mut out = doc.clone();
    let mut found = false;
    for it in out.items.iter_mut().filter(|it| it.id == item_id) {
        it.locked = locked;
        found = true;
    }
    if found {
        Ok(out)
    } else {
        Err(format!("no item {item_id}"))
    }
}

/// Trim a clip's head and tail (0 for none). The source offset moves with the head.
///
/// # Errors
/// Unknown clip, or a trim leaving no length.
pub fn trim_clip(doc: &TimelineDoc, clip_id: &str, head_ms: f64, tail_ms: f64) -> OpResult {
    let idx = doc
        .clips
        .iter()
        .position(|c| c.id == clip_id)
        .ok_or_else(|| format!("no clip {clip_id}"))?;
    let from = &doc.clips[idx];
    let head = js_round(head_ms).max(0.0);
    let tail = js_round(tail_ms).max(0.0);
    if head + tail >= clip_length_ms(from) {
        return Err("that trim would leave the clip with no length".to_owned());
    }
    let mut to = from.clone();
    to.start_ms += head;
    to.end_ms -= tail;
    to.src_start_ms += head;
    let items = retime_items(doc, from, &to);
    let mut clips = doc.clips.clone();
    clips[idx] = to;
    Ok(TimelineDoc {
        clips: reflow(clips),
        items,
        ..doc.clone()
    })
}

/// Move items after one clip changed: inside it they scale with it, after it they shift. Locked items stay.
fn retime_items(doc: &TimelineDoc, from: &TimelineClip, to: &TimelineClip) -> Vec<TimelineItem> {
    let (from_len, to_len) = (clip_length_ms(from), clip_length_ms(to));
    let map = |ms: f64| {
        if ms >= from.start_ms && ms < from.end_ms {
            let frac = if from_len == 0.0 {
                0.0
            } else {
                (ms - from.start_ms) / from_len
            };
            js_round(to.start_ms + frac * to_len)
        } else if from.end_ms <= ms {
            ms + (to_len - from_len)
        } else {
            ms
        }
    };
    let mut items = doc.items.clone();
    for it in items.iter_mut().filter(|it| !it.locked) {
        let start = map(it.start_ms);
        it.end_ms = map(it.end_ms).max(start);
        it.start_ms = start;
    }
    items
}

/// The re-rendered audio that replaces a span.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplaceSpanInput {
    /// Its source id.
    pub source_id: String,
    /// Its length, ms.
    pub duration_ms: f64,
    /// What produced it.
    pub prompt: String,
    /// Offset into it, ms (default 0).
    pub src_start_ms: Option<f64>,
    /// Gain (default 1).
    pub gain: Option<f64>,
}

/// Replace the audio under a span with one new clip carrying its parent and prompt.
///
/// # Errors
/// Nothing selected, a locked item, a bad duration, source or prompt, or a span with no audio.
pub fn replace_span(doc: &TimelineDoc, item_ids: &[&str], input: &ReplaceSpanInput) -> OpResult {
    let span = editable_span(doc, item_ids, "replace")?;
    let duration = js_round(input.duration_ms);
    if duration.is_nan() || duration <= 0.0 {
        return Err("a replacement needs a positive duration".to_owned());
    }
    if input.source_id.is_empty() {
        return Err("a replacement needs a source id".to_owned());
    }
    let prompt = js_trim(&input.prompt);
    if prompt.is_empty() {
        return Err("a re-render must record the prompt that produced it".to_owned());
    }

    let cut = renumber(cut_at(doc, &span));
    let Some(first) = cut.iter().find(|c| inside(c, &span)) else {
        return Err(NO_AUDIO.to_owned());
    };
    let fresh = TimelineClip {
        id: next_id("clip", cut.iter().map(|c| c.id.as_str())),
        start_ms: span.start_ms,
        end_ms: span.start_ms + duration,
        source_id: input.source_id.clone(),
        src_start_ms: js_round(input.src_start_ms.unwrap_or(0.0)).max(0.0),
        gain: input.gain.unwrap_or(1.0),
        parent_clip_id: Some(first.id.clone()),
        prompt: Some(prompt.to_owned()),
    };
    let from = TimelineClip {
        start_ms: span.start_ms,
        end_ms: span.end_ms,
        ..first.clone()
    };
    let items = retime_items(doc, &from, &fresh);
    let before = cut.iter().filter(|c| c.end_ms <= span.start_ms).cloned();
    let after = cut.iter().filter(|c| c.start_ms >= span.end_ms).cloned();
    let clips = before.chain([fresh]).chain(after).collect();
    Ok(TimelineDoc {
        clips: reflow(clips),
        items,
        ..doc.clone()
    })
}

/// Delete a span's audio and words and close the gap.
///
/// # Errors
/// Nothing selected, a locked item, no audio under it, or nothing left.
pub fn delete_span(doc: &TimelineDoc, item_ids: &[&str]) -> OpResult {
    let span = editable_span(doc, item_ids, "delete")?;
    let mut kept = renumber(cut_at(doc, &span));
    let all = kept.len();
    kept.retain(|c| c.end_ms <= span.start_ms || c.start_ms >= span.end_ms);
    if kept.len() == all {
        return Err(NO_AUDIO.to_owned());
    }
    if kept.is_empty() {
        return Err("that would delete the whole timeline".to_owned());
    }
    let removed: HashSet<&str> = span.item_ids.iter().map(String::as_str).collect();
    let gap = span.end_ms - span.start_ms;
    let items = doc
        .items
        .iter()
        .filter(|it| !removed.contains(it.id.as_str()))
        .map(|it| {
            let mut it = it.clone();
            if it.start_ms >= span.end_ms {
                it.start_ms -= gap;
                it.end_ms -= gap;
            }
            it
        })
        .collect();
    Ok(TimelineDoc {
        clips: reflow(kept),
        items,
        ..doc.clone()
    })
}

/// Cut a span out and reinsert it at the boundary nearest `target_ms`.
///
/// # Errors
/// Nothing selected, a locked item, a target inside the span, or no audio under it.
pub fn move_span(doc: &TimelineDoc, item_ids: &[&str], target_ms: f64) -> OpResult {
    let span = editable_span(doc, item_ids, "move")?;
    let target = js_round(target_ms).max(0.0);
    if target > span.start_ms && target < span.end_ms {
        return Err("a span cannot be dropped inside itself".to_owned());
    }
    let cut = renumber(split_clips_at(cut_at(doc, &span), target));
    let (moving, rest): (Vec<_>, Vec<_>) = cut.into_iter().partition(|c| inside(c, &span));
    if moving.is_empty() {
        return Err(NO_AUDIO.to_owned());
    }
    let (head, tail): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .filter(|c| c.end_ms <= span.start_ms || c.start_ms >= span.end_ms)
        .partition(|c| c.start_ms < target);
    // Where the span lands: the total length now before it.
    let landed_at: f64 = head.iter().map(clip_length_ms).sum();
    let delta = landed_at - span.start_ms;
    let span_len = span.end_ms - span.start_ms;
    let moved: HashSet<&str> = span.item_ids.iter().map(String::as_str).collect();

    let mut items = doc.items.clone();
    for it in items.iter_mut().filter(|it| !it.locked) {
        let shift = if moved.contains(it.id.as_str()) {
            delta
        } else if delta > 0.0 && it.start_ms >= span.end_ms && it.end_ms <= span.end_ms + delta {
            -span_len
        } else if delta < 0.0 && it.start_ms >= target && it.end_ms <= span.start_ms {
            span_len
        } else {
            0.0
        };
        it.start_ms += shift;
        it.end_ms += shift;
    }
    // Adding 0.0 folds -0.0 into 0.0, which JS subtraction treats as equal.
    items.sort_by(|a, b| {
        (a.start_ms + 0.0)
            .total_cmp(&(b.start_ms + 0.0))
            .then_with(|| a.id.cmp(&b.id))
    });
    let clips = head.into_iter().chain(moving).chain(tail).collect();
    Ok(TimelineDoc {
        clips: reflow(clips),
        items,
        ..doc.clone()
    })
}

/// Redistribute the unlocked words across the current audio, weighted by their length.
///
/// # Errors
/// An empty timeline with words.
pub fn lock_to_text(doc: &TimelineDoc) -> OpResult {
    if doc.items.is_empty() {
        return Ok(doc.clone());
    }
    let total = doc_duration_ms(doc);
    if total <= 0.0 {
        return Err("an empty timeline has nothing to align to".to_owned());
    }
    let free: Vec<&TimelineItem> = doc.items.iter().filter(|it| !it.locked).collect();
    if free.is_empty() {
        return Ok(doc.clone());
    }
    let weight = |it: &TimelineItem| weight_of(js_trim(&it.text));
    let sum: f64 = free.iter().map(|it| weight(it)).sum();
    let locked_ms: f64 = doc
        .items
        .iter()
        .filter(|it| it.locked)
        .map(|it| it.end_ms - it.start_ms)
        .sum();
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a word count"
    )]
    let budget = (total - locked_ms).max(free.len() as f64);
    let mut at = 0.0_f64;
    let mut out = doc.clone();
    for it in &mut out.items {
        if it.locked {
            at = at.max(it.end_ms);
            continue;
        }
        let len = js_round(weight(it) / sum * budget).max(1.0);
        it.start_ms = at;
        at = total.min(at + len);
        it.end_ms = at;
    }
    Ok(out)
}

/// A word's share when time is split by length: its UTF-16 length, at least 1.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a word length"
)]
fn weight_of(text: &str) -> f64 {
    utf16_len(text).max(1) as f64
}

/// Undo and redo over whole documents.
#[derive(Debug, Clone, PartialEq)]
pub struct EditHistory {
    /// Older documents, oldest first.
    pub past: Vec<TimelineDoc>,
    /// Undone documents, next redo first.
    pub future: Vec<TimelineDoc>,
    /// The current document.
    pub present: TimelineDoc,
}

/// A history holding only `doc`.
pub fn new_history(doc: TimelineDoc) -> EditHistory {
    EditHistory {
        past: Vec::new(),
        future: Vec::new(),
        present: doc,
    }
}

fn push_bounded(past: &mut Vec<TimelineDoc>, doc: TimelineDoc) {
    past.push(doc);
    let excess = past.len().saturating_sub(MAX_HISTORY);
    past.drain(..excess);
}

/// Record an edit, dropping the redo branch.
pub fn commit(mut h: EditHistory, doc: TimelineDoc) -> EditHistory {
    push_bounded(&mut h.past, std::mem::replace(&mut h.present, doc));
    h.future.clear();
    h
}

/// Whether there is something to undo.
pub fn can_undo(h: &EditHistory) -> bool {
    !h.past.is_empty()
}

/// Whether there is something to redo.
pub fn can_redo(h: &EditHistory) -> bool {
    !h.future.is_empty()
}

/// Step back; unchanged when there is no past.
pub fn undo(mut h: EditHistory) -> EditHistory {
    if let Some(previous) = h.past.pop() {
        h.future
            .insert(0, std::mem::replace(&mut h.present, previous));
        h.future.truncate(MAX_HISTORY);
    }
    h
}

/// Step forward; unchanged when there is no future.
pub fn redo(mut h: EditHistory) -> EditHistory {
    if !h.future.is_empty() {
        let next = h.future.remove(0);
        push_bounded(&mut h.past, std::mem::replace(&mut h.present, next));
    }
    h
}

/// A word and its UTF-16 offsets in the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WordToken {
    /// The word, punctuation attached.
    pub text: String,
    /// First UTF-16 unit.
    pub start: usize,
    /// One past the last.
    pub end: usize,
}

/// Split on JS whitespace.
pub fn tokenize_words(text: &str) -> Vec<WordToken> {
    let mut out = Vec::new();
    let mut offset = 0;
    for piece in text.split_inclusive(is_js_ws) {
        let word = piece.trim_end_matches(is_js_ws);
        if !word.is_empty() {
            out.push(WordToken {
                text: word.to_owned(),
                start: offset,
                end: offset + utf16_len(word),
            });
        }
        offset += utf16_len(piece);
    }
    out
}

/// An engine's timing for one UTF-16 unit of the text.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharTiming {
    /// Start, ms.
    pub start_ms: f64,
    /// End, ms.
    pub end_ms: f64,
}

fn item(
    n: usize,
    text: String,
    span: (f64, f64),
    confidence: f64,
    source: AlignSource,
) -> TimelineItem {
    TimelineItem {
        id: format!("item-{n}"),
        text,
        start_ms: span.0,
        end_ms: span.1,
        confidence,
        source,
        locked: false,
    }
}

/// Word items from per-character vendor timings. A word with no usable timing is dropped.
pub fn align_from_vendor(text: &str, chars: &[CharTiming]) -> Vec<TimelineItem> {
    let mut items = Vec::new();
    for w in tokenize_words(text) {
        let timed = chars.get(w.start..w.end.min(chars.len())).unwrap_or(&[]);
        if timed
            .iter()
            .any(|t| t.start_ms.is_nan() || t.end_ms.is_nan())
        {
            continue;
        }
        let start = timed
            .iter()
            .map(|t| t.start_ms)
            .fold(f64::INFINITY, f64::min);
        let end = timed
            .iter()
            .map(|t| t.end_ms)
            .fold(f64::NEG_INFINITY, f64::max);
        if !start.is_finite() || !end.is_finite() || end <= start {
            continue;
        }
        let span = (js_round(start), js_round(end));
        items.push(item(
            items.len() + 1,
            w.text,
            span,
            1.0,
            AlignSource::Vendor,
        ));
    }
    items
}

/// One contiguous loud region.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechRun {
    /// Start, ms.
    pub start_ms: f64,
    /// End, ms.
    pub end_ms: f64,
}

/// Energy analysis settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergyOptions {
    /// Analysis hop, ms.
    pub frame_ms: f64,
    /// A shorter run is noise.
    pub min_run_ms: f64,
    /// A shorter gap is not a pause.
    pub min_gap_ms: f64,
}

impl Default for EnergyOptions {
    fn default() -> Self {
        Self {
            frame_ms: 20.0,
            min_run_ms: 60.0,
            min_gap_ms: 80.0,
        }
    }
}

/// Bytes per frame, 0 for a format under 8 bits or with no channels.
fn frame_stride(fmt: WavFormat) -> usize {
    usize::from(fmt.bits_per_sample >> 3) * usize::from(fmt.channels)
}

/// The 16-bit little-endian sample starting at `o`; bytes past the end read as 0, as in JS.
fn sample_at(pcm: &[u8], o: usize) -> i16 {
    let byte = |i: usize| pcm.get(i).copied().unwrap_or(0);
    i16::from_le_bytes([byte(o), byte(o + 1)])
}

/// RMS per hop of the first channel, 0..1.
pub fn frame_energy(pcm: &[u8], fmt: WavFormat, frame_ms: f64) -> Vec<f64> {
    let stride = frame_stride(fmt);
    if stride == 0 {
        return Vec::new();
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "at least 1; `as` saturates"
    )]
    let per_frame = js_round(f64::from(fmt.sample_rate) * frame_ms / 1000.0).max(1.0) as usize;
    let total = pcm.len() / stride;
    (0..total)
        .step_by(per_frame)
        .map(|first| {
            let end = total.min(first.saturating_add(per_frame));
            let sum: f64 = (first..end)
                .map(|s| {
                    let v = f64::from(sample_at(pcm, s * stride));
                    v * v
                })
                .sum();
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "a sample count"
            )]
            let n = (end - first) as f64;
            (sum / n).sqrt() / 32768.0
        })
        .collect()
}

/// Loud regions, thresholded against the clip's own noise floor (10th percentile).
pub fn speech_runs(energy: &[f64], opts: EnergyOptions) -> Vec<SpeechRun> {
    let mut sorted = energy.to_vec();
    sorted.sort_by(f64::total_cmp);
    let Some(&peak) = sorted.last() else {
        return Vec::new();
    };
    if peak <= 0.0 {
        return Vec::new();
    }
    let floor = sorted[sorted.len() / 10];
    let threshold = (floor * 2.5).max(peak * 0.12).max(0.005);
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a frame index"
    )]
    let at = |i: usize| i as f64 * opts.frame_ms;
    let mut merged: Vec<SpeechRun> = Vec::new();
    let mut start = None;
    // One quiet frame past the end closes a run that reaches it.
    for (i, loud) in energy
        .iter()
        .map(|&e| e >= threshold)
        .chain([false])
        .enumerate()
    {
        match start {
            None if loud => start = Some(i),
            Some(first) if !loud => {
                start = None;
                let run = SpeechRun {
                    start_ms: at(first),
                    end_ms: at(i),
                };
                match merged.last_mut() {
                    Some(last) if run.start_ms - last.end_ms < opts.min_gap_ms => {
                        last.end_ms = run.end_ms;
                    }
                    _ => merged.push(run),
                }
            }
            _ => {}
        }
    }
    merged.retain(|r| r.end_ms - r.start_ms >= opts.min_run_ms);
    merged
}

/// Words distributed over measured speech.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DerivedAlignment {
    /// One item per word, all `derived`.
    pub items: Vec<TimelineItem>,
    /// The measured runs.
    pub runs: Vec<SpeechRun>,
    /// Provenance line for the UI.
    pub note: String,
}

/// Distribute the words of `text` over the audio's speech runs, proportionally to their length.
pub fn derive_alignment(
    text: &str,
    pcm: &[u8],
    fmt: WavFormat,
    opts: EnergyOptions,
) -> DerivedAlignment {
    let words = tokenize_words(text);
    let energy = frame_energy(pcm, fmt, opts.frame_ms);
    let runs = speech_runs(&energy, opts);
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "counts of frames and words"
    )]
    let (frames, word_count) = (energy.len() as f64, words.len() as f64);
    let total_ms = js_round(frames * opts.frame_ms);
    if words.is_empty() {
        return DerivedAlignment {
            items: Vec::new(),
            runs,
            note: "no text to align".to_owned(),
        };
    }

    let whole = [SpeechRun {
        start_ms: 0.0,
        end_ms: total_ms.max(1.0),
    }];
    let usable: &[SpeechRun] = if runs.is_empty() { &whole } else { &runs };
    let speech_ms: f64 = usable.iter().map(|r| r.end_ms - r.start_ms).sum();
    let total_weight: f64 = words.iter().map(|w| weight_of(&w.text)).sum();

    // How close the run count is to the word count; one run for many words is pure proportion.
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a run count"
    )]
    let ratio = usable.len() as f64 / word_count;
    let closeness = if ratio >= 1.0 {
        (1.0 / ratio).min(1.0)
    } else {
        ratio
    };
    let confidence = to_fixed(0.25 + 0.45 * closeness, 3).clamp(0.2, DERIVED_CONFIDENCE_CEILING);

    let mut items = Vec::with_capacity(words.len());
    let mut run_idx = 0;
    let mut cursor = usable[0].start_ms;
    for w in words {
        let mut remaining = weight_of(&w.text) / total_weight * speech_ms;
        let start = js_round(cursor);
        while remaining > 0.0 && run_idx < usable.len() {
            let run = usable[run_idx];
            let left = run.end_ms - cursor;
            if left > remaining {
                cursor += remaining;
                break;
            }
            remaining -= left;
            run_idx += 1;
            let Some(next) = usable.get(run_idx) else {
                cursor = run.end_ms;
                break;
            };
            cursor = next.start_ms;
        }
        let span = (start, js_round(cursor).max(start + 1.0));
        items.push(item(
            items.len() + 1,
            w.text,
            span,
            confidence,
            AlignSource::Derived,
        ));
    }
    let note = if runs.is_empty() {
        format!(
            "derived from {total_ms}ms of audio with no measurable speech run: word boundaries are proportional only"
        )
    } else {
        format!(
            "derived locally: {} measured speech run(s) across {} word(s), boundaries proportional within a run",
            runs.len(),
            items.len()
        )
    };
    DerivedAlignment { items, runs, note }
}

/// The user's words bound to a model's timestamps.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MeasuredAlignment {
    /// One item per user word.
    pub items: Vec<TimelineItem>,
    /// Words the model recognized.
    pub matched: usize,
    /// Words interpolated (labeled `derived`).
    pub interpolated: usize,
    /// Provenance line for the UI.
    pub note: String,
}

/// NFKC, lowercase, outer punctuation stripped.
pub(crate) fn normalize_word(raw: &str) -> String {
    #[expect(clippy::expect_used, reason = "a constant pattern")]
    static OUTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$").expect("constant pattern"));
    let folded = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(raw)
        .to_lowercase();
    OUTER.replace_all(&folded, "").into_owned()
}

/// Per user word, the model word it matched: Levenshtein with a backtrace.
fn match_tokens(user: &[String], model: &[String]) -> Vec<Option<usize>> {
    let (n, m) = (user.len(), model.len());
    let width = m + 1;
    // u32 like TS: half the table. No sequence here comes near 2^32 words.
    let count = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let mut dp = vec![0_u32; (n + 1) * width];
    for i in 0..=n {
        dp[i * width] = count(i);
    }
    for (j, cell) in dp.iter_mut().take(width).enumerate() {
        *cell = count(j);
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = dp[(i - 1) * width + j - 1] + u32::from(user[i - 1] != model[j - 1]);
            let del = dp[(i - 1) * width + j] + 1;
            let ins = dp[i * width + j - 1] + 1;
            dp[i * width + j] = sub.min(del).min(ins);
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let here = dp[i * width + j];
        let equal = user[i - 1] == model[j - 1];
        if here == dp[(i - 1) * width + j - 1] + u32::from(!equal) {
            if equal {
                out[i - 1] = Some(j - 1);
            }
            i -= 1;
            j -= 1;
        } else if here == dp[(i - 1) * width + j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    out
}

/// Bind the user's text to recognized words: matched words are `measured`, the rest are interpolated
/// between their neighbours and labeled `derived`.
///
/// Memory grows with words of `text` times `words`; callers bound both.
pub fn align_from_measured(
    text: &str,
    words: &[MeasuredWord],
    duration_ms: f64,
    provider_label: &str,
) -> MeasuredAlignment {
    let tokens = tokenize_words(text);
    let total = tokens.len();
    let clip_end = js_round(duration_ms).max(0.0);
    let user: Vec<String> = tokens.iter().map(|t| normalize_word(&t.text)).collect();
    let model: Vec<String> = words.iter().map(|w| normalize_word(&w.word)).collect();
    let link = match_tokens(&user, &model);

    let mut spans: Vec<Option<(f64, f64)>> = link
        .iter()
        .map(|found| {
            found.map(|at| {
                let w = &words[at];
                let start = js_round(w.start_ms).max(0.0).min(clip_end);
                (start, js_round(w.end_ms).max(start).min(clip_end))
            })
        })
        .collect();
    let matched = spans.iter().flatten().count();

    // Each run of unmatched words shares the gap between its neighbours, by length.
    let mut i = 0;
    while i < total {
        if spans[i].is_some() {
            i += 1;
            continue;
        }
        let j = (i..total).find(|&k| spans[k].is_some()).unwrap_or(total);
        let (prev_start, prev_end) = i
            .checked_sub(1)
            .and_then(|k| spans[k])
            .unwrap_or((0.0, 0.0));
        let lo = prev_end.max(prev_start);
        let hi = spans
            .get(j)
            .copied()
            .flatten()
            .map_or(clip_end, |s| s.0)
            .max(lo);
        let weight_total: f64 = tokens[i..j].iter().map(|t| weight_of(&t.text)).sum();
        let (mut cursor, mut shared) = (lo, 0.0);
        for k in i..j {
            shared += weight_of(&tokens[k].text);
            let next = js_round(lo + (hi - lo) * shared / weight_total).max(cursor);
            spans[k] = Some((cursor, next));
            cursor = next;
        }
        i = j;
    }

    // A model may report overlapping words; starts never go backwards.
    let mut floor = 0.0_f64;
    let items = tokens
        .into_iter()
        .zip(spans)
        .zip(&link)
        .enumerate()
        .map(|(k, ((token, span), found))| {
            let (start, end) = span.unwrap_or_default();
            let start = start.max(floor);
            floor = start;
            let (confidence, source) = match found {
                Some(at) => {
                    let p = words[*at].probability;
                    let p = if p.is_nan() { 0.0 } else { p.clamp(0.0, 1.0) };
                    (p, AlignSource::Measured)
                }
                None => (DERIVED_CONFIDENCE_CEILING.min(0.5), AlignSource::Derived),
            };
            item(
                k + 1,
                token.text,
                (start, end.max(start)),
                confidence,
                source,
            )
        })
        .collect();
    let interpolated = total - matched;
    let note = format!(
        "measured in-process by {provider_label}: {matched} of {total} words matched, {interpolated} interpolated"
    );
    MeasuredAlignment {
        items,
        matched,
        interpolated,
        note,
    }
}

/// A document over one whole source.
pub fn doc_from_source(
    source_id: &str,
    fmt: WavFormat,
    duration_ms: f64,
    items: Vec<TimelineItem>,
    aligned_by: Option<AlignedBy>,
) -> TimelineDoc {
    TimelineDoc {
        sample_rate: fmt.sample_rate,
        channels: fmt.channels,
        bits_per_sample: fmt.bits_per_sample,
        items,
        clips: vec![TimelineClip {
            id: "clip-1".to_owned(),
            start_ms: 0.0,
            end_ms: js_round(duration_ms).max(1.0),
            source_id: source_id.to_owned(),
            src_start_ms: 0.0,
            gain: 1.0,
            parent_clip_id: None,
            prompt: None,
        }],
        aligned_by,
    }
}

/// A WAV with its measured length. `Debug` shows the data's length, not the audio.
#[derive(Clone, Copy, PartialEq)]
pub struct WavDuration<'a> {
    /// Format.
    pub fmt: WavFormat,
    /// Length, ms.
    pub duration_ms: f64,
    /// Sample bytes.
    pub data: &'a [u8],
}

impl fmt::Debug for WavDuration<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WavDuration")
            .field("fmt", &self.fmt)
            .field("duration_ms", &self.duration_ms)
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// Parse a WAV and measure it.
///
/// # Errors
/// Not a WAV, or a format with no frame size or sample rate to measure by.
pub fn duration_of_wav(bytes: &[u8]) -> Result<WavDuration<'_>, WavError> {
    let Wav { fmt, data, .. } = parse_wav(bytes)?;
    let stride = frame_stride(fmt);
    // TS builds the rate with `<< 24`, so one above `i32::MAX` is negative there and the mixer drops it.
    if stride == 0 || fmt.sample_rate == 0 || i32::try_from(fmt.sample_rate).is_err() {
        return Err(WavError::NoFrameSize);
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "byte counts of one file"
    )]
    let frames = data.len() as f64 / stride as f64;
    Ok(WavDuration {
        fmt,
        data,
        duration_ms: js_round(frames / f64::from(fmt.sample_rate) * 1000.0),
    })
}

/// Samples a render may draw from. `Debug` shows the length, not the audio.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceAudio {
    /// Format.
    pub fmt: WavFormat,
    /// Sample bytes.
    pub data: Vec<u8>,
}

impl SourceAudio {
    /// The sample bytes of a WAV file, reusing its buffer. A buffer that is not a WAV is left silent.
    pub(crate) fn from_wav(mut bytes: Vec<u8>) -> Self {
        let (fmt, start, len) = match parse_wav(&bytes) {
            Ok(w) => (w.fmt, w.data_offset, w.data.len()),
            Err(_) => (WavFormat::default(), 0, 0),
        };
        bytes.truncate(start + len);
        bytes.drain(..start);
        Self { fmt, data: bytes }
    }
}

impl fmt::Debug for SourceAudio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceAudio")
            .field("fmt", &self.fmt)
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// Render the edit list to one WAV. Deterministic; a missing or mismatched source refuses.
///
/// # Errors
/// An invalid or over-long document, or a source that is absent or in another format.
pub fn render_timeline<S: BuildHasher>(
    doc: &TimelineDoc,
    sources: &HashMap<String, SourceAudio, S>,
) -> Result<Vec<u8>, String> {
    if let Some(first) = validate_doc(doc).first() {
        return Err(format!("timeline is not renderable: {first}"));
    }
    let fmt = doc_format(doc);
    let bytes_per_frame = f64::from(fmt.bits_per_sample >> 3) * f64::from(fmt.channels);
    let ms_to_bytes =
        |ms: f64| js_round(ms / 1000.0 * f64::from(fmt.sample_rate)) * bytes_per_frame;
    let total: f64 = doc
        .clips
        .iter()
        .map(|c| ms_to_bytes(clip_length_ms(c)))
        .sum();
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "the limit is far below 2^52"
    )]
    if total > MAX_RENDER_BYTES as f64 {
        return Err("that timeline is too long to render".to_owned());
    }
    // Whole, non-negative and at most MAX_RENDER_BYTES once clamped, so `as` is exact.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "see above"
    )]
    let index = |bytes: f64| bytes as usize;

    let mut out = vec![0_u8; index(total)];
    let mut rest = out.as_mut_slice();
    for c in &doc.clips {
        let want = index(ms_to_bytes(clip_length_ms(c))).min(rest.len());
        let (slot, tail) = rest.split_at_mut(want);
        rest = tail;
        if c.source_id == SILENCE_SOURCE {
            continue; // already zeroed
        }
        let src = sources.get(&c.source_id).ok_or_else(|| {
            format!(
                "clip {} needs source \"{}\", which was not supplied",
                c.id, c.source_id
            )
        })?;
        if src.fmt != fmt {
            return Err(format!(
                "source \"{}\" is {}Hz/{}ch, the timeline is {}Hz/{}ch",
                c.source_id, src.fmt.sample_rate, src.fmt.channels, fmt.sample_rate, fmt.channels
            ));
        }
        let from = index(ms_to_bytes(c.src_start_ms).min(f64::from(u32::MAX))).min(src.data.len());
        // A source shorter than the clip leaves the rest silent.
        let take = slot.len().min(src.data.len() - from);
        let region = &src.data[from..from + take];
        #[expect(clippy::float_cmp, reason = "exactly 1 is the untouched copy")]
        if c.gain == 1.0 {
            slot[..take].copy_from_slice(region);
        } else {
            apply_gain(region, &mut slot[..take], c.gain);
        }
    }
    Ok(build_wav(fmt, &out))
}

/// Scale 16-bit frames by `gain`, clamped.
fn apply_gain(region: &[u8], out: &mut [u8], gain: f64) {
    let (frames, _) = region.as_chunks::<2>();
    let (slots, _) = out.as_chunks_mut::<2>();
    for (slot, &raw) in slots.iter_mut().zip(frames) {
        let v = js_round(f64::from(i16::from_le_bytes(raw)) * gain).clamp(-32768.0, 32767.0);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "clamped to i16; NaN becomes 0 as in JS"
        )]
        let scaled = v as i16;
        *slot = scaled.to_le_bytes();
    }
}

/// `buckets` peak values in 0..1.
pub fn waveform_peaks(pcm: &[u8], fmt: WavFormat, buckets: usize) -> Vec<f64> {
    let n = buckets.max(1);
    let stride = frame_stride(fmt);
    let frames = pcm.len().checked_div(stride).unwrap_or(0);
    if frames == 0 {
        return vec![0.0; n];
    }
    let per = (frames / n).max(1);
    (0..n)
        .map(|b| {
            let end = frames.min(b.saturating_add(1).saturating_mul(per));
            let peak = (b.saturating_mul(per)..end)
                .map(|s| sample_at(pcm, s * stride).unsigned_abs())
                .max()
                .unwrap_or(0);
            to_fixed(f64::from(peak) / 32768.0, 4)
        })
        .collect()
}
