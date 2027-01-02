// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_report.ts - P-SCHED.REPORT1 (ADR-0860): the HTML report of a scheduled run.
//
// The agent ends its last message with one fenced `lucid-report` block of JSON (reportInstructions says how); LUCID
// draws the page from it: a headline, what needs the user, what was done, tables, charts, and diagrams through the
// built-in lucid-sketch engine (tools/sketch). The model supplies facts, never markup, so every report looks the same
// and nothing it wrote reaches the page unescaped. A run whose answer has no readable block still gets a report: its
// own words, labeled as such, with the outcome LUCID measured.
//
// The page is one self-contained file that opens from disk: a CSP allows its own inline style and the one theme script
// (by hash) and nothing from the network. PURE except saveReport, newReportIn and openReport at the bottom.

import { mustOwn } from "./engine_owners.ts";
import { createHash } from "node:crypto";
import { spawn } from "node:child_process";
import { mkdirSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { renderSvg } from "../tools/sketch/render.ts";
import { normalizeSpec } from "../tools/sketch/spec.ts";
import { redactSecrets } from "./ask_lucid_screen.ts";
import type { RunOutcome } from "./scheduled_jobs.ts";

export const REPORT_FENCE = "lucid-report";
/** The most answer text kept for one run: the report block is at the end, so the tail is what matters. */
export const ANSWER_MAX = 600_000;

const LIMITS = { stats: 6, items: 40, tables: 8, columns: 10, rows: 200, charts: 6, points: 40, diagrams: 4, links: 8, short: 160, long: 2_000 };

export type Severity = "high" | "medium" | "low";
export interface ReportLink { label: string; url: string }
export interface ReportItem { title: string; detail: string; links: ReportLink[] }
export interface AttentionItem extends ReportItem { severity: Severity; action: string }
export interface ReportStat { label: string; value: string; note: string }
export interface ReportTable { title: string; columns: string[]; rows: string[][] }
export interface ReportChart { title: string; type: "bar" | "line" | "donut"; unit: string; data: { label: string; value: number }[] }
export interface ReportDiagram { heading: string; description: string; spec: unknown }
export interface JobReport {
  headline: string; summary: string;
  stats: ReportStat[]; attention: AttentionItem[]; done: ReportItem[]; next: string[];
  tables: ReportTable[]; charts: ReportChart[]; diagrams: ReportDiagram[];
}

/** What LUCID knows about the run itself. */
export interface ReportRun {
  agent: string; jobName: string; prompt: string; folder: string; model?: string;
  startedAt: number; endedAt: number; outcome: RunOutcome; error?: string;
}

/** Appended to the job's prompt when it asks for a report. */
export function reportInstructions(): string {
  return `

---
This is a scheduled, unattended run and the user wants a report of it. Do the work first. Then end your final message with exactly ONE fenced code block whose language is ${REPORT_FENCE}, holding one JSON object. LUCID turns it into an HTML page and opens it, so do not write a report file yourself for this. Shape (leave out what does not apply):

\`\`\`${REPORT_FENCE}
{
  "headline": "The verdict in one sentence",
  "summary": "Two or three plain sentences: what happened and what it means",
  "stats": [{ "label": "Fixes merged", "value": "3", "note": "all low risk" }],
  "attention": [{ "title": "Decision or problem waiting on the user", "detail": "why, and the options", "severity": "high|medium|low", "action": "exact command to run or sentence to say", "links": [{ "label": "PR 12", "url": "https://..." }] }],
  "done": [{ "title": "What you did", "detail": "how it was checked", "links": [] }],
  "tables": [{ "title": "Results", "columns": ["Item", "Status"], "rows": [["a", "ok"]] }],
  "charts": [{ "title": "Alerts by week", "type": "bar|line|donut", "unit": "", "data": [{ "label": "Dec 1", "value": 4 }] }],
  "diagrams": [{ "heading": "How it fits together", "description": "one sentence", "spec": { "nodes": [{ "id": "a", "title": "Queue", "subtitle": "what it does", "shape": "rect|ellipse|diamond|database|note", "color": "blue|purple|emerald|cyan|amber|rose|carbon" }], "edges": [{ "from": "a", "to": "b", "label": "sends" }] } }],
  "next": ["What should happen next"]
}
\`\`\`

Rules: report only what this run did or observed. Use a table for lists of like things, a chart only for real numbers, and a diagram (the lucid-sketch spec, 4 to 12 nodes) only when a flow or structure explains the result better than words. Put anything the user must decide or fix under "attention"; leave it empty when nothing is waiting. Never include secrets, tokens or passwords.`;
}

// ---------------------------------------------------------------- reading the agent's block

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj => (v && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : {});
const arr = (v: unknown, max: number): unknown[] => (Array.isArray(v) ? v.slice(0, max) : []);
/** Text as the page may show it: strings and numbers only, secrets masked, control and bidi characters gone, clipped. */
function text(v: unknown, max: number): string {
  if (typeof v !== "string" && typeof v !== "number" && typeof v !== "boolean") return "";
  const s = redactSecrets(String(v)).replace(/[\u0000-\u0008\u000b-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2060-\u2069\ufeff]/g, "").trim();
  return s.length > max ? `${s.slice(0, max - 3)}...` : s;
}
/** Absolute http(s) links only. */
function link(v: unknown): ReportLink | null {
  const o = obj(v);
  try {
    const u = new URL(String(o.url ?? ""));
    if ((u.protocol !== "https:" && u.protocol !== "http:") || u.username || u.password) return null;
    return { label: text(o.label, LIMITS.short) || u.hostname, url: u.href };
  } catch { return null; }
}
const links = (v: unknown): ReportLink[] => arr(v, LIMITS.links).map(link).filter((l): l is ReportLink => l !== null);
function item(v: unknown): ReportItem | null {
  if (typeof v === "string") { const title = text(v, LIMITS.long); return title ? { title, detail: "", links: [] } : null; }
  const o = obj(v), title = text(o.title, LIMITS.long);
  return title ? { title, detail: text(o.detail, LIMITS.long), links: links(o.links) } : null;
}

/** PURE: the agent's object as a report, every field checked and clipped; null when it says nothing. */
export function normalizeReport(raw: unknown): JobReport | null {
  const o = obj(raw);
  const r: JobReport = {
    headline: text(o.headline, 300), summary: text(o.summary, LIMITS.long),
    stats: arr(o.stats, LIMITS.stats).map((v) => ({ label: text(obj(v).label, LIMITS.short), value: text(obj(v).value, 40), note: text(obj(v).note, LIMITS.short) })).filter((s) => s.label && s.value),
    attention: arr(o.attention, LIMITS.items).flatMap((v) => {
      const it = item(v), sev = obj(v).severity;
      return it ? [{ ...it, severity: sev === "high" || sev === "low" ? sev : "medium", action: text(obj(v).action, LIMITS.long) }] : [];
    }),
    done: arr(o.done, LIMITS.items).map(item).filter((i): i is ReportItem => i !== null),
    next: arr(o.next, LIMITS.items).map((v) => text(v, LIMITS.long)).filter(Boolean),
    tables: arr(o.tables, LIMITS.tables).flatMap((v) => {
      const t = obj(v), columns = arr(t.columns, LIMITS.columns).map((c) => text(c, LIMITS.short));
      const rows = arr(t.rows, LIMITS.rows).filter(Array.isArray).map((row) => columns.map((_, i) => text((row as unknown[])[i], LIMITS.long)));
      return columns.length && rows.length ? [{ title: text(t.title, LIMITS.short), columns, rows }] : [];
    }),
    charts: arr(o.charts, LIMITS.charts).flatMap((v) => {
      const c = obj(v);
      const type = c.type === "line" || c.type === "donut" ? c.type : "bar";
      const data = arr(c.data, LIMITS.points).map((p) => ({ label: text(obj(p).label, 60), value: Number(obj(p).value) }))
        .filter((p) => Number.isFinite(p.value) && (type === "line" || p.value >= 0)); // a bar or a slice has no negative length
      return data.length && data.some((p) => p.value !== 0) ? [{ title: text(c.title, LIMITS.short), type, unit: text(c.unit, 16), data }] : [];
    }),
    diagrams: arr(o.diagrams, LIMITS.diagrams).map((v) => ({ heading: text(obj(v).heading, LIMITS.short), description: text(obj(v).description, 600), spec: maskSpec(obj(v).spec) })),
  };
  const says = r.headline || r.summary || r.attention.length || r.done.length || r.tables.length || r.charts.length;
  return says ? r : null;
}

/** A sketch spec with every string masked; its shape, limits and escaping are the sketch engine's. */
function maskSpec(v: unknown, depth = 0): unknown {
  if (typeof v === "string") return redactSecrets(v);
  if (!v || typeof v !== "object" || depth > 6) return typeof v === "object" ? null : v;
  if (Array.isArray(v)) return v.slice(0, 400).map((x) => maskSpec(x, depth + 1));
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, maskSpec(x, depth + 1)]));
}

/** PURE: the LAST report block of an answer, and the answer without it. */
export function parseReport(answer: string): { report: JobReport | null; rest: string } {
  const at = answer.lastIndexOf("```" + REPORT_FENCE);
  if (at < 0) return { report: null, rest: answer.trim() };
  const body = answer.slice(at + 3 + REPORT_FENCE.length);
  // The closing fence starts a line; a fence inside a JSON string never does (JSON strings hold no raw newline).
  const end = /\n[ \t]*```/.exec(body);
  const json = end ? body.slice(0, end.index) : body;
  let report: JobReport | null = null;
  try { report = normalizeReport(JSON.parse(json)); } catch { /* cut off or not JSON: the fallback page says so */ }
  return { report, rest: `${answer.slice(0, at)}${end ? body.slice(end.index + end[0].length) : ""}`.trim() };
}

// ---------------------------------------------------------------- the page

const esc = (s: string): string => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
/** Escaped text with `code`, **bold** and line breaks, nothing else. */
const rich = (s: string): string => esc(s).replace(/`([^`\n]+)`/g, "<code>$1</code>").replace(/\*\*([^*\n]+)\*\*/g, "<b>$1</b>").replace(/\n/g, "<br>");
const linkRow = (ls: readonly ReportLink[]): string => (ls.length ? `<p class="links">${ls.map((l) => `<a href="${esc(l.url)}" target="_blank" rel="noopener noreferrer">${esc(l.label)}</a>`).join("")}</p>` : "");
const n1 = (v: number): string => String(Math.round(v * 10) / 10);
const show = (v: number, unit: string): string => `${v.toLocaleString("en-US", { maximumFractionDigits: 2 })}${unit ? (/^[%°]/.test(unit) ? unit : ` ${unit}`) : ""}`;
const SERIES = 6;

function barChart(c: ReportChart): string {
  const max = Math.max(...c.data.map((p) => p.value));
  return `<div class="bars" role="img" aria-label="${esc(`${c.title}: ${c.data.map((p) => `${p.label} ${show(p.value, c.unit)}`).join(", ")}`)}">`
    + c.data.map((p) => `<span class="bl" title="${esc(p.label)}">${esc(p.label)}</span><span class="bt"><i style="width:${n1((p.value / max) * 100)}%"></i></span><span class="bv">${esc(show(p.value, c.unit))}</span>`).join("") + `</div>`;
}
function lineChart(c: ReportChart): string {
  const W = 640, H = 220, L = 56, R = 16, T = 14, B = 30;
  const vs = c.data.map((p) => p.value);
  const lo = Math.min(0, ...vs), hi = Math.max(0, ...vs);
  const x = (i: number): number => (c.data.length === 1 ? (L + W - R) / 2 : L + (i * (W - L - R)) / (c.data.length - 1));
  const y = (v: number): number => T + ((hi - v) * (H - T - B)) / (hi - lo);
  const pts = c.data.map((p, i) => `${n1(x(i))},${n1(y(p.value))}`);
  const every = Math.ceil(c.data.length / 7);
  const grid = [0, 0.25, 0.5, 0.75, 1].map((f) => { const v = lo + (hi - lo) * f; return `<line class="gl" x1="${L}" x2="${W - R}" y1="${n1(y(v))}" y2="${n1(y(v))}"/><text x="${L - 8}" y="${n1(y(v) + 4)}" text-anchor="end">${esc(v.toLocaleString("en-US", { maximumFractionDigits: 1 }))}</text>`; }).join("");
  return `<svg class="line" viewBox="0 0 ${W} ${H}" role="img" aria-label="${esc(c.title || "Line chart")}">${grid}`
    + `<polygon class="ar" points="${n1(x(0))},${n1(y(0))} ${pts.join(" ")} ${n1(x(c.data.length - 1))},${n1(y(0))}"/><polyline class="ln" points="${pts.join(" ")}"/>`
    + c.data.map((p, i) => `<circle cx="${n1(x(i))}" cy="${n1(y(p.value))}" r="4"><title>${esc(`${p.label}: ${show(p.value, c.unit)}`)}</title></circle>${i % every === 0 ? `<text x="${n1(x(i))}" y="${H - 8}" text-anchor="middle">${esc(p.label.slice(0, 12))}</text>` : ""}`).join("") + `</svg>`;
}
function donutChart(c: ReportChart): string {
  const total = c.data.reduce((s, p) => s + p.value, 0), R = 60, C = 2 * Math.PI * R;
  let at = 0;
  const arcs = c.data.map((p, i) => {
    const len = (p.value / total) * C;
    const s = `<circle class="s${i % SERIES}" cx="80" cy="80" r="${R}" stroke-dasharray="${n1(len)} ${n1(C - len)}" stroke-dashoffset="${n1(-at)}"/>`;
    at += len;
    return s;
  }).join("");
  return `<div class="donut"><svg viewBox="0 0 160 160" role="img" aria-label="${esc(c.title || "Donut chart")}"><g transform="rotate(-90 80 80)">${arcs}</g><text x="80" y="86" text-anchor="middle">${esc(total.toLocaleString("en-US", { maximumFractionDigits: 1 }))}</text></svg>`
    + `<ul>${c.data.map((p, i) => `<li><i class="s${i % SERIES}"></i><span>${esc(p.label)}</span><b>${esc(show(p.value, c.unit))}</b></li>`).join("")}</ul></div>`;
}
const chart = (c: ReportChart): string => `<figure class="panel">${c.title ? `<figcaption>${esc(c.title)}</figcaption>` : ""}${c.type === "line" ? lineChart(c) : c.type === "donut" ? donutChart(c) : barChart(c)}</figure>`;

/** Beyond these a diagram is not drawn: laying one out takes long, holds the next job up, and nobody reads it. */
const DRAWN = { nodes: 40, edges: 80 };

function diagram(d: ReportDiagram, i: number): string {
  const { spec } = normalizeSpec(d.spec);
  if (!spec.nodes.length) return "";
  const drawing = spec.nodes.length > DRAWN.nodes || spec.edges.length > DRAWN.edges
    ? `<p class="muted">This diagram is too large to draw here (more than ${DRAWN.nodes} boxes or ${DRAWN.edges} links).</p>`
    : `<div class="draw">${renderSvg(spec, { theme: "light", showTitle: false, idPrefix: `d${i}`, embed: true })}</div>`;
  return `<figure class="panel sketch">${d.heading ? `<figcaption>${esc(d.heading)}</figcaption>` : ""}${d.description ? `<p class="muted">${esc(d.description)}</p>` : ""}${drawing}</figure>`;
}

const table = (t: ReportTable): string => `${t.title ? `<h3>${esc(t.title)}</h3>` : ""}<div class="scroll"><table><thead><tr>${t.columns.map((c) => `<th>${esc(c)}</th>`).join("")}</tr></thead>`
  + `<tbody>${t.rows.map((r) => `<tr>${r.map((c) => `<td>${rich(c)}</td>`).join("")}</tr>`).join("")}</tbody></table></div>`;

const THEME_JS = `(function(){var r=document.documentElement,b=document.getElementById("theme"),k="lucid-report-theme",s=null;try{s=localStorage.getItem(k)}catch(e){}
function set(d){r.setAttribute("data-theme",d?"dark":"light");b.textContent=d?"Light mode":"Dark mode";b.setAttribute("aria-pressed",String(d));document.querySelectorAll("svg.sk").forEach(function(x){x.classList.toggle("sk-dark",d)})}
set(s==="dark");b.addEventListener("click",function(){var d=r.getAttribute("data-theme")!=="dark";set(d);try{localStorage.setItem(k,d?"dark":"light")}catch(e){}})})();`;

const CSS = `:root{--bg:#f5f7fb;--surface:#fff;--surface2:#f0f3f9;--text:#111827;--muted:#4b5563;--border:#dfe4ee;--accent:#2563eb;--good:#047857;--warn:#92400e;--bad:#b42318;--shadow:0 1px 2px rgba(17,24,39,.06),0 8px 24px rgba(17,24,39,.08);--ha:#1d4ed8;--hb:#7c3aed;--alt:#f8fafd;--head:#eef2f8;--c0:#2563eb;--c1:#7c3aed;--c2:#059669;--c3:#d97706;--c4:#dc2626;--c5:#0891b2}
[data-theme=dark]{--bg:#0b1020;--surface:#131a2b;--surface2:#1a2337;--text:#eef1f7;--muted:#b3bccd;--border:#2b3650;--accent:#7aa7ff;--good:#4ade80;--warn:#fbbf24;--bad:#ff8f85;--shadow:0 1px 2px rgba(0,0,0,.4),0 8px 24px rgba(0,0,0,.35);--ha:#1e3a8a;--hb:#5b21b6;--alt:#161e31;--head:#1a2338;--c0:#7aa7ff;--c1:#b794f6;--c2:#34d399;--c3:#fbbf24;--c4:#f87171;--c5:#22d3ee}
*{box-sizing:border-box}html{scroll-behavior:smooth;scroll-padding-top:76px}
body{margin:0;background:var(--bg);color:var(--text);font:17px/1.6 "Segoe UI",-apple-system,BlinkMacSystemFont,Roboto,"Helvetica Neue",Arial,sans-serif;overflow-wrap:break-word}
a{color:var(--accent)}.wrap{max-width:1080px;margin:0 auto;padding:0 22px}.muted{color:var(--muted)}
.top{position:sticky;top:0;z-index:5;background:var(--surface);border-bottom:1px solid var(--border)}.top .wrap{display:flex;align-items:center;gap:20px;height:60px}
.brand{font-weight:800;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}.brand span{color:var(--accent)}
.top nav{margin-left:auto;display:flex;gap:20px;flex:none}.top nav a{color:var(--muted);font-size:15px;font-weight:600;text-decoration:none;white-space:nowrap}.top nav a:hover{color:var(--text)}
#theme{flex:none;font:inherit;font-size:15px;font-weight:700;color:var(--text);background:var(--surface2);border:1px solid var(--border);border-radius:10px;padding:8px 14px;cursor:pointer;white-space:nowrap}
.hero{background:linear-gradient(135deg,var(--ha),var(--hb));color:#fff;padding:44px 0 104px}.when{font-size:14px;font-weight:700;letter-spacing:.08em;text-transform:uppercase;opacity:.88;margin:0 0 10px}
h1{font-size:clamp(27px,4.2vw,42px);line-height:1.15;letter-spacing:-.02em;margin:0 0 12px}.hero .sum{font-size:18.5px;max-width:780px;margin:0;opacity:.95}
section{padding:26px 0 0}.lift{margin-top:-68px;padding:0}.card{background:var(--surface);border:1px solid var(--border);border-radius:20px;box-shadow:var(--shadow);padding:28px 30px}
.kick{font-size:13px;font-weight:800;letter-spacing:.08em;text-transform:uppercase;color:var(--accent);margin:0}h2{font-size:clamp(23px,3vw,30px);letter-spacing:-.01em;margin:2px 0 14px}h3{font-size:19px;margin:22px 0 10px}
.stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;margin:4px 0 18px}.stat{background:var(--surface2);border:1px solid var(--border);border-radius:14px;padding:14px 16px}.stat b{display:block;font-size:27px;line-height:1.2}.stat span{display:block;font-weight:600}.stat i{display:block;font-style:normal;font-size:14.5px;color:var(--muted)}
.asks{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:16px}.ask{border:2px solid var(--border);border-left:6px solid var(--warn);border-radius:16px;padding:16px 18px;min-width:0}.ask.high{border-left-color:var(--bad)}.ask.low{border-left-color:var(--accent)}
.sev{font-size:12.5px;font-weight:800;letter-spacing:.07em;text-transform:uppercase;color:var(--warn);margin:0}.high .sev{color:var(--bad)}.low .sev{color:var(--accent)}.ask h3{margin:4px 0 6px}.ask p{margin:0 0 8px}
pre{margin:8px 0;padding:10px 12px;border-radius:10px;border:1px solid var(--border);background:var(--surface2);font:13.5px/1.55 Consolas,Menlo,monospace;white-space:pre-wrap;overflow-wrap:anywhere}code{font:.9em Consolas,Menlo,monospace;background:var(--surface2);border-radius:5px;padding:1px 5px}
.links{display:flex;flex-wrap:wrap;gap:4px 16px;margin:6px 0 0}.clear{border:1px solid var(--border);border-left:6px solid var(--good);border-radius:14px;padding:14px 18px;margin:0;font-weight:600}
.done{list-style:none;margin:0;padding:0}.done li{position:relative;padding:12px 0 12px 34px;border-top:1px solid var(--border)}.done li:first-child{border-top:0}.done li::before{content:"\\2713";position:absolute;left:4px;top:12px;color:var(--good);font-weight:800}.done p{margin:2px 0 0;color:var(--muted)}
.scroll{overflow-x:auto;border:1px solid var(--border);border-radius:14px}table{width:100%;border-collapse:collapse;font-size:16px}th,td{text-align:left;vertical-align:top;padding:10px 14px;border-bottom:1px solid var(--border);min-width:110px}th{background:var(--head);font-size:14px;white-space:nowrap}tbody tr:nth-child(even){background:var(--alt)}tbody tr:last-child td{border-bottom:0}
.figs{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(420px,100%),1fr));gap:16px}.panel{margin:0;border:1px solid var(--border);border-radius:16px;padding:16px 18px;min-width:0}.panel figcaption{font-weight:700;margin-bottom:10px}.panel .muted{margin:0 0 10px}.sketch{margin-top:16px}.sketch:first-child{margin-top:0}
.bars{display:grid;grid-template-columns:minmax(0,34%) 1fr auto;gap:8px 12px;align-items:center;font-size:15px}.bl{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.bt{height:16px;border-radius:8px;background:var(--surface2);overflow:hidden}.bt i{display:block;height:100%;min-width:3px;border-radius:8px;background:linear-gradient(90deg,var(--c0),var(--c1))}.bv{font-weight:700;white-space:nowrap}
.line{width:100%;height:auto}.line text{font-size:12px;fill:var(--muted)}.gl{stroke:var(--border)}.ln{fill:none;stroke:var(--c0);stroke-width:3;stroke-linejoin:round}.ar{fill:var(--c0);opacity:.12}.line circle{fill:var(--surface);stroke:var(--c0);stroke-width:2.5}
.donut{display:flex;flex-wrap:wrap;align-items:center;gap:22px}.donut svg{width:160px;flex:none}.donut circle{fill:none;stroke-width:24}.donut text{font-size:24px;font-weight:800;fill:var(--text)}.donut ul{list-style:none;margin:0;padding:0;flex:1 1 180px;min-width:0}.donut li{display:grid;grid-template-columns:12px minmax(0,1fr) auto;gap:10px;align-items:center;padding:4px 0}.donut li i{width:12px;height:12px;border-radius:4px}.donut li span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
${[0, 1, 2, 3, 4, 5].map((i) => `circle.s${i}{stroke:var(--c${i})}i.s${i}{background:var(--c${i})}`).join("")}
.draw{overflow-x:auto;border-radius:12px}.draw svg{display:block;width:100%;height:auto;max-height:560px;min-width:560px}
.facts{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;margin:0}.facts div{min-width:0}.facts dt{font-size:13px;font-weight:700;letter-spacing:.05em;text-transform:uppercase;color:var(--muted)}.facts dd{margin:0;overflow-wrap:anywhere}
details{margin-top:18px}summary{cursor:pointer;font-weight:700}footer{padding:30px 0 44px;color:var(--muted);font-size:14.5px;text-align:center}
@media(max-width:760px){.top nav{display:none}#theme{margin-left:auto}.card{padding:20px 18px}}@media print{.top{display:none}.card{box-shadow:none}}`;

const OUTCOME_WORDS: Partial<Record<RunOutcome, string>> = { ok: "Finished", error: "Stopped with an error", timeout: "Stopped at its time limit" };
function duration(ms: number): string {
  const m = Math.floor(ms / 60_000);
  return m < 1 ? `${Math.max(1, Math.round(ms / 1000))} sec` : m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
}

/** PURE: the page for one run, from the agent's final answer and what LUCID measured. */
export function renderReport(run: ReportRun, answer: string): { html: string; headline: string } {
  const { report, rest } = parseReport(answer);
  const failed = run.outcome !== "ok";
  const words = OUTCOME_WORDS[run.outcome] ?? run.outcome;
  const r: JobReport = report ?? { headline: "", summary: "", stats: [], attention: [], done: [], next: [], tables: [], charts: [], diagrams: [] };
  const headline = r.headline || (failed ? `${words}. ${run.agent} did not finish this run.` : `${run.agent} finished its run.`);
  const summary = r.summary || (report ? "" : rest ? "The agent did not send a structured report for this run, so its own answer is shown below." : "The agent sent no answer for this run.");
  // The outcome is LUCID's own measurement: a run that failed always says so first, whatever the agent wrote.
  const attention: AttentionItem[] = failed
    ? [{ title: words, detail: text(run.error, LIMITS.long) || "Open the agent in Fleet to see where it stopped.", severity: "high", action: "", links: [] }, ...r.attention]
    : r.attention;
  const rank = { high: 0, medium: 1, low: 2 };
  attention.sort((a, b) => rank[a.severity] - rank[b.severity]);
  const when = new Date(run.startedAt);
  const section = (id: string, kick: string, title: string, body: string): string => `<section id="${id}"><div class="wrap"><div class="card"><p class="kick">${kick}</p><h2>${esc(title)}</h2>${body}</div></div></section>`;
  const figs = r.diagrams.map(diagram).join("");
  const parts: { id: string; nav: string; html: string }[] = [];
  if (r.done.length) parts.push({ id: "done", nav: "Done", html: section("done", "What was done", `${r.done.length} ${r.done.length === 1 ? "thing" : "things"} finished`, `<ul class="done">${r.done.map((d) => `<li><b>${rich(d.title)}</b>${d.detail ? `<p>${rich(d.detail)}</p>` : ""}${linkRow(d.links)}</li>`).join("")}</ul>`) });
  if (r.charts.length || r.tables.length) parts.push({ id: "numbers", nav: "Details", html: section("numbers", "Details", "The numbers behind it", `${r.charts.length ? `<div class="figs">${r.charts.map(chart).join("")}</div>` : ""}${r.tables.map(table).join("")}`) });
  if (figs) parts.push({ id: "picture", nav: "Diagram", html: section("picture", "Diagram", "How it fits together", figs) });
  if (r.next.length) parts.push({ id: "next", nav: "Next", html: section("next", "What next", "What happens from here", `<ul>${r.next.map((x) => `<li>${rich(x)}</li>`).join("")}</ul>`) });
  if (!report && rest) parts.push({ id: "answer", nav: "Answer", html: section("answer", "In the agent's words", "Its answer", `<p>${rich(text(rest, 60_000))}</p>`) });
  const fact = (k: string, v: string): string => `<div><dt>${k}</dt><dd>${esc(v)}</dd></div>`;
  parts.push({ id: "run", nav: "This run", html: section("run", "This run", run.jobName, `<dl class="facts">${fact("Result", words)}${fact("Started", when.toLocaleString())}${fact("Took", duration(run.endedAt - run.startedAt))}${run.model ? fact("Model", run.model) : ""}${fact("Folder", run.folder)}</dl><details><summary>Instructions it was given</summary><pre>${esc(text(run.prompt, 8_000))}</pre></details>`) });
  const asks = attention.length
    ? `<div class="asks">${attention.map((a) => `<article class="ask ${a.severity}"><p class="sev">${a.severity} priority</p><h3>${rich(a.title)}</h3>${a.detail ? `<p>${rich(a.detail)}</p>` : ""}${a.action ? `<pre>${esc(a.action)}</pre>` : ""}${linkRow(a.links)}</article>`).join("")}</div>`
    : `<p class="clear">${report ? "Nothing is waiting on you." : "The agent did not list anything that needs you. Check its answer below."}</p>`;
  const stats = r.stats.length ? `<div class="stats">${r.stats.map((s) => `<div class="stat"><b>${esc(s.value)}</b><span>${esc(s.label)}</span>${s.note ? `<i>${esc(s.note)}</i>` : ""}</div>`).join("")}</div>` : "";
  const csp = `default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-${createHash("sha256").update(THEME_JS).digest("base64")}'; base-uri 'none'; form-action 'none'`;
  const html = `<!DOCTYPE html>
<html lang="en-US" data-theme="light">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<title>${esc(`${run.agent}: ${when.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" })}`)}</title>
<style>${CSS}</style>
</head>
<body>
<header class="top"><div class="wrap"><div class="brand">${esc(run.agent)} <span>Report</span></div><nav><a href="#needs">Needs you</a>${parts.map((p) => `<a href="#${p.id}">${p.nav}</a>`).join("")}</nav><button type="button" id="theme" aria-pressed="false">Dark mode</button></div></header>
<div class="hero"><div class="wrap"><p class="when">${esc(when.toLocaleString("en-US", { weekday: "short", month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit" }))}</p><h1>${esc(headline)}</h1>${summary ? `<p class="sum">${rich(summary)}</p>` : ""}</div></div>
<main>
<section class="lift" id="needs"><div class="wrap"><div class="card"><p class="kick">Needs your attention</p><h2>${attention.length ? `${attention.length} ${attention.length === 1 ? "item" : "items"} waiting on you` : "All clear"}</h2>${stats}${asks}</div></div></section>
${parts.map((p) => p.html).join("\n")}
</main>
<footer>Written by ${esc(run.agent)}, drawn by LUCID Agent IDE. This page loads nothing from the network.</footer>
<script>${THEME_JS}</script>
</body>
</html>
`;
  return { html, headline };
}

// ---------------------------------------------------------------- files

/** Where reports are kept, one folder per agent under it: LUCID's data root, which a sandboxed agent cannot write
 *  (~/.omp, which it can, only for a standalone engine). */
export function reportsRoot(): string { return join(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), "job-reports"); }

const slug = (s: string): string => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "agent";

/** Write one run's page and return its absolute path. The name carries the start to the second and the job id, so two
 *  runs never share a file. Throws when the folder cannot be written; the caller records that on the run. */
export function saveReport(agent: string, jobId: string, startedAt: number, html: string): string {
  mustOwn("jobs");
  const d = new Date(startedAt);
  const two = (n: number): string => String(n).padStart(2, "0");
  const dir = join(reportsRoot(), slug(agent));
  mkdirSync(dir, { recursive: true });
  const file = join(dir, `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}_${two(d.getHours())}${two(d.getMinutes())}${two(d.getSeconds())}_${slug(jobId)}.html`);
  writeFileSync(file, html, { encoding: "utf8", mode: 0o600 });
  return file;
}

/** The newest HTML file the run itself left in the Agent's own `reports` folder (an Agent that writes its own reports),
 *  or null. */
export function newReportIn(folder: string, since: number): string | null {
  const dir = join(folder, "reports");
  let best: { path: string; at: number } | null = null;
  try {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      if (!e.isFile() || !/\.html?$/i.test(e.name)) continue;
      const path = join(dir, e.name), at = statSync(path).mtimeMs;
      if (at >= since && (!best || at > best.at)) best = { path, at };
    }
  } catch { /* no reports folder */ }
  return best?.path ?? null;
}

/** The OS command that opens a file with its default app: a fixed program by its own path, the file as one argv
 *  element (no shell). */
export function openCommand(file: string, platform: NodeJS.Platform = process.platform, env: Record<string, string | undefined> = process.env): string[] {
  if (platform === "win32") return [`${env.SystemRoot || env.windir || "C:\\Windows"}\\explorer.exe`, file];
  if (platform === "darwin") return ["/usr/bin/open", file];
  return ["/usr/bin/xdg-open", file];
}

/** Open a report in the user's browser. LUCID_JOB_REPORT_OPEN=0 keeps QA engines and CI from opening windows. */
export function openReport(file: string): void {
  if (process.env.LUCID_JOB_REPORT_OPEN === "0") return;
  const [cmd, ...args] = openCommand(file);
  const child = spawn(cmd!, args, { detached: true, stdio: "ignore" });
  child.on("error", (e) => console.error(`[jobs] could not open ${file}: ${e.message}`));
  child.unref();
}
