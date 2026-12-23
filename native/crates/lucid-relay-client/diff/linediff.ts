// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for linediff: imports the original TS and records inputs plus outputs. The inputs
// come from a seeded generator over a tiny line alphabet, so the LCS tie-breaks are hit often.
import { diffStat, lineDiff, patchLineType, patchStat } from "../../../../desktop/renderer/linediff.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 7;
  const rand = (n: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return (seed >> 16) % n;
  };
  const alphabet = ["a", "b", "c", "", "  x", "\u{1f600}", "a\r", "+p", "-q"];
  const text = () => Array.from({ length: rand(9) }, () => alphabet[rand(alphabet.length)]).join("\n") + (rand(3) === 0 ? "\n" : "");
  const pairs: [string, string][] = [["", ""], ["\n", "\n"], ["\n\n", ""], ["a", "a"], ["a\n\n", "a\n"]];
  for (let i = 0; i < 150; i++) pairs.push([text(), text()]);
  for (const [a, b] of pairs) {
    const rows = lineDiff(a, b);
    out.push({ fn: "lineDiff", input: [a, b], output: { rows, stat: diffStat(rows) } });
  }
  const lines = ["", "+", "-", "\u2212x", "\u2012x", "[a#1]", " [a]", "SWAP 1.=1:", "SWAPPED", "KEEP", "DEL", "DELTA", "INS", "MOVE", "REPL", "@@", "@", "swap", " +x", "+-", "-+", "@x", "x"];
  for (const l of lines) out.push({ fn: "patchLineType", input: l, output: patchLineType(l) });
  for (const p of ["", "\n", lines.join("\n"), "+a\r\n-b\r\n", "[f#1]\nSWAP 1.=2:\n+a\n+b\n-c"]) {
    out.push({ fn: "patchStat", input: p, output: patchStat(p) });
  }
  return out;
}
