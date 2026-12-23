// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Compressed streams differ between zlib implementations, so IDAT and fdAT are compared inflated.
import { inflateSync } from "node:zlib";
import { encodeApng } from "../../../../harness/creator/design/apng.ts";
import { encodePngTiled } from "../../../../harness/creator/design/png_stream.ts";
import type { RasterData } from "../../../../harness/creator/design/types.ts";
import { noise, raster } from "./export_util.ts";

/** [type, hex of the data] per chunk; IDAT chunks joined and inflated, fdAT inflated after its sequence. */
function parts(png: Uint8Array): [string, string][] {
  const b = Buffer.from(png);
  const out: [string, string][] = [];
  const idat: Buffer[] = [];
  for (let at = 8; at < b.length; ) {
    const len = b.readUInt32BE(at), type = b.toString("latin1", at + 4, at + 8);
    const data = b.subarray(at + 8, at + 8 + len);
    if (type === "IDAT") idat.push(data);
    else {
      if (idat.length) out.push(["IDAT", inflateSync(Buffer.concat(idat.splice(0))).toString("hex")]);
      out.push([type, type === "fdAT" ? data.subarray(0, 4).toString("hex") + inflateSync(data.subarray(4)).toString("hex") : data.toString("hex")]);
    }
    at += 12 + len;
  }
  return out;
}

/** Flat areas, ramps and noise, so each of the five filters wins some rows. */
function mixed(w: number, h: number): RasterData {
  const r = noise(w, h, 7);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const i = (y * w + x) * 4, band = y % 5;
    if (band === 0) r.rgba.set([0, 0, 0, 0], i);
    else if (band === 1) r.rgba.set([x * 9, x * 5, x * 3, 255], i);
    else if (band === 2) r.rgba.set([y * 40, 200, 90, 255], i);
    else if (band === 3) r.rgba.set([x * 4 + y * 3, x * 4 + y * 3, x + y, 255], i);
  }
  return r;
}

export default async function cases(): Promise<unknown> {
  const png = [];
  for (const [src, rowsPerStrip] of [[mixed(31, 23), 4], [noise(9, 7, 3), 64], [mixed(1, 11), 1]] as const) {
    const rb = src.width * 4;
    const out = await encodePngTiled(src.width, src.height, (y0, rows) => src.rgba.subarray(y0 * rb, (y0 + rows) * rb), { rowsPerStrip });
    png.push({ src: raster(src), rowsPerStrip, parts: parts(out) });
  }
  const apng = [];
  for (const [delays, loop] of [[[100, 33.5, 65535.4], 0], [[65535.5, 70004, 1e9], 2.5], [[0, 0.5, 1.49], -3]] as const) {
    const frames = [mixed(8, 6), noise(8, 6, 5), mixed(8, 6)];
    apng.push({ frames: frames.map(raster), delays, loop, parts: parts(await encodeApng(frames, { delayMs: [...delays], loop })) });
  }
  return { png, apng };
}
