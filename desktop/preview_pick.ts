// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/preview_pick.ts - P-PICK.1 (ADR-0786): Pick element in the Preview panel.
//
// The user arms Pick, hovers the previewed page (a box and a tag/class label follow the pointer), clicks an element,
// and LUCID attaches a context item to the chat composer: a unique CSS selector, the element's outerHTML (capped),
// a subset of its computed style (layout, box model, typography, colors), its bounding box, a screenshot of it (the
// desktop app's capture seam, preview_capture.ts), the page, and an optional note.
//
// WHERE EACH PART RUNS. The preview frame is opaque-origin sandboxed, so the renderer cannot read its DOM. The
// selector, the HTML and the styles are therefore computed INSIDE the frame by PICK_FRAME_JS, which the inspect
// bridge (preview_bridge.ts, ADR-0153) carries. It stays read-only like the rest of the bridge: it listens in the
// capture phase, swallows the page's own pointer events while Pick is on (so picking a button does not press it),
// and posts what it found to its parent. It never writes to the page. The renderer draws the highlight over the
// frame from the rect the frame reports.
//
// UNTRUSTED (invariant 5). Everything the frame sends is page-derived. The renderer validates it (parsePickResult),
// shows it only through textContent, and writes it into a Markdown file that goes through the existing attachment
// path (P-ATTACH.1): staged, scanned fail-closed, and at send fenced inside UNTRUSTED_CONTENT_START/END after the
// cache breakpoint. The file NAME is LUCID's own ("picked-element-1.md"), because attachments.ts puts the name in
// the trusted header line outside the fence; the selector is only a display label on the chip.
//
// The in-frame code is a plain ES5 string (it is injected into arbitrary pages). Its pure part, PICK_CORE_JS, works
// on any object with tagName, getAttribute, parentElement and children, so the tests run it on a small DOM model.

/** outerHTML characters kept per pick. The rest is named as truncated in the context item. */
export const PICK_HTML_MAX = 4000;

/** The pure in-frame helpers: selector generation, the HTML cap and the computed-style subset. No page access
 *  beyond the element handed in; `pickDetail` reads the window it is given. Evaluated as-is by the tests. */
export const PICK_CORE_JS = String.raw`
var PICK_HTML_MAX=${PICK_HTML_MAX}, PICK_SCAN_MAX=60000;
function pickTag(el){ if(el&&typeof el.localName==='string'&&el.localName) return el.localName; return String(el&&el.tagName||'').toLowerCase(); }
function pickAttr(el,name){ try{ var v=el.getAttribute?el.getAttribute(name):null; return v==null?null:String(v); }catch(_){ return null; } }
function pickAllClasses(el){ var c=pickAttr(el,'class'); if(!c) return []; var parts=c.split(/\s+/), out=[]; for(var i=0;i<parts.length;i++){ if(parts[i]&&out.indexOf(parts[i])<0) out.push(parts[i]); } return out; }
function pickClasses(el){
  var all=pickAllClasses(el), out=[];
  for(var i=0;i<all.length;i++){ var c=all[i];
    if(!/^[A-Za-z_-][\w-]{0,39}$/.test(c)) continue;
    if(/\d{4,}/.test(c)||/^(css|sc|jsx|emotion|svelte)-/.test(c)) continue;
    out.push(c); }
  return out;
}
function pickIdent(s){
  s=String(s); var out='';
  for(var i=0;i<s.length;i++){
    var c=s.charAt(i), code=s.charCodeAt(i);
    if(code===0){ out+='\uFFFD'; continue; }
    if((code>=1&&code<=31)||code===127){ out+='\\'+code.toString(16)+' '; continue; }
    var digit=code>=48&&code<=57;
    if(digit&&(i===0||(i===1&&s.charAt(0)==='-'))){ out+='\\'+code.toString(16)+' '; continue; }
    if(i===0&&c==='-'&&s.length===1){ out+='\\-'; continue; }
    if(code>=128||c==='-'||c==='_'||digit||(code>=65&&code<=90)||(code>=97&&code<=122)){ out+=c; continue; }
    out+='\\'+c;
  }
  return out;
}
function pickNth(el){ var p=el.parentElement, t=pickTag(el), n=0; if(!p) return 1; var k=p.children; for(var i=0;i<k.length;i++){ if(pickTag(k[i])===t) n++; if(k[i]===el) return n; } return 1; }
function pickStepMatches(el,s){
  if(s.id!=null) return pickAttr(el,'id')===s.id;
  if(pickTag(el)!==s.tag) return false;
  if(s.attr&&pickAttr(el,s.attr.name)!==s.attr.value) return false;
  if(s.cls&&pickAllClasses(el).indexOf(s.cls)<0) return false;
  if(s.nth&&pickNth(el)!==s.nth) return false;
  return true;
}
function pickChainMatches(el,steps){ var cur=el; for(var i=steps.length-1;i>=0;i--){ if(!cur||!pickStepMatches(cur,steps[i])) return false; cur=cur.parentElement; } return true; }
function pickCount(root,steps,limit){
  var n=0, seen=0, stack=[root];
  while(stack.length){
    var e=stack.pop(); if(!e) continue;
    if(++seen>PICK_SCAN_MAX) return Infinity;
    if(pickChainMatches(e,steps)){ n++; if(n>=limit) return n; }
    var k=e.children; if(k) for(var i=k.length-1;i>=0;i--) stack.push(k[i]);
  }
  return n;
}
function pickLocalStep(el){
  var tag=pickTag(el), p=el.parentElement;
  if(!p) return {tag:tag};
  var kids=p.children, same=[];
  for(var i=0;i<kids.length;i++){ if(kids[i]!==el&&pickTag(kids[i])===tag) same.push(kids[i]); }
  if(!same.length) return {tag:tag};
  var cls=pickClasses(el);
  for(var c=0;c<cls.length;c++){
    var shared=false;
    for(var j=0;j<same.length;j++){ if(pickAllClasses(same[j]).indexOf(cls[c])>=0){ shared=true; break; } }
    if(!shared) return {tag:tag, cls:cls[c]};
  }
  return {tag:tag, nth:pickNth(el)};
}
var PICK_TEST_ATTRS=['data-testid','data-test','data-cy','data-qa'];
function pickSelector(el,doc){
  var root=doc.documentElement;
  function unique(steps){ return pickCount(root,steps,2)===1; }
  if(!el||el===root) return [{tag:pickTag(el||root)}];
  var tag=pickTag(el), id=pickAttr(el,'id');
  if(id&&unique([{id:id}])) return [{id:id}];
  for(var a=0;a<PICK_TEST_ATTRS.length;a++){
    var v=pickAttr(el,PICK_TEST_ATTRS[a]);
    if(v&&v.length<=80){ var st=[{tag:tag, attr:{name:PICK_TEST_ATTRS[a], value:v}}]; if(unique(st)) return st; }
  }
  var cls=pickClasses(el);
  for(var c=0;c<cls.length;c++){ var sc=[{tag:tag, cls:cls[c]}]; if(unique(sc)) return sc; }
  var steps=[], cur=el;
  while(cur&&cur!==root){
    var cid=pickAttr(cur,'id');
    if(cur!==el&&cid&&unique([{id:cid}])){ steps.unshift({id:cid}); return steps; }
    steps.unshift(pickLocalStep(cur));
    if(unique(steps)) return steps;
    cur=cur.parentElement;
  }
  if(cur===root) steps.unshift({tag:pickTag(root)});
  return steps;
}
function pickStepText(s){
  if(s.id!=null) return '#'+pickIdent(s.id);
  var t=pickIdent(s.tag);
  if(s.attr) t+='['+s.attr.name+'="'+String(s.attr.value).replace(/\\/g,'\\\\').replace(/"/g,'\\"')+'"]';
  if(s.cls) t+='.'+pickIdent(s.cls);
  if(s.nth) t+=':nth-of-type('+s.nth+')';
  return t;
}
function pickRender(steps){ var out=[]; for(var i=0;i<steps.length;i++) out.push(pickStepText(steps[i])); return out.join(' > '); }
function pickCapHtml(html,max){
  html=String(html==null?'':html);
  if(html.length<=max) return {html:html, truncated:false};
  var end=max, c=html.charCodeAt(end-1);
  if(c>=55296&&c<=56319) end--;
  var cut=html.slice(0,end), lt=cut.lastIndexOf('<'), gt=cut.lastIndexOf('>');
  if(lt>gt&&lt>0) cut=cut.slice(0,lt);
  return {html:cut, truncated:true};
}
var PICK_STYLE_GROUPS=[
  ['layout',['display','position','top','right','bottom','left','z-index','float','overflow-x','overflow-y','flex-direction','flex-wrap','justify-content','align-items','align-self','flex-grow','flex-shrink','flex-basis','order','gap','grid-template-columns','grid-template-rows','grid-column','grid-row','visibility','transform']],
  ['box',['box-sizing','width','height','min-width','min-height','max-width','max-height','margin','padding','border-width','border-style','border-color','border-radius']],
  ['typography',['font-family','font-size','font-weight','font-style','line-height','letter-spacing','text-align','text-transform','text-decoration-line','white-space','text-overflow','word-break']],
  ['colors',['color','background-color','background-image','opacity','box-shadow','fill','stroke']]
];
var PICK_STYLE_KEEP={'display':1,'position':1,'width':1,'height':1,'font-family':1,'font-size':1,'font-weight':1,'line-height':1,'color':1,'background-color':1};
var PICK_STYLE_DEFAULTS={'top':'auto','right':'auto','bottom':'auto','left':'auto','z-index':'auto','float':'none','overflow-x':'visible','overflow-y':'visible','flex-direction':'row','flex-wrap':'nowrap','justify-content':'normal','align-items':'normal','align-self':'auto','flex-grow':'0','flex-shrink':'1','flex-basis':'auto','order':'0','gap':'normal','grid-template-columns':'none','grid-template-rows':'none','grid-column':'auto','grid-row':'auto','visibility':'visible','transform':'none','box-sizing':'content-box','min-width':'auto','min-height':'auto','max-width':'none','max-height':'none','margin':'0px','padding':'0px','border-width':'0px','border-style':'none','border-radius':'0px','font-style':'normal','letter-spacing':'normal','text-align':'start','text-transform':'none','text-decoration-line':'none','white-space':'normal','text-overflow':'clip','word-break':'normal','background-image':'none','opacity':'1','box-shadow':'none','fill':'rgb(0, 0, 0)','stroke':'none'};
var PICK_SIDES={
  'margin':['margin-top','margin-right','margin-bottom','margin-left'],
  'padding':['padding-top','padding-right','padding-bottom','padding-left'],
  'border-width':['border-top-width','border-right-width','border-bottom-width','border-left-width'],
  'border-style':['border-top-style','border-right-style','border-bottom-style','border-left-style'],
  'border-color':['border-top-color','border-right-color','border-bottom-color','border-left-color'],
  'border-radius':['border-top-left-radius','border-top-right-radius','border-bottom-right-radius','border-bottom-left-radius']
};
function pickCollapse(v){ var t=v[0],r=v[1],b=v[2],l=v[3]; if(t===r&&r===b&&b===l) return t; if(t===b&&r===l) return t+' '+r; if(r===l) return t+' '+r+' '+b; return t+' '+r+' '+b+' '+l; }
function pickStyleValue(cs,prop){
  var s=PICK_SIDES[prop];
  if(s){ var v=[]; for(var i=0;i<4;i++) v.push(String(cs.getPropertyValue(s[i])||'').trim());
    if(v[0]||v[1]||v[2]||v[3]) return pickCollapse(v); }
  return String(cs.getPropertyValue(prop)||'').trim();
}
function pickStyles(cs){
  var out={}, bw='';
  for(var g=0;g<PICK_STYLE_GROUPS.length;g++){
    var name=PICK_STYLE_GROUPS[g][0], props=PICK_STYLE_GROUPS[g][1], grp={}, n=0;
    for(var i=0;i<props.length;i++){
      var p=props[i], v=pickStyleValue(cs,p);
      if(p==='border-width') bw=v;
      if(!v) continue;
      if(!PICK_STYLE_KEEP[p]&&(v===PICK_STYLE_DEFAULTS[p]||((p==='min-width'||p==='min-height')&&v==='0px'))) continue;
      if(p==='border-color'&&(!bw||bw==='0px')) continue;
      grp[p]=v.length>160?v.slice(0,160)+'\u2026':v; n++;
    }
    if(n) out[name]=grp;
  }
  return out;
}
function pickLabel(el){
  var t=pickTag(el), id=pickAttr(el,'id'), cls=pickAllClasses(el).slice(0,2), s=t;
  if(id) s+='#'+id;
  for(var i=0;i<cls.length;i++) s+='.'+cls[i];
  return s.length>60?s.slice(0,60)+'\u2026':s;
}
function pickBox(el){ var r=el.getBoundingClientRect(); return {x:Math.round(r.left), y:Math.round(r.top), w:Math.round(r.width), h:Math.round(r.height)}; }
function pickDetail(el,doc,win){
  var sel=pickRender(pickSelector(el,doc)), unique=false;
  try{ var q=doc.querySelectorAll(sel); unique=q.length===1&&q[0]===el; }catch(_){ unique=false; }
  var html=''; try{ html=String(el.outerHTML||''); }catch(_){ html=''; }
  var cap=pickCapHtml(html,PICK_HTML_MAX), cs=null;
  try{ cs=win.getComputedStyle(el); }catch(_){ cs=null; }
  var text=String(el.textContent||'').replace(/\s+/g,' ').trim();
  return { selector:sel, unique:unique, tag:pickTag(el), label:pickLabel(el), text:text.length>200?text.slice(0,200)+'\u2026':text,
    html:cap.html, htmlChars:html.length, htmlTruncated:cap.truncated, styles:cs?pickStyles(cs):{}, rect:pickBox(el),
    scroll:{x:Math.round(win.scrollX||0), y:Math.round(win.scrollY||0)}, viewport:{w:Math.round(win.innerWidth||0), h:Math.round(win.innerHeight||0)},
    hash:String((win.location&&win.location.hash)||'').slice(0,200) };
}
`;

/** Pick mode inside the frame: capture-phase listeners that report the hovered element, report a click as a pick
 *  (swallowing it, so the page's own handler never runs), and report Esc. Uses the bridge's postMessage channel
 *  only; `pick(cmd)` is routed from the bridge's message handler. Never writes to the page.
 *  S12 (review of #868): a pick is not click-only. The arrow keys move the highlight (Down and Up: the next and
 *  previous visible element in document order; Left: the parent; Right: the first visible child), Enter picks the
 *  highlighted element; the same moves come from the renderer as `{ pick: 'move', dir }` and `{ pick: 'choose' }`
 *  while the focus is outside the frame. */
export const PICK_MODE_JS = String.raw`
var pickOn=false, pickLast=null;
var PICK_KEYS={ ArrowDown:'next', ArrowUp:'prev', ArrowLeft:'parent', ArrowRight:'child' };
function pickPost(m){ try{ window.parent.postMessage(m,'*'); }catch(_){} }
function pickTargetOf(e){ var t=e&&e.target; while(t&&t.nodeType!==1) t=t.parentNode; return t||null; }
function pickHover(el){ pickLast=el; try{ pickPost({ __lucid:'pick-hover', rect:pickBox(el), label:pickLabel(el) }); }catch(_){} }
function pickSwallow(e){ if(!pickOn) return; if(e.cancelable) e.preventDefault(); e.stopPropagation(); if(e.stopImmediatePropagation) e.stopImmediatePropagation(); }
function pickVisible(el){ try{ var r=el.getBoundingClientRect(); return r.width>0&&r.height>0; }catch(_){ return false; } }
function pickAll(){ var l=[], out=[]; try{ l=document.querySelectorAll('body *'); }catch(_){ l=[]; } for(var i=0;i<l.length;i++) if(pickVisible(l[i])) out.push(l[i]); return out; }
function pickMove(dir){
  var cur=pickLast, t=null;
  if(dir==='parent'){ t=cur&&cur.parentElement; if(t&&t===document.documentElement) t=null; }
  else if(dir==='child'){ t=cur&&cur.firstElementChild; while(t&&!pickVisible(t)) t=t.nextElementSibling; }
  else { var all=pickAll(); if(!all.length) return { ok:false, error:'nothing to pick on this page' };
    var i=cur?all.indexOf(cur):-1; t=dir==='prev'?all[i<=0?all.length-1:i-1]:all[(i+1)%all.length]; }
  if(!t) return { ok:true, moved:false };
  try{ if(t.scrollIntoView) t.scrollIntoView({ block:'nearest' }); }catch(_){}
  pickHover(t);
  return { ok:true, moved:true, label:pickLabel(t) };
}
function pickChoose(t){
  if(!t) return { ok:false, error:'nothing is highlighted' };
  var d; try{ d=pickDetail(t,document,window); }catch(err){ d={ error:String(err&&err.message||err) }; }
  pickPost({ __lucid:'pick-select', detail:d });
  return { ok:true };
}
window.addEventListener('mousemove', function(e){ if(!pickOn) return; var t=pickTargetOf(e); if(t&&t!==pickLast) pickHover(t); }, true);
window.addEventListener('click', function(e){
  if(!pickOn) return; pickSwallow(e);
  var t=pickTargetOf(e); if(!t) return;
  pickChoose(t);
}, true);
['mousedown','mouseup','pointerdown','pointerup','dblclick','auxclick','contextmenu','submit'].forEach(function(k){ window.addEventListener(k, pickSwallow, true); });
window.addEventListener('keydown', function(e){
  if(!pickOn) return;
  if(e.key==='Escape'){ pickSwallow(e); pickPost({ __lucid:'pick-exit' }); return; }
  if(e.ctrlKey||e.metaKey||e.altKey) return;
  var dir=Object.prototype.hasOwnProperty.call(PICK_KEYS,e.key)?PICK_KEYS[e.key]:null;
  if(dir){ pickSwallow(e); pickMove(dir); return; }
  if(e.key==='Enter'&&pickLast){ pickSwallow(e); pickChoose(pickLast); }
}, true);
window.addEventListener('scroll', function(){ if(pickOn&&pickLast) pickHover(pickLast); }, true);
function pick(cmd){
  var m=String(cmd&&cmd.pick||'');
  if(m==='start'){ pickOn=true; pickLast=null; return { ok:true, picking:true }; }
  if(m==='stop'){ pickOn=false; pickLast=null; return { ok:true, picking:false }; }
  if(m==='move'){ if(!pickOn) return { error:'not picking' }; return pickMove(String(cmd.dir||'next')); }
  if(m==='choose'){ if(!pickOn) return { error:'not picking' }; return pickChoose(pickLast); }
  return { error:'unknown pick mode: '+m };
}
`;

/** What the bridge carries: the pure helpers plus pick mode. */
export const PICK_FRAME_JS = PICK_CORE_JS + PICK_MODE_JS;

// ───────────────────────── renderer side (pure) ─────────────────────────

export interface PickRect { x: number; y: number; w: number; h: number }

export type PickStyleGroup = "layout" | "box" | "typography" | "colors";

/** A pick as the renderer accepts it from the frame (validated; every string is page-derived). */
export interface PickedElement {
  selector: string;
  /** The frame confirmed with querySelectorAll that the selector matches this element alone. */
  unique: boolean;
  tag: string;
  label: string;
  text: string;
  html: string;
  htmlChars: number;
  htmlTruncated: boolean;
  styles: Partial<Record<PickStyleGroup, Record<string, string>>>;
  rect: PickRect;
  scroll: { x: number; y: number };
  viewport: { w: number; h: number };
  hash: string;
}

export const PICK_STYLE_GROUP_LABELS: Record<PickStyleGroup, string> = { layout: "Layout", box: "Box model", typography: "Typography", colors: "Colors" };

const STYLE_GROUPS = Object.keys(PICK_STYLE_GROUP_LABELS) as PickStyleGroup[];
const PROP_RE = /^[a-z][a-z-]{0,39}$/;

const str = (v: unknown, max: number): string => {
  const s = typeof v === "string" ? v : "";
  return s.length > max ? s.slice(0, max) : s;
};
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? Math.round(v) : 0);
const obj = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? v as Record<string, unknown> : {});

/** PURE: a rect the frame reported (hover or pick), narrowed to whole numbers with no negative size. */
export function parsePickRect(raw: unknown): PickRect {
  const r = obj(raw);
  return { x: num(r.x), y: num(r.y), w: Math.max(0, num(r.w)), h: Math.max(0, num(r.h)) };
}

/** PURE: the frame's pick-select detail as a PickedElement, or null when it is not one. The frame is page code's
 *  neighbor, so every field is narrowed and capped again here: a page cannot widen what reaches the composer. */
export function parsePickResult(raw: unknown): PickedElement | null {
  const d = obj(raw);
  const selector = str(d.selector, 2000).trim();
  if (!selector || typeof d.error === "string") return null;
  const styles: PickedElement["styles"] = {};
  const rawStyles = obj(d.styles);
  for (const g of STYLE_GROUPS) {
    const grp = obj(rawStyles[g]);
    const out: Record<string, string> = {};
    let n = 0;
    for (const [k, v] of Object.entries(grp)) {
      if (n >= 40 || !PROP_RE.test(k) || typeof v !== "string") continue;
      out[k] = str(v, 200);
      n++;
    }
    if (n) styles[g] = out;
  }
  const html = str(d.html, PICK_HTML_MAX);
  const htmlChars = Math.max(num(d.htmlChars), html.length);
  const scroll = obj(d.scroll), viewport = obj(d.viewport);
  return {
    selector,
    unique: d.unique === true,
    tag: str(d.tag, 60),
    label: str(d.label, 80),
    text: str(d.text, 240),
    html,
    htmlChars,
    htmlTruncated: d.htmlTruncated === true || htmlChars > html.length,
    styles,
    rect: parsePickRect(d.rect),
    scroll: { x: num(scroll.x), y: num(scroll.y) },
    viewport: { w: Math.max(0, num(viewport.w)), h: Math.max(0, num(viewport.h)) },
    hash: str(d.hash, 200),
  };
}

/** PURE: the hover label's text, "button.cta  120 x 32". */
export function pickHoverText(label: string, rect: PickRect): string {
  return `${label}  ${rect.w} x ${rect.h}`;
}

/** PURE: the staged file names. LUCID's own words only: the name sits in the trusted header line of the prompt's
 *  attachment block, so nothing page-derived may be in it. */
export function pickFileName(n: number): string { return `picked-element-${n}.md`; }
export function pickShotName(n: number): string { return `picked-element-${n}.png`; }

/** A code fence longer than any backtick run in `s`, so page HTML cannot close it. */
function fenceFor(s: string): string {
  let longest = 0;
  for (const m of s.matchAll(/`+/g)) longest = Math.max(longest, m[0].length);
  return "`".repeat(Math.max(3, longest + 1));
}

/** PURE: the context item's text (the staged Markdown file). `page` is the previewed file or URL as the panel
 *  shows it (never the frame's own address, which carries the engine's capability token); `shot` says where the
 *  screenshot went or why there is none. */
export function pickContextDoc(p: PickedElement, ctx: { page: string; note: string; shot: string }): string {
  const lines: string[] = [
    "# Element picked in the LUCID preview",
    "",
    `Page: ${ctx.page || "(unknown)"}${p.hash ? ` (${p.hash})` : ""}`,
    `Selector: \`${p.selector}\`${p.unique ? "" : " (could not be confirmed unique on the page)"}`,
    `Element: ${p.label || p.tag}`,
    `Bounding box: x ${p.rect.x}, y ${p.rect.y}, ${p.rect.w} x ${p.rect.h} px (viewport ${p.viewport.w} x ${p.viewport.h}, scrolled ${p.scroll.x}, ${p.scroll.y})`,
    `Screenshot: ${ctx.shot}`,
  ];
  if (p.text) lines.push(`Text: ${p.text}`);
  const note = ctx.note.trim();
  if (note) lines.push("", "Note from the user:", note);
  lines.push("", "## Computed style");
  let any = false;
  for (const g of STYLE_GROUPS) {
    const grp = p.styles[g];
    if (!grp) continue;
    any = true;
    lines.push("", `${PICK_STYLE_GROUP_LABELS[g]}:`);
    for (const [k, v] of Object.entries(grp)) lines.push(`- ${k}: ${v}`);
  }
  if (!any) lines.push("", "(none reported)");
  const total = p.htmlChars.toLocaleString("en-US");
  const shown = p.html.length.toLocaleString("en-US");
  lines.push("", `## HTML (${p.htmlTruncated ? `first ${shown} of ${total} characters` : `${total} characters`})`, "");
  const fence = fenceFor(p.html);
  lines.push(`${fence}html`, p.html, fence, "");
  return lines.join("\n");
}

/** The frame element's geometry, as getBoundingClientRect, offsetWidth and clientLeft/Top report it. */
export interface FrameBox { left: number; top: number; width: number; offsetWidth: number; clientLeft: number; clientTop: number }
export interface WinRect { x: number; y: number; width: number; height: number }

/** PURE: a rect in the frame's viewport (CSS px of the page) to window CSS px. The preview stage may be scaled
 *  (Fit, zoom, device mode), so the factor is the frame's rendered width over its layout width. */
export function mapFrameRect(r: PickRect, f: FrameBox): WinRect {
  const s = f.offsetWidth > 0 && f.width > 0 ? f.width / f.offsetWidth : 1;
  return { x: f.left + (f.clientLeft + r.x) * s, y: f.top + (f.clientTop + r.y) * s, width: r.w * s, height: r.h * s };
}

/** The overlay layer's geometry: getBoundingClientRect's left/top/width and its offsetWidth. */
export interface LayerBox { left: number; top: number; width: number; offsetWidth: number }

/** PURE: a window rect (what getBoundingClientRect reports) in the overlay layer's own CSS px, the units its
 *  children's style.left/top/width/height are in. They differ when an ancestor is CSS-zoomed: the browser build zooms
 *  all of #app (bridge.setZoom), so a window rect written as-is would be scaled by that zoom a second time and drift
 *  away from the element. */
export function toLayerRect(r: WinRect, layer: LayerBox): WinRect {
  const z = layer.offsetWidth > 0 && layer.width > 0 ? layer.width / layer.offsetWidth : 1;
  return { x: (r.x - layer.left) / z, y: (r.y - layer.top) / z, width: r.width / z, height: r.height / z };
}

/** PURE: the overlap of two rects (zero size when they do not meet). */
export function intersectRect(a: WinRect, b: WinRect): WinRect {
  const x = Math.max(a.x, b.x), y = Math.max(a.y, b.y);
  const right = Math.min(a.x + a.width, b.x + b.width), bottom = Math.min(a.y + a.height, b.y + b.height);
  return { x, y, width: Math.max(0, right - x), height: Math.max(0, bottom - y) };
}

/** PURE: Ctrl+Shift+C (Cmd+Shift+C on a Mac) toggles Pick while the Preview panel is open. */
export function isPickShortcut(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }): boolean {
  return (e.ctrlKey || e.metaKey) && e.shiftKey && !e.altKey && e.key.toLowerCase() === "c";
}
