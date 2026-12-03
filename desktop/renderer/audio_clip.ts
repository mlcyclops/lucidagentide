// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/audio_clip.ts - recorded mic clips as speech-to-text uploads (shared by dictation and Talk).

import { downmixMono, encodeWavPcm16, resampleLinear, WHISPER_SAMPLE_RATE } from "./dictation.ts";

/** whisper.cpp's /inference (and OpenAI-compatible STT) decode WAV/PCM, not the WebM/Opus that MediaRecorder
 *  produces - a raw upload 400s and the mic looks "heard you, but nothing transcribed". Decode the clip with
 *  the Web Audio API (Chromium decodes its own WebM/Opus), downmix to mono, resample to 16 kHz, and re-encode
 *  as 16-bit PCM WAV. Returns null when the clip can't be decoded, so the caller falls back to the raw blob. */
export async function clipToWav16kMono(blob: Blob): Promise<Blob | null> {
  try {
    const bytes = await blob.arrayBuffer();
    // A fresh OfflineAudioContext per clip just decodes (no playback) and avoids the live-AudioContext cap.
    const decoded = await new OfflineAudioContext(1, 1, 48000).decodeAudioData(bytes);
    const channels: Float32Array[] = [];
    for (let c = 0; c < decoded.numberOfChannels; c++) channels.push(decoded.getChannelData(c));
    const pcm = resampleLinear(downmixMono(channels), decoded.sampleRate, WHISPER_SAMPLE_RATE);
    if (pcm.length === 0) return null;
    return new Blob([encodeWavPcm16(pcm, WHISPER_SAMPLE_RATE)], { type: "audio/wav" });
  } catch { return null; }
}
