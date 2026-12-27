// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for native/crates/lucid-ui-kit/src/markdown. Runs the TypeScript spec and writes what it
// returns, so the Rust tests assert the same values.
//
// Needs dompurify 3.4.16 (the repo's pinned version) and jsdom 26 (a fixture-only DOM, never shipped; jsdom 27+ does not start under bun):
//   mkdir -p /tmp/mdfx && cd /tmp/mdfx && bun add jsdom@26 dompurify@3.4.16
//   NODE_PATH=/tmp/mdfx/node_modules bun native/fixtures/lucid-ui-kit/markdown/gen.ts
// Writes golden.json (the record) and golden.rs (the same data as Rust consts, `include!`d by the tests).

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { JSDOM } from "jsdom";
import createDOMPurify from "dompurify";
import { compactColumns, isCompactValue } from "../../../../desktop/renderer/md_table_fit.ts";

const here = dirname(new URL(import.meta.url).pathname);
const root = join(here, "../../../..");

// ── md_table_fit ─────────────────────────────────────────────────────────────
const compactProbes = [
  "0:00", "3:11", "12:04:59", "9:30 AM", "42", "-3.5", "1,234,567", "$19.99", "87%", "4.2k", "120 ms", "3m 2s",
  "2026-11-21", "11/21/2026", "v2.5.4", "2.5.4-beta.8", "1.5 GB",
  "Office, Monday 9 A.M.", "Finale", "Close on the stapler", "anthropic/claude-opus-5-5", "12345678901234567890123456789", "3 agents",
  "", "  7  ", "~5x", "€3", "12°C", "1h 2m 3s 4ms", "2026-11-21T10:00", "2026-11-21 10:00:05", "9:30 p.m.", "1.2.3.4.5", "100tok", "5 KB", "+1,000.50",
];
const columnProbes: string[][][] = [
  [["0:00", "Office, Monday 9 A.M.", "Close on Milton's stapler and the TPS reports"], ["0:43", "The boss gets an order", "Debate the meaning of life"], ["3:11", "Finale", "Another live commit and bolt"]],
  [["12", "-"], ["n/a", ""], ["7", "--"]],
  [["12"], ["about a dozen"]],
  [["1", "a"], ["2"]],
  [],
  [["TBD", "?"], ["none", "NA"]],
];

// ── markdown.ts extractMath + emojify, evaluated from the source with a recording tex() ─────────────────
const mdSrc = readFileSync(join(root, "desktop/renderer/markdown.ts"), "utf8");
const grab = (start: string, end: string) => { const a = mdSrc.indexOf(start); const b = mdSrc.indexOf(end, a); if (a < 0 || b < 0) throw new Error(`markdown.ts moved: ${start}`); return mdSrc.slice(a, b); };
const sentinels = grab("const OPEN", "function extractMath");
const extractSrc = grab("function extractMath", "function reinsertMath").replace(/: string\[\]/g, "").replace(/: string/g, "").replace(/: boolean/g, "");
const emojiSrc = grab("const EMOJI", "const SANITIZE").replace(/: Record<string, string>/, "").replace(/\(t: string\)/, "(t)");
// tex() stand-in: KaTeX with throwOnError:false always yields HTML, so every match is stashed. Record display + source.
const mathMod = new Function(`
  const tex = (src, display) => (display ? "D:" : "I:") + src;
  ${sentinels}
  ${extractSrc}
  ${emojiSrc}
  return { extractMath, emojify, OPEN, CLOSE };
`)() as { extractMath: (t: string, s: string[]) => string; emojify: (t: string) => string; OPEN: string; CLOSE: string };

const mathProbes = [
  "plain text", "$x$", "Euler: $e^{i\\pi}+1=0$ done", "$$\\int_0^1 x\\,dx$$", "a $$ x \n y $$ b",
  "\\[a^2+b^2=c^2\\]", "\\(\\alpha\\)", "cost $5 and $10", "$5.00$", "$ x$", "$x $", "$x$$", "\\$x$", "a$x$",
  "$a$ and $b$", "$x\ny$", "\\begin{align}a&=b\\\\c&=d\\end{align}", "\\begin{pmatrix}1&2\\end{pmatrix}",
  "\\begin{align}a\\end{aligned}", "$$a$$ then $b$", "\\(a\\) \\[b\\] $$c$$ $d$", "$$$x$$$", "$1,000$", "$$ $$", "$\\frac{a}{b}$",
  "price is $3 or $x$", "`$x$` in code", "$$\n\\sum_{i=1}^n i\n$$",
];
const mathOut = mathProbes.map((input) => { const store: string[] = []; const out = mathMod.extractMath(input, store); return { input, out, store }; });
const emojiProbes = [":rocket: go", ":ROCKET:", ":nope:", "a:x:b", ":white_check_mark::tada:", "10:30:45", ":+1:", "::", ":thumbsup :"];
const emojiOut = emojiProbes.map((input) => ({ input, out: mathMod.emojify(input) }));

// ── DOMPurify: the markdown SANITIZE config and the svg_sanitize config, in a real (jsdom) DOM ────
const win = new JSDOM("").window;
const purify = createDOMPurify(win as unknown as Window & typeof globalThis);
const MD = { USE_PROFILES: { html: true, svg: true, svgFilters: true, mathMl: true }, FORBID_TAGS: ["style", "form", "input", "button", "textarea"], FORBID_ATTR: ["style"] };
const SVG_FORBID_TAGS = ["style", "image", "a", "animate", "set", "animatemotion", "animatetransform", "animatecolor", "use", "foreignObject", "script"];
const SVG = { USE_PROFILES: { svg: true, svgFilters: false }, FORBID_TAGS: SVG_FORBID_TAGS, FORBID_ATTR: ["style"], ALLOWED_URI_REGEXP: /^#/ };

const hrefProbes = [
  "https://example.com", "http://x.y/a?b=c", "HTTPS://EXAMPLE.COM", "ftp://h/f", "ftps://h", "mailto:a@b.c", "tel:+1555", "callto:x", "sms:1",
  "cid:x", "xmpp:a@b", "matrix:u/x", "javascript:alert(1)", "JaVaScRiPt:alert(1)", " javascript:alert(1)", "java\tscript:alert(1)",
  "vbscript:x", "data:text/html,<b>", "data:image/png;base64,AA", "file:///etc/passwd", "/relative/path", "#frag", "?q=1", "./a", "../b",
  "relative", "a:b", "foo:bar", "c+d.e-f:x", "x1:y", "", "  https://a.b  ", "https://a/b-->", "https://a/</script>", "https://a/b/>", "\u00a0javascript:x",
];
const linkOut = hrefProbes.map((href) => {
  const div = win.document.createElement("div");
  div.setAttribute("data-x", href); // serialize the attribute safely
  const html = `<a href="${div.getAttribute("data-x")!.replace(/&/g, "&amp;").replace(/"/g, "&quot;")}">x</a>`;
  const frag = purify.sanitize(html, { ...MD, RETURN_DOM_FRAGMENT: true }) as unknown as DocumentFragment;
  const a = frag.querySelector("a");
  return { href, kept: !!a && a.hasAttribute("href") };
});

const lists = (() => {
  const src = readFileSync(join(dirname(Bun.resolveSync("dompurify", process.cwd())), "purify.es.mjs"), "utf8");
  const arr = (name: string) => { const m = src.match(new RegExp(`const ${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} = freeze\\(\\[([\\s\\S]*?)\\]\\)`)); if (!m) throw new Error(name); return JSON.parse(`[${m[1]}]`) as string[]; };
  return { svgTags: arr("svg$1"), svgAttrs: arr("svg"), xmlAttrs: arr("xml") };
})();

// Tag probes: every svg profile tag, the filter tags, and a few never-allowed ones. Kept = an element survives.
const tagProbes = [...lists.svgTags, "feblend", "feimage", "script", "foreignobject", "iframe", "div", "animate", "set", "use", "math", "unknowntag"].filter((t) => t !== "svg");
const tagOut = tagProbes.map((tag) => {
  const frag = purify.sanitize(`<svg><${tag} id="#k"></${tag}></svg>`, { ...SVG, RETURN_DOM_FRAGMENT: true }) as unknown as DocumentFragment;
  const s = frag.querySelector("svg");
  const kept = !!s && [...s.querySelectorAll("*")].some((e) => e.localName.toLowerCase() === tag);
  return { tag, kept };
});

const attrProbes: [string, string, string][] = [
  ["path", "d", "M0 0 L10 10"], ["path", "d", "#M0"], ["rect", "width", "10"], ["rect", "fill", "red"], ["rect", "fill", "#ff0000"],
  ["rect", "fill", "url(#g)"], ["rect", "id", "a"], ["rect", "class", "x y"], ["rect", "style", "fill:red"], ["rect", "onclick", "x"],
  ["rect", "data-k", "v"], ["rect", "aria-label", "v"], ["rect", "href", "#a"], ["rect", "xlink:href", "#a"], ["rect", "xlink:href", "javascript:x"],
  ["rect", "xmlns", "http://www.w3.org/2000/svg"], ["rect", "fill", ""], ["rect", "fill", "  #fff  "], ["rect", "title", "hello"],
  ["rect", "fill", "#a-->"], ["rect", "fill", "#a/>"], ["rect", "attributename", "href"], ["rect", "transform", "rotate(4)"],
  ["text", "x", "0"], ["rect", "patchsrc", "#a"], ["rect", "for", "#a"], ["rect", "bogus", "#a"], ["rect", "FILL", "#fff"],
  ["rect", "role", "img"], ["rect", "viewbox", "0 0 1 1"], ["rect", "fill", "#\u00a0x"],
];
const attrOut = attrProbes.map(([tag, name, value]) => {
  const v = value.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const frag = purify.sanitize(`<svg><${tag} ${name}="${v}"></${tag}></svg>`, { ...SVG, RETURN_DOM_FRAGMENT: true }) as unknown as DocumentFragment;
  const el = frag.querySelector(tag);
  return { tag, name, value, kept: !!el && el.getAttributeNames().some((n) => n.toLowerCase() === name.toLowerCase()) };
});

const golden = {
  compact: compactProbes.map((v) => ({ v, out: isCompactValue(v) })),
  columns: columnProbes.map((rows) => ({ rows, out: compactColumns(rows) })),
  sentinels: { open: mathMod.OPEN, close: mathMod.CLOSE },
  math: mathOut, emoji: emojiOut, links: linkOut, svgTags: tagOut, svgAttrs: attrOut, lists,
};
writeFileSync(join(here, "golden.json"), JSON.stringify(golden, null, 1) + "\n");

// Rust literal for any string: escape what a Rust "..." needs; control chars as \u{..}.
const rs = (s: string) => `"${[...s].map((c) => {
  const n = c.codePointAt(0)!;
  if (c === "\\") return "\\\\"; if (c === "\"") return "\\\""; if (c === "\n") return "\\n"; if (c === "\t") return "\\t"; if (c === "\r") return "\\r";
  return n < 0x20 || n === 0x7f || (n >= 0x80 && n < 0xa0) || n === 0xa0 ? `\\u{${n.toString(16)}}` : c;
}).join("")}"`;
const strs = (a: readonly string[]) => `&[${a.map(rs).join(", ")}]`;
const lines = [
  "// Copyright (c) 2026 TechLead 187 LLC",
  "// SPDX-License-Identifier: BUSL-1.1",
  "// Generated by gen.ts from the TypeScript spec. Do not edit by hand.",
  `const COMPACT: &[(&str, bool)] = &[${golden.compact.map((c) => `(${rs(c.v)}, ${c.out})`).join(", ")}];`,
  `const COLUMNS: &[(&[&[&str]], &[bool])] = &[${golden.columns.map((c) => `(&[${c.rows.map(strs).join(", ")}], &[${c.out.join(", ")}])`).join(", ")}];`,
  `const SENTINELS: (&str, &str) = (${rs(mathMod.OPEN)}, ${rs(mathMod.CLOSE)});`,
  `const MATH: &[(&str, &str, &[&str])] = &[${mathOut.map((m) => `(${rs(m.input)}, ${rs(m.out)}, ${strs(m.store)})`).join(", ")}];`,
  `const EMOJI: &[(&str, &str)] = &[${emojiOut.map((e) => `(${rs(e.input)}, ${rs(e.out)})`).join(", ")}];`,
  `const LINKS: &[(&str, bool)] = &[${linkOut.map((l) => `(${rs(l.href)}, ${l.kept})`).join(", ")}];`,
  `const SVG_TAGS: &[(&str, bool)] = &[${tagOut.map((t) => `(${rs(t.tag)}, ${t.kept})`).join(", ")}];`,
  `const SVG_ATTRS: &[(&str, &str, &str, bool)] = &[${attrOut.map((a) => `(${rs(a.tag)}, ${rs(a.name)}, ${rs(a.value)}, ${a.kept})`).join(", ")}];`,
  `const DOMPURIFY_SVG_TAGS: &[&str] = ${strs(lists.svgTags)};`,
  `const DOMPURIFY_SVG_ATTRS: &[&str] = ${strs(lists.svgAttrs)};`,
  `const DOMPURIFY_XML_ATTRS: &[&str] = ${strs(lists.xmlAttrs)};`,
];
writeFileSync(join(here, "golden.rs"), lines.join("\n") + "\n");
console.log(`wrote golden.json + golden.rs: ${golden.compact.length} compact, ${mathOut.length} math, ${linkOut.length} links, ${tagOut.length} tags, ${attrOut.length} attrs`);
