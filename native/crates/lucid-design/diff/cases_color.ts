// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { isHexColor, namedColor, parseColor, toHex } from "../../../../harness/creator/design/color.ts";

const inputs = [
  "#000", "#FfFf", "#123456", "#12345678", " #abc\t", "\uFEFF#abc", "\u0085#abc", "\u3000#abc\u00a0", "#ab", "#abcde", "#é12", "#１２３",
  "rgb(0,0,0)", "RGB( 1 , 2 , 3 )", "rgba(1,2,3,.5)", "rgb(1,2,3,50%)", "rgb(1 2 3)", "rgb(1 2 3 / .25)", "rgb(1 2 3/1)", "rgb(1 2 3 .5)",
  "rgb(+1,-2,3.5)", "rgb(1.,.2,3..)", "rgb(1e2,0,0)", "rgb(10% 20% 30%)", "rgb(127.5,127.4,254.5)", "rgb(50%,50%,50%,0.502)",
  "rgb(1,2 3)", "rgb(1 2,3)", "rgb(1,2/3)", "rgb(1/2/3)", "rgb(,1,2,3)", "rgb(1,,2)", "rgb()", "rgb( )", "rgb(1,2,3))", "rgb(1,2,3)x",
  "rgb (1,2,3)", "rgbx(1,2,3)", "rgb(1,2,3", "rgb(\n1,2,3)", "rgb(1,2,3, )", "rgb(1 2 3 )", "rgb(100 200 300 / 200%)", "ＲＧＢ(1,2,3)",
  "", "   ", "white", "#", `rgb(${" ".repeat(60)}1,2,3)`, `#fff${"😀".repeat(40)}`,
];
const names = ["White", "  RED ", "rebeccapurple", "transparent", "grey", "blac\u212A", "constructor", "yellowgreen", "aliceblue", `${" ".repeat(30)}red`, "red\u0085"];

export default function cases(): unknown {
  return {
    parse: inputs.map((input) => ({ input, output: parseColor(input), strict: isHexColor(input) })),
    named: names.map((input) => ({ input, output: namedColor(input) })),
    hex: [[0, 0, 0], [255, 255, 255, 254.5], [255, 255, 255, 254.4], [-1, 256, 127.5, 0], [1.49, 1.5, 2.5, 128], [7]].map((input) => ({ input, output: toHex(input) })),
  };
}
