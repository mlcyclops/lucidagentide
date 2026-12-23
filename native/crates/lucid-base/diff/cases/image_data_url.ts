// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { ALLOWED_IMAGE_MIME, base64Bytes, isAllowedImageMime, parseImageDataUrl } from "../../../../../desktop/renderer/image_data_url.ts";

const HEADS = ["data:", "DATA:", "Data:", "data", "xdata:", "dat\u00e9:", ""];
const MIMES = ["image/png", "IMAGE/PNG", "image/jpeg", "image/jpg", "Image/JpG", "image/jpe", "image/webp", "image/gif", "image/svg+xml", "image/", "text/html", "\u0130mage/png", "image/png ", ""];
const MARKS = [";base64,", ";BASE64,", ";Base64,", ";base64", ",", ";charset=utf-8;base64,", ";base64,;base64,", ";bas\u00e964,"];
const BODIES = ["QUJD", "QQ==", "QUI=", "a+/=", "=", "==", "", "QU JD", "QUJD\n", "\nQUJD", "QUJD_-", "QU,JD", "\"><script>", "\u212Aimi", "caf\u00e9"];
const WRAPS: [string, string][] = [["", ""], [" ", " "], ["\n\t", "\r\n"], ["\ufeff", "\u00a0"], ["\u2028", "\u2029"], ["\u0085", ""], ["", "\u200b"]];

export function cases(): unknown {
  const urls = new Set<string>();
  for (const mime of MIMES) for (const mark of MARKS) urls.add(`data:${mime}${mark}QUJD`);
  for (const head of HEADS) for (const mime of MIMES) urls.add(`${head}${mime};base64,QUJD`);
  for (const body of BODIES) for (const [before, after] of WRAPS) urls.add(`${before}data:image/png;base64,${body}${after}`);
  return {
    constants: ALLOWED_IMAGE_MIME,
    parse: [...urls].map((u) => [u, parseImageDataUrl(u)]),
    allowed: MIMES.map((mime) => [mime, isAllowedImageMime(mime)]),
    bytes: [...BODIES, "A".repeat(1001), "\u20ac\u20ac\u20ac\u20ac", "\u{1f600}\u{1f600}="].map((b) => [b, base64Bytes(b)]),
  };
}
