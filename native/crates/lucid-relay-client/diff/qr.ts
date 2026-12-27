// Differential cases for qr: imports the original TS and records inputs plus outputs.
// Matrices are recorded as one "0"/"1" string per row to keep the fixture compact.
import { FORMAT_M, encodeQr, gfMultiply, qrSvg, rsEncode, rsGenerator } from "../../../../desktop/collab/qr.ts";
import type { QrSvgOptions } from "../../../../desktop/collab/qr.ts";

function run(fn: () => unknown): unknown {
  try {
    return fn();
  } catch (e) {
    return { error: true, message: (e as Error).message };
  }
}

// byte capacities at EC level M, versions 1..10
const CAPS = [14, 26, 42, 62, 84, 106, 122, 152, 180, 213];

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  out.push({ fn: "FORMAT_M", input: null, output: [...FORMAT_M] });

  const vals = [0, 1, 2, 3, 7, 16, 29, 76, 128, 142, 200, 254, 255];
  for (const a of vals) for (const b of vals) out.push({ fn: "gfMultiply", input: [a, b], output: gfMultiply(a, b) });

  for (let d = 0; d <= 30; d++) out.push({ fn: "rsGenerator", input: d, output: rsGenerator(d) });

  const datas: number[][] = [
    [],
    [0],
    [255],
    [0, 0, 0, 0],
    Array.from({ length: 20 }, (_, i) => (i * 37 + 5) & 0xff),
    Array.from({ length: 16 }, (_, i) => (i * 91 + 13) & 0xff),
    Array.from({ length: 44 }, (_, i) => 255 - i),
    [64, 86, 134, 86, 198, 198, 242, 194, 4, 132, 20, 37, 34, 16, 236, 17],
  ];
  for (const data of datas) for (const ec of [0, 1, 7, 10, 18, 26, 30]) out.push({ fn: "rsEncode", input: { data, ecLen: ec }, output: rsEncode(data, ec) });

  const texts: string[] = ["", "a", "hello", "hi", "https://lucid-agent.web.app", "x".repeat(214), "é".repeat(107), "é".repeat(106) + "a", "日本語のテキスト", "🙂🙃 emoji", "a\u0000b", "line\nbreak\ttab", "C:\\path\\to/file"];
  for (const cap of CAPS) texts.push("x".repeat(cap), "x".repeat(cap + 1));
  texts.push("https://lucid-agent.web.app/remote/#a1b2c3d4.dGhpcy1pcy1hLTMyLWJ5dGUtcm9vbS1rZXktYjY0dXJsLXg");
  texts.push("ü".repeat(Math.floor(213 / 2)), "ü".repeat(Math.floor(213 / 2)) + "ab");
  for (const text of texts) {
    out.push({
      fn: "encodeQr",
      input: text,
      output: run(() => {
        const m = encodeQr(text);
        return { version: m.version, size: m.size, rows: m.modules.map((r) => r.map((x) => (x ? "1" : "0")).join("")) };
      }),
    });
  }

  const svgCases: [string, QrSvgOptions][] = [
    ["hello", {}],
    ["hello", { margin: 4 }],
    ["hello", { margin: 0 }],
    ["hello", { margin: 1 }],
    ["hi", { light: null }],
    ["hi", { light: "" }],
    ["hi", { light: "#ff00ff", dark: "rebeccapurple" }],
    ["hi", { dark: "" }],
    ["ключ", { margin: 10, dark: "#123", light: null }],
    ["", {}],
    ["x".repeat(214), {}],
    ["x".repeat(152), { margin: 2 }],
  ];
  for (const [text, opts] of svgCases) {
    // Rust takes the full options: record them with TS defaults applied (light null stays null)
    const full = { margin: opts.margin ?? 4, dark: opts.dark ?? "#000", light: opts.light === undefined ? "#fff" : opts.light };
    out.push({ fn: "qrSvg", input: { text, opts: full }, output: run(() => qrSvg(text, opts)) });
  }
  return out;
}
