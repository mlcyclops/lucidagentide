// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_mixer (see tests/differential.rs).
import { buildWav, type WavFormat } from "../../../../../harness/brief/tts_backend.ts";
import { mixTrack, type MixGraph } from "../../../../../harness/creator/mix.ts";
import { addTrack, foldLibrary, libraryAudioDir, libraryLedger } from "../../../../../desktop/creator_library.ts";
import type { EditorIo } from "../../../../../desktop/creator_editor.ts";
import { decodeMixGraph, mixProvenance, mixerTracks, renderAndSaveMix } from "../../../../../desktop/creator_mixer.ts";

const BASE = "/data";
const hex = (b: Uint8Array) => Buffer.from(b).toString("hex");

function fakeIo(): EditorIo & { files: Map<string, Uint8Array> } {
  let seq = 0;
  let clock = 1_700_000_000_000;
  const files = new Map<string, Uint8Array>();
  const text = (p: string) => new TextDecoder().decode(files.get(p) ?? new Uint8Array());
  return {
    files,
    ensureDir: () => {},
    readText: text,
    appendLine: (p, line) => { files.set(p, new TextEncoder().encode(text(p) + line + "\n")); },
    copyIn: (src, dest) => { const b = files.get(src); if (!b) throw new Error("missing"); files.set(dest, b); return b.length; },
    readBase64: (p) => { const b = files.get(p); if (!b) throw new Error("missing"); return Buffer.from(b).toString("base64"); },
    writeBytes: (p, b) => { files.set(p, b); },
    removeFile: (p) => { files.delete(p); },
    exists: (p) => files.has(p),
    now: () => (clock += 1000),
    id: () => "trk" + ++seq,
  };
}

function wav(channels: number, sampleRate: number, bitsPerSample: number, frames: number, value: number): Uint8Array {
  const data = new Uint8Array(frames * channels * (bitsPerSample >> 3));
  const view = new DataView(data.buffer);
  if (bitsPerSample === 16) for (let i = 0; i < frames * channels; i++) view.setInt16(i * 2, value + (i % 17), true);
  const fmt: WavFormat = { channels, sampleRate, bitsPerSample };
  return buildWav(fmt, data);
}

export default function cases(): Record<string, unknown[]> {
  const seeds = [
    { name: "vox.wav", bytes: hex(wav(1, 100, 16, 100, -12000)), title: "Vox" },
    { name: "bed.wav", bytes: hex(wav(2, 100, 16, 60, -8000)), title: "Bed" },
    { name: "hot.wav", bytes: hex(wav(1, 100, 16, 100, -30000)), title: "Hot" },
    { name: "fast.wav", bytes: hex(wav(1, 200, 16, 10, 5)), title: "Fast" },
    { name: "deep.wav", bytes: hex(wav(1, 100, 24, 10, 0)), title: "Deep" },
    { name: "tri.wav", bytes: hex(wav(3, 100, 16, 10, 5)), title: "Tri" },
    { name: "junk.wav", bytes: hex(new TextEncoder().encode("junk")), title: "Junk" },
    { name: "song.mp3", bytes: hex(new TextEncoder().encode("ID3")), title: "Song" },
    { name: "empty.wav", bytes: hex(wav(2, 100, 16, 0, 0)), title: "Empty" },
  ];
  const seeded = () => {
    const io = fakeIo();
    for (const s of seeds) {
      io.files.set("/in/" + s.name, new Uint8Array(Buffer.from(s.bytes, "hex")));
      addTrack(io, BASE, { sourcePath: "/in/" + s.name, title: s.title });
    }
    return io;
  };

  const clip = (id: string, sourceId: string, startMs = 0, durationMs = 1000) => ({ id, sourceId, startMs, durationMs, srcStartMs: 0, gain: 1, fadeInMs: 0, fadeOutMs: 0 });
  const graph = (ids: string[], channels = 1, gain = 1): MixGraph => ({
    sampleRate: 100, channels, bitsPerSample: 16, masterGain: gain, buses: [],
    tracks: ids.map((id, i) => mixTrack({ id: "t" + i, label: i === 1 ? "" : "L".repeat(70), clips: [clip("c" + i, id, i * 100)] })),
  });
  const two = graph(["trk1", "trk2"]);
  const saves = [
    { graph: two, title: "  Mix  ", primaryTrackId: " trk1 ", prompt: "  warmer  " },
    { graph: graph(["trk1", "trk3"], 1), title: "Hot", primaryTrackId: "trk1" },
    { graph: graph(["trk1", "trk3"], 1), title: "Recovered", primaryTrackId: "trk1", applyHeadroom: true },
    { graph: graph(["trk1", "trk3"], 2, 0.9), title: "Recovered stereo", primaryTrackId: "trk3", applyHeadroom: true },
    { graph: graph(["silence", "trk1", "trk1"]), title: "🎵".repeat(120), primaryTrackId: "trk2", prompt: "" },
    { graph: graph(["silence"]), title: "Quiet", primaryTrackId: "trk1", applyHeadroom: true },
    ...["trk4", "trk5", "trk6", "trk7", "trk8", "trk9", "ghost"].map((id) => ({ graph: graph([id]), title: "x", primaryTrackId: "trk1" })),
    { graph: graph([]), title: "x", primaryTrackId: "trk1" },
    { graph: two, title: " ", primaryTrackId: "trk1" },
    { graph: two, title: "x", primaryTrackId: "nope" },
  ].map((input) => {
    const io = seeded();
    const result = renderAndSaveMix(io, BASE, input);
    const track = foldLibrary(io.readText(libraryLedger(BASE))).find((t) => t.id === result.trackId);
    const file = track ? hex(io.files.get(libraryAudioDir(BASE) + "/" + track.file)!) : null;
    return { in: input, out: { result, track: track ?? null, file }, provenance: mixProvenance(input.graph) };
  });

  const good = { ...two, buses: [{ id: "b", label: "", gain: 1, muted: false }] };
  const t0 = good.tracks[0]!;
  const raws: unknown[] = [
    good, null, 3, [], {}, { ...good, sampleRate: "1" }, { ...good, masterGain: undefined }, { ...good, masterGain: "1" }, { ...good, tracks: null }, { ...good, buses: {} },
    { ...good, tracks: [{ ...t0, id: "" }] }, { ...good, tracks: [{ ...t0, label: 4 }] }, { ...good, tracks: [{ ...t0, muted: 0 }] }, { ...good, tracks: [{ ...t0, clips: {} }] },
    { ...good, tracks: [{ ...t0, busId: "" }] }, { ...good, tracks: [{ ...t0, busId: "b".repeat(130), extra: 1 }] },
    { ...good, tracks: [{ ...t0, clips: [{ ...t0.clips[0], fadeInMs: null }] }] }, { ...good, tracks: [{ ...t0, clips: [7] }] },
    { ...good, tracks: [{ ...t0, envelope: [{ atMs: 2, gain: -1 }, { atMs: 1, gain: 1 }] }] }, { ...good, tracks: [{ ...t0, envelope: [null] }] },
    { ...good, buses: [{ id: "b", label: "B", gain: 1 }] }, { ...good, buses: ["b"] },
    { ...good, tracks: new Array(33).fill(t0) }, { ...good, tracks: [{ ...t0, clips: new Array(201).fill(t0.clips[0]) }] },
  ];

  return {
    seeds,
    mixerTracks: [{ in: null, out: mixerTracks(seeded(), BASE) }, { in: null, out: mixerTracks(fakeIo(), BASE) }],
    renderAndSaveMix: saves,
    decodeMixGraph: raws.map((raw) => ({ in: raw ?? null, out: decodeMixGraph(raw) })),
  };
}
