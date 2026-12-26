// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for timeline (see tests/differential.rs).
import { buildWav, type WavFormat } from "../../../../../harness/brief/tts_backend.ts";
import {
  alignFromMeasured, alignFromVendor, deleteSpan, deriveAlignment, durationOfWav, frameEnergy, lockToText, moveSpan,
  renderTimeline, replaceSpan, setItemLock, speechRuns, splitItem, tokenizeWords, trimClip, validateDoc, waveformPeaks,
  type TimelineDoc,
} from "../../../../../harness/creator/timeline.ts";

export default function cases(): Record<string, unknown[]> {
  let seed = 7;
  const rand = (n: number) => { seed = (seed * 1103515245 + 12345) % 2147483648; return Math.floor((seed / 2147483648) * n); };
  const pick = <T>(xs: readonly T[]): T => xs[rand(xs.length)]!;

  const fmt: WavFormat = { channels: 1, sampleRate: 1000, bitsPerSample: 16 };
  const hex = (bytes: ArrayLike<number>) => Buffer.from(Array.from(bytes)).toString("hex");
  const pcm = (samples: number, loud: (i: number) => boolean) => {
    const out: number[] = [];
    for (let i = 0; i < samples; i++) { const v = loud(i) ? (i * 7919) % 30000 - 15000 : (i % 3) - 1; out.push(v & 0xff, (v >> 8) & 0xff); }
    return out;
  };
  const audios = [pcm(0, () => true), pcm(90, () => true), pcm(700, (i) => i < 200 || (i > 320 && i < 520) || i > 650), pcm(400, () => false), pcm(333, (i) => i % 100 < 50)];

  const texts = [
    "", "  ", "one", "Ship it, now", "alpha beta gamma delta", "a bb ccc dddd eeeee ffffff ggggggg hhhhhhhh",
    "nbsp\u00a0split\ufeffbom\u0085nel", "emoji 🎵🎵 word", "ﬁne ＦＵＬＬ ½ Ⅻ İstanbul ΣΟΦΟΣ", "don't well-known \"quoted\" (paren) ...", "की कि क",
  ];
  const audio = audios.flatMap((data, a) => texts.filter((_, t) => (t + a) % 2 === 0).map((text) => {
    const bytes = new Uint8Array(data);
    return { in: { text, audio: a, fmt }, out: { ...deriveAlignment(text, bytes, fmt), energy: frameEnergy(bytes, fmt), runs: speechRuns(frameEnergy(bytes, fmt)) } };
  }));

  const heardWords = ["the", "The,", "quick", "thick", "brown", "fox", "fine", "full", "12", "XII", "i̇stanbul", "σοφος", "don't", "क", "?!", ""];
  const measured: unknown[] = [];
  for (let n = 0; n < 30; n++) {
    const text = Array.from({ length: rand(7) }, () => pick([...heardWords, "ﬁne", "½", "ΣΟΦΟΣ", "की", "\"Fox\"!"])).join(pick([" ", "  ", "\n"]));
    let t = 0;
    const words = Array.from({ length: rand(8) }, () => {
      const startMs = t + rand(90) - 20;
      const endMs = startMs + rand(120) - 10;
      t = endMs;
      return { word: pick(heardWords), startMs: startMs + pick([0, 0.5, 0.25]), endMs, probability: pick([0.9, 0.5, 1.5, -0.2, 1]) };
    });
    const durationMs = pick([0, 100, 600, 999.5]);
    measured.push({ in: { text, words, durationMs }, out: alignFromMeasured(text, words, durationMs, "Whistle") });
  }

  const vendor = texts.map((text) => {
    const chars = Array.from({ length: rand(text.length + 3) }, (_, i) => ({ startMs: i * 10 + pick([0, 0.5]), endMs: i * 10 + pick([0, 10, 10.5]) }));
    return { in: { text, chars }, out: { items: alignFromVendor(text, chars), tokens: tokenizeWords(text) } };
  });

  const start = (): TimelineDoc => ({
    sampleRate: 1000, channels: 1, bitsPerSample: 16,
    items: ["Ship", "it", "on", "Friday", "a🎵b", "  padded  ", "x", "y", "zed", "end"].map((text, i) => ({ id: "item-" + (i + 1), text, startMs: i * 100, endMs: i * 100 + 100, confidence: 1, source: "vendor" as const, locked: false })),
    clips: [{ id: "clip-1", startMs: 0, endMs: 600, sourceId: "take-1", srcStartMs: 0, gain: 1 }, { id: "clip-2", startMs: 600, endMs: 1000, sourceId: "take-2", srcStartMs: 30, gain: 0.5 }],
  });
  const sources = [["take-1", pcm(600, () => true)], ["take-2", pcm(200, () => true)], ["retake", pcm(120, () => true)]] as [string, number[]][];
  const supplied = new Map(sources.map(([id, data]) => [id, { fmt, data: new Uint8Array(data) }]));

  // Random edit sequences: every step records the op and what TS answered.
  const ops: unknown[] = [];
  for (let run = 0; run < 6; run++) {
    let doc = start();
    const steps: unknown[] = [];
    for (let s = 0; s < 8; s++) {
      const ids = [pick(doc.items.map((i) => i.id).concat("nope"))];
      if (rand(3) === 0) ids.push(pick(doc.items.map((i) => i.id)));
      const ms = rand(1300) - 50 + pick([0, 0.5]);
      const kind = pick(["split", "lock", "trim", "replace", "delete", "move", "move", "bind"]);
      const op = { kind, ids, ms, clip: pick(doc.clips.map((c) => c.id)), head: rand(120), tail: pick([0, 0, 40.5]), locked: rand(2) === 0 };
      const r = kind === "split" ? splitItem(doc, ids[0]!, ms)
        : kind === "lock" ? setItemLock(doc, ids[0]!, op.locked)
        : kind === "trim" ? trimClip(doc, op.clip, { headMs: op.head, tailMs: op.tail })
        : kind === "replace" ? replaceSpan(doc, ids, { sourceId: "retake", durationMs: op.head, prompt: "  again  " })
        : kind === "delete" ? deleteSpan(doc, ids)
        : kind === "move" ? moveSpan(doc, ids, ms)
        : lockToText(doc);
      // Lone surrogates (a split inside an emoji) are a documented difference; skip that step.
      if (r.ok && JSON.stringify(r.doc.items.map((i) => i.text)).includes("\\ud")) continue;
      if (r.ok) doc = r.doc;
      const render = renderTimeline(doc, supplied);
      steps.push({ op, result: r, problems: validateDoc(doc), render: render.ok ? hex(render.wav) : render.error });
    }
    ops.push({ in: start(), sources: sources.map(([id, data]) => [id, hex(data)]), steps });
  }

  const peaks = audios.flatMap((data) => [1, 3, 40, 1000].map((buckets) => ({ in: { data: hex(data), fmt, buckets }, out: waveformPeaks(new Uint8Array(data), fmt, buckets) })));
  const ties = [1024, 3072, 5120, 32767, 1].map((v) => { const data = [v & 0xff, v >> 8]; return { in: { data: hex(data), fmt, buckets: 1 }, out: waveformPeaks(new Uint8Array(data), fmt, 1) }; });
  const durations = [[1, 1000, 16, 90], [2, 44100, 16, 1001], [1, 8000, 24, 500], [3, 7, 8, 10], [1, 48000, 16, 0]].map(([channels, sampleRate, bitsPerSample, n]) => {
    const wav = [...buildWav({ channels: channels!, sampleRate: sampleRate!, bitsPerSample: bitsPerSample! }, new Uint8Array(n!))];
    return { in: hex(wav), out: durationOfWav(new Uint8Array(wav)).durationMs };
  });

  return { audios: audios.map(hex), deriveAlignment: audio, alignFromMeasured: measured, alignFromVendor: vendor, edits: ops, waveformPeaks: [...peaks, ...ties], durationOfWav: durations };
}
