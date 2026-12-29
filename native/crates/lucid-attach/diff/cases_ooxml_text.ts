// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture for src/ooxml_text.rs: what desktop/ooxml_text.ts does with seeded markup fuzz,
// damaged archives and helper inputs. diff/gen.ts imports this; it also runs alone from the repo root.

import { join } from "node:path";
import { zipEntries } from "../../../../harness/kb/zip.ts";
import { columnIndex, decodeXmlEntities, extractOoxmlText, OOXML_LIMITS, resolvePartPath, xmlAttrs, type OoxmlFormat } from "../../../../desktop/ooxml_text.ts";

let seed = 0x5eed;
const rand = (n: number): number => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return (seed >>> 8) % n;
};
const pick = <T>(a: readonly T[]): T => a[rand(a.length)]!;
const soup = (tokens: readonly string[], max: number): string => Array.from({ length: rand(max) }, () => pick(tokens)).join("");

const attempt = <T>(f: () => T): { ok: T } | { error: string } => {
  try { return { ok: f() }; }
  catch (e) { return { error: e instanceof Error ? e.message : String(e) }; }
};

const enc = new TextEncoder();
const archive = (files: Record<string, string>): Uint8Array =>
  new Uint8Array(zipEntries(Object.entries(files).map(([name, v]) => ({ name, data: enc.encode(v) }))));
const run = (format: OoxmlFormat, files: Record<string, string>, maxChars = OOXML_LIMITS.maxChars) => ({
  format, files: Object.entries(files), maxChars,
  out: attempt(() => extractOoxmlText(format, archive(files), { ...OOXML_LIMITS, maxChars })),
});

const TEXT = ["a", " ", "B c", "\n", "\t", "&amp;", "&#x41;", "&lt;t&gt;", "é", "\u{1F600}", "\uFEFF", "\u0085", ">", "'", "\"", "="];
const BROKEN = ["<", "&", "&;", "&#;", "&#0;", "&nbsp;", "<!-- x -->", "<!--", "<![CDATA[c&amp;<d>]]>", "<?pi x?>", "<!DOCTYPE a>", "</", "/>", "<a b='>'>", "<x y=\"", "&#1114112;", "&#+1;", "< w:t>"];
const DOCX = ["<w:p>", "</w:p>", "<w:t>", "<w:t>", "</w:t>", "</w:t>", "<w:t/>", "<w:tab/>", "<w:tabs>", "</w:tabs>", "<w:br/>", "<w:cr />", "<w:t xml:space=\"preserve\">", "</ w:p >", "<w:p/>"];
const PPTX = ["<a:p>", "</a:p>", "</a:p>", "<a:t>", "<a:t>", "</a:t>", "<a:br/>", "<a:t/>", "<a:p/>"];
const XLSX = [
  "<row>", "</row>", "<row/>", "<c>", "</c>", "<c/>", "<c r=\"B1\">", "<c r=\"AA9\" t=\"s\">", "<c t='b'>", "<c t=\"inlineStr\">", "<c t=\"str\" r=\"c2\">", "<c r=\"XFE1\">", "<c r=\"\">",
  "<v>", "<v>", "</v>", "</v>", "<v/>", "<is><t>", "</t></is>", "<t>", "</t>", "0", "1", "2", " 1 ", "0x1", "1e0", "-0", "1.0", "3",
];

const markup: unknown[] = [];
const body = (own: readonly string[], broken: boolean): string => soup(broken ? [...own, ...own, ...TEXT, ...BROKEN] : [...own, ...own, ...TEXT], 40);
for (let i = 0; i < 120; i++) markup.push(run("docx", { "word/document.xml": body(DOCX, i % 3 === 0) }));
for (let i = 0; i < 160; i++) {
  markup.push(run("xlsx", {
    "xl/sharedStrings.xml": `<sst><si><t>n</t></si><si><r><t>r\t1</t></r><rPh><t>x</t></rPh></si><si/>${soup(["<si>", "</si>", "<t>", "</t>", "<rPh>", "</rPh>", "s", "&amp;"], 10)}</sst>`,
    "xl/worksheets/sheet1.xml": `<sheetData>${body(XLSX, i % 8 === 0)}</row></sheetData>`,
  }));
}
for (let i = 0; i < 60; i++) {
  markup.push(run("pptx", { "ppt/slides/slide2.xml": body(PPTX, i % 4 === 0), "ppt/slides/slide10.xml": body(PPTX, false) }));
}
// Character budgets, in UTF-16 units.
for (let max = 0; max < 12; max++) {
  markup.push(run("docx", { "word/document.xml": "<w:p><w:t>ab\u{1F600}</w:t></w:p><w:p><w:t>cd</w:t></w:p>" }, max));
  markup.push(run("xlsx", { "xl/worksheets/sheet1.xml": "<row><c><v>ab</v></c><c r=\"D1\"><v/></c></row>" }, max + 8));
}
// Listed order, missing and external targets, a part listed twice.
const rels = `<Relationships><Relationship Id="a" Target="worksheets/x.xml"/><Relationship Id="b" Target="./worksheets/../worksheets/y.xml"/>
<Relationship Id="c" Target="worksheets/gone.xml"/><Relationship Id="d" Target="worksheets/x.xml" TargetMode="External"/><Relationship Id="" Target="worksheets/x.xml"/></Relationships>`;
const ids = ["a", "b", "c", "d", "z", ""];
for (let i = 0; i < 40; i++) {
  markup.push(run("xlsx", {
    "xl/workbook.xml": `<sheets>${Array.from({ length: rand(5) }, () => `<sheet name="${pick(["", "One", "T&amp;C"])}" r:id="${pick(ids)}"/>`).join("")}</sheets>`,
    "xl/_rels/workbook.xml.rels": i % 10 === 0 ? `${rels}<Relationship Id="e" Target="../../out"/>` : rels,
    "xl/worksheets/x.xml": "<row><c><v>x</v></c></row>",
    "xl/worksheets/y.xml": "<row><c><v>y</v></c></row>",
    "xl/worksheets/sheet3.xml": "<row><c><v>three</v></c></row>",
    "xl/worksheets/sheet1.xml": "<row><c><v>one</v></c></row>",
  }));
}

// Damage one archive: single bytes set, or cut to a length.
const base = archive({
  "word/document.xml": `<w:document><w:p><w:r><w:t>${"deflated words ".repeat(8)}</w:t></w:r></w:p></w:document>`,
  "s": "x",
});
const damaged: unknown[] = [];
const hit = (set: [number, number][], len = base.length) => {
  const data = base.slice(0, len);
  for (const [at, v] of set) if (at < len) data[at] = v;
  const out = attempt(() => extractOoxmlText("docx", data));
  damaged.push({ set, len, out });
};
for (let len = 0; len <= base.length; len += 3) hit([], len);
for (let i = 0; i < 700; i++) {
  hit(Array.from({ length: 1 + rand(2) }, (): [number, number] => [rand(base.length), pick([0, 1, 2, 8, 0x7f, 0xff, rand(256)])]));
}

const entities = [
  "", "plain", "a&amp;b", "&lt;&gt;&quot;&apos;", "&#65;&#x42;&#X43;", "&#x10FFFF;", "&#x110000;", "&#55296;", "&#0;", "&#;", "&#x;", "&;", "&", "a & b", "&AMP;", "&nbsp;",
  "&#0000000065;", "&#00000000065;", "&#x00000041;", "&#-1;", "&#+65;", "&abcdefghijk;", "&abcdefghijkl;", "&\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600};", "&\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600};",
  "&constructor;", "&__proto__;", "x&amp;&amp;y&#10;",
];
const attrs = [
  "", " a=\"1\"", "a='x' b=\"y\"", "a = \"1\"  b\n=\n'2'", "junk a=1 b=\"2\"", "a=\"1\"b=\"2\"", "a=\"un", "a=\"un b='v'", "=\"x\"", "a==\"x\"", "a=\"x\" a=\"y\"",
  "r:id=\"rId1\" name=\"A &amp; B\"", "a\u00a0=\u00a0\"n\"", "a\u0085=\"n\"", "\uFEFFa=\"b\"", "q\"=\"v\"", "a=\"&bad;\"", "a='>' b=\"<\"", "a= b=\"c\"",
];
const columns = ["A", "a", "Z", "AA", "AZ", "XFD", "XFE", "ZZZ", "AAAA", "A1", "ab12", "1", "", "A-1", "A1B", "\u00df1", "\u0131", "\ufb01", "\u00c4", "A\u0661"];
const parts: [string, string][] = [
  ["xl", "worksheets/sheet1.xml"], ["xl", "/xl/a"], ["ppt/slides", "../media/a.png"], ["xl", "../../etc"], ["", "a//./b/"], ["a/b", ""], ["a//b", "c"], ["xl", ".."], ["xl", "a/../../.."], ["/x/", "y"], ["xl", "//y"],
];

await Bun.write(join(import.meta.dir, "..", "tests", "fixtures", "ooxml_text.json"), JSON.stringify({
  markup,
  base: Buffer.from(base).toString("hex"),
  damaged,
  entities: entities.map((s) => ({ s, out: attempt(() => decodeXmlEntities(s)) })),
  attrs: attrs.map((s) => ({ s, out: attempt(() => Object.entries(xmlAttrs(s)).sort(([a], [b]) => (a < b ? -1 : 1))) })),
  columns: columns.map((s) => ({ s, out: columnIndex(s) })),
  parts: parts.map(([dir, target]) => ({ dir, target, out: attempt(() => resolvePartPath(dir, target)) })),
}) + "\n");
