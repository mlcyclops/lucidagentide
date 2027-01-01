// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_editor (see tests/differential.rs).
import { buildWav, type WavFormat } from "../../../../../harness/brief/tts_backend.ts";
import type { WhistleWord } from "../../../../../harness/voice/whistle.ts";
import { addTrack, foldLibrary, libraryAudioDir, libraryLedger, type AddTrackInput } from "../../../../../desktop/creator_library.ts";
import { decodeTimelineDoc, measureEditorAlignment, openEditor, saveEdit, type EditorIo } from "../../../../../desktop/creator_editor.ts";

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

/** A 100 Hz WAV of four tone bursts, small enough to commit. */
function wav(fmt: WavFormat, bursts: number): Uint8Array {
  const per = Math.round(fmt.sampleRate * 0.35) * fmt.channels;
  const out = new Uint8Array(per * bursts * (fmt.bitsPerSample >> 3));
  const view = new DataView(out.buffer);
  for (let i = 0; i < per * bursts; i++) {
    const loud = i % per < per * 0.55;
    view.setInt16(i * (fmt.bitsPerSample >> 3), loud ? (i % 2 ? 9000 : -9000) + (i % 31) : 0, true);
  }
  return buildWav(fmt, out);
}

export default async function cases(): Promise<Record<string, unknown[]>> {
  const mono: WavFormat = { channels: 1, sampleRate: 100, bitsPerSample: 16 };
  const seedsAt = (mono: WavFormat): { name: string; bytes: string; input: Omit<AddTrackInput, "sourcePath"> }[] => [
    { name: "vox.wav", bytes: hex(wav(mono, 4)), input: { title: "Vox", tags: ["a", "B"], lyrics: "  one two  three four " } },
    { name: "take2.wav", bytes: hex(wav(mono, 2)), input: { title: "Take 2", origin: "suno" } },
    { name: "wide.wav", bytes: hex(wav({ ...mono, channels: 2 }, 1)), input: { title: "Wide" } },
    { name: "song.mp3", bytes: hex(new TextEncoder().encode("ID3")), input: { title: "Song" } },
    { name: "deep.wav", bytes: hex(wav({ ...mono, bitsPerSample: 24 }, 1)), input: { title: "Deep" } },
    { name: "junk.wav", bytes: hex(new TextEncoder().encode("junk")), input: { title: "Junk" } },
    { name: "empty.wav", bytes: hex(buildWav(mono, new Uint8Array(0))), input: { title: "Empty" } },
  ];
  const seeds = seedsAt(mono);
  // Rust measures nothing under 4 kHz, so the measurement cases have their own files.
  const measureSeeds = seedsAt({ ...mono, sampleRate: 4000 });
  const seeded = (list = seeds) => {
    const io = fakeIo();
    for (const s of list) {
      io.files.set("/in/" + s.name, new Uint8Array(Buffer.from(s.bytes, "hex")));
      addTrack(io, BASE, { ...s.input, sourcePath: "/in/" + s.name });
    }
    return io;
  };

  const opens = [
    { trackId: "trk1" }, { trackId: " trk1 ", text: "ünïcode Ｗords 🎵 here!", buckets: 41.5 }, { trackId: "trk2", buckets: 0 },
    { trackId: "trk2", text: "   " }, { trackId: "trk3", text: "a b" }, { trackId: "trk4" }, { trackId: "trk5" }, { trackId: "trk6" },
    { trackId: "trk7", text: "nothing here" }, { trackId: "nope" }, { trackId: "" },
  ].map((input) => ({ in: input, out: openEditor(seeded(), BASE, input) }));

  const HEARD: WhistleWord[] = [
    { word: "One", startMs: 0, endMs: 200, probability: 0.95 }, { word: "free", startMs: 350, endMs: 550, probability: 0.9 },
    { word: "three,", startMs: 700, endMs: 900, probability: 0.85 }, { word: "four.", startMs: 1050, endMs: 1250, probability: 0.8 },
  ];
  const measure: unknown[] = [];
  for (const input of [
    { trackId: "trk1" }, { trackId: "trk1", text: "One ONE \"one\" two... ﬁne ½ İstanbul ΣΟΦΟΣ -- !!", language: "de" },
    { trackId: "trk3", text: "one four", language: "" }, { trackId: "trk2" }, { trackId: "trk4", text: "x" },
  ]) {
    let call: unknown = null;
    const out = await measureEditorAlignment(seeded(measureSeeds), BASE, input, {
      modelSha256: "abc",
      async transcribe(pcm, opts) {
        call = { samples: pcm.length, keywords: opts?.keywords, language: opts?.language ?? null };
        return { text: "heard", language: "en", ttftMs: 1, decodeTps: 1, words: HEARD, windows: 2 };
      },
    });
    measure.push({ in: { input, words: HEARD }, out: { result: out, call } });
  }

  const base = openEditor(seeded(), BASE, { trackId: "trk1" }).session!.doc;
  const clip = base.clips[0]!;
  const saves = [
    { trackId: "trk1", doc: base, title: "  Edit  ", prompt: "  keep me  " },
    { trackId: "trk1", doc: base, title: "🎵".repeat(150), prompt: "   " },
    { trackId: "trk2", doc: { ...base, clips: [{ ...clip, endMs: 300, gain: 1.7 }, { ...clip, id: "c2", startMs: 300, endMs: 800, sourceId: "trk2", srcStartMs: 90, gain: 0.33 }, { ...clip, id: "c3", startMs: 800, endMs: 900, sourceId: "silence" }] }, title: "Mixed" },
    { trackId: "trk1", doc: { ...base, clips: [{ ...clip, sourceId: "trk3" }] }, title: "Wide" },
    { trackId: "trk1", doc: { ...base, clips: [{ ...clip, sourceId: "trk4" }] }, title: "Mp3" },
    { trackId: "trk1", doc: { ...base, clips: [{ ...clip, sourceId: "trk5" }] }, title: "Deep" },
    { trackId: "trk1", doc: { ...base, clips: [{ ...clip, sourceId: "trk6" }] }, title: "Junk" },
    { trackId: "trk1", doc: { ...base, clips: [{ ...clip, sourceId: "ghost" }] }, title: "Ghost" },
    { trackId: "trk1", doc: { ...base, clips: [{ ...clip, startMs: 5 }] }, title: "Gap" },
    { trackId: "", doc: base, title: "x" },
    { trackId: "trk1", doc: base, title: "  " },
  ].map((input) => {
    const io = seeded();
    const result = saveEdit(io, BASE, input);
    const track = foldLibrary(io.readText(libraryLedger(BASE))).find((t) => t.id === result.trackId);
    const file = track ? hex(io.files.get(libraryAudioDir(BASE) + "/" + track.file)!) : null;
    return { in: input, out: { result, track: track ?? null, file } };
  });

  const item = { id: "item-1", text: "a", startMs: 0, endMs: 1.5, confidence: 0.5, source: "derived", locked: false };
  const good = { sampleRate: 100, channels: 1, bitsPerSample: 16, items: [item], clips: [{ ...clip, parentClipId: "p", prompt: "why" }] };
  const raws: unknown[] = [
    good, null, 7, "x", [], {}, { ...good, sampleRate: "100" }, { ...good, channels: null }, { ...good, items: {} }, { ...good, clips: undefined },
    { ...good, extra: 1, items: [{ ...item, more: 2 }] },
    { ...good, items: [{ ...item, id: "" }] }, { ...good, items: [{ ...item, text: "" }] }, { ...good, items: [{ ...item, text: "x".repeat(399) + "é".repeat(9) }] },
    { ...good, items: [{ ...item, id: "i".repeat(130) }] }, { ...good, items: [{ ...item, locked: 1 }] }, { ...good, items: [{ ...item, source: "guess" }] },
    { ...good, items: [item, { ...item, startMs: "0" }] }, { ...good, items: [null] }, { ...good, clips: [{ ...clip, sourceId: "" }] },
    { ...good, clips: [{ ...clip, parentClipId: "", prompt: 4 }] }, { ...good, clips: [{ ...clip, gain: null }] }, { ...good, clips: [[]] },
    { ...good, alignedBy: { provider: "w".repeat(70), modelSha256: "a".repeat(64) } }, { ...good, alignedBy: { provider: "", modelSha256: "a".repeat(64) } },
    { ...good, alignedBy: { provider: "w", modelSha256: "A".repeat(64) } }, { ...good, alignedBy: { provider: "w", modelSha256: "a".repeat(63) } },
    { ...good, alignedBy: null }, { ...good, alignedBy: [] },
  ];

  return {
    seeds,
    measureSeeds,
    openEditor: opens,
    measureEditorAlignment: measure,
    saveEdit: saves,
    decodeTimelineDoc: raws.map((raw) => ({ in: raw ?? null, out: decodeTimelineDoc(raw) })),
  };
}
