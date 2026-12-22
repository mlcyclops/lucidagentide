// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for figma_client: calls the original TS functions.
import { parseFigmaFileKey, collectTopFrames, figmaBoardHtml, type FigmaNode } from "../../../../../desktop/figma_client.ts";

export default function cases(): Record<string, unknown[]> {
  const keys = ["", "   ", "short", "abcdefghij", "abcdefghi", "  Q1w2E3r4T5y6  ", "https://www.figma.com/file/abcDEF123456/My-App?node-id=1-2",
    "https://figma.com/design/XyZ9876543210/Board", "HTTPS://FIGMA.COM/PROTO/abcdefghij12/x", "https://figma.com/board/abcdefghij12/x",
    "https://example.com/x", "figma.com/file/short/x", "abcdé fghijk", "file\\abcdefghij12", "日本語日本語日本語日本語"];
  const node = (id: string | undefined, name: string | undefined, type: string | undefined): FigmaNode => ({ id, name, type });
  const docs: [FigmaNode | null, number][] = [
    [null, 24], [{}, 24], [{ children: [] }, 24], [{ children: [{ name: "P", children: [] }] }, 24],
    [{ children: [{ name: "Page 1", children: [node("1:1", "Home", "FRAME"), node("1:2", "v", "VECTOR"), node("1:3", "Card", "COMPONENT")] }, { name: "Page 2", children: [node("2:1", "Settings", "FRAME")] }] }, 24],
    [{ children: [{ name: "P", children: Array.from({ length: 30 }, (_, i) => node(`${i}`, `F${i}`, "FRAME")) }] }, 24],
    [{ children: [{ name: "P", children: [node("a", "A", "FRAME"), node("b", "B", "FRAME")] }] }, 1],
    [{ children: [{ name: "P", children: [node("a", "A", "FRAME")] }] }, 0],
    [{ children: [{ name: "  ", children: [node("a", "  Sec  ", "section"), node("b", "", "INSTANCE"), node("c", "x", "COMPONENT_SET"), node(undefined, "noid", "FRAME"), node("e", undefined, undefined)] }] }, 24],
    [{ children: [{ children: [node("z", "日本", "frame")] }, { name: "Two", children: [node("y", "y", "TEXT")] }] }, 24],
  ];
  const png = "data:image/png;base64,iVBORw0KGgo=";
  const boards: [string, { name: string; page: string; dataUrl: string }[]][] = [
    ["", []], ["Empty", []], ["My App", [{ name: "<b>Home</b>", page: "Page 1", dataUrl: png }]],
    ["X", [{ name: "F", page: "P", dataUrl: "javascript:alert(1)" }]],
    ["A&B 'q\"", [{ name: "a", page: "p", dataUrl: png }, { name: "b", page: "p", dataUrl: "DATA:IMAGE/png;x" }]],
    ["日本", [{ name: "é", page: "ü", dataUrl: "" }]],
    ["Q", [{ name: "x", page: "y", dataUrl: 'data:image/svg+xml,<svg onload="x">' }]],
    ["C:\\path/to", [{ name: "a/b\\c", page: "", dataUrl: png }]],
    ["three", [1, 2, 3].map((i) => ({ name: `n${i}`, page: "p", dataUrl: png }))],
    ["odd", [{ name: "&amp;", page: "'", dataUrl: " data:image/png" }]],
  ];
  return {
    parseFigmaFileKey: keys.map((k) => ({ in: k, out: parseFigmaFileKey(k) })),
    collectTopFrames: docs.map(([d, cap]) => ({ in: { document: d, cap }, out: collectTopFrames(d, cap) })),
    figmaBoardHtml: boards.map(([f, fr]) => ({ in: { fileName: f, frames: fr }, out: figmaBoardHtml(f, fr) })),
  };
}
