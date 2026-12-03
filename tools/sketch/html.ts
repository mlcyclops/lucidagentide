// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/html.ts - renderHtml(doc, opts): one standalone page holding one or several diagrams as sections.
// Zero external resources. The only script is the constant CONTROLS below (theme toggle, flow play/pause, zoom and
// pan, SVG download); no user text is ever placed inside it, and all user text elsewhere goes through esc().

import type { FontMode } from "./layout.ts";
import { esc, renderSvg, themeOf } from "./render.ts";
import type { SketchDoc, Theme } from "./spec.ts";

export interface HtmlOptions {
  theme?: Theme;
  /** No draw-in animation and no flow particles (the Pause flow button is left out). */
  static?: boolean;
  font?: FontMode;
}

const PAGE_LIGHT = "--pbg:#f2f0e9;--pcard:#fffefb;--pink:#1d1c1a;--pmute:#6a665d;--pline:#ddd8cb;--pacc:#0070f3;--pshadow:rgba(40,34,14,.28);";
const PAGE_DARK = "--pbg:#0d0f12;--pcard:#14161a;--pink:#ecebe6;--pmute:#9d9a92;--pline:#2c3038;--pacc:#4aa3ff;--pshadow:rgba(0,0,0,.6);";

const PAGE_CSS = [
  `:root{${PAGE_LIGHT}color-scheme:light}`,
  `@media (prefers-color-scheme:dark){:root[data-theme=auto]{${PAGE_DARK}color-scheme:dark}}`,
  `:root[data-theme=dark]{${PAGE_DARK}color-scheme:dark}`,
  "*{box-sizing:border-box}",
  'body{margin:0;background:var(--pbg);color:var(--pink);font:15px/1.55 "Segoe UI",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif}',
  ".bar{position:sticky;top:0;z-index:5;display:flex;align-items:center;justify-content:space-between;gap:16px;padding:12px 28px;background:var(--pcard);border-bottom:1px solid var(--pline)}",
  ".tag{font-weight:700;letter-spacing:.04em;font-size:13px;color:var(--pmute);white-space:nowrap}",
  ".ctl{display:flex;gap:8px}",
  ".btn{font:inherit;font-size:13px;padding:6px 14px;border-radius:999px;border:1px solid var(--pline);background:var(--pcard);color:var(--pink);cursor:pointer;white-space:nowrap}",
  ".btn:hover{border-color:var(--pacc);color:var(--pacc)}",
  ".btn:focus-visible,.stage:focus-visible{outline:2px solid var(--pacc);outline-offset:2px}",
  "main{max-width:1320px;margin:0 auto;padding:32px 28px 72px}",
  ".intro h1{margin:0 0 6px;font-size:32px;line-height:1.15}",
  ".intro p{margin:0 0 30px;color:var(--pmute);font-size:17px;max-width:80ch}",
  ".dg{margin:0 0 48px}",
  ".hd h2{margin:0 0 6px;font-size:23px}",
  ".hd p{margin:0 0 14px;color:var(--pmute);max-width:80ch}",
  ".card{border:1px solid var(--pline);border-radius:18px;background:var(--pcard);box-shadow:0 14px 34px -20px var(--pshadow);overflow:hidden}",
  ".stage{overflow:hidden;cursor:grab;touch-action:none}",
  ".stage.grab{cursor:grabbing}",
  ".vp{transform-origin:0 0;will-change:transform}",
  // a tall (top-to-bottom) diagram fits the window instead of scaling to the card's width; the viewBox keeps it centered
  ".vp svg{display:block;width:100%;height:auto;max-height:78vh}",
  ".tools{display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding:10px 14px;border-top:1px solid var(--pline)}",
  ".hint{margin-left:auto;color:var(--pmute);font-size:12.5px}",
  "footer{padding:0 28px 40px;text-align:center;color:var(--pmute);font-size:12.5px}",
  ".flow-off .sk-comet{display:none}",
].join("\n");

// The page's only script. Plain strings throughout: nothing here is built from document content.
const CONTROLS = String.raw`(function(){
'use strict';
var root=document.documentElement;
var svgs=[].slice.call(document.querySelectorAll('svg.sk'));
var themeBtn=document.getElementById('sk-theme');
var flowBtn=document.getElementById('sk-flow');
var mq=window.matchMedia?window.matchMedia('(prefers-color-scheme: dark)'):null;
function applyTheme(t){
  root.setAttribute('data-theme',t);
  svgs.forEach(function(s){s.classList.remove('sk-auto','sk-light','sk-dark');s.classList.add('sk-'+t);});
  themeBtn.textContent=t==='dark'?'Light mode':'Dark mode';
  themeBtn.setAttribute('aria-pressed',t==='dark'?'true':'false');
}
var t0=root.getAttribute('data-theme');
if(t0!=='light'&&t0!=='dark'){t0=mq&&mq.matches?'dark':'light';}
applyTheme(t0);
themeBtn.addEventListener('click',function(){applyTheme(root.getAttribute('data-theme')==='dark'?'light':'dark');});
var flowOn=true;
function setFlow(on){
  flowOn=on;
  root.classList.toggle('flow-off',!on);
  svgs.forEach(function(s){
    if(on){if(s.unpauseAnimations){s.unpauseAnimations();}}
    else if(s.pauseAnimations){s.pauseAnimations();}
  });
  if(flowBtn){flowBtn.textContent=on?'Pause flow':'Play flow';flowBtn.setAttribute('aria-pressed',on?'true':'false');}
}
if(flowBtn){flowBtn.addEventListener('click',function(){setFlow(!flowOn);});}
document.addEventListener('keydown',function(e){
  if(e.code!=='Space'||!flowBtn){return;}
  var tag=e.target&&e.target.tagName;
  if(tag==='INPUT'||tag==='TEXTAREA'||tag==='SELECT'){return;}
  e.preventDefault();
  if(!e.repeat){setFlow(!flowOn);}
});
document.addEventListener('keyup',function(e){if(e.code==='Space'&&flowBtn){e.preventDefault();}});
function download(svg,name){
  var xml='<?xml version="1.0" encoding="UTF-8"?>\n'+new XMLSerializer().serializeToString(svg.cloneNode(true));
  var url=URL.createObjectURL(new Blob([xml],{type:'image/svg+xml'}));
  var a=document.createElement('a');
  a.href=url;a.download=name||'diagram.svg';
  document.body.appendChild(a);a.click();document.body.removeChild(a);
  setTimeout(function(){URL.revokeObjectURL(url);},2000);
}
[].forEach.call(document.querySelectorAll('.card'),function(card){
  var st=card.querySelector('.stage');
  var vp=card.querySelector('.vp');
  var svg=vp.querySelector('svg');
  var s=1,x=0,y=0,drag=null;
  function put(){vp.style.transform='translate('+x+'px,'+y+'px) scale('+s+')';}
  function zoomAt(f,cx,cy){var ns=Math.min(8,Math.max(0.3,s*f));f=ns/s;x=cx-(cx-x)*f;y=cy-(cy-y)*f;s=ns;put();}
  function center(f){var r=st.getBoundingClientRect();zoomAt(f,r.width/2,r.height/2);}
  function reset(){s=1;x=0;y=0;put();}
  st.addEventListener('wheel',function(e){
    e.preventDefault();
    var r=st.getBoundingClientRect();
    zoomAt(Math.exp(-e.deltaY*0.0015),e.clientX-r.left,e.clientY-r.top);
  },{passive:false});
  st.addEventListener('pointerdown',function(e){
    if(e.button!==0){return;}
    drag={px:e.clientX,py:e.clientY,x:x,y:y};
    st.setPointerCapture(e.pointerId);
    st.classList.add('grab');
  });
  st.addEventListener('pointermove',function(e){
    if(!drag){return;}
    x=drag.x+e.clientX-drag.px;y=drag.y+e.clientY-drag.py;put();
  });
  function end(){drag=null;st.classList.remove('grab');}
  st.addEventListener('pointerup',end);
  st.addEventListener('pointercancel',end);
  st.addEventListener('dblclick',reset);
  st.addEventListener('keydown',function(e){
    var k=e.key;
    if(k==='+'||k==='='){center(1.25);}
    else if(k==='-'){center(0.8);}
    else if(k==='0'){reset();}
    else if(k==='ArrowLeft'){x+=40;put();}
    else if(k==='ArrowRight'){x-=40;put();}
    else if(k==='ArrowUp'){y+=40;put();}
    else if(k==='ArrowDown'){y-=40;put();}
    else{return;}
    e.preventDefault();
  });
  card.addEventListener('click',function(e){
    var b=e.target&&e.target.closest?e.target.closest('button[data-act]'):null;
    if(!b){return;}
    var a=b.getAttribute('data-act');
    if(a==='in'){center(1.25);}
    else if(a==='out'){center(0.8);}
    else if(a==='fit'){reset();}
    else if(a==='svg'){download(svg,b.getAttribute('data-file'));}
  });
});
})();`;

/** Render a document (one or several diagrams) as a standalone HTML page. */
export function renderHtml(doc: SketchDoc, opts: HtmlOptions = {}): string {
  const theme = themeOf(opts.theme);
  const flow = opts.static !== true;
  const pageTitle = doc.title || doc.diagrams.find((d) => d.heading)?.heading || "LUCID Sketch";

  const sections = doc.diagrams.map((d) => {
    const svg = renderSvg(d.spec, { theme, static: !flow, font: opts.font, showTitle: false, idPrefix: d.id, embed: true });
    const head = d.heading || d.description
      ? `<div class="hd">${d.heading ? `<h2>${esc(d.heading)}</h2>` : ""}${d.description ? `<p>${esc(d.description)}</p>` : ""}</div>`
      : "";
    const aria = `${d.heading || "Diagram"}: drag to pan, scroll to zoom`;
    return `<section class="dg" id="${esc(d.id)}">${head}<div class="card">`
      + `<div class="stage" tabindex="0" role="group" aria-label="${esc(aria)}"><div class="vp">${svg}</div></div>`
      + `<div class="tools"><button type="button" class="btn" data-act="out" aria-label="Zoom out">-</button>`
      + `<button type="button" class="btn" data-act="in" aria-label="Zoom in">+</button>`
      + `<button type="button" class="btn" data-act="fit">Fit</button>`
      + `<button type="button" class="btn" data-act="svg" data-file="${esc(d.id)}.svg">Download SVG</button>`
      + `<span class="hint">Scroll to zoom, drag to pan, double-click to reset${flow ? ", Space toggles flow" : ""}</span></div>`
      + `</div></section>`;
  });

  const intro = doc.title || doc.subtitle
    ? `<div class="intro">${doc.title ? `<h1>${esc(doc.title)}</h1>` : ""}${doc.subtitle ? `<p>${esc(doc.subtitle)}</p>` : ""}</div>`
    : "";

  return `<!doctype html>
<html lang="en" data-theme="${theme}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark">
<title>${esc(pageTitle)}</title>
<style>
${PAGE_CSS}
</style>
</head>
<body>
<header class="bar"><span class="tag">LUCID SKETCH</span><div class="ctl">${flow ? '<button type="button" class="btn" id="sk-flow" aria-pressed="true">Pause flow</button>' : ""}<button type="button" class="btn" id="sk-theme" aria-pressed="false">Dark mode</button></div></header>
<main>
${intro}
${sections.join("\n")}
</main>
<footer>Drawn by LUCID Sketch. Fully offline: nothing on this page is loaded from the network.</footer>
<script>
${CONTROLS}
</script>
</body>
</html>
`;
}
