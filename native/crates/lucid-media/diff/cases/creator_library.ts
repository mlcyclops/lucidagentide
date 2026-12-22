// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for creator_library: export default function cases(): Record<string, unknown[]>.
import {
  addTrack, applyPatch, extensionOf, foldLibrary, libraryAudioDir, libraryDir, libraryLedger, libraryStats, lineageOf,
  normalizeTags, removeTrack, trackAudio, updateTrack,
  type AddTrackInput, type CreatorTrack, type LibraryIo, type TrackPatch,
} from "../../../../../desktop/creator_library.ts";

const track = (over: Partial<CreatorTrack>): CreatorTrack => ({
  id: "t", title: "T", origin: "local", file: "t.wav", mime: "audio/wav", bytes: 1, createdAt: 10, updatedAt: 10,
  prompt: "p", lyrics: "l", tags: [], rating: null, review: "", parentId: null, kind: "original", ...over,
});
const line = (v: unknown): string => JSON.stringify(v);
const add = (t: CreatorTrack, at = 1): string => line({ op: "add", at, track: t });

/** Deterministic fake IO like the TS unit test's. Files are utf8 strings; sizes are JS string lengths. */
function fakeIo(files: Record<string, string>): LibraryIo & { store: Record<string, string> } {
  let seq = 0;
  let clock = 1_700_000_000_000;
  const store: Record<string, string> = { ...files };
  return {
    store,
    ensureDir: () => {},
    readText: (p) => store[p] ?? "",
    appendLine: (p, l) => { store[p] = (store[p] ?? "") + l + "\n"; },
    copyIn: (src, dest) => { if (!(src in store)) throw new Error("missing"); store[dest] = store[src]!; return store[src]!.length; },
    readBase64: (p) => Buffer.from(store[p] ?? "", "utf8").toString("base64"),
    removeFile: (p) => { delete store[p]; },
    exists: (p) => p in store,
    now: () => (clock += 1000),
    id: () => `trk${++seq}`,
  };
}

type Op =
  | { fn: "addTrack"; input: AddTrackInput }
  | { fn: "updateTrack"; id: string; patch: TrackPatch }
  | { fn: "removeTrack"; id: string }
  | { fn: "trackAudio"; id: string }
  | { fn: "deleteFile"; path: string };

/** Runs a script of IO operations against the fake IO; `out` holds each result plus the final files. */
function scenario(base: string, files: Record<string, string>, ops: Op[]): { in: unknown; out: unknown } {
  const io = fakeIo(files);
  const results: unknown[] = [];
  for (const op of ops) {
    if (op.fn === "addTrack") results.push(addTrack(io, base, op.input));
    else if (op.fn === "updateTrack") results.push(updateTrack(io, base, op.id, op.patch));
    else if (op.fn === "removeTrack") results.push(removeTrack(io, base, op.id));
    else if (op.fn === "trackAudio") results.push(trackAudio(io, base, op.id));
    else { io.removeFile(op.path); results.push(null); }
  }
  return { in: { base, files, ops }, out: { results, files: io.store } };
}

export default function cases(): Record<string, unknown[]> {
  const bases = ["/data", "/data/", "", "/", "a//b", "rel", "C:\\Lib", "/ünï/çødé", "//x//", "/a/b/c/"];

  const tagInputs: unknown[] = [
    null, "synthwave", 7, {}, [],
    ["A", "a", 7, "  b  "],
    ["Synthwave", " synthwave ", "demo"],
    ["a\t\n  b", "A  B", "a b"],
    ["x".repeat(50), "y".repeat(40)],
    Array.from({ length: 20 }, (_, i) => `t${i}`),
    ["", "   ", null, true, "ok"],
    ["ÉCOLE", "école", "İstanbul", "ΣΟΦΟΣ"],
    ["\u00a0nbsp\u00a0", "\ufeffbom\ufeff", "\u2003em\u2003space", "\u3000ideo"],
    ["🎵".repeat(25), "xx" + "🎵".repeat(20)],
    Array.from({ length: 15 }, () => "same"),
  ];

  const paths = [
    "C:\\Users\\me\\Song.FLAC", "/music/song", "", ".mp3", "a.tar.GZ", "dir.d/name", "C:\\x.y\\song", "song.",
    "/x/../../etc/evil.wav", "relative/ÜNÏ.MP3", "trailing/", "a\\b/c.Ogg", "..", "/a/.hidden.opus", "名前.m4a",
  ];

  const ledgers = [
    "",
    "not json",
    add(track({ id: "a" })),
    [add(track({ id: "a", createdAt: 5 })), add(track({ id: "b", createdAt: 9 }))].join("\n"),
    [add(track({ id: "a", tags: ["X", "x", " Y "] }))].join("\n"),
    [add(track({ id: "a" })), line({ op: "remove", at: 2, id: "a" })].join("\n"),
    [add(track({ id: "a", createdAt: 1 })), add(track({ id: "b", createdAt: 1 })), line({ op: "remove", at: 2, id: "a" }), add(track({ id: "a", createdAt: 1 }))].join("\n"),
    [add(track({ id: "a" })), line({ op: "update", at: 50, id: "a", patch: { rating: 9, review: "great", title: "  New  " } })].join("\n"),
    [add(track({ id: "a" })), line({ op: "update", id: "a", patch: { rating: 2 } })].join("\n"),
    [add(track({ id: "a", rating: 3 })), line({ op: "update", at: 50, id: "a", patch: { rating: null, title: "   " } })].join("\n"),
    [add(track({ id: "a" })), line({ op: "update", at: 50, id: "a" })].join("\n"),
    line({ op: "update", at: 1, id: "ghost", patch: { review: "x" } }),
    line({ op: "remove", at: 1, id: "ghost" }) + "\n" + line({ op: 3 }) + "\n" + line({ op: "add", at: 1 }),
    [add(track({ id: "a", title: "first" })), add(track({ id: "a", title: "second" }))].join("\r\n"),
    '{"op":"add","at":1,"trac\n{"op":"frobnicate","at":2}\n' + add(track({ id: "ok", title: "ünïcødé 🎵" })),
  ];

  const base = track({ id: "p", title: "Old", rating: 3, prompt: "old prompt", lyrics: "old lyrics", review: "old", tags: ["keep"] });
  const patches: TrackPatch[] = [
    {},
    { rating: 9 },
    { rating: 0 },
    { rating: -4 },
    { rating: 2.5 },
    { rating: 4.49 },
    { rating: null },
    { title: "   " },
    { title: "  " + "x".repeat(300) + "  " },
    { title: "Néw 🎵 title", prompt: "", lyrics: "", review: "" },
    { prompt: "p".repeat(4100), lyrics: "l".repeat(20_100), review: "r".repeat(4100) },
    { tags: ["A", "a", "B "] },
    { tags: [] },
    { title: "🎵".repeat(101) },
  ];

  const chain = [
    track({ id: "a", title: "A" }),
    track({ id: "b", title: "B", parentId: "a", kind: "remix" }),
    track({ id: "c", title: "C", parentId: "b", kind: "reprompt" }),
    track({ id: "self", parentId: "self", kind: "remix" }),
    track({ id: "x", parentId: "y", kind: "remix" }),
    track({ id: "y", parentId: "x", kind: "remix" }),
    track({ id: "orphan", parentId: "missing", kind: "remix" }),
  ];
  const long = Array.from({ length: 30 }, (_, i) => track({ id: `t${i}`, parentId: i ? `t${i - 1}` : null, kind: i ? "remix" : "original" }));
  const lineageCases: [CreatorTrack[], string][] = [
    [chain, "c"], [chain, "b"], [chain, "a"], [chain, "self"], [chain, "x"], [chain, "y"], [chain, "orphan"],
    [chain, "nope"], [[], "a"], [long, "t29"], [long, "t5"],
    [[track({ id: "d", title: "first" }), track({ id: "d", title: "last" })], "d"],
  ];

  const statSets: CreatorTrack[][] = [
    [],
    [track({})],
    [track({ review: "  " })],
    [track({ review: " ok " })],
    [track({ rating: 1 })],
    [track({ origin: "suno", bytes: 4 }), track({ origin: "suno", bytes: 6, kind: "remix" })],
    [track({ origin: "elevenlabs" }), track({ origin: "dots-tts", kind: "reprompt" }), track({ origin: "comfyui" })],
    chain,
    long,
    [track({ bytes: 200 * 1024 * 1024 }), track({ bytes: 200 * 1024 * 1024, review: "x", rating: 5 })],
  ];

  const song = { "/downloads/Neon Skyline.mp3": "ID3-bytes", "/downloads/notes.txt": "nope", "/a.wav": "aaaa", "/b.wav": "bb" };
  const scenarios = [
    scenario("/data", song, [
      { fn: "addTrack", input: { sourcePath: "/downloads/Neon Skyline.mp3", origin: "suno", prompt: "synthwave, 100 bpm", tags: ["Synthwave", " synthwave ", "demo"] } },
      { fn: "updateTrack", id: "trk1", patch: { review: "chorus", rating: 9, tags: ["keep"], title: "v1" } },
      { fn: "updateTrack", id: "nope", patch: { review: "x" } },
      { fn: "trackAudio", id: "trk1" },
      { fn: "removeTrack", id: "trk1" },
      { fn: "removeTrack", id: "trk1" },
      { fn: "trackAudio", id: "trk1" },
    ]),
    scenario("/data", song, [
      { fn: "addTrack", input: { sourcePath: "/downloads/notes.txt" } },
      { fn: "addTrack", input: { sourcePath: "/downloads/gone.wav" } },
      { fn: "addTrack", input: { sourcePath: "   " } },
      { fn: "addTrack", input: { sourcePath: "/downloads/readme" } },
      { fn: "addTrack", input: { sourcePath: "/downloads/Neon Skyline.mp3", kind: "remix" } },
      { fn: "addTrack", input: { sourcePath: "/downloads/Neon Skyline.mp3", kind: "reprompt", parentId: "" } },
    ]),
    scenario("/data/", song, [
      { fn: "addTrack", input: { sourcePath: "  /a.wav  ", title: "  Take 1  ", origin: "suno", lyrics: "la la" } },
      { fn: "addTrack", input: { sourcePath: "/b.wav", origin: "elevenlabs", kind: "remix", parentId: "trk1", title: "🎵".repeat(110) } },
      { fn: "addTrack", input: { sourcePath: "/a.wav", parentId: "trk1" } },
      { fn: "updateTrack", id: "trk1", patch: { rating: null } },
      { fn: "deleteFile", path: "/data/library/audio/trk2.wav" },
      { fn: "trackAudio", id: "trk2" },
      { fn: "trackAudio", id: "trk3" },
    ]),
    scenario("", { "C:\\m\\a..b.OGG": "ogg-bytes", "/x/../../etc/evil.wav": "evil" }, [
      { fn: "addTrack", input: { sourcePath: "C:\\m\\a..b.OGG" } },
      { fn: "addTrack", input: { sourcePath: "/x/../../etc/evil.wav", origin: "dots-tts", tags: ["ÜBER", "über"] } },
      { fn: "updateTrack", id: "trk2", patch: { title: "   ", prompt: "new" } },
    ]),
    scenario("/data", { "/ünï/çødé 🎵.flac": "flac-bytes-ünï" }, [
      { fn: "addTrack", input: { sourcePath: "/ünï/çødé 🎵.flac", origin: "comfyui" } },
      { fn: "trackAudio", id: "trk1" },
    ]),
  ];

  return {
    libraryDir: bases.map((b) => ({ in: b, out: libraryDir(b) })),
    libraryLedger: bases.map((b) => ({ in: b, out: libraryLedger(b) })),
    libraryAudioDir: bases.map((b) => ({ in: b, out: libraryAudioDir(b) })),
    normalizeTags: tagInputs.map((t) => ({ in: t, out: normalizeTags(t) })),
    extensionOf: paths.map((p) => ({ in: p, out: extensionOf(p) })),
    foldLibrary: ledgers.map((l) => ({ in: l, out: foldLibrary(l) })),
    applyPatch: patches.map((patch, i) => ({ in: { track: base, patch, at: 100 + i }, out: applyPatch(base, patch, 100 + i) })),
    lineageOf: lineageCases.map(([tracks, id]) => ({ in: { tracks, id }, out: lineageOf(tracks, id) })),
    libraryStats: statSets.map((ts) => ({ in: ts, out: libraryStats(ts) })),
    scenario: scenarios,
  };
}
