// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_openfilm (see tests/differential.rs).
import {
  findOpenfilmExternalRefs, findUrlLiterals, isLookSheetPath, openfilmEnv, openfilmVersionArgv, parseOpenfilmLook,
  planOpenfilmLook, planOpenfilmRender,
  type OpenfilmLookPlanInput, type OpenfilmRenderPlanInput,
} from "../../../../../desktop/creator_openfilm.ts";

export default function cases(): Record<string, unknown[]> {
  const base = { exe: "/usr/bin/node", prefixArgs: ["/of/openfilm.mjs"], projectDir: "/p/film" };
  const launchers: Record<string, unknown>[] = [
    {}, { exe: "" }, { exe: "x\u0001" }, { exe: "o.cmd" }, { exe: "/u/npx" }, { exe: "C:\\n\\NPM.exe" }, { exe: "npx.js.exe" }, { exe: "/u/dlx.bin" },
    { exe: ".npx" }, { exe: "/u/.hidden" }, { prefixArgs: ["Doctor"] }, { prefixArgs: [" skills "] }, { prefixArgs: ["getter"] }, { prefixArgs: ["a\u007f"] },
  ];
  const looks: Record<string, unknown>[] = [
    ...launchers, { at: 0 }, { at: -0 }, { at: 1.0005 }, { at: 2.0004999 }, { at: 1e6 }, { at: 1000000.5 }, { at: 1e-9 }, { at: -0.0001 }, { at: 0.1 },
    { range: [0, 1] }, { range: [1.0001, 1.0004] }, { range: [1, 1.001] }, { range: [-1, 2] }, { range: [0, 2e6] }, { at: 1, range: [0, 1] },
    { count: 1 }, { count: 200 }, { count: 0 }, { count: 1.5 }, { count: -1 }, { at: 3, count: 5 },
    { projectDir: "" }, { projectDir: "rel" }, { projectDir: "/p/.." }, { projectDir: "/p", roots: ["/q"] },
  ];
  const renders: Record<string, unknown>[] = [
    {}, { format: "webm", outPath: "/o/R.WEBM" }, { format: "mov", outPath: "/o/r.mov", fourK: true }, { format: "gif" }, { fps: 1 }, { fps: 240 }, { fps: 0.999 }, { fps: 240.1 },
    { fps: 23.976023 }, { fps: 1.0005 }, { blur: true }, { fourK: true, blur: true }, { outPath: "" }, { outPath: "r.mp4" }, { outPath: "/o/../r.mp4" }, { outPath: "/o/r\n.mp4" },
    { outPath: "/o/r.mp4x" }, { outPath: "/o/mp4" }, { projectDir: "rel" }, { exe: "" },
  ];
  const stdouts = [
    "", "noise\nfilm 1\n✓ a\n        more\n        and more\n! w\n        cont\n✗ e\n♪ 0  s\n✎ edit\n→ a.png\n        ignored\n→ /abs/b.png\n→ \n→ C:\\c.png\nplain\n        lost",
    "film\u00a0x\r\n✗\r\n✗   \n!    spaced   out   \n", "film 2\n→ sub\\x.png\n→ ./y.png", "filmx\n✓ no", "film " + "h".repeat(300), "film 3\n✗ " + "e".repeat(700),
    "film 4\n" + "✓ p\n".repeat(205) + "        tail", "film 5\n✗ \u0007bell\u202eflip\u2066iso\u200bzero\ttab\u00a0nbsp",
  ];
  const texts: [string, string][] = [
    ["a.html", `<img src="https://a/1"><script>x("https://b/2")</script><style>@import "https://c/3";</style><p>"https://not/scanned"</p>`],
    ["a.HTM", `<SCRIPT type=x>'//d/4'</SCRIPT ><script>\`https://e/5\``], ["a.html", `<scripts>"https://no"</scripts><style>a{}</style>`],
    ["a.css", `a{b:url("https://f/6")} @import 'https://g/7'; x:"//h/8"`], ["a.js", `"http://www.w3.org/2000/svg" 'HTTPS://WWW.W3.ORG/1999/xlink' "https://www.w3.org/other" "  https://i/9"`],
    ["a.mjs", `src = "https://${"j".repeat(300)}"; k="//l/10" + 'x//y'`], ["a.txt", `"https://m/11"`], ["noext", `"https://n/12"`],
  ];
  const sheetPaths = ["/p/film/.film/cache/look/a.png", "/p/film/.film/cache/look/A.PNG", "/P/FILM/.film/cache/look/a.png", "/p/film/.film/cache/look/.png",
    "/p/film/.film/cache/look/", "/p/film/.film/cache/look/./a.png", "/p/film/.film/cache/look/../a.png", "/p/film/.film/cache/lookx/a.png", "rel/.film/cache/look/a.png",
    "\\p\\film\\.film\\cache\\look\\a.png", "/p/film/.film/cache/look/a.jpg"];
  const envBase: Record<string, string> = { PATH: "/b", HOME: "/h", OS: "x", TZ: "UTC", USER: "u", HTTPS_PROXY: "p", SECRET: "s", OPENFILM_HOME: "/bad", LANG: "", WAYLAND_DISPLAY: "w" };
  return {
    look: looks.map((o) => {
      const input = { ...base, ...o };
      return { input, output: planOpenfilmLook(input as unknown as OpenfilmLookPlanInput) };
    }),
    render: renders.map((o) => {
      const input = { ...base, outPath: "/o/r.mp4", ...o };
      return { input, output: planOpenfilmRender(input as unknown as OpenfilmRenderPlanInput) };
    }),
    version: launchers.map((o) => {
      const input = { ...base, ...o };
      return { input, output: openfilmVersionArgv(input) };
    }),
    look_out: stdouts.flatMap((s) => [0, 1, null].map((code) => ({ input: { stdout: s, code }, output: parseOpenfilmLook(s, code, "/p/film") }))),
    refs: texts.map(([name, text]) => ({ input: { name, text }, output: { refs: findOpenfilmExternalRefs(name, text), literals: findUrlLiterals(text) } })),
    sheet: sheetPaths.map((p) => ({ input: p, output: isLookSheetPath("/p/film", p) })),
    env: [false, true].map((locked) => ({ input: { base: envBase, locked }, output: openfilmEnv(envBase, { home: "/l/home", locked }) })),
  };
}
