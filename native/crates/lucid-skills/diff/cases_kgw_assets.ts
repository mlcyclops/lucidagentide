// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/kgw_assets.ts.
// - sniff: header bytes and the type they declare.
// - names: an uploaded file name and the stored name.
// - index: an index file (every id it names has a file), what listAssets reads, and the bytes left after a
//   store and a remove.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { listAssets, removeAsset, sniffAsset, storeAsset } from "../../../../desktop/kgw_assets.ts";

// xorshift32: the same cases on every run.
let seed = 187;
const below = (n: number): number => {
  seed ^= seed << 13; seed >>>= 0;
  seed ^= seed >>> 17;
  seed ^= seed << 5; seed >>>= 0;
  return seed % n;
};
const pick = <T>(all: readonly T[]): T => all[below(all.length)]!;

const HEADS = ["89504e470d0a1a0a", "89504e470d0a1a00", "ffd8ff", "474946383761", "474946383961", "474946383861", "52494646000000005745425" + "0", "524946460000000057415645", "5249464600000000415649", "4f676753", "664c6143", "0000002066747970", "494433", "fff", "ffe", "ffd", "ff", ""];

const NAMES = [
  "a.png", "C:\\pics\\frame one.png", "/etc/passwd", "../..", "..", ".", "", "   ", "a<b>:c\"d|e?f*.gif", "nul", "NUL.png", "Com7.tar.gz", "com\u00b9.x", "lpt0", "lpt10", "console",
  " con .txt", ".con", "a\u202eb\ufeffc", "tab\there", "nbsp\u00a0\u2003x", "line\u2028x", "c1\u0085x", "trail. . .", "x".repeat(130), `${"x".repeat(130)}.JPEG`,
  `a.${"y".repeat(130)}`, `${"z".repeat(118)}\ud83e\udd80`, `${"z".repeat(113)}. .x.webp`, "\u0130STANBUL".repeat(14) + ".P\u0130G", "é🦀.mp3", "con\u0000.png",
];

export interface KgwCases {
  sniff: { in: string; out: unknown }[];
  names: { in: string; out: string }[];
  index: { in: { index: string; ids: string[]; remove: string }; out: unknown }[];
}

export function kgwCases(): KgwCases {
  const sniff = Array.from({ length: 500 }, () => {
    let hex = pick(HEADS);
    if (hex.length % 2) hex += below(16).toString(16);
    const len = pick([2, 11, 12, 16]);
    while (hex.length < len * 2) hex += below(3) ? "00" : below(256).toString(16).padStart(2, "0");
    return { in: hex, out: sniffAsset(new Uint8Array(Buffer.from(hex, "hex"))) };
  });

  const base = mkdtempSync(join(tmpdir(), "lucid-kgw-diff-"));
  try {
    const png = new Uint8Array(32);
    png.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const names = NAMES.map((name, i) => {
      const r = storeAsset({ kind: "image", name, data: png }, join(base, `name-${i}`), () => 0);
      return { in: name, out: r.ok ? r.asset.name : r.error };
    });

    const ids = ["a".repeat(24) + ".png", "b".repeat(24) + ".mp3", "0123456789abcdef01234567.wav"];
    const entry = (): unknown => pick<unknown>([
      null, 7, "x", [], {},
      {
        id: pick([...ids, "../evil", "a".repeat(24) + ".svg", 7]),
        kind: pick(["image", "audio", "video", 1]),
        name: pick(["n", "x".repeat(130), "q\"\\\n\u0001é🦀", 4]),
        mime: pick(["image/png", "", null]),
        bytes: pick([0, 1, 32, 2.5, -1, "3", null]),
        createdAt: pick(["", "2026-01-01T00:00:00.000Z", "2027-01-01T00:00:00.000Z", "z", "é", 9]),
        ...pick<object>([{}, { origin: "upload" }, { origin: "painted" }, { origin: "elevenlabs-music" }, { origin: "other" }]),
        extra: 1,
      },
    ]);
    const index = Array.from({ length: 200 }, (_, i) => {
      const text = below(10) === 0
        ? pick(["", "{", "null", "[]", "7", '{"assets":{}}', "\ufeff{\"assets\":[]}"])
        : JSON.stringify({ assets: Array.from({ length: below(8) }, entry) });
      const root = join(base, `index-${i}`);
      mkdirSync(root);
      for (const id of ids) writeFileSync(join(root, id), "");
      writeFileSync(join(root, "assets.json"), text);
      const remove = pick(ids);
      const listed = listAssets(undefined, root);
      const audio = listAssets("audio", root);
      const stored = storeAsset({ kind: "image", name: "new.png", data: png, origin: "painted" }, root, () => 1_790_000_000_000);
      const afterStore = readFileSync(join(root, "assets.json"), "utf8");
      const removed = removeAsset(remove, root);
      const afterRemove = readFileSync(join(root, "assets.json"), "utf8");
      return { in: { index: text, ids, remove }, out: { listed, audio, ok: stored.ok, afterStore, removed, afterRemove } };
    });
    return { sniff, names, index };
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
}
