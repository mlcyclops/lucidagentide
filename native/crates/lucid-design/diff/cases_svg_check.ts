// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Markup assembled from the tokens the scanner looks at, and damaged clean documents: the verdict and the
// reason must match, so the port refuses exactly what TypeScript refuses.
import { svgSafetyCheck } from "../../../../harness/creator/design/svg_check.ts";
import { rand } from "./rand.ts";

const tokens = [
  "<", ">", "/", "/>", "</", "=", "\"", "'", " ", "\t", "\n", "\u000b", "\u0001", "\u00a0", "\u3000", "\u0085", "\uFEFF", "é", "😀", "K", "İ",
  "svg", "SvG", "g", "a", "script", "ScRiPt", "style", "x:style", "portal", "foreignObject", "on", "onload", "href", "xlink:href", "src", "xmlns", "xmlns:x", "xml:base", "attributeName",
  "&", "#", "x", ";", "amp", "lt", "nbsp", "65", "233", "41", "99999999999999999999", "&amp;", "&#233;", "&#x41;",
  "url(", "URL (", "#a", "data:", "data:image/png;base64,", "data:text/html", "javascript:", "@import", "expression(", "behavior:", "\\",
  "<!--", "-->", "<!", "<?xml ", "?>", "<?", "http://www.w3.org/2000/svg", "http://evil/", "<svg>", "</svg>", "<style>", "</style>", "<g a=\"", "\">",
];

const clean = [
  "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>.a{fill:url('#g')}</style><a href=\"#x\"><rect style=\"fill:#fff\"/></a></svg>",
  "<?xml version=\"1.0\"?>\n<!-- c --><svg xmlns:xlink=\"http://www.w3.org/1999/xlink\"><use xlink:href=\"#a\"/><image href=\"data:image/gif;base64,R0lG\"/><text>é &amp; &#233;</text></svg>",
  "<svg><set attributeName=\"fill\" to=\"red\"/><style type=\"text/css\">g{}</style></svg>",
];

export default function cases(): unknown[] {
  const next = rand(5);
  const pick = (): string => tokens[next(tokens.length)]!;
  const inputs: string[] = [...clean, `<svg>&${"a".repeat(38)};`, `<svg>&${"é".repeat(39)};`, `<svg>&${"é".repeat(40)};`, `<svg>&${"😀".repeat(19)};`, `<svg>&${"😀".repeat(20)};`,
    `<svg ${"o".repeat(1)}n${"x".repeat(60)}="1"/>`, `<svg xmlns="${"é".repeat(70)}"/>`, `<svg><${"s".repeat(50)} a>`];
  for (let i = 0; i < 550; i++) {
    let s = next(5) === 0 ? "" : "<svg";
    for (let k = next(14); k > 0; k--) s += pick();
    inputs.push(s);
  }
  for (let i = 0; i < 450; i++) {
    let s = clean[next(clean.length)]!;
    for (let k = next(3) + 1; k > 0; k--) {
      const at = next(s.length);
      const cut = next(3) === 0 ? next(6) : 0;
      s = s.slice(0, at) + (next(4) === 0 ? "" : pick()) + s.slice(at + cut);
    }
    // A cut through a surrogate pair leaves a lone surrogate, which a Rust string cannot hold.
    inputs.push(s.toWellFormed());
  }
  return inputs.map((text) => {
    const r = svgSafetyCheck(text);
    return { text, reason: r.ok ? null : r.reason };
  });
}
