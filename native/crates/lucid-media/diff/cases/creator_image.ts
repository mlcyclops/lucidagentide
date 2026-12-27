// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_image, imaging and parseHistoryOutputs (see tests/differential.rs).
import { inflateSync } from "node:zlib";
import {
  ComfyClient, applyWorkflowTemplate, buildGif, buildSpriteSheet, decodePngDataUrl, decodeWireFrames, foldArtifacts,
  parseHistoryImages, parseObjectInfoModels, storeArtifact, viewUrl, type ArtifactIo, type CompositionSpec,
} from "../../../../../desktop/creator_image.ts";
import { composeSpriteSheet, encodeGif, encodePng, quantize, sheetManifest, spriteCss, type RgbaFrame } from "../../../../../harness/creator/imaging.ts";
import { parseHistoryOutputs } from "../../../../../harness/creator/comfy_stream.ts";

const hex = (b: Uint8Array) => Buffer.from(b).toString("hex");

export default async function cases(): Promise<Record<string, unknown[]>> {
  const objectInfo: unknown[] = [
    null, [], {}, { VAELoader: { input: { required: { vae_name: [["v", "v", "  ", 3, "\u{feff}", "w"]] } } } },
    { CheckpointLoader: { input: { required: { config_name: [["a"]] } } }, CheckpointLoaderSimple: { input: { required: { ckpt_name: [["a", "b"]] } } } },
    { UNETLoader: { input: { required: { unet_name: [Array.from({ length: 405 }, (_, i) => `m${i}`)] } } } },
    { UNETLoader: { input: { required: { unet_name: { 0: ["x"] } } } } },
  ];
  const specs: CompositionSpec[] = [
    { prompt: "p" },
    { prompt: "a $1 \\ {{model}}", negative: "n", model: "m", seed: -0.5, width: 1024.9, height: 1e18, inputs: [{ role: " Style ", filename: "a.png" }, { role: "style", filename: "b.png" }] },
  ];
  const templates: unknown[] = [
    null, 7, 7.0, "  {{ seed }}  ", "{{Seed}}{{width}}x{{height}} {{prompt}} {{negative}} {{model}}",
    { "b": "{{image:STYLE }}", "10": "{{nope}}", "9": "{{image:x:y}} {{ image }}", "a": ["{{}}", "{{1x}}", "{{model}} and {{seed}}", { z: "{{width}}", "1": "{{height}}" }] },
    "{{image:a\nb}}", "{ {prompt}}", "{{prompt}}}",
  ];
  const histories: unknown[] = [
    null, "x", { p: { outputs: {} } },
    { p: { outputs: { "10": { images: [{ filename: "ten.png" }] }, "9": { images: [{ filename: "nine.png", subfolder: 4, type: "" }, { filename: " " }, {}], videos: [{ filename: "v.MP4", type: "  temp  " }] }, "x:1": { gifs: [{ filename: "g.gif" }] }, "2": { animated: [true], images: [{ filename: " pad.webp ", subfolder: " s " }, { filename: "A\\b.d/.hidden" }, { filename: "d." }, { filename: "n.toolongext1" }, { filename: "t.jpg", type: "t".repeat(40) }] } } } },
    { outputs: [{ images: [{ filename: "arr.png" }] }] },
    { p: { outputs: { "1": { images: Array.from({ length: 30 }, (_, i) => ({ filename: `${i}.png` })) } } } },
  ];
  const refs = [{ filename: "a b&c=d+e.png", subfolder: "s/1 é*-._~!'()", type: "output" }, { filename: "😀", subfolder: "", type: "" }];
  const ledger = [
    "", 'junk\n{"id":"a","file":"f","createdAt":5}\n{"id":"b","file":"g","createdAt":9,"sidecars":["x.css"]}\n{"id":1,"file":"h"}\n[1]\n  {"id":"c","file":"i","createdAt":5}  ',
  ];
  const makeIo = () => {
    const files: Record<string, string> = {};
    let n = 0;
    const io: ArtifactIo = {
      ensureDir: () => {},
      writeBytes: (p, b) => { files[p] = hex(b); },
      writeText: (p, t) => { files[p] = t; },
      appendLine: (p, l) => { files[p] = (files[p] ?? "") + l + "\n"; },
      readText: (p) => files[p] ?? "",
      now: () => 1000 + ++n,
      id: () => `id${++n}`,
    };
    return { io, files };
  };
  const stores: Record<string, unknown>[] = [
    { kind: "image", mime: "image/png", bytes: [1, 2, 3], width: 3.9, height: -2, source: "s".repeat(250), sidecars: { "j.s-on": "{}", css: "é" } },
    { kind: "vector", mime: "image/svg+xml", bytes: [1], width: 1, height: 1, source: "é", prompt: "p".repeat(4001), model: "m" },
    { kind: "image", mime: "image/vnd.adobe.photoshop", bytes: [1], width: 1, height: 1, source: "x", ext: "psb" },
    { kind: "image", mime: "image/png", bytes: [1], width: 1, height: 1, source: "x", ext: "psb" },
    { kind: "image", mime: "text/html", bytes: [1], width: 1, height: 1, source: "x" },
    { kind: "model-3d", mime: "model/step", bytes: [], width: 1, height: 1, source: "x" },
    { kind: "design", mime: "application/vnd.lucid.design+json", bytes: [123, 125], width: 0, height: 0, source: "x" },
  ];
  const b64 = (n: number) => Buffer.alloc(n, 9).toString("base64");
  const wires: unknown[] = [
    null, {}, [], [null], [5], [[]], [{}], [{ width: 1.9, height: 1, rgbaB64: b64(4) }], [{ width: 0.5, height: 1, rgbaB64: "" }],
    [{ width: 2049, height: 1, rgbaB64: "" }], [{ width: 1, height: 1 }], [{ width: 1, height: 1, rgbaB64: "ab-_" }],
    [{ width: 1, height: 1, rgbaB64: "CQkJCQ" }], [{ width: 1, height: 1, rgbaB64: "CQkJCR==junk" }], [{ width: 1, height: 1, rgbaB64: "CQkJCQk" }],
    [{ width: 1, height: 1, rgbaB64: "CQk=JCQ=" }], [{ width: 1, height: 1, rgbaB64: b64(4) }, { width: 1, height: 1, rgbaB64: b64(5) }],
  ];
  const urls: unknown[] = [
    5, "", "data:image/png;base64,", "data:image/png;base64,iVBORw==", "data:image/png;base64,iVBO", "data:image/jpeg;base64,AA==",
    "data:image/webp;base64,A", "data:image/webp;base64,=", "data:image/gif;base64,AA==", "data:image/png;base64,iVBORw==\n", "DATA:image/png;base64,iVBORw==",
  ];

  // Frames from a fixed integer recurrence: few colors, many colors, transparency.
  let seed = 7;
  const next = () => (seed = (seed * 1103 + 12345) % 65536) >> 6;
  const noise = (w: number, h: number, levels: number, alpha: boolean): RgbaFrame => {
    const rgba = new Uint8Array(w * h * 4);
    for (let i = 0; i < rgba.length; i += 4) {
      for (let c = 0; c < 3; c++) rgba[i + c] = Math.floor((next() % levels) * (255 / Math.max(1, levels - 1)));
      rgba[i + 3] = alpha && next() % 4 === 0 ? 0 : 255;
    }
    return { width: w, height: h, rgba };
  };
  const sets: { frames: RgbaFrame[]; delayMs?: number | number[]; loop?: number; maxColors?: number; columns?: number }[] = [
    { frames: [noise(1, 1, 2, false)] },
    { frames: [noise(9, 7, 2, false), noise(9, 7, 2, true)], delayMs: [255, -5], loop: 3, columns: 1 },
    { frames: [noise(40, 30, 200, false), noise(40, 30, 200, true)], delayMs: 45, loop: -1 },
    { frames: [noise(120, 90, 256, false)], maxColors: 256 },
    { frames: [noise(20, 20, 9, true)], maxColors: 8, delayMs: [] },
    { frames: [noise(3, 3, 4, false), noise(3, 3, 4, false), noise(3, 3, 4, false), noise(3, 3, 4, false), noise(3, 3, 4, false), noise(3, 3, 4, false), noise(3, 3, 4, false)], loop: 70000.9 },
  ];
  const wireFrame = (f: RgbaFrame) => ({ width: f.width, height: f.height, rgbaB64: Buffer.from(f.rgba).toString("base64") });
  const encoded = sets.map((set) => {
    const q = quantize(set.frames, set.maxColors);
    const gif = encodeGif(set.frames, { delayMs: set.delayMs, loop: set.loop, maxColors: set.maxColors });
    const sheet = composeSpriteSheet(set.frames, set.columns);
    const png = encodePng(sheet.frame);
    const len = Buffer.from(png).readUInt32BE(33);
    return {
      in: { frames: set.frames.map(wireFrame), delayMs: set.delayMs ?? null, loop: set.loop ?? null, maxColors: set.maxColors ?? null, columns: set.columns ?? null },
      out: {
        quantized: { palette: hex(q.palette), colors: q.colors, indices: q.indices.map(hex), transparentIndex: q.transparentIndex, exact: q.exact },
        gif: hex(gif), layout: sheet.layout, scanlines: hex(inflateSync(png.subarray(41, 41 + len))),
        css: spriteCss("é x😀", sheet.layout, 1234.5), manifest: sheetManifest("n\"\u0001", sheet.layout, 1000),
      },
    };
  });
  const builds = [
    { name: undefined, columns: undefined, durationMs: undefined, n: 3 },
    { name: "é run!😀" + "x".repeat(50), columns: 2, durationMs: 1, n: 5 },
    { name: "", columns: 99, durationMs: 1e9, n: 64 },
    { name: "---", columns: 0, durationMs: 333.9, n: 2 },
  ].map((b) => {
    const frames = Array.from({ length: b.n }, () => noise(2, 2, 3, false));
    const { io } = makeIo();
    const sheet = buildSpriteSheet(io, "/c//", frames, b);
    const { io: gifIo } = makeIo();
    const gif = buildGif(gifIo, "/c", frames, {});
    const { sha256: _s, bytes: _b, ...artifact } = sheet.result!.artifact;
    return { in: { ...b, name: b.name ?? null, columns: b.columns ?? null, durationMs: b.durationMs ?? null, frames: frames.map(wireFrame) }, out: { sheet: { ...sheet.result, artifact }, gif } };
  });

  const seen: unknown[] = [];
  const client = new ComfyClient({
    baseUrl: "http://h:8188/base//", token: "t",
    fetchImpl: async (url, init) => {
      seen.push({ url, body: typeof init?.body === "string" ? init.body : null, headers: init?.headers });
      // One history poll finishes the wait, whatever the clock does.
      return new Response(JSON.stringify({ prompt_id: "p", "a b/é?#%'": {} }));
    },
  });
  await client.submit({ "10": { cfg: 7.0, seed: 3, t: "é\u{2028}" }, "9": [] }, { clientId: "c" });
  await client.submit(1.5, { clientId: "" });
  await client.waitForImages("a b/é?#%'", { sleep: async () => {} });
  await client.fetchImage(refs[0]!);

  return {
    parseObjectInfoModels: objectInfo.map((raw) => ({ in: raw, out: parseObjectInfoModels(raw) })),
    applyWorkflowTemplate: specs.flatMap((spec) => templates.map((template) => ({ in: { template, spec }, out: applyWorkflowTemplate(template, spec) }))),
    parseHistory: histories.map((raw) => ({ in: raw, out: { images: parseHistoryImages(raw, "p"), outputs: parseHistoryOutputs(raw, "p") } })),
    viewUrl: refs.map((ref) => ({ in: ref, out: viewUrl("http://h//", ref) })),
    foldArtifacts: ledger.map((text) => ({ in: text, out: foldArtifacts(text).map((a) => ({ id: a.id, file: a.file, createdAt: a.createdAt, sidecars: a.sidecars ?? [] })) })),
    storeArtifact: stores.map((s) => {
      const { io, files } = makeIo();
      const out = storeArtifact(io, "/c", { ...s, bytes: new Uint8Array(s.bytes as number[]) } as never);
      return { in: s, out: { result: out, files } };
    }),
    decodeWireFrames: wires.map((raw) => {
      const r = decodeWireFrames(raw);
      return { in: raw, out: r.ok ? { frames: r.frames.map((f) => ({ width: f.width, height: f.height, rgba: hex(f.rgba) })) } : { error: r.error } };
    }),
    decodePngDataUrl: urls.map((raw) => {
      const r = decodePngDataUrl(raw);
      return { in: raw, out: r.ok ? { mime: r.mime, bytes: hex(r.bytes) } : { error: r.error } };
    }),
    encoded,
    builds,
    requests: [{ in: null, out: seen }],
  };
}
