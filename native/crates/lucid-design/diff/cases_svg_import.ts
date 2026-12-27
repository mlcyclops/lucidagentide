// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { parseTransform, svgNodesToShapes, type SvgNode } from "../../../../harness/creator/design/svg_import.ts";

interface Tree { tag: string; attrs: Record<string, string>; children: Tree[]; text?: string }
const el = (tag: string, attrs: Record<string, string> = {}, children: Tree[] = [], text?: string): Tree =>
  text === undefined ? { tag, attrs, children } : { tag, attrs, children, text };
const node = (t: Tree): SvgNode => ({ ...t, attrs: new Map(Object.entries(t.attrs)), children: t.children.map(node) });

/** Every spelling a number or keyword attribute may take. */
const SCALARS = [
  "5", "  5px ", "5px", "5 px", "5%", "50%", "5em", "1e3", "1E-2", "1e", ".5", "5.", "+5", "-5", "-0", "+", "-", ".", "",
  "  ", "NaN", "Infinity", "0x10", "1_000", "\u00a05", "5\u00a0", "1e999", "7\t\n", "none", "inherit", "0.30000000000000004",
  "9".repeat(300), "round", " square ", "bevel", "miter", "Round",
];
const COLORS = ["#f00", "#FF000080", "rgb(10%, 20%, 30%)", "rgba(1 2 3 / 50%)", "Red", " transparent ", "url(#a)", "currentColor", "hsl(0,0%,0%)", "none", "inherit", "", "\ufeff#000\ufeff", "x".repeat(300)];
const TRANSFORMS = [
  "translate(1.5,-2)", "scale(2)", "rotate(30)", "rotate(30 10 20)", "skewX(15) skewY(-15)", " matrix(1 .5 -.5 1 10 20) ",
  "translate(1),scale(2 3),,rotate(45)", "translate(1,)", "translate( 1 , 2 )", "translate(1-2)", "Scale(2)", "scale (2)", "scale(2)x", "",
];
const FONTS = ["monospace", "Consolas", "COURIER", "Open Sans", "sans-serif", "serif", "Georgia", "Times", "Comic", ""];

export default function cases(): unknown {
  const trees: Tree[] = [];
  const rect = (attrs: Record<string, string>): Tree => el("rect", { width: "10", height: "8", ...attrs });
  for (const name of ["x", "width", "rx", "ry", "stroke-width", "opacity", "fill-opacity", "stroke-opacity", "stroke-linecap", "stroke-linejoin"]) {
    trees.push(el("svg", {}, SCALARS.map((v) => rect({ stroke: "#000", [name]: v }))));
  }
  trees.push(el("svg", {}, COLORS.flatMap((v) => [rect({ fill: v }), rect({ stroke: v, "stroke-opacity": "0.5" })])));
  trees.push(el("SVG", { fill: "#123456", transform: "scale(3)" }, TRANSFORMS.map((t) => el("G", { transform: t, opacity: "0.9" }, [rect({})]))));
  trees.push(el("svg", {}, [
    el("path", { d: "M10 20 C 1,2 3,4 5,6 s 7 8 9 10 Q1 2 3 4 T 5 6 A 5 7 30 1 0 40 50 h5 v-5 z" }),
    el("path", { d: "" }), el("path", {}), el("path", { d: "L1 1" }),
    el("circle", { cx: "3", cy: "4", r: "2.5" }), el("circle", { r: "-1" }),
    el("ellipse", { rx: "4" }), el("ellipse", { ry: "4", cx: "1" }), el("ellipse", {}),
    el("line", { x2: "5", y2: "5", stroke: "#000" }),
    el("polyline", { points: "1,2 3,4 5" }), el("polygon", { points: "1,2" }), el("polygon", { points: "1,2 a" }), el("polygon", {}),
    el("polygon", { points: " ,1,,2 3-4 " }),
    rect({ width: "0" }), rect({ height: "-1" }), rect({ rx: "100" }), rect({ rx: "nope", ry: "1" }),
    el("unknown-thing-with-a-very-long-name-that-is-cut-at-thirty-two"), el("x".repeat(70)), el("a\u0007b"), el(""), el("#text", {}, [], "x"),
  ]));
  trees.push(el("svg", {}, FONTS.map((f, i) => el("text", { "font-family": f, "font-size": SCALARS[i]!, x: "1 2 3", y: "4,x" }, [], "t"))));
  trees.push(el("svg", {}, [
    el("text", {}, [el("tspan", {}, [], "  b\n\tc "), el("tspan", {}, [el("tspan", {}, [], "d")])], "a  "),
    el("text", {}, [], "   "), el("text", {}, [el("tspan", {}, [], "z")]),
    el("text", { x: "1".repeat(300), y: Array(70).fill("1").join(" ") }, [], "q"),
    el("text", {}, [], "a" + "😀".repeat(5000)),
    el("text", {}, [el("tspan", {}, [], "y".repeat(7999)), el("tspan", {}, [], "😀"), el("tspan", {}, [], "z")], "\u200b"),
  ]));
  const imports = trees.map((tree) => ({ tree, result: svgNodesToShapes(node(tree)) }));
  const transforms = TRANSFORMS.map((s) => [s, parseTransform(s)]);
  return { imports, transforms };
}
