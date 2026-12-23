// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the OLD app's side of the parts gallery: the same parts, sizes and states as
// native/crates/lucid-ui-kit/tests/parts_gallery.rs, as HTML drawn by the real desktop/renderer/styles.css with
// the same fonts. Shoot the pages in any Chromium at the size in each file's name and compare.
//
// bun native/fixtures/lucid-ui-kit/parts/ref.ts <out-dir>

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { icon } from "../../../../desktop/renderer/icons.ts";

const out = process.argv[2];
if (!out) throw new Error("usage: ref.ts <out-dir>");
mkdirSync(out, { recursive: true });
const root = join(import.meta.dir, "../../../..");
const fonts = join(root, "native/crates/lucid-ui-kit/fonts");
const font = (f: string) => `url(data:font/ttf;base64,${readFileSync(join(fonts, f)).toString("base64")})`;

// Pseudo-classes become classes too, so one page can show every state at once.
const css = readFileSync(join(root, "desktop/renderer/styles.css"), "utf8")
  .replaceAll(":focus-visible", ":is(:focus-visible,.is-focus)")
  .replaceAll(":focus-within", ":is(:focus-within,.is-focus)")
  .replace(/:focus(?![-\w])/g, ":is(:focus,.is-focus)")
  .replace(/:hover/g, ":is(:hover,.is-hover)")
  .replace(/(?<!-webkit-scrollbar-thumb):active/g, ":is(:active,.is-active)");

const STATES = ["", "is-hover", "is-focus", "is-hover is-active", "SELECTED", "DISABLED"];
export const COL = 150, LABEL = 110, HEAD = 28;

type Cell = (cls: string, dis: string) => string;
const btn = (kind: string, ic: string, label: string): Cell => (c, d) =>
  `<button class="btn-mini ${kind} ${c}" ${d}>${ic ? icon(ic, 12) : ""}${label}</button>`;
const ib = (cls: string, ic: string, n: number, on = ""): Cell => (c, d) =>
  `<button class="${cls} ${c.replace("SELECTED", on)}" ${d}>${icon(ic, n)}</button>`;
const box = (inner: Cell): Cell => (c, d) => `<div style="width:134px">${inner(c, d)}</div>`;

// id, row height, cell. Keep in step with ROWS in parts_gallery.rs.
const ROWS: [string, number, Cell][] = [
  ["button", 36, btn("", "refresh", "Refresh")],
  ["ok", 36, btn("ok", "", "Approve")],
  ["danger", 36, btn("danger", "trash", "Delete")],
  ["warn", 36, btn("warn", "", "Sign in")],
  ["armed", 36, btn("armed", "", "Really delete")],
  ["large", 38, (c, d) => `<button class="perm-btn ${c}" ${d}>Not now</button>`],
  ["primary", 38, (c, d) => `<button class="perm-btn ok ${c}" ${d}>Allow</button>`],
  ["refuse", 38, (c, d) => `<button class="perm-btn no ${c}" ${d}>Deny</button>`],
  ["outline", 38, (c, d) => `<button class="coach-btn ${c}" ${d}>Skip</button>`],
  ["link", 32, (c, d) => `<span style="font-size:12px"><button class="btn-link ${c}" ${d}>Open the guide</button></span>`],
  ["ghost", 40, ib("fb-x", "close", 16)],
  ["boxed", 36, (c, d) => `<div style="display:flex;height:24px"><button class="btn-mini btn-icon ${c}" ${d}>${icon("refresh", 14)}</button></div>`],
  ["small", 36, ib("side-new", "plus", 15)],
  ["window", 36, (c, d) => `<div class="win-ctrls" style="margin:0"><button class="${c}" ${d}>${icon("minus", 15)}</button><button class="close ${c}" ${d}>${icon("close", 14)}</button></div>`],
  ["rail", 54, (c, d) => `<div style="padding-left:12px"><button class="rail-btn ${c.replace("SELECTED", "active")}" ${d}>${icon("shield", 20)}<span class="badge">3</span></button></div>`],
  ["send", 50, (c, d) => `<div style="display:flex;gap:10px"><button class="send-btn ${c}" ${d}>${icon("send", 18)}</button><button class="send-btn stop ${c}" ${d}>${icon("square", 18)}</button></div>`],
  ["pill", 40, (c, d) => `<div class="titlebar" style="all:unset"><button class="tb-chip ${c}" ${d}>${icon("user", 13)}Persona</button></div>`],
  ["model", 40, (c, d) => `<div class="titlebar" style="all:unset;display:flex"><button class="model-badge ${c}" ${d}><span class="dot"></span><span>GPT-5.5</span></button></div>`],
  ["seg", 42, box((c, d) => `<div class="seg"><button class="${c.replace("SELECTED", "on")}" ${d}>Plan</button><button class="${c.replace("SELECTED", "on")}" ${d}>Act</button></div>`)],
  ["tabs", 56, box((c, d) => `<div class="insp-tabs" style="padding:8px 0"><button class="insp-tab sec ${c.replace("SELECTED", "active")}" ${d}>${icon("shield", 15)}Sec</button><button class="insp-tab mem ${c.replace("SELECTED", "active")}" ${d}>${icon("layers", 15)}Mem</button></div>`)],
  ["input", 48, box((c, d) => `<input class="prov-key ${c}" ${d} style="width:100%" value="sk-local-0042">`)],
  ["hint", 48, box((c, d) => `<input class="prov-key ${c}" ${d} style="width:100%" placeholder="Paste a key">`)],
  ["search", 50, box((c, d) => `<div class="cfg-search ${c}" ${d} style="margin:0">${icon("search", 15)}<input style="min-width:0" placeholder="Search"></div>`)],
  ["option", 52, box((c, d) => `<div class="cfg-opt ${c.replace("SELECTED", "on")}" ${d}><span class="tick">${icon("check", 13)}</span><span class="nm">Sonnet 5</span><span class="id">id0</span></div>`)],
  ["session", 72, box((c, d) => `<div class="sess ${c.replace("SELECTED", "active")}" ${d}><div class="t">Fix the parser and more</div><div class="m"><b>Opus</b> · 3 turns</div></div>`)],
  ["palette", 52, box((c, d) => `<div class="pal-item ${c.replace("is-hover", "sel").replace("SELECTED", "sel")}" ${d}>${icon("search", 17)}<span class="t">Settings</span><span class="hint">K</span></div>`)],
  ["file", 48, box((c, d) => `<button class="fb-item ${c}" ${d}>${icon("folder", 16)}<span class="fb-name">src</span></button>`)],
  ["menu", 42, box((c, d) => `<button class="ctx-it ${c}" ${d}><span>Copy</span><span class="kbd">Ctrl+C</span></button>`)],
];

const pages: Record<string, { w: number; h: number; body: string }> = {};
{
  let y = HEAD, body = "";
  ["Rest", "Hover", "Focus", "Pressed", "Selected", "Disabled"].forEach((s, i) => {
    body += `<div class="cap" style="left:${LABEL + i * COL}px;top:6px">${s}</div>`;
  });
  for (const [id, h, cell] of ROWS) {
    body += `<div class="cap" style="left:12px;top:${y + 10}px">${id}</div>`;
    STATES.forEach((s, i) => {
      const dis = s === "DISABLED";
      // styles.css dims a disabled .btn-mini only in some places; the kit always does, at the common .5.
      const own = ["send", "menu"].includes(id);
      const dim = dis && !own ? "opacity:.5;" : "";
      body += `<div style="position:absolute;left:${LABEL + i * COL}px;top:${y + 6}px;${dim}">${cell(dis ? "" : s, dis ? "disabled" : "")}</div>`;
    });
    y += h;
  }
  pages["states"] = { w: LABEL + 6 * COL, h: y + 8, body };
}

const at = (x: number, y: number, w: number, html: string) =>
  `<div style="position:absolute;left:${x}px;top:${y}px;width:${w}px">${html}</div>`;
const chip = (cls: string, n: string, l: string) => `<div class="chip ${cls}"><div class="n">${n}</div><div class="l">${l}</div></div>`;
pages["surfaces"] = {
  w: 900, h: 640,
  body:
    at(20, 20, 400, `<div class="chips" style="margin:0">${chip("q", "3", "Quarantined")}${chip("a", "12", "Awaiting review")}${chip("f", "1,204", "Findings")}${chip("g", "0", "Leaks")}</div>`) +
    at(20, 176, 400, `<div class="kvs" style="margin:0"><span class="kv">events <b>1,204</b></span><span class="kv">sinks <b>duckdb</b></span></div>`) +
    at(20, 216, 400, `<div style="display:flex;gap:7px">${[["trusted", "Trusted"], ["untrusted", "Untrusted"], ["suspicious", "Suspicious"], ["quarantined", "Quarantined"], ["low", "Low"]].map(([c, t]) => `<span class="pill ${c}">${t}</span>`).join("")}</div>`) +
    at(20, 250, 400, `<div style="display:flex;gap:7px">${[["ok", "Connected"], ["set", "2 keys"], ["none", "Not set"], ["warn", "Rotate"], ["danger", "Expired"], ["acct", "Work"]].map(([c, t]) => `<span class="abadge ${c}">${t}</span>`).join("")}</div>`) +
    at(20, 288, 400, `<div class="set-note" style="margin:0">${icon("shield", 13)}Keys stay on this machine, sealed in the vault. LUCID never writes one to a log, a prompt or a crash report.</div>`) +
    at(20, 372, 400, `<div class="set-note ok" style="margin:0">${icon("check", 13)}Every request to this provider goes through the gate.</div>`) +
    at(20, 428, 400, `<div class="set-note warn" style="margin:0">${icon("alertBadge", 13)}This key is 180 days old. Rotate it at the provider.</div>`) +
    at(20, 490, 400, `<div class="empty">No sessions yet. Start one with the plus button above the list.</div>`) +
    at(460, 20, 400, `<div class="acc open" style="margin:0"><div class="acc-head"><span class="ttl">Prompt cache</span><span class="count">3</span>${icon("chevron", 14, "chev")}</div><div class="acc-body"><div class="acc-inner"><div class="acc-pad"><span style="font-size:12px;color:var(--txt-2)">Hit rate over the last ten turns.</span></div></div></div></div>`) +
    at(460, 110, 400, `<div class="acc" style="margin:0"><div class="acc-head"><span class="ttl">Network diagnostics</span><span class="count">12</span>${icon("chevron", 14, "chev")}</div></div>`) +
    at(460, 170, 400, `<div class="prov" style="margin:0"><div class="prov-name" style="margin-bottom:10px">OpenAI</div><input class="prov-key" style="width:100%" placeholder="Paste a key"></div>`) +
    at(460, 290, 400, [
      `<div style="font-size:22px;font-weight:700;font-family:var(--mono);line-height:1.1;letter-spacing:-.01em;font-variant-numeric:tabular-nums slashed-zero;font-feature-settings:'zero' 1,'calt' 0">1,204.50 0O</div>`,
      `<div style="font-size:17px;font-weight:650">Title 17 / 650</div>`,
      `<div>Body 15 / 400. The quick brown fox jumps over 13 lazy dogs.</div>`,
      `<div style="font-size:14px;font-weight:600">Panel title 14 / 600</div>`,
      `<div style="font-size:13px;font-weight:550">Row title 13 / 550</div>`,
      `<div style="font-size:12.5px">Note 12.5 / 400, wraps at the measure it is given.</div>`,
      `<div style="font-size:11.5px">Label 11.5 / 400</div>`,
      `<div style="font-size:11.5px;font-variant-numeric:tabular-nums">Tabular 11:11 vs 08:48</div>`,
      `<div style="font-size:11px;letter-spacing:1.4px;text-transform:uppercase">Sessions</div>`,
      `<div class="mono" style="font-size:12.5px;line-height:1.5">let port = 8080; // 0O 1lI</div>`,
    ].map((x) => `<div style="margin-bottom:6px">${x}</div>`).join("")),
};

const toast = (tone: string, art: string, h: string, d: string, y: number, extra = "") =>
  at(500, y, 340, `<div class="toast ${tone}" style="position:relative"><div class="toast-card"><span class="toast-art">${art}</span><div class="toast-body"><div class="h">${h}<button>${icon("close", 14)}</button></div><div class="d">${d}</div>${extra}</div><i class="toast-prog" style="transform:scaleX(.5)"></i></div></div>`);
const SVG = `viewBox="0 0 36 36" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"`;
const OK = `<svg ${SVG}><circle cx="18" cy="18" r="11.5" stroke-width="1.4" opacity=".6"/><path d="M12 18.6l4.3 4.2 7.9-9.2"/></svg>`;
const DANGER = `<svg ${SVG}><g transform="translate(3.4 3.6) scale(1.2)" stroke-width="1.8"><path d="M12 3 5 5.6v5c0 4.3 3 7.6 7 9.4 4-1.8 7-5.1 7-9.4v-5z"/><path d="M12 8.6v4"/><path d="M12 15.6h.01"/></g></svg>`;
pages["floating"] = {
  w: 880, h: 560,
  body:
    at(30, 30, 172, `<div class="ctx-menu" style="position:static"><button class="ctx-it" disabled><span>Cut</span><span class="kbd">Ctrl+X</span></button><button class="ctx-it is-hover"><span>Copy</span><span class="kbd">Ctrl+C</span></button><button class="ctx-it"><span>Paste</span><span class="kbd">Ctrl+V</span></button><button class="ctx-it"><span>Select all</span><span class="kbd">Ctrl+A</span></button></div>`) +
    at(260, 30, 200, `<div class="popover show" style="position:static;width:200px;padding:12px"><span style="font-size:13px">Pick a model</span></div>`) +
    at(30, 220, 380, `<div class="share-dock" style="position:static;width:380px;height:240px"><div class="share-dock-head"><span class="share-dock-grip">${icon("layers", 15)}</span><span class="share-dock-title">Fleet</span><button class="share-dock-btn" style="border:0">${icon("close", 14)}</button></div><div style="padding:12px;font-size:12px;color:var(--txt-2)">Three lanes are running.</div></div>`) +
    toast("ok", OK, "Key saved", "OpenAI is ready. The key is sealed in the vault.", 30) +
    toast("danger", DANGER, "Sign-in failed", "The provider refused the code.", 150, `<div class="meta">HTTP 401</div><div class="acts"><button class="btn-mini">Try again</button></div>`),
};
pages["tip"] = {
  w: 360, h: 170,
  body:
    at(60, 110, 24, `<button class="side-new is-hover">${icon("plus", 15)}</button>`) +
    `<div id="tip" class="show" data-side="top" style="left:TIPX;top:auto;bottom:69px;position:absolute;transform:none"><div class="tt"><span>New session</span></div><div class="d">Start a fresh conversation in this workspace.</div></div>`.replace("TIPX", "8px").replace('data-side="top"', 'data-side="top" data-ax'),
};
const page = Array.from({ length: 14 }, (_, i) => `<div style="position:absolute;left:24px;top:${20 + i * 36}px;font-size:13px;color:var(--txt-2)">Line ${i + 1} of the page behind.</div>`).join("");
pages["dialog"] = {
  w: 760, h: 480,
  body: page + `<div class="modal-ov"><div class="modal"><div class="modal-icon">${icon("shield", 22)}</div><h3 class="modal-title">Unlock the vault</h3><p class="modal-desc">Your passphrase opens the keys for this session. LUCID forgets it when you quit.</p><div class="modal-field"><input class="prov-key" style="text-align:left" placeholder="Passphrase"></div><div class="modal-actions"><button class="btn-mini">Cancel</button><button class="btn-mini ok">Unlock</button></div></div></div>`,
};
pages["drawer"] = {
  w: 900, h: 420,
  body: page + `<div class="set-scrim"></div><aside id="settings" data-layout="panel"><div class="set-head"><span class="set-title">${icon("sliders", 16)}Settings</span><button class="fb-x">${icon("close", 16)}</button></div><div class="set-body"><div class="prov"><div class="prov-name" style="margin:0">Appearance</div></div></div></aside>`,
};

for (const theme of ["lucid-dark", "lucid-light", "evergreen"]) {
  for (const [name, p] of Object.entries(pages)) {
    const html = `<!doctype html><html data-theme="${theme}"><head><meta charset="utf-8"><style>
@font-face{font-family:Inter;src:${font("InterVariable.ttf")};font-weight:100 900}
@font-face{font-family:"Cascadia Code";src:${font("CascadiaMono.ttf")};font-weight:200 700}
${css}
*,*::before,*::after{animation:none!important;transition:none!important}
body{width:${p.w}px;height:${p.h}px;position:relative}
.cap{position:absolute;font-size:10.5px;color:var(--txt-4)}
</style></head><body>${p.body}</body></html>`;
    writeFileSync(join(out, `${name}-${theme}-${p.w}x${p.h}.html`), html);
  }
}
console.log(Object.entries(pages).map(([n, p]) => `${n} ${p.w}x${p.h}`).join(", "));
