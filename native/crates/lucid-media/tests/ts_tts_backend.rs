// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from the WAV half of `harness/brief/tts_backend.test.ts`.
use lucid_media::tts_backend::{WavError, WavFormat, build_wav, concat_wav, parse_wav};

const FMT: WavFormat = WavFormat {
    channels: 1,
    sample_rate: 24_000,
    bits_per_sample: 16,
};

fn wav(n: usize, fill: u8) -> Vec<u8> {
    build_wav(FMT, &vec![fill; n])
}

#[test]
fn ts_tts_backend_build_wav_parse_wav_round_trips_format_data() {
    let data = [1, 2, 3, 4, 5, 6, 7, 8];
    let bytes = build_wav(FMT, &data);
    let p = parse_wav(&bytes).expect("wav");
    assert_eq!(p.fmt, FMT);
    assert_eq!(p.data, data);
}

#[test]
fn ts_tts_backend_parse_wav_rejects_a_non_wav_buffer() {
    let err = parse_wav(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]).expect_err("not a wav");
    assert_eq!(err, WavError::NotRiffWave);
    assert_eq!(err.to_string(), "not a RIFF/WAVE buffer");
}

#[test]
fn ts_tts_backend_parse_wav_tolerates_an_extra_chunk_before_data() {
    let data = [9, 9, 9, 9];
    let base = build_wav(FMT, &data);
    let mut merged = base[..36].to_vec();
    merged.extend_from_slice(b"LIST\x04\0\0\0\0\0\0\0");
    merged.extend_from_slice(&base[36..]);
    let riff = u32::try_from(merged.len() - 8).expect("small");
    merged[4..8].copy_from_slice(&riff.to_le_bytes());
    assert_eq!(parse_wav(&merged).expect("wav").data, data);
}

#[test]
fn ts_tts_backend_concat_wav_sums_sample_data_and_rebuilds_a_valid_wav() {
    let (a, b, c) = (wav(8, 1), wav(4, 2), wav(6, 3));
    let out = concat_wav(&[&a, &b, &c]).expect("concat");
    let p = parse_wav(&out).expect("wav");
    assert_eq!(p.data.len(), 18);
    assert_eq!(p.fmt, FMT);
}

#[test]
fn ts_tts_backend_concat_wav_rejects_a_format_mismatch() {
    let other = build_wav(WavFormat { channels: 2, ..FMT }, &[0; 4]);
    let a = wav(8, 1);
    let err = concat_wav(&[&a, &other]).expect_err("mismatch");
    assert_eq!(err.to_string(), "concatWav: segment format mismatch");
}

#[test]
fn ts_tts_backend_concat_wav_throws_on_empty_input() {
    let err = concat_wav(&[]).expect_err("empty");
    assert_eq!(err.to_string(), "concatWav: no segments");
}

#[test]
fn char_tts_backend_every_length_field_is_checked_against_the_buffer() {
    let good = wav(8, 1);
    // Every truncation: never a panic, and data never runs past the buffer.
    for n in 0..good.len() {
        if let Ok(p) = parse_wav(&good[..n]) {
            assert!(p.data.len() <= n.saturating_sub(44), "len {n}");
        }
    }
    // A data size far past the end clamps to what is there (streaming writers leave 0xFFFFFFFF).
    for size in [9_u32, 0x7fff_ffff, 0x8000_0000, 0xffff_fff8, u32::MAX] {
        let mut b = good.clone();
        b[40..44].copy_from_slice(&size.to_le_bytes());
        assert_eq!(parse_wav(&b).expect("wav").data, [1; 8], "size {size}");
    }
    // A huge unknown chunk ends the scan instead of wrapping back into the file.
    let mut b = good;
    b[12..16].copy_from_slice(b"JUNK");
    b[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_wav(&b), Err(WavError::MissingChunk));
}

#[test]
fn char_tts_backend_a_short_fmt_chunk_is_refused_not_zero_filled() {
    let mut declared = wav(8, 1);
    declared[16..20].copy_from_slice(&8_u32.to_le_bytes());
    assert_eq!(parse_wav(&declared), Err(WavError::TruncatedFmt));
    let cut = &wav(8, 1)[..30];
    assert_eq!(parse_wav(cut), Err(WavError::TruncatedFmt));
}

#[test]
fn char_tts_backend_odd_chunks_are_word_aligned() {
    let base = build_wav(FMT, &[7, 7]);
    let mut b = base[..36].to_vec();
    b.extend_from_slice(b"LIST\x03\0\0\0abc\0");
    b.extend_from_slice(&base[36..]);
    assert_eq!(parse_wav(&b).expect("wav").data, [7, 7]);
}
