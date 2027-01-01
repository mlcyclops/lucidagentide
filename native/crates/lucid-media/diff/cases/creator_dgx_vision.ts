// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_dgx_vision (see tests/differential.rs).
import {
  buildVisionRequest, checkVisionImage, decodeB64, parseVisionHealth, parseVisionJob, parseVisionResult,
  untrustedText, visionHealthCapabilities, visionHealthDetail, visionRemoteRow, type VisionImage, type VisionOp,
} from "../../../../../desktop/creator_dgx_vision.ts";

function png(w: number, h: number, color = 6): Uint8Array {
  const b = new Uint8Array(33);
  b.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 73, 72, 68, 82]);
  const v = new DataView(b.buffer);
  v.setUint32(16, w);
  v.setUint32(20, h);
  b[24] = 8;
  b[25] = color;
  return b;
}
const b64 = (u: Uint8Array): string => Buffer.from(u).toString("base64");

export default function cases(): Record<string, unknown[]> {
  const image: VisionImage = { bytes: png(8, 6), width: 8, height: 6, format: "png" };
  const mask = b64(png(8, 6, 0));
  const wrong = b64(png(4, 6, 0));
  const requests: [VisionOp, Record<string, unknown>][] = [
    ["segment", {}], ["segment", { positive: [[1, 2.5]], negative: [[8, 6]], extra: 1 }], ["segment", { positive: null }], ["segment", { positive: "x" }], ["segment", { positive: [[1]] }], ["segment", { positive: [[1, "2"]] }],
    ["segment", { positive: [[-1, 0]] }], ["segment", { negative: [[0, 7]] }], ["segment", { box: [0, 0, 8, 6], multimask: true }], ["segment", { box: null, maskB64: null }], ["segment", { box: [0, 0, 8] }], ["segment", { box: [1, 1, 1, 2] }],
    ["segment", { maskB64: mask, multimask: null }], ["segment", { maskB64: mask }], ["segment", { maskB64: wrong }], ["segment", { maskB64: "!!!!" }], ["segment", { maskB64: "AAAA" }], ["segment", { maskB64: 3 }],
    ["decompose", {}], ["decompose", { maxLayers: 32, mode: "generative", fillBackground: false, minArea: 48 }], ["decompose", { maxLayers: null }], ["decompose", { maxLayers: 2.5 }], ["decompose", { mode: null }], ["decompose", { fillBackground: 1 }], ["decompose", { minArea: null }], ["decompose", { minArea: 49 }],
    ["matte", { junk: 1 }], ["depth", {}], ["inpaint", {}], ["inpaint", { maskB64: mask }], ["inpaint", { maskB64: wrong }],
    ["upscale", {}], ["upscale", { scale: 8, tile: 1024, overlap: 0 }], ["upscale", { scale: null }], ["upscale", { scale: "2" }], ["upscale", { tile: 127 }], ["upscale", { overlap: 129 }], ["upscale", { tile: 128, overlap: 63 }],
    ["label", {}], ["label", { boxes: null }], ["label", { boxes: [] }], ["label", { boxes: "x" }], ["label", { boxes: [[0, 0, 9, 1]] }], ["label", { boxes: Array.from({ length: 65 }, () => [0, 0, 1, 1]) }],
    ["vectorize", {}], ["vectorize", { colors: 2, filterSpeckle: 128, mode: "polygon" }], ["vectorize", { colors: 1 }], ["vectorize", { filterSpeckle: -1 }], ["vectorize", { mode: "curvy" }],
  ];
  const art = "0123456789abcdef".repeat(2);
  const full = b64(png(8, 6));
  const layer = (o: Record<string, unknown> = {}) => ({ id: "l1", pngB64: b64(png(3, 2)), x: 1, y: 2, width: 3, height: 2, label: "a\u0007b", confidence: -1, depth: 2, area: 100, ...o });
  const results: [VisionOp, unknown, number][] = [
    ["segment", null, 1], ["segment", [], 1], ["segment", {}, 1], ["segment", { maskB64: mask }, 1], ["segment", { maskB64: mask, bbox: [0, 0, 0, 0], score: "1", area: -1 }, 1], ["segment", { maskB64: mask, bbox: [1, 0, 0, 0] }, 1], ["segment", { maskB64: mask, score: 0.25, area: 9999 }, 1],
    ["matte", { maskB64: mask, extra: 1 }, 1], ["matte", { maskB64: wrong }, 1], ["inpaint", { pngB64: full }, 1], ["inpaint", {}, 1], ["depth", { depthB64: mask }, 1], ["depth", { depthB64: full }, 1],
    ["label", {}, 1], ["label", { labels: [1, {}, { box: null, text: "x" }, { box: [0, 0, 1, 1] }, { box: [0, 0, 1, 1], text: 5 }, { box: [0, 0, 1, 1], text: " a \u200b b ", score: 2 }, { box: [0, 0, 1], text: "x" }] }, 1],
    ["vectorize", {}, 1], ["vectorize", { svg: 1 }, 1], ["vectorize", { svg: "<svg xmlns=\"http://www.w3.org/2000/svg\"/>" }, 1], ["vectorize", { svg: "<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"x()\"/>" }, 1],
    ["decompose", {}, 1], ["decompose", { layers: [] }, 1], ["decompose", { layers: [], background: { pngB64: full } }, 1], ["decompose", { layers: [1], background: {} }, 1], ["decompose", { layers: [layer()], background: { pngB64: full } }, 1],
    ["decompose", { layers: [layer({ label: 1, area: "x" })], background: { pngB64: mask } }, 1], ["decompose", { layers: [layer({ id: 1 })] }, 1], ["decompose", { layers: [layer({ x: 1.5 })] }, 1], ["decompose", { layers: [layer({ width: 0 })] }, 1], ["decompose", { layers: [layer({ y: 5 })] }, 1], ["decompose", { layers: [layer({ pngB64: full })] }, 1], ["decompose", { layers: Array.from({ length: 33 }, () => layer()) }, 1],
    ["upscale", {}, 2], ["upscale", { width: "16", height: null }, 2], ["upscale", { width: {}, height: true }, 2], ["upscale", { width: 16, height: 12 }, 2], ["upscale", { width: 16, height: 12, artifactId: art }, 2], ["upscale", { width: 16, height: 12, artifactId: "x" }, 2], ["upscale", { width: 16, height: 12, pngB64: b64(png(16, 12)) }, 2], ["upscale", { width: 16, height: 12, pngB64: full }, 2], ["upscale", { width: 16, height: 12, pngB64: "x", artifactId: art }, 2],
  ];
  const health: unknown[] = [null, {}, { ok: true, service: "dgx-vision" }, { ok: true, service: "dgx-vision", version: "\u202e1", capabilities: { segment: true, decompose: true, matte: true, inpaint: true, upscale: true, depth: true, label: true, vectorize: true }, models: [{ ready: true }], versions: { torch: "2", transformers: 4 } },
    { ok: true, service: "dgx-vision", version: "v", capabilities: {}, models: { b: { ready: false, detail: "d" }, "2": { ready: false }, a: 1, c: [], "Bad": {}, ...Object.fromEntries(Array.from({ length: 40 }, (_, i) => [`m${i}`, { ready: false }])) } }];
  const jobs: unknown[] = [null, {}, { id: art }, { id: art, state: "queued", progress: 2, message: "m".repeat(400), error: "e\u0007" }, { id: art, state: "done" }, { id: art, state: "done", result: null }, { id: art, state: "error", result: 1 }, { id: art.toUpperCase(), state: "done" }, { id: art, state: "cancelled", progress: "1" }];
  const row = { jobId: "j", endpointId: "e", remoteJobId: art, op: "decompose", width: 1.5, height: 2, scale: 1 };
  const ledgers = ["", "\n \n", "nope\n[1]\n", JSON.stringify(row), JSON.stringify({ ...row, settled: true, artifactId: "a" }) + "\n" + JSON.stringify({ ...row, jobId: "k" }), JSON.stringify({ ...row, settled: "yes", artifactId: 3 }),
    JSON.stringify(row) + "\n" + [{ endpointId: 1 }, { remoteJobId: "x" }, { op: "matte" }, { width: "1" }, { scale: null }].map((o) => JSON.stringify({ ...row, ...o })).join("\r\n")];
  const texts = ["", "  a  ", "a\tb\nc", "\ta", "a\u00a0 b", "x".repeat(199) + " y", "😀".repeat(101), "\u0085\u009fz\ufeff"];
  const inputs = [new Uint8Array(0), png(8, 6), png(0, 6), png(70000, 1), png(20000, 20000), new TextEncoder().encode("GIF89a\u0004\u0000\u0004\u0000\u0000\u0000\u0000;"), new TextEncoder().encode("<svg/>"), new TextEncoder().encode("hello")];
  const b64s: [unknown, number][] = [["QUJD", 3], ["QUJD", 0], ["QR==", 8], ["Q===", 8], ["QUJ", 8], ["QUJD".repeat(4), 3], ["", 1], [5, 1], ["QU J", 8], ["=", 8], ["AAAA".repeat(3), 1048576 * 2]];
  const json = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T;
  return {
    requests: requests.map(([op, input]) => ({ input: { op, input }, output: buildVisionRequest(op, json(input), image) })),
    results: results.map(([op, raw, scale]) => ({ input: { op, raw, scale }, output: parseVisionResult(op, json(raw), image, scale) })),
    health: health.map((raw) => { const h = parseVisionHealth(json(raw)); return { input: raw, output: h ? { health: h, caps: visionHealthCapabilities(h), detail: visionHealthDetail(h) } : null }; }),
    jobs: jobs.map((raw) => ({ input: raw, output: parseVisionJob(json(raw)) })),
    ledgers: ledgers.map((text) => ({ input: text, output: visionRemoteRow(text, "j") })),
    texts: texts.map((t) => ({ input: t, output: untrustedText(t) })),
    images: inputs.map((bytes) => { const r = checkVisionImage(bytes); return { input: Array.from(bytes), output: r.ok ? { ok: true, width: r.image.width, height: r.image.height, format: r.image.format } : r }; }),
    b64: b64s.map(([v, max]) => { const r = decodeB64(v, max); return { input: { v, max }, output: r.ok ? { ok: true, bytes: Array.from(r.bytes) } : r }; }),
  };
}
