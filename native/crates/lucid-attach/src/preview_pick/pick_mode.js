// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

var pickOn=false, pickLast=null;
var PICK_KEYS={ ArrowDown:'next', ArrowUp:'prev', ArrowLeft:'parent', ArrowRight:'child' };
function pickClean(v){ if(typeof v==='string') return pickWell(v); if(v&&typeof v==='object') for(var k in v) if(Object.prototype.hasOwnProperty.call(v,k)) v[k]=pickClean(v[k]); return v; }
function pickPost(m){ try{ window.parent.postMessage(pickClean(m),'*'); }catch(_){} }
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
