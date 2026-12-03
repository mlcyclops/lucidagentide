// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { renderHtml } from "./html.ts";
import { esc, renderSvg } from "./render.ts";
import { hashString, mulberry32 } from "./rough.ts";
import { normalizeDoc, normalizeSpec } from "./spec.ts";

const demo = () => normalizeSpec({
  title: "Demo",
  subtitle: "A small system",
  legend: true,
  nodes: [
    { id: "user", title: "User", subtitle: "browser", shape: "ellipse", color: "client", step: 1 },
    { id: "api", title: "API", subtitle: "REST", shape: "rect", fill: "hachure" },
    { id: "router", title: "Router", shape: "diamond", color: "purple" },
    { id: "db", title: "Store", subtitle: "Postgres", shape: "database" },
    { id: "memo", title: "Note", subtitle: "remember me", shape: "note" },
  ],
  edges: [
    { from: "user", to: "api", label: "request", step: 1 },
    { from: "api", to: "router" },
    { from: "router", to: "db", style: "dashed", label: "write" },
    { from: "db", to: "api", style: "dotted" },
  ],
  zones: [{ id: "backend", label: "Backend", nodes: ["api", "router", "db"] }],
}).spec;

const EVIL = `<script>alert(1)</script>"'&<img src=x onerror=alert(2)>`;
const evil = () => normalizeSpec({
  title: EVIL,
  subtitle: EVIL,
  nodes: [{ id: 'a"><script>', title: EVIL, subtitle: EVIL, zone: EVIL, color: 'red" onload="x' }, { id: "b", title: "b" }],
  edges: [{ from: 'a"><script>', to: "b", label: EVIL, color: "javascript:alert(1)" }],
  zones: [{ id: "z", label: EVIL, nodes: ["b"] }],
  legend: [{ color: "blue", label: EVIL }],
}).spec;

/** Walk `markup` tag by tag (no regex filtering): the lowercase name of every tag, and how many `<` or `>`
 *  sit outside a well-formed tag. Escaped document text adds to neither. */
function scanMarkup(markup: string): { tags: string[]; stray: number } {
  const tags: string[] = [];
  let stray = 0;
  let i = 0;
  while (i < markup.length) {
    const ch = markup[i]!;
    if (ch === ">") { stray++; i++; continue; }
    if (ch !== "<") { i++; continue; }
    const end = markup.indexOf(">", i + 1);
    const nextOpen = markup.indexOf("<", i + 1);
    if (end < 0 || (nextOpen >= 0 && nextOpen < end)) { stray++; i++; continue; }
    const name = markup.slice(i + 1, end).replace(/^\//, "").split(/[\s/>]/, 1)[0]!.toLowerCase();
    if (/^[a-z!][\w:-]*$/.test(name)) tags.push(name);
    else stray++;
    i = end + 1;
  }
  return { tags, stray };
}
/** Tags an injected label would bring; the renderer itself never emits them outside its one script. */
const FORBIDDEN_TAGS = ["script", "img", "iframe", "object", "embed", "a", "foreignobject"];
/** The text between the first `open` and the next `close` (indexOf, not a regex). */
function between(text: string, open: string, close: string): string {
  const start = text.indexOf(open);
  if (start < 0) throw new Error(`no ${open}`);
  const end = text.indexOf(close, start + open.length);
  if (end < 0) throw new Error(`no ${close} after ${open}`);
  return text.slice(start + open.length, end);
}
/** `text` without each `open`...`close` block (indexOf, not a regex). */
function withoutBlocks(text: string, open: string, close: string): string {
  let out = "";
  let at = 0;
  for (let start = text.indexOf(open); start >= 0; start = text.indexOf(open, at)) {
    const end = text.indexOf(close, start + open.length);
    if (end < 0) break;
    out += text.slice(at, start);
    at = end + close.length;
  }
  return out + text.slice(at);
}

describe("seeded pen", () => {
  test("mulberry32 and hashString are stable", () => {
    const a = mulberry32(hashString("node-a"));
    const b = mulberry32(hashString("node-a"));
    const seq = Array.from({ length: 5 }, () => a());
    expect(seq).toEqual(Array.from({ length: 5 }, () => b()));
    expect(seq.every((x) => x >= 0 && x < 1)).toBe(true);
    expect(hashString("a")).not.toBe(hashString("b"));
    expect(mulberry32(1)()).not.toBe(mulberry32(2)());
  });
});

describe("renderSvg", () => {
  test("the same spec always renders the same bytes", () => {
    expect(renderSvg(demo())).toBe(renderSvg(demo()));
    expect(renderSvg(demo(), { theme: "dark", static: true, font: "clean" })).toBe(renderSvg(demo(), { theme: "dark", static: true, font: "clean" }));
  });

  test("a different seed or font changes the ink", () => {
    const spec = demo();
    expect(renderSvg({ ...spec, seed: 7 })).not.toBe(renderSvg(spec));
    expect(renderSvg(spec, { font: "clean" })).not.toBe(renderSvg(spec));
  });

  test("labels, titles, ids and colors cannot inject markup", () => {
    const svg = renderSvg(evil());
    expect(svg).not.toMatch(/<script/i);
    expect(svg).not.toMatch(/<img/i);
    expect(svg).not.toContain('"><script');
    expect(svg).toContain("&lt;script&gt;");
    expect(svg).toContain("&quot;");
    expect(svg).not.toContain("javascript:");
    const scan = scanMarkup(svg);
    expect(scan.stray).toBe(0);
    expect(scan.tags.filter((t) => FORBIDDEN_TAGS.includes(t))).toEqual([]);
  });

  test("is self-contained: the only URL is the SVG namespace, internal references only", () => {
    const svg = renderSvg(demo());
    expect(svg.match(/https?:\/\/[^"'\s)]*/g)).toEqual(["http://www.w3.org/2000/svg"]);
    expect(svg).not.toMatch(/\b(src|href)=/);
    expect(svg).not.toMatch(/url\((?!#)/);
    expect(renderSvg(demo(), { embed: true })).not.toContain("http");
  });

  test("hand-built specs with control characters still produce clean XML text", () => {
    const spec = demo();
    spec.title = "bad\u0001title\u0008";
    expect(renderSvg(spec)).not.toMatch(/[\u0000-\u0008\u000B\u000C\u000E-\u001F]/);
  });

  test("theme classes and the prefers-color-scheme rule", () => {
    expect(renderSvg(demo(), { theme: "light" })).toContain("sk-light");
    expect(renderSvg(demo(), { theme: "dark" })).toContain("sk-dark");
    const auto = renderSvg(demo());
    expect(auto).toContain("sk-auto");
    expect(auto).toContain("prefers-color-scheme:dark");
    expect(renderSvg(demo(), { theme: "neon" as never })).toContain("sk-auto");
  });

  test("static output has no animation, live output draws in and flows", () => {
    const live = renderSvg(demo());
    expect(live).toMatch(/class="[^"]*sk-live/);
    expect(live).toContain("animateMotion");
    expect(live).toContain("prefers-reduced-motion");
    const fixed = renderSvg(demo(), { static: true });
    expect(fixed).not.toMatch(/class="[^"]*sk-live/);
    expect(fixed).not.toContain("animateMotion");
  });

  test("badges, label pills, legend and hachure show up when asked for", () => {
    const svg = renderSvg(demo());
    expect((svg.match(/class="sk-badge sk-fade"/g) ?? []).length).toBe(2);
    expect((svg.match(/class="sk-pill"/g) ?? []).length).toBe(2);
    expect((svg.match(/class="sk-lsw"/g) ?? []).length).toBe(demo().legend.length);
    expect(svg).toContain("<clipPath");
    expect(svg).toContain("sk-hatch");
    expect(svg).toContain('class="sk-zl');
    expect(svg).toContain('class="sk-line sk-fade sk-dash"');
    expect(svg).toContain('class="sk-line sk-fade sk-dot"');
    const plain = renderSvg(normalizeSpec({ nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "b" }] }).spec);
    expect(plain).not.toContain("<clipPath");
    expect(plain).not.toContain("sk-badge sk-fade");
    expect(plain).not.toContain('class="sk-pill"');
  });

  test("showTitle false leaves the title out and the idPrefix namespaces clip ids", () => {
    const spec = demo();
    expect(renderSvg(spec)).toContain('class="sk-title"');
    expect(renderSvg(spec, { showTitle: false })).not.toContain('class="sk-title"');
    expect(renderSvg(spec, { idPrefix: "first" })).toContain('id="first-k');
  });

  test("an empty diagram renders a placeholder instead of throwing", () => {
    expect(renderSvg(normalizeSpec({}).spec)).toContain("Empty diagram");
  });

  test("esc escapes the five XML specials", () => {
    expect(esc(`<a href="x">'&'</a>`)).toBe("&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
  });
});

describe("renderHtml", () => {
  const doc = () => normalizeDoc({
    title: "Repo tour",
    subtitle: "How it fits together",
    diagrams: [
      { id: "context", heading: "Context", description: "Who talks to the system.", spec: { nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "b" }] } },
      { id: "flow", heading: "Request flow", description: "One request, end to end.", spec: demo() },
    ],
  }).doc;

  test("one page, a section per diagram, deterministic", () => {
    const html = renderHtml(doc());
    expect(html).toBe(renderHtml(doc()));
    expect(html.startsWith("<!doctype html>")).toBe(true);
    expect((html.match(/<section class="dg"/g) ?? []).length).toBe(2);
    expect(html).toContain("<h1>Repo tour</h1>");
    expect(html).toContain("<h2>Request flow</h2>");
    expect(html).toContain("<p>One request, end to end.</p>");
    expect((html.match(/data-act="svg"/g) ?? []).length).toBe(2);
    expect(html).toContain('data-file="flow.svg"');
    expect(html).toContain("Download SVG");
    expect(html).toContain("Pause flow");
    expect(html).toContain("id=\"sk-theme\"");
    expect(html).toContain("e.code!=='Space'");
  });

  test("ids stay unique across the diagrams on one page", () => {
    const html = renderHtml(doc());
    const ids = [...html.matchAll(/(?<![\w-])id="([^"]+)"/g)].map((m) => m[1]!);
    expect(new Set(ids).size).toBe(ids.length);
  });

  test("zero external resources", () => {
    const html = renderHtml(doc());
    expect(html).not.toMatch(/https?:|\/\/[a-z]/i);
    expect(html).not.toMatch(/<[^<>]+\s(src|href)=/i);
    expect(html).not.toMatch(/url\((?!#)/);
    expect(html).not.toMatch(/@import|<link|<iframe|<img/i);
  });

  test("exactly one script, constant, free of document text", () => {
    const evilDoc = normalizeDoc({ title: EVIL, subtitle: EVIL, diagrams: [{ id: 'x"><script>', heading: EVIL, description: EVIL, spec: evil() }] }).doc;
    const html = renderHtml(evilDoc);
    expect(scanMarkup(html).tags.filter((t) => t === "script")).toEqual(["script", "script"]); // one open, one close
    const script = between(html, "<script>", "</script>");
    expect(script).not.toContain("alert");
    expect(script).not.toContain("onerror");
    expect(script).toBe(between(renderHtml(doc()), "<script>", "</script>"));
    const outside = withoutBlocks(withoutBlocks(html, "<script>", "</script>"), "<style>", "</style>");
    const scan = scanMarkup(outside);
    expect(scan.stray).toBe(0);
    expect(scan.tags.filter((t) => FORBIDDEN_TAGS.includes(t))).toEqual([]);
  });

  test("theme, static and a single untitled diagram", () => {
    expect(renderHtml(doc(), { theme: "dark" })).toContain('data-theme="dark"');
    const fixed = renderHtml(doc(), { static: true });
    expect(fixed).not.toContain('id="sk-flow"');
    expect(fixed).not.toContain("animateMotion");
    const single = renderHtml(normalizeDoc({ title: "Solo", nodes: [{ id: "a" }, { id: "b" }], edges: [{ from: "a", to: "b" }] }).doc);
    expect(single).toContain("<h1>Solo</h1>");
    expect(single).not.toContain("<h2>");
    expect((single.match(/<section class="dg"/g) ?? []).length).toBe(1);
  });
});
