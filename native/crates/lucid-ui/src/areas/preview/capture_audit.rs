// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Capture frames" judging: a pure port of `desktop/renderer/capture_driver.ts` and the parts of
//! `harness/creator/frame_capture.ts` it uses.
//!
//! The transport and the image decoder belong to the caller. With a baseline it first sends
//! `command(&probe_plan(&plan))` and hands the reply to [`noise_floor`]; then it sends `command(&plan)` and
//! hands that reply to [`judge`]. The page's reply is untrusted and is shape-checked before anything reads
//! it.

use serde_json::{Value, json};

/// Frames per second of the capture plan.
pub(super) const FPS: u32 = 30;
/// Length of the capture plan.
const DURATION_MS: u32 = 2000;
/// The most frames one pass may carry; equals the bridge's `CAP_MAX_FRAMES`.
const MAX_CAPTURE_PASS: usize = 64;
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_PASS_BYTES: usize = 64 * 1024 * 1024;
/// Headroom over the measured cell delta before it becomes a tolerance.
const TOLERANCE_MARGIN: u8 = 1;
/// Points across the plan the noise floor is sampled at.
const FLOOR_SAMPLE_POINTS: usize = 3;
/// "Longer than 2 identical frames".
const STUCK_RUN_MIN: usize = 3;
const SIGNATURE_COLS: u32 = 32;
const SIGNATURE_ROWS: u32 = 18;
const INVALID: &str = "invalid:";

/// One planned capture: render at exactly `t_ms`, then read it back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    pub(super) index: u32,
    pub(super) t_ms: u64,
}

/// The capture timeline. Every time derives from the index, never from an accumulator.
pub(super) fn plan() -> Vec<Frame> {
    (0..DURATION_MS * FPS / 1000)
        .map(|index| Frame {
            index,
            t_ms: u64::from((index * 1000 + FPS / 2) / FPS),
        })
        .collect()
}

/// The capture command sent to the previewed document.
pub(super) fn command(plan: &[Frame]) -> Value {
    let frames: Vec<Value> = plan
        .iter()
        .map(|f| json!({"index": f.index, "tMs": f.t_ms}))
        .collect();
    json!({"capture": true, "plan": frames})
}

/// First, middle and last time of the plan, each asked for twice.
pub(super) fn probe_plan(plan: &[Frame]) -> Vec<Frame> {
    let mut picks: Vec<u64> = Vec::with_capacity(FLOOR_SAMPLE_POINTS);
    let last = plan.len().saturating_sub(1);
    for i in 0..FLOOR_SAMPLE_POINTS {
        if let Some(at) = plan.get((i * last) / (FLOOR_SAMPLE_POINTS - 1))
            && !picks.contains(&at.t_ms)
        {
            picks.push(at.t_ms);
        }
    }
    (0u32..)
        .step_by(2)
        .zip(picks)
        .flat_map(|(index, t_ms)| {
            [
                Frame { index, t_ms },
                Frame {
                    index: index + 1,
                    t_ms,
                },
            ]
        })
        .collect()
}

/// One decoded frame.
pub(super) struct Image {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rgba: Vec<u8>,
}

/// Decodes an image data URL to RGBA; `None` means undecodable.
pub(super) type Decode<'a> = &'a dyn Fn(&str) -> Option<Image>;

struct Wire<'a> {
    index: f64,
    t_ms: f64,
    data_url: &'a str,
}

struct Reply<'a> {
    driven: bool,
    width: f64,
    height: f64,
    frames: Vec<Wire<'a>>,
}

/// Shape gate for the bridge's reply: anything not exactly this shape is refused whole.
fn parse_reply(v: &Value) -> Option<Reply<'_>> {
    let frames = v
        .get("frames")?
        .as_array()?
        .iter()
        .map(|f| {
            Some(Wire {
                index: f.get("index")?.as_f64()?,
                t_ms: f.get("tMs")?.as_f64()?,
                data_url: f.get("dataUrl")?.as_str()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Reply {
        driven: v.get("driven")?.as_bool()?,
        width: v.get("width")?.as_f64()?,
        height: v.get("height")?.as_f64()?,
        frames,
    })
}

/// A number from the page, printed the way JavaScript prints it.
fn js_number(n: f64) -> String {
    if n == 0.0 {
        return "0".to_owned();
    }
    if (1e-6..1e21).contains(&n.abs()) {
        return n.to_string();
    }
    let s = format!("{n:e}");
    if s.contains("e-") {
        s
    } else {
        s.replace('e', "e+")
    }
}

/// What two renders of the same time proved about this platform's readback.
pub(super) struct NoiseFloor {
    byte_stable: bool,
    changed_pixels: u64,
    max_cell_delta: u8,
    reason: String,
}

/// Judge the reply to the probe command. `plan` is the capture plan, not the probe. `None` means the floor
/// could not be measured, which is never treated as stable.
pub(super) fn noise_floor(plan: &[Frame], reply: &Value, decode: Decode<'_>) -> Option<NoiseFloor> {
    let probe = probe_plan(plan);
    let raw = parse_reply(reply)?;
    // The same byte caps as the pass itself, before anything is decoded.
    if raw.frames.len() != probe.len() || over_caps(&raw.frames) {
        return None;
    }
    let times = probe.len() / 2;
    let mut byte_stable = true;
    let mut worst_pixels = 0u64;
    let mut worst_channel = 0u8;
    let mut worst_cell = 0u8;
    let mut worst_at = None;
    for [first, second] in raw.frames.as_chunks::<2>().0 {
        let a = decode(first.data_url)?;
        let b = decode(second.data_url)?;
        // Exact comparison over the shared bytes; a length mismatch is never equal.
        let mut changed = 0u64;
        let mut last_pixel = None;
        for (i, (x, y)) in a.rgba.iter().zip(&b.rgba).enumerate() {
            let delta = x.abs_diff(*y);
            worst_channel = worst_channel.max(delta);
            if delta != 0 && last_pixel != Some(i / 4) {
                changed += 1;
                last_pixel = Some(i / 4);
            }
        }
        if changed != 0 || a.rgba.len() != b.rgba.len() {
            byte_stable = false;
        }
        worst_pixels = worst_pixels.max(changed);
        let cells = compare_signatures(&signature(&a), &signature(&b), 0).max_cell_delta;
        if cells > worst_cell {
            worst_cell = cells;
            worst_at = Some(first.t_ms);
        }
    }
    Some(if byte_stable {
        NoiseFloor {
            byte_stable,
            changed_pixels: 0,
            max_cell_delta: worst_cell,
            reason: format!(
                "{times} time(s) across the plan each rendered twice and came back byte-identical, so an exact compare is meaningful here"
            ),
        }
    } else {
        let at = worst_at.map_or_else(
            || probe.first().map_or(0, |f| f.t_ms).to_string(),
            js_number,
        );
        NoiseFloor {
            byte_stable,
            changed_pixels: worst_pixels,
            max_cell_delta: worst_cell,
            reason: format!(
                "rendering the SAME time twice differs here: worst case {worst_pixels} pixel(s) and {worst_channel} per channel across {times} sampled time(s), but only {worst_cell} per signature cell (worst at {at}ms), so this platform needs a coarse compare rather than a byte compare"
            ),
        }
    })
}

/// What an accepted capture stores for later regression compares.
#[derive(Clone, Debug)]
pub(super) struct Baseline {
    pub(super) fingerprints: Vec<String>,
    pub(super) signatures: Vec<Vec<u8>>,
}

/// Which comparison ran against the baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Method {
    Exact,
    Signature,
}

/// One judged capture pass.
#[derive(Clone, Debug)]
pub(super) struct Verdict {
    pub(super) ok: bool,
    pub(super) error: String,
    /// True when the scene rendered at LUCID's times; false means it was sampled on its own clock.
    pub(super) driven: bool,
    pub(super) width: u64,
    pub(super) height: u64,
    pub(super) frames: usize,
    pub(super) method: Option<Method>,
    /// From the noise floor; 0 without one.
    pub(super) changed_pixels: u64,
    pub(super) inconclusive: bool,
    pub(super) note: String,
    /// The new baseline, only when `ok && driven` and none was given.
    pub(super) earns: Option<Baseline>,
}

/// `said` cut to 300 characters, control characters as spaces.
fn plain(said: &str) -> String {
    said.chars()
        .take(300)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the page's own yes or no, handed on"
)]
fn refuse(error: String, driven: bool) -> Verdict {
    Verdict {
        ok: false,
        note: error.clone(),
        error,
        driven,
        width: 0,
        height: 0,
        frames: 0,
        method: None,
        changed_pixels: 0,
        inconclusive: false,
        earns: None,
    }
}

/// The base64 payload of a strict image data URL, or `None`.
fn image_payload(data_url: &str) -> Option<&str> {
    let url =
        data_url.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    let (head, payload) = url.split_once(',')?;
    let known = ["png", "jpeg", "jpg", "webp", "gif"]
        .iter()
        .any(|kind| head.eq_ignore_ascii_case(&format!("data:image/{kind};base64")));
    let clean = !payload.is_empty()
        && payload
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    (known && clean).then_some(payload)
}

/// Approximate decoded size of a base64 payload.
fn base64_bytes(b64: &str) -> usize {
    let pad = if b64.ends_with("==") {
        2
    } else {
        usize::from(b64.ends_with('='))
    };
    (b64.len() * 3 / 4).saturating_sub(pad)
}

fn rgba_len(width: u32, height: u32) -> u64 {
    (u64::from(width) * u64::from(height)).saturating_mul(4)
}

fn fits(image: &Image) -> bool {
    u64::try_from(image.rgba.len()).is_ok_and(|len| len == rgba_len(image.width, image.height))
}

/// 64-bit FNV-1a over the dimensions and the pixels. A regression mark, not cryptography.
fn fingerprint(image: &Image) -> String {
    let Image {
        width,
        height,
        ref rgba,
    } = *image;
    if width == 0 || height == 0 || !fits(image) {
        return format!("{INVALID}{}!={}", rgba.len(), rgba_len(width, height));
    }
    let hash = width
        .to_le_bytes()
        .iter()
        .chain(&height.to_le_bytes())
        .chain(rgba)
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &byte| {
            (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{width}x{height}:{}:{hash:016x}", rgba.len())
}

/// Coarse luminance signature: 32x18 cell means. Empty when the buffer does not match its dimensions.
fn signature(image: &Image) -> Vec<u8> {
    let Image {
        width,
        height,
        ref rgba,
    } = *image;
    if width == 0 || height == 0 || !fits(image) {
        return Vec::new();
    }
    let (w, h) = (u64::from(width), u64::from(height));
    let span = |cell: u32, size: u64, cells: u32| {
        let from = u64::from(cell) * size / u64::from(cells);
        let to = (u64::from(cell + 1) * size / u64::from(cells)).max(from + 1);
        from..to.min(size)
    };
    let mut out = Vec::new();
    for cy in 0..SIGNATURE_ROWS {
        for cx in 0..SIGNATURE_COLS {
            let mut sum = 0.0_f64;
            let mut n = 0.0_f64;
            for y in span(cy, h, SIGNATURE_ROWS) {
                for x in span(cx, w, SIGNATURE_COLS) {
                    let pixel = usize::try_from((y * w + x) * 4)
                        .ok()
                        .and_then(|o| rgba.get(o..o + 4));
                    if let Some(&[r, g, b, a]) = pixel {
                        let alpha = f64::from(a) / 255.0;
                        sum += (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b))
                            * alpha;
                        n += 1.0;
                    }
                }
            }
            let mean = if n == 0.0 { 0.0 } else { (sum / n).round() };
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a rounded mean of bytes lies in 0..=255"
            )]
            out.push(mean as u8);
        }
    }
    out
}

struct SignatureDiff {
    equal: bool,
    max_cell_delta: u8,
    reason: String,
}

fn compare_signatures(a: &[u8], b: &[u8], tolerance: u16) -> SignatureDiff {
    let unusable = |reason: String| SignatureDiff {
        equal: false,
        max_cell_delta: 0,
        reason,
    };
    if a.is_empty() || b.is_empty() {
        return unusable(
            "one of these frames produced no signature, so they cannot be compared".to_owned(),
        );
    }
    if a.len() != b.len() {
        return unusable(format!(
            "signature lengths differ ({} vs {})",
            a.len(),
            b.len()
        ));
    }
    let tolerance = tolerance.min(255);
    let mut changed = 0usize;
    let mut max = 0u8;
    let mut first = None;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let delta = x.abs_diff(*y);
        max = max.max(delta);
        if u16::from(delta) > tolerance {
            changed += 1;
            first.get_or_insert(i);
        }
    }
    let reason = match first {
        None => format!(
            "every cell is within the measured tolerance of {tolerance} (largest delta seen: {max})"
        ),
        Some(cell) => format!(
            "{changed} of {} cells moved more than the measured tolerance of {tolerance}, up to {max}, first at cell {cell}",
            a.len()
        ),
    };
    SignatureDiff {
        equal: first.is_none(),
        max_cell_delta: max,
        reason,
    }
}

/// `None` when equal, else why not.
fn signature_difference(a: &[Vec<u8>], b: &[Vec<u8>], tolerance: u16) -> Option<String> {
    if a.is_empty() || b.is_empty() {
        return Some("nothing to compare: one of these captures has no frames".to_owned());
    }
    if a.len() != b.len() {
        return Some(format!(
            "these captures are different lengths ({} vs {} frames)",
            a.len(),
            b.len()
        ));
    }
    a.iter().zip(b).enumerate().find_map(|(i, (x, y))| {
        let diff = compare_signatures(x, y, tolerance);
        (!diff.equal).then(|| format!("frame {i} differs: {}", diff.reason))
    })
}

fn is_invalid(mark: &str) -> bool {
    mark.trim().is_empty() || mark.starts_with(INVALID)
}

/// A possibly hostile fingerprint for a message: control characters replaced, length capped.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    let mut units = 0;
    let mut cut = false;
    for ch in value.chars() {
        units += ch.len_utf16();
        if units > 48 {
            cut = true;
            break;
        }
        out.push(match ch {
            '\0'..='\u{1f}' | '\u{7f}' | '\u{200b}'..='\u{206f}' => '?',
            _ => ch,
        });
    }
    if cut {
        out.push_str("...");
    }
    out.push('"');
    out
}

/// `None` when two runs agree fingerprint for fingerprint, else why not. Fail-closed on empty, unusable and
/// unequal-length runs.
fn capture_difference(a: &[String], b: &[String]) -> Option<String> {
    if a.is_empty() && b.is_empty() {
        return Some("both runs are empty, so there is nothing to compare".to_owned());
    }
    for (i, (l, r)) in a.iter().zip(b).enumerate() {
        if is_invalid(l) || is_invalid(r) {
            let which = match (is_invalid(l), is_invalid(r)) {
                (true, true) => "both runs",
                (true, false) => "run A",
                _ => "run B",
            };
            return Some(format!(
                "frame {i} carries an unusable fingerprint in {which} (A {}, B {}), so these runs cannot be called equal",
                quote(l),
                quote(r)
            ));
        }
        if l != r {
            return Some(format!(
                "frame {i} differs: A {} vs B {}",
                quote(l),
                quote(r)
            ));
        }
    }
    (a.len() != b.len()).then(|| {
        format!(
            "the runs match for {} frames but their lengths differ: {} vs {}",
            a.len().min(b.len()),
            a.len(),
            b.len()
        )
    })
}

fn plan_fault(plan: &[Frame]) -> Option<String> {
    let mut previous: Option<u64> = None;
    for (i, frame) in plan.iter().enumerate() {
        if usize::try_from(frame.index) != Ok(i) {
            return Some(format!("entry {i} carries index {}", frame.index));
        }
        if let Some(prev) = previous
            && frame.t_ms <= prev
        {
            return Some(format!(
                "entry {i} at {}ms does not advance past entry {} at {prev}ms",
                frame.t_ms,
                i - 1
            ));
        }
        previous = Some(frame.t_ms);
    }
    None
}

/// Structural audit of the fingerprint list: `(ok, verdict sentence)`.
fn audit(plan: &[Frame], marks: &[String]) -> (bool, String) {
    let planned = plan.len();
    let got = marks.len();
    let invalid: Vec<usize> = (0..got)
        .filter(|&i| marks.get(i).is_some_and(|m| is_invalid(m)))
        .collect();

    // An invalid entry breaks a run rather than joining it.
    let mut stuck: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    for run in marks.chunk_by(|a, b| a == b) {
        if run.len() >= STUCK_RUN_MIN && run.first().is_some_and(|m| !is_invalid(m)) {
            stuck.push((from, from + run.len() - 1));
        }
        from += run.len();
    }

    let mut parts: Vec<String> = Vec::new();
    if planned == 0 {
        parts.push("the plan has no frames, so nothing was captured".to_owned());
    }
    if let Some(fault) = plan_fault(plan) {
        parts.push(format!(
            "the plan is not a contiguous ascending capture plan: {fault}"
        ));
    }
    if planned > got {
        parts.push(format!(
            "{} of {planned} planned frames have no fingerprint",
            planned - got
        ));
    }
    if got > planned {
        parts.push(format!(
            "{got} fingerprints arrived for {planned} planned frames, so the list is misaligned by {}",
            got - planned
        ));
    }
    if !invalid.is_empty() {
        let shown: Vec<String> = invalid.iter().take(8).map(ToString::to_string).collect();
        let mut list = shown.join(", ");
        if invalid.len() > 8 {
            list = format!("{list}, and {} more", invalid.len() - 8);
        }
        parts.push(format!(
            "{} frames could not be fingerprinted ({list})",
            invalid.len()
        ));
    }
    if !stuck.is_empty() {
        let frames: usize = stuck.iter().map(|(a, b)| b - a + 1).sum();
        let runs: Vec<String> = stuck
            .iter()
            .map(|(a, b)| format!("frames {a}-{b}"))
            .collect();
        parts.push(format!(
            "{frames} of {got} captured frames repeat in {} run{} ({}), which reads either as a genuinely static scene or as a scene animating off the wall clock instead of the supplied tMs, and this capture cannot tell those two apart",
            stuck.len(),
            if stuck.len() == 1 { "" } else { "s" },
            runs.join(", ")
        ));
    }
    if parts.is_empty() {
        (
            true,
            format!(
                "all {planned} planned frames were fingerprinted, every fingerprint is well formed, and no {STUCK_RUN_MIN} consecutive frames repeat"
            ),
        )
    } else {
        (false, parts.join("; "))
    }
}

/// A reply dimension as a whole number.
fn dimension(n: f64) -> u64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "saturating: a negative size from the page reads as 0"
    )]
    let whole = n as u64;
    whole
}

/// A frame or the whole reply is over the byte caps.
fn over_caps(frames: &[Wire<'_>]) -> bool {
    let size = |f: &Wire<'_>| f.data_url.len() / 4 * 3;
    frames.iter().any(|f| size(f) > MAX_FRAME_BYTES)
        || frames.iter().map(size).sum::<usize>() > MAX_PASS_BYTES
}

/// Fingerprint and signature of every frame, within the byte caps; else the refusal text.
fn read_frames(frames: &[Wire<'_>], decode: Decode<'_>) -> Result<Baseline, String> {
    let mut total = 0usize;
    let mut fingerprints = Vec::new();
    let mut signatures = Vec::new();
    for frame in frames {
        let index = || js_number(frame.index);
        let Some(payload) = image_payload(frame.data_url) else {
            return Err(format!(
                "Frame {} came back as something other than an image data URL, so the whole pass was refused.",
                index()
            ));
        };
        let bytes = base64_bytes(payload);
        total = total.saturating_add(bytes);
        if bytes > MAX_FRAME_BYTES {
            return Err(format!(
                "Frame {} is {bytes} bytes, over the {MAX_FRAME_BYTES}-byte per-frame limit.",
                index()
            ));
        }
        if total > MAX_PASS_BYTES {
            return Err(format!(
                "This pass exceeded the {MAX_PASS_BYTES}-byte total limit at frame {}.",
                index()
            ));
        }
        let Some(image) = decode(frame.data_url).filter(fits) else {
            return Err(format!(
                "Frame {} would not decode to pixels, so the whole pass was refused.",
                index()
            ));
        };
        fingerprints.push(fingerprint(&image));
        signatures.push(signature(&image));
    }
    Ok(Baseline {
        fingerprints,
        signatures,
    })
}

/// Judge the reply to the capture command. One bad frame refuses the whole pass.
pub(super) fn judge(
    plan: &[Frame],
    reply: &Value,
    floor: Option<&NoiseFloor>,
    baseline: Option<&Baseline>,
    decode: Decode<'_>,
) -> Verdict {
    if plan.is_empty() {
        return refuse(
            "A capture needs a frame plan, and this one is empty.".to_owned(),
            false,
        );
    }
    if plan.len() > MAX_CAPTURE_PASS {
        return refuse(
            format!(
                "That plan is {} frames, over the {MAX_CAPTURE_PASS}-frame limit for one capture pass. Shorten the duration or lower the frame rate.",
                plan.len()
            ),
            false,
        );
    }
    if let Some(said) = reply.get("error").and_then(Value::as_str)
        && !said.is_empty()
    {
        // The page wrote it: one line, and not without end.
        return refuse(plain(said), false);
    }
    let Some(raw) = parse_reply(reply) else {
        return refuse(
            "The preview answered with a capture this build cannot read, so nothing was judged."
                .to_owned(),
            false,
        );
    };

    let read = match read_frames(&raw.frames, decode) {
        Ok(read) => read,
        Err(error) => return refuse(error, raw.driven),
    };

    let (report_ok, report) = audit(plan, &read.fingerprints);

    // The measurement decides which compare runs. Exact only when the platform proved it repeats a render;
    // otherwise coarse, at the measured jitter. With no measurement the baseline stays unjudged.
    let wanted = baseline.filter(|b| !b.fingerprints.is_empty() || !b.signatures.is_empty());
    let mut method = None;
    let mut difference = None;
    if let (Some(base), Some(floor)) = (wanted, floor) {
        if floor.byte_stable && !base.fingerprints.is_empty() {
            method = Some(Method::Exact);
            difference = capture_difference(&base.fingerprints, &read.fingerprints);
        } else if !base.signatures.is_empty() {
            method = Some(Method::Signature);
            let tolerance = u16::from(floor.max_cell_delta) + u16::from(TOLERANCE_MARGIN);
            difference = signature_difference(&base.signatures, &read.signatures, tolerance);
        }
    }
    let inconclusive = wanted.is_some() && method.is_none();

    let how = if raw.driven {
        "This scene was driven at LUCID's own times, so an identical second pass is a real reproducibility result."
    } else {
        "This page exposed no window.lucidRenderAt, so it was SAMPLED on its own clock: repeats and differences here are the page's timing, not evidence about determinism. Add the hook to make this capture reproducible."
    };
    let by_what = if method == Some(Method::Signature) {
        let tolerance =
            u16::from(floor.map_or(0, |f| f.max_cell_delta)) + u16::from(TOLERANCE_MARGIN);
        format!(
            " Compared by {SIGNATURE_COLS}x{SIGNATURE_ROWS} luminance signature at a tolerance of {tolerance} measured from this platform's own readback jitter, because it does not repeat a byte-identical render."
        )
    } else {
        String::new()
    };
    let regression_note = match (&difference, method) {
        (Some(reason), _) => format!(" It DIFFERS from the stored baseline: {reason}{by_what}"),
        (None, Some(_)) => format!(" It matches the stored baseline.{by_what}"),
        (None, None) if inconclusive => format!(
            " No baseline verdict was drawn: {}, and no signature baseline was stored to fall back on.",
            floor.map_or(
                "this platform's readback stability could not be measured",
                |f| f.reason.as_str()
            )
        ),
        (None, None) => String::new(),
    };

    let ok = report_ok && difference.is_none();
    let note = format!("{how} {report}{regression_note}");
    let error = if !report_ok {
        report
    } else if difference.is_some() {
        "This capture differs from its baseline.".to_owned()
    } else {
        String::new()
    };
    Verdict {
        ok,
        error,
        driven: raw.driven,
        width: dimension(raw.width),
        height: dimension(raw.height),
        frames: read.fingerprints.len(),
        method,
        changed_pixels: floor.map_or(0, |f| f.changed_pixels),
        inconclusive,
        note,
        earns: (ok && raw.driven && baseline.is_none()).then_some(read),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 64;
    const H: u32 = 36;

    fn image(width: u32, height: u32, seed: u64) -> Image {
        let rgba = (0..u64::from(width * height * 4))
            .map(|i| {
                let v = i * 7 + seed * 13 + if i % 4 == 3 { 255 } else { 0 };
                v.to_le_bytes()[0]
            })
            .collect();
        Image {
            width,
            height,
            rgba,
        }
    }

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    fn unbase64(text: &str) -> Vec<u8> {
        let (mut acc, mut bits, mut out) = (0u32, 0, Vec::new());
        for c in text.bytes().take_while(|&c| c != b'=') {
            let v = ALPHABET.iter().position(|&a| a == c).unwrap();
            acc = ((acc << 6) | u32::try_from(v).unwrap()) & 0xffff;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits).to_le_bytes()[0]);
            }
        }
        out
    }

    fn encode(seed: u8, jitter: u8) -> String {
        let n = (u32::from(seed) << 16) | (u32::from(jitter) << 8);
        let chars: String = [18, 12, 6]
            .iter()
            .map(|s| char::from(ALPHABET[usize::try_from((n >> s) & 63).unwrap()]))
            .collect();
        format!("data:image/png;base64,{chars}=")
    }

    fn decode(url: &str) -> Option<Image> {
        let bytes = unbase64(url.split_once(',')?.1);
        let [seed, jitter] = bytes[..] else {
            return None;
        };
        let mut img = image(W, H, u64::from(seed));
        for i in 0..usize::from(jitter) {
            img.rgba[i * 4] ^= 64;
        }
        Some(img)
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../../../../fixtures/preview/capture.json")).unwrap()
    }

    fn seed_for(t_ms: u64) -> u8 {
        u8::try_from((t_ms + 16) / 33 + 1).unwrap()
    }

    #[test]
    fn plan_and_images_match_the_fixture() {
        let fx = fixture();
        assert_eq!(command(&plan())["plan"], fx["plan"]);
        for case in fx["images"].as_array().unwrap() {
            let n = |key: &str| case[key].as_u64().unwrap();
            let img = image(
                u32::try_from(n("w")).unwrap(),
                u32::try_from(n("h")).unwrap(),
                n("seed"),
            );
            assert_eq!(fingerprint(&img), case["fingerprint"].as_str().unwrap());
            assert_eq!(
                signature(&img),
                unbase64(case["signature"].as_str().unwrap())
            );
        }
    }

    #[test]
    fn runs_match_the_fixture() {
        let plan = &plan()[..6];
        for run in fixture()["runs"].as_array().unwrap() {
            let name = run["name"].as_str().unwrap();
            let driven = run["driven"].as_bool().unwrap();
            let jitter = run["jitter"].as_bool().unwrap();
            let same = run["seeds"] == "same";
            let mut calls = 0u8;
            let mut send = |plan: &[Frame]| {
                let frames: Vec<Value> = plan
                    .iter()
                    .map(|f| {
                        let j = if jitter { calls % 2 } else { 0 };
                        calls += u8::from(jitter);
                        let seed = if same { 9 } else { seed_for(f.t_ms) };
                        json!({"index": f.index, "tMs": f.t_ms, "dataUrl": encode(seed, j)})
                    })
                    .collect();
                json!({"ok": true, "driven": driven, "width": W, "height": H, "frames": frames})
            };
            let baseline = run["baseline"].as_str().map(|kind| {
                let shift = if kind == "shifted" { 40 } else { 0 };
                let images: Vec<Image> = plan
                    .iter()
                    .map(|f| decode(&encode(seed_for(f.t_ms) + shift, 0)).unwrap())
                    .collect();
                Baseline {
                    fingerprints: images.iter().map(fingerprint).collect(),
                    signatures: images.iter().map(signature).collect(),
                }
            });
            let floor = baseline
                .as_ref()
                .and_then(|_| noise_floor(plan, &send(&probe_plan(plan)), &decode));
            let v = judge(
                plan,
                &send(plan),
                floor.as_ref(),
                baseline.as_ref(),
                &decode,
            );
            let want = &run["verdict"];
            assert_eq!(v.ok, want["ok"], "{name}");
            assert_eq!(v.error, want["error"].as_str().unwrap(), "{name}");
            assert_eq!(v.driven, want["driven"], "{name}");
            assert_eq!(v.width, want["width"].as_u64().unwrap(), "{name}");
            assert_eq!(v.height, want["height"].as_u64().unwrap(), "{name}");
            assert_eq!(json!(v.frames), want["frames"], "{name}");
            assert_eq!(v.inconclusive, want["inconclusive"], "{name}");
            let method = v.method.map(|m| match m {
                Method::Exact => "exact",
                Method::Signature => "signature",
            });
            assert_eq!(method, want["method"].as_str(), "{name}");
            assert_eq!(
                v.changed_pixels,
                want["changedPixels"].as_u64().unwrap_or(0),
                "{name}"
            );
            assert_eq!(v.note, want["note"].as_str().unwrap(), "{name}");
            assert_eq!(
                v.earns.is_some(),
                v.ok && v.driven && baseline.is_none(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_pages_error_is_one_short_line() {
        let long = format!("a\nb{}", "x".repeat(5000));
        let got = plain(&long);
        assert!(got.len() == 300 && got.starts_with("a bx"), "{got}");
    }

    #[test]
    fn bad_replies_refuse() {
        let plan = plan();
        let unreadable =
            "The preview answered with a capture this build cannot read, so nothing was judged.";
        for reply in [
            Value::Null,
            json!([]),
            json!({"driven": true, "width": 1, "height": 1, "frames": [{"index": 0}]}),
        ] {
            let v = judge(&plan, &reply, None, None, &decode);
            assert_eq!((v.ok, v.error.as_str()), (false, unreadable));
            assert_eq!(v.note, unreadable);
        }
        let v = judge(&plan, &json!({"error": "no canvas"}), None, None, &decode);
        assert_eq!((v.ok, v.error.as_str()), (false, "no canvas"));
        let v = judge(
            &plan,
            &json!({"driven": true, "width": 1, "height": 1,
                "frames": [{"index": 3, "tMs": 0, "dataUrl": "data:image/svg+xml;base64,AA=="}]}),
            None,
            None,
            &decode,
        );
        assert!(v.driven);
        assert_eq!(
            v.error,
            "Frame 3 came back as something other than an image data URL, so the whole pass was refused."
        );
    }
}
