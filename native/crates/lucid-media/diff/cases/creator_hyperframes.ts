// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_hyperframes (see tests/differential.rs).
import {
  findExternalRefs, hyperframesEnv, hyperframesVersionArgv, planHyperframesRender, preflightHyperframes,
  type HyperframesPlanInput,
} from "../../../../../desktop/creator_hyperframes.ts";

export default function cases(): Record<string, unknown[]> {
  const base = { exe: "/usr/bin/node", prefixArgs: ["/hf/cli.js"], projectDir: "/p/promo", outPath: "/o/r.mp4" };
  const overrides: Record<string, unknown>[] = [
    {}, { exe: "" }, { exe: " \ufeff " }, { exe: "a\u0001b" }, { exe: "x.CMD" }, { exe: "x.sh " }, { exe: "x.cmdx" }, { exe: " /n " },
    { prefixArgs: [] }, { prefixArgs: ["Publish"] }, { prefixArgs: ["ok", " auth\t"] }, { prefixArgs: ["\u00a0login "] }, { prefixArgs: ["x\u007f"] }, { prefixArgs: ["clouds"] },
    { format: "webm", quality: "high" }, { format: "MP4" }, { quality: "" }, { format: "mov" },
    { projectDir: "" }, { projectDir: "  " }, { projectDir: " /p/x " }, { projectDir: "rel" }, { projectDir: "C:x" }, { projectDir: "C:\\w\\p\\" }, { projectDir: "c:/" }, { projectDir: "/" }, { projectDir: "\\\\srv\\share" },
    { projectDir: "/p/../x" }, { projectDir: "/p/..x" }, { projectDir: "-p" }, { projectDir: "/p/a\u001fb" },
    { projectDir: "/p/promo", roots: ["/p"] }, { projectDir: "/pp", roots: ["/p"] }, { projectDir: "/p", roots: ["/p/"] }, { projectDir: "/P/Q", roots: ["/p"] }, { projectDir: "/p", roots: ["", "/"] }, { projectDir: "/p", roots: ["/q"] }, { projectDir: "/p", roots: [""] },
    { outPath: "" }, { outPath: "r.mp4" }, { outPath: "/o/../r.mp4" },
  ];
  const html = [
    "", `<img src="https://a/x.png">`, `<a HREF = 'HTTP://B/'>`, `<img src=//c/d>`, `<img src= " https://e/f ">`, `<x srcset="https://a/1 1x, https://a/2 2x">`,
    `<use xlink:href="https://g/h">`, `<div data-src=https://i></div>`, `<form action="//j">`, `<img datasrc="https://no">`, `<img xsrc="https://no">`, `<img éSRC="https://k">`,
    `url( "https://l/m" )`, `URL(//n)`, `@import 'https://o/p';`, `@IMPORT "//q"`, `import("https://r/s.js")`, `import x from "https://no-match"`, `import"https://t"`, `reimport("https://no")`,
    `<img src="https://dup"><img src="https://dup">`, `<img src="https://${"a".repeat(300)}">`, `<img src="https://${"a".repeat(190)}😀😀">`,
    `<img src="logo.png"><img src="data:image/png;base64,AA==">`, `<img src="ftp://no">`, `<img src="https://u\u00a0rest">`, `<img src="https://v\u0085rest">`, `<a href="//">`,
  ];
  const envBase: Record<string, string> = { PATH: "/b", HOME: "/h", LANG: "", SECRET_TOKEN: "s", HYPERFRAMES_NO_TELEMETRY: "0", DO_NOT_TRACK: "0", DISPLAY: ":0", TZ: "UTC", HOMEDRIVE: "C:", PUPPETEER_CACHE_DIR: "/c" };
  const preflights = [true, false].flatMap((locked) => [
    { files: { "/usr/bin/node": "" }, locked }, { files: {}, locked },
    { files: { "/usr/bin/node": "", "/p/promo/index.html": "<p>ok</p>" }, locked },
    { files: { "/usr/bin/node": "", "/p/promo/index.html": `<img src="https://1"><img src="https://2"><img src="https://3"><img src="https://4">` }, locked },
    { files: { "/usr/bin/node": "", "/p/promo/index.html": `<img src="https://1">` }, locked },
  ]);
  const planOf = (input: unknown) => planHyperframesRender(input as HyperframesPlanInput);
  const okPlan = planOf(base);
  return {
    plan: overrides.map((o) => {
      const input = { ...base, ...o };
      return { input, output: planOf(input) };
    }),
    version: overrides.map((o) => {
      const input = { ...base, ...o };
      return { input, output: hyperframesVersionArgv(input) };
    }),
    refs: html.map((h) => ({ input: h, output: findExternalRefs(h) })),
    env: [{ input: envBase, output: hyperframesEnv(envBase) }],
    preflight: preflights.map((p) => {
      const files = p.files as Record<string, string>;
      const deps = { exists: (x: string) => x in files, readText: (x: string) => files[x] ?? "" };
      return { input: p, output: preflightHyperframes(deps, (okPlan as { plan: never }).plan, base.exe, p.locked) };
    }),
  };
}
