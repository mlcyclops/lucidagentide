// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden pairs for native/crates/lucid-ui/src/areas/chat/images.rs, from the real TS modules.
// Run: bun native/fixtures/lucid-ui/chat/gen_images.ts
import { parseImageDataUrl } from "../../../../desktop/renderer/image_data_url.ts";
import { extractToolImages, imageFileName } from "../../../../desktop/renderer/chat_images.ts";

const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const urls = [
  `data:image/png;base64,${PNG}`, "DATA:Image/JPG;BASE64,QUJD", " data:image/gif;base64,QQ==\n", "\ufeffdata:image/webp;base64,QUJD",
  "data:image/svg+xml;base64,QUJD", "data:image/png;base64,", "data:image/png;base64,QU JD", "data:image/png,QUJD",
  "data:image/pngx;base64,QUJD", "data:text/plain;base64,QUJD", "", "data:image/jpeg;base64,é",
];
const names: [string, number, string][] = [
  ["image/png", 0, ""], ["IMAGE/JPEG", 2.7, "shot"], ["image/webp", -4, "../../etc/passwd"], ["x/y", 0, "  a  b  "],
  ["image/gif", 1, "...---..."], ["image/png", 0, "Été photo.v2"], ["image/png", 3, "a__b--c..d"],
];
const blocks = [
  [{ type: "image", data: PNG, mimeType: "image/png" }, { type: "text", text: "x" }],
  [{ type: "content", content: { type: "image", data: `data:image/png;base64,${PNG}` } }],
  [{ type: "image", uri: `data:image/jpg;base64,${PNG}` }, { type: "image", data: "  QUJD  ", mimeType: "IMAGE/WEBP" }],
  [{ type: "image", data: "", mimeType: "image/png" }, { type: "image", data: "=", mimeType: "image/png" }, { type: "content", content: [] }],
  [{ type: "image", data: 5, mimeType: "image/png" }, { type: "image", data: "PHN2Zz4=", mimeType: "image/svg+xml" }],
];
const out = {
  dataUrl: urls.map((u) => ({ in: u, out: parseImageDataUrl(u) })),
  fileName: names.map(([mime, idx, stem]) => ({ mime, idx, stem, out: imageFileName(mime, idx, stem) })),
  extract: blocks.map((b) => ({ in: b, out: extractToolImages(b) })),
};
await Bun.write(new URL("./images.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
