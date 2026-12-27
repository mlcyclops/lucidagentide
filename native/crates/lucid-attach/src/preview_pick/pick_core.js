// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

var PICK_HTML_MAX=4000, PICK_SCAN_MAX=60000;
function pickWell(s){ return String(s).replace(/[\uD800-\uDBFF][\uDC00-\uDFFF]|[\uD800-\uDFFF]/g, function(m){ return m.length===2?m:'\uFFFD'; }); }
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
  return pickWell(s.length>60?s.slice(0,60)+'\u2026':s);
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
