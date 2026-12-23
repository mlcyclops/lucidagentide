// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the WAV helpers of `harness/brief/tts_backend.ts` (ADR-0071). The HTTP backend in that file is
//! not ported. A WAV is untrusted input: every length field is checked against the real buffer.

use std::fmt;

use serde::{Deserialize, Serialize};

/// PCM format of a WAV (TS `WavFormat`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WavFormat {
    /// Interleaved channels.
    pub channels: u16,
    /// Frames per second.
    pub sample_rate: u32,
    /// Bits per sample.
    pub bits_per_sample: u16,
}

/// A parsed WAV, borrowing its sample bytes. `Debug` shows their length, not the audio.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Wav<'a> {
    /// Format from the `fmt ` chunk.
    pub fmt: WavFormat,
    /// The `data` chunk, never longer than the buffer it came from.
    pub data: &'a [u8],
    /// Where `data` starts in that buffer.
    pub data_offset: usize,
}

impl fmt::Debug for Wav<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Wav")
            .field("fmt", &self.fmt)
            .field("bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// Why a buffer is not a usable WAV, or segments cannot be joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WavError {
    /// No `RIFF....WAVE` header.
    NotRiffWave,
    /// The `fmt ` or `data` chunk is absent.
    MissingChunk,
    /// The `fmt ` chunk is shorter than the 16 bytes PCM needs.
    TruncatedFmt,
    /// A zero frame size, or a sample rate that is zero or above `i32::MAX`: no length to report.
    NoFrameSize,
    /// [`concat_wav`] was given nothing.
    NoSegments,
    /// [`concat_wav`] segments differ in format.
    FormatMismatch,
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRiffWave => "not a RIFF/WAVE buffer",
            Self::MissingChunk => "WAV missing fmt/data chunk",
            Self::TruncatedFmt => "WAV fmt chunk is truncated",
            Self::NoFrameSize => "WAV declares an unusable sample rate or frame size",
            Self::NoSegments => "concatWav: no segments",
            Self::FormatMismatch => "concatWav: segment format mismatch",
        })
    }
}

impl std::error::Error for WavError {}

/// Parse a PCM RIFF/WAVE buffer, scanning sub-chunks so extra ones (LIST, fact) are skipped.
/// A `data` size larger than what remains is clamped to the buffer.
///
/// # Errors
/// [`WavError`] when the header, the `fmt ` chunk or the `data` chunk is missing or cut short.
pub fn parse_wav(bytes: &[u8]) -> Result<Wav<'_>, WavError> {
    let Some((head, mut rest)) = bytes.split_first_chunk::<12>() else {
        return Err(WavError::NotRiffWave);
    };
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Err(WavError::NotRiffWave);
    }
    let mut format = None;
    let mut data = None;
    while let Some((chunk, body)) = rest.split_first_chunk::<8>() {
        let [a, b, c, d, s0, s1, s2, s3] = *chunk;
        // A size beyond usize (16-bit targets only) is as good as "the rest".
        let size = usize::try_from(u32::from_le_bytes([s0, s1, s2, s3])).unwrap_or(usize::MAX);
        match &[a, b, c, d] {
            b"fmt " => {
                let fields = body
                    .first_chunk::<16>()
                    .filter(|_| size >= 16)
                    .ok_or(WavError::TruncatedFmt)?;
                format = Some(WavFormat {
                    channels: u16::from_le_bytes([fields[2], fields[3]]),
                    sample_rate: u32::from_le_bytes([fields[4], fields[5], fields[6], fields[7]]),
                    bits_per_sample: u16::from_le_bytes([fields[14], fields[15]]),
                });
            }
            b"data" => data = Some((&body[..size.min(body.len())], bytes.len() - body.len())),
            _ => {}
        }
        // Chunks are word aligned. A size past the end stops the scan.
        rest = body.get(size.saturating_add(size & 1)..).unwrap_or(&[]);
    }
    match (format, data) {
        (Some(fmt), Some((data, data_offset))) => Ok(Wav {
            fmt,
            data,
            data_offset,
        }),
        _ => Err(WavError::MissingChunk),
    }
}

/// Build a canonical 44-byte-header PCM WAV.
pub fn build_wav(fmt: WavFormat, data: &[u8]) -> Vec<u8> {
    let block_align = (u32::from(fmt.channels) * u32::from(fmt.bits_per_sample)) >> 3;
    // `DataView.setUint32` / `setUint16` keep the low bits.
    let byte_rate = fmt.sample_rate.wrapping_mul(block_align);
    let [a0, a1, _, _] = block_align.to_le_bytes();
    // Callers cap audio far below 4 GiB; saturate rather than wrap if one ever does not.
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&len.saturating_add(36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&fmt.channels.to_le_bytes());
    out.extend_from_slice(&fmt.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&[a0, a1]);
    out.extend_from_slice(&fmt.bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// Join WAV segments of one format into a single WAV.
///
/// # Errors
/// [`WavError`] for no segments, an unreadable segment or differing formats.
pub fn concat_wav(segments: &[&[u8]]) -> Result<Vec<u8>, WavError> {
    let parsed = segments
        .iter()
        .map(|s| parse_wav(s))
        .collect::<Result<Vec<_>, _>>()?;
    let fmt = parsed.first().ok_or(WavError::NoSegments)?.fmt;
    if parsed.iter().any(|p| p.fmt != fmt) {
        return Err(WavError::FormatMismatch);
    }
    let merged: Vec<u8> = parsed.iter().flat_map(|p| p.data).copied().collect();
    Ok(build_wav(fmt, &merged))
}
