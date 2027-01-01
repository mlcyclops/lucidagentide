(function(){
  if (window.__lucidInspect) return; window.__lucidInspect = 1;
  // P-PREVIEW.13: ADOPT the early shim's buffer rather than starting a fresh one, so preview_inspect's
  // { what: 'errors' } also reports failures thrown before this script existed. That is the common case
  // for a dead page: the throw happens in the page's own first script, long before the body closes.
  // (Never spell a closing body tag anywhere in this string: a page with no body tag gets the bridge APPENDED,
  // and injectPreviewZoom's lastIndexOf would then land inside this script and cut it in half.)
  var errs = window.__lucidErrs = window.__lucidErrs || [];
  function push(s){ try{ errs.push(String(s)); if(errs.length>60) errs.shift(); }catch(_){} }
  window.addEventListener('error', function(e){ push('error: ' + (e && e.message || e)); });
  window.addEventListener('unhandledrejection', function(e){ push('unhandledrejection: ' + (e && e.reason)); });
  ['error','warn'].forEach(function(k){ var o=console[k]; console[k]=function(){ push(k+': '+Array.prototype.slice.call(arguments).join(' ')); return o.apply(console,arguments); }; });
  function clip(s,n){ s=String(s==null?'':s).replace(/\s+/g,' ').trim(); return s.length>n ? s.slice(0,n)+'…' : s; }
  function el2o(el){ var r=el.getBoundingClientRect(); return {
    tag: el.tagName.toLowerCase(), text: clip(el.textContent,300), id: el.id||undefined,
    cls: (el.className && el.className.toString().slice(0,120))||undefined,
    role: el.getAttribute&&el.getAttribute('role')||undefined,
    name: el.getAttribute&&(el.getAttribute('name')||el.getAttribute('aria-label')||el.getAttribute('placeholder'))||undefined,
    visible: !!(r.width && r.height), rect:{x:Math.round(r.x),y:Math.round(r.y),w:Math.round(r.width),h:Math.round(r.height)} }; }
  // P-PREVIEW-CURTAIN.1 (ADR-0621): a PAINT look for the loading curtain. The host decides whether an auto
  // preview is worth showing BEFORE the user sees it, from a hidden probe frame, so it asks the page what
  // it actually painted: visible text, loaded media, boxes that differ from the page background, and a
  // nearest-neighbor readback grid of the largest canvases (the host classifies the pixels; the
  // thresholds arrive with the command). LUCID's own banners are excluded, so a dead page carrying only
  // "This preview stopped early" does not count as content. Read-only: the readback draws into a canvas
  // this function creates, never into the page's own.
  function paint(cmd){
    try{
      var de=document.documentElement, b=document.body;
      var vw=window.innerWidth||(de&&de.clientWidth)||0, vh=window.innerHeight||(de&&de.clientHeight)||0;
      var area=Math.max(1,vw*vh), minPx=Number(cmd.minBoxPx)||64, full=Number(cmd.fullFrac)||0.9;
      var edge=Math.max(8,Math.min(96,Number(cmd.sampleEdge)||48));
      var skip=[document.getElementById('lucid-script-error'),document.getElementById('lucid-blocked-refs')].filter(Boolean);
      function skipped(el){ for(var i=0;i<skip.length;i++){ if(skip[i]===el||skip[i].contains(el)) return true; } return false; }
      var text=b?String(b.innerText||''):'';
      for(var s=0;s<skip.length;s++){ var t=String(skip[s].innerText||''); if(t) text=text.split(t).join(''); }
      function rgba(c){ var m=/rgba?\(([^)]+)\)/.exec(String(c||'')); if(!m) return null;
        var p=m[1].split(/[\s,\/]+/).filter(Boolean).map(function(x){ return parseFloat(x); });
        return { r:p[0], g:p[1], b:p[2], a:p.length>3?p[3]:1 }; }
      function same(x,y){ return !!(x&&y&&Math.abs(x.r-y.r)<=12&&Math.abs(x.g-y.g)<=12&&Math.abs(x.b-y.b)<=12); }
      var bg={ r:255, g:255, b:255, a:1 };
      [de,b].forEach(function(e){ if(!e) return; var c=rgba(getComputedStyle(e).backgroundColor); if(c&&c.a>0.5) bg=c; });
      var els=b?b.getElementsByTagName('*'):[], n=Math.min(els.length,2500), boxes=0, media=0, canv=[];
      for(var i=0;i<n;i++){
        var el=els[i]; if(skipped(el)) continue;
        var tag=String(el.tagName||'').toLowerCase();
        if(tag==='script'||tag==='style'||tag==='noscript'||tag==='template') continue;
        var r=el.getBoundingClientRect(), a=r.width*r.height;
        if(a<minPx||r.right<=0||r.bottom<=0) continue;
        var cs=getComputedStyle(el);
        if(cs.visibility==='hidden'||cs.opacity==='0') continue;
        if(tag==='canvas'){ canv.push(el); continue; }
        if(tag==='img'){ if(el.complete&&el.naturalWidth>0) media++; continue; }
        if(tag==='svg'){ if(el.childElementCount>0) media++; continue; }
        if(tag==='video'||tag==='iframe'||tag==='embed'||tag==='object'){ media++; continue; }
        var fill=rgba(cs.backgroundColor), img=cs.backgroundImage&&cs.backgroundImage!=='none';
        if(a>=area*full&&!img){ if(fill&&fill.a>0.5) bg=fill; continue; } // a full-viewport fill restates the background
        var bc=rgba(cs.borderTopColor), border=parseFloat(cs.borderTopWidth)>0&&cs.borderTopStyle!=='none'&&bc&&bc.a>0.3&&!same(bc,bg);
        if((fill&&fill.a>0.5&&!same(fill,bg))||img||border||(cs.boxShadow&&cs.boxShadow!=='none')) boxes++;
      }
      canv.sort(function(x,y){ return (y.width*y.height)-(x.width*x.height); });
      var canvases=[], sc=document.createElement('canvas'), sx=null;
      sc.width=edge; sc.height=edge;
      try{ sx=sc.getContext('2d',{ willReadFrequently:true }); }catch(_){ sx=null; }
      for(var k=0;k<canv.length&&k<3;k++){
        var cv=canv[k], px=null;
        if(sx&&cv.width>0&&cv.height>0){
          try{ sx.clearRect(0,0,edge,edge); sx.imageSmoothingEnabled=false; sx.drawImage(cv,0,0,edge,edge); px=Array.prototype.slice.call(sx.getImageData(0,0,edge,edge).data); }catch(_){ px=null; }
        }
        canvases.push({ w:cv.width|0, h:cv.height|0, px:px });
      }
      var thumb='';
      if(canv.length&&canv[0].width>0&&canv[0].height>0){
        try{ var tc=document.createElement('canvas'); tc.width=Math.max(16,Math.min(240,Number(cmd.thumbW)||112)); tc.height=Math.max(10,Math.min(160,Number(cmd.thumbH)||70));
          var tx=tc.getContext('2d'); if(tx){ tx.drawImage(canv[0],0,0,tc.width,tc.height); thumb=tc.toDataURL('image/png'); } }catch(_){ thumb=''; }
      }
      var bad=0; for(var j=0;j<errs.length;j++){ if(errs[j].indexOf('error:')===0||errs[j].indexOf('unhandledrejection:')===0) bad++; }
      return { title: clip(document.title,80), textChars: text.replace(/\s+/g,'').length, media:media, boxes:boxes, canvases:canvases,
        errors:bad, scriptError: !!document.getElementById('lucid-script-error'), blockedRefs: !!document.getElementById('lucid-blocked-refs'), thumb:thumb };
    }catch(e){ return { error: String(e&&e.message||e) }; }
  }
  function inspect(cmd){
    try{
      var what=(cmd&&cmd.what)||(cmd&&cmd.selector?'select':'summary'), sel=cmd&&cmd.selector;
      if(what==='errors') return { errors: errs.slice(-30) };
      if(what==='paint') return paint(cmd);
      if(what==='title') return { title: document.title, url: location.href };
      if(sel){
        var q; try{ q=document.querySelectorAll(sel); }catch(e){ return { error:'bad selector: '+String(e&&e.message||e) }; }
        var els=Array.prototype.slice.call(q,0,20);
        if(!els.length) return { count:0, note:'no element matches '+clip(sel,80) };
        return { count:q.length, matches: els.map(el2o) };
      }
      return { title: document.title, url: location.href,
        text: clip(document.body?document.body.innerText:'',Number(cmd&&cmd.maxText)||1400),
        headings: Array.prototype.slice.call(document.querySelectorAll('h1,h2,h3'),0,20).map(function(h){return clip(h.textContent,120);}),
        controls: Array.prototype.slice.call(document.querySelectorAll('button,a,[role="button"],input,select,textarea'),0,40).map(function(b){return clip(b.textContent||b.getAttribute('aria-label')||b.getAttribute('placeholder')||b.getAttribute('value'),60);}).filter(Boolean),
        errors: errs.slice(-10) };
    }catch(e){ return { error: String(e&&e.message||e) }; }
  }
  function act(cmd){
    try{
      var sel=cmd&&cmd.selector, action=String(cmd&&cmd.action||'').toLowerCase();
      if(!sel) return { error:'a CSS selector is required for '+action };
      var el; try{ el=document.querySelector(sel); }catch(e){ return { error:'bad selector: '+String(e&&e.message||e) }; }
      if(!el) return { error:'no element matches '+clip(sel,80) };
      if(el.scrollIntoView) try{ el.scrollIntoView({block:'center'}); }catch(_){}
      if(action==='click'){ el.click(); return { ok:true, action:'click', on: el2o(el) }; }
      if(action==='focus'){ if(el.focus) el.focus(); return { ok:true, action:'focus', on: el2o(el) }; }
      if(action==='scroll'){ return { ok:true, action:'scroll', on: el2o(el) }; }
      if(action==='type'){
        var v = cmd.value==null ? '' : String(cmd.value);
        if(el.focus) el.focus();
        if('value' in el){ el.value=v; el.dispatchEvent(new Event('input',{bubbles:true})); el.dispatchEvent(new Event('change',{bubbles:true})); return { ok:true, action:'type', value:clip(v,80), on: el2o(el) }; }
        if(el.isContentEditable){ el.textContent=v; el.dispatchEvent(new Event('input',{bubbles:true})); return { ok:true, action:'type', value:clip(v,80), on: el2o(el) }; }
        return { error:'element is not a text input/textarea/contenteditable' };
      }
      return { error:'unknown action: '+action+' (allowed: click, type, focus, scroll)' };
    }catch(e){ return { error:String(e&&e.message||e) }; }
  }
  // CREATOR-3b (ADR-0287 item 3): deterministic FRAME CAPTURE. The parent hands a plan of TIMES; for each
  // one this asks the page to render that time and reads its canvas back. Two honesty rules live here:
  //
  //   * A scene exposing window.lucidRenderAt(tMs) is DRIVEN: the times are LUCID's, so the capture is
  //     reproducible and a regression compare means something. A page without it can only be SAMPLED on its
  //     own clock, and the answer says "sampled", so nobody reads a wall-clock animation as a deterministic
  //     capture.
  //   * NOTHING HERE EVALUATES A STRING. lucidRenderAt is a function the PREVIEWED DOCUMENT defined, called
  //     only behind a typeof check; this block adds no dynamic-code primitive and no markup-writing path of
  //     any kind, and the read is the plain canvas API. A scene that throws is reported, never swallowed.
  //     The demo asserts that absence by scanning this very string, which is why the forbidden spellings do
  //     not appear even inside a comment.
  //
  // WebGL note, stated rather than left to be discovered: the readback happens in the SAME synchronous task
  // as the render call, before compositing can clear the drawing buffer. A WebGL scene with no
  // lucidRenderAt and no preserveDrawingBuffer reads back blank, which the audit surfaces as a stuck
  // capture rather than as a pass. Backticks are avoided in this comment on purpose: the whole bridge is a
  // template literal, so one would end the string.
  var CAP_MAX_FRAMES=64, CAP_MAX_EDGE=2048;
  function capture(cmd){
    try{
      var sel=cmd&&cmd.selector, cv=null;
      if(sel){ try{ cv=document.querySelector(sel); }catch(e){ return { error:'bad selector: '+String(e&&e.message||e) }; } }
      else { var all=document.querySelectorAll('canvas');
        for(var i=0;i<all.length;i++){ var c=all[i]; if(!cv || (c.width*c.height)>(cv.width*cv.height)) cv=c; } }
      if(!cv || String(cv.tagName||'').toLowerCase()!=='canvas') return { error: sel ? 'no canvas matches '+clip(sel,80) : 'this page has no canvas to capture' };
      var w=cv.width|0, h=cv.height|0;
      if(!w||!h) return { error:'that canvas is '+w+'x'+h+', so there are no pixels to read' };
      if(w>CAP_MAX_EDGE||h>CAP_MAX_EDGE) return { error:'that canvas is '+w+'x'+h+', over the '+CAP_MAX_EDGE+'px capture limit' };
      var plan=(cmd&&cmd.plan)||[];
      if(!plan.length) return { error:'a capture needs a frame plan' };
      if(plan.length>CAP_MAX_FRAMES) return { error:plan.length+' frames is over the '+CAP_MAX_FRAMES+'-frame limit for one capture pass' };
      var driven = typeof window.lucidRenderAt==='function';
      var frames=[];
      for(var j=0;j<plan.length;j++){
        var p=plan[j]||{}, t=Number(p.tMs);
        if(!isFinite(t)) return { error:'frame '+j+' carries no usable time' };
        if(driven){ try{ window.lucidRenderAt(t); }catch(e){ return { error:'the scene threw while rendering '+t+'ms: '+String(e&&e.message||e) }; } }
        var url; try{ url=cv.toDataURL('image/png'); }catch(e){ return { error:'this canvas refuses readback (it may be tainted): '+String(e&&e.message||e) }; }
        frames.push({ index: isFinite(Number(p.index))?Number(p.index):j, tMs:t, dataUrl:url });
      }
      return { ok:true, driven:driven, width:w, height:h, frames:frames };
    }catch(e){ return { error:String(e&&e.message||e) }; }
  }
  // P-PICK.1 (ADR-0786): Pick element mode (selector, capped HTML, style subset, box). Read-only like the rest.
  
var PICK_HTML_MAX=4000, PICK_SCAN_MAX=60000;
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

  window.addEventListener('message', function(ev){
    var d=ev.data;
    if(!d || d.__lucid!=='inspect' || ev.source!==window.parent) return;
    var cmd=d.cmd||{};
    // PICK mode, then CAPTURE, then the structured action allowlist, then the read. Written as one chain so the
    // routing contract pinned by preview_bridge.test.ts stays a literal substring of this line.
    var res = cmd.pick ? pick(cmd) : cmd.capture ? capture(cmd) : cmd.action ? act(cmd) : inspect(cmd); // STRUCTURED action (click/type/focus/scroll) vs read
    try{ window.parent.postMessage({ __lucid:'inspect-result', id:d.id, result:res }, '*'); }catch(_){}
  });
  // P-PREVIEW.7 (ADR-0179): proactive HEALTH report - a page whose script died (e.g. an Electron
  // renderer hitting "require is not defined") typically paints NOTHING, leaving a silent white
  // pane. Shortly after load, tell the parent what happened so it can explain instead of staying
  // mute. Read-only, fire-once, same postMessage channel; still zero egress under the frame CSP.
  function bodyEmpty(){
    try{
      var b=document.body; if(!b) return true;
      if(b.querySelector('canvas,img,svg,video,iframe,embed,object')) return false;
      return (b.innerText||'').replace(/\s+/g,'')==='';
    }catch(_){ return false; }
  }
  var healthSent=false;
  function health(){
    if(healthSent) return; healthSent=true;
    try{ window.parent.postMessage({ __lucid:'preview-health', emptyBody: bodyEmpty(), errors: errs.slice(-6) }, '*'); }catch(_){}
  }
  if(document.readyState==='complete') setTimeout(health,600);
  else window.addEventListener('load', function(){ setTimeout(health,600); });
  setTimeout(health,2500); // belt-and-braces: report even if the load event never fires
})();