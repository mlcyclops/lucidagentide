// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Damaged headers of every format: identification and the budget verdict must match.
import { checkDecodeBudget, sniffImage } from "../../../../harness/creator/design/sniff.ts";
import { rand } from "./rand.ts";

const hex = (s: string): number[] => (s.replace(/\s/g, "").match(/../g) ?? []).map((x) => parseInt(x, 16));
const ascii = (s: string): number[] => Array.from(s, (c) => c.charCodeAt(0));

const seeds: number[][] = [
  [...hex("89504e470d0a1a0a 0000000d"), ...ascii("IHDR"), ...hex("00000140 000000f0 0806000000 00000000 00000008"), ...ascii("acTL"), ...hex("0000000c 00000000 00000000 00000000"), ...ascii("IDAT"), 0, 0, 0, 0],
  hex("ffd8 ffe0 0004 0000 ffd0 ff01 ffff c2 0011 08 012c 0190 03 012200 021101 031101 ffd9"),
  [...ascii("GIF89a"), ...hex("0700 0500 80 00 00 000000 ffffff 21f904 000a0000 00 2c 0000 0000 0200 0200 81 000000 111111 222222 333333 02 02 4401 00 2c 0000 0000 0200 0200 00 02 02 4401 00 3b")],
  [...ascii("RIFF"), 40, 0, 0, 0, ...ascii("WEBPVP8 "), 10, 0, 0, 0, ...hex("300100 9d012a 8042 e081 0000")],
  [...ascii("RIFF"), 40, 0, 0, 0, ...ascii("WEBPVP8L"), 7, 0, 0, 0, 0x2f, ...hex("e7c3f301 0000 00")],
  [...ascii("RIFF"), 80, 0, 0, 0, ...ascii("WEBPVP8X"), 10, 0, 0, 0, ...hex("02000000 7f0700 370400"), ...ascii("ANMF"), 2, 0, 0, 0, 0, 0, ...ascii("ANMF"), 1, 0, 0, 0, 0, 0],
  [...ascii("BM"), ...hex("e8030000 00000000 36000000 28000000 7b000000 d3ffffff 0100 2000")],
  [...ascii("BM"), ...hex("1a000000 00000000 1a000000 0c000000 4000 3000 0100 1800")],
  [...ascii("8BPS"), ...hex("0001 000000000000 0003 00000258 00000320 0008 0003")],
  ascii("\u00ef\u00bb\u00bf \t\r\n<?xml version=\"1.0\"?><!-- x --><SvG/>"),
];

export default function cases(): unknown[] {
  const next = rand(11);
  const inputs: number[][] = [[], [0x42, 0x4d], ascii("8BPS"), ascii("<!-- <svg"), ascii("<?XML?><svg"), ascii("<sv"), ...seeds];
  for (const s of seeds) {
    for (let i = 0; i < 60; i++) {
      const c = [...s];
      for (let k = next(4) + 1; k > 0; k--) c[next(c.length)] = [0, 1, 2, 0x21, 0x2c, 0x80, 0xff, next(256)][next(8)]!;
      inputs.push(next(3) === 0 ? c.slice(0, next(c.length + 1)) : c);
    }
  }
  return inputs.map((bytes, i) => {
    const info = sniffImage(new Uint8Array(bytes));
    const max = [1, 76_800, 50_000_000, 268_435_456][i % 4]!;
    return { bytes, info, max, refused: checkDecodeBudget(info, max) };
  });
}
