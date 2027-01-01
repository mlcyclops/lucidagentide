(function(){
  if (window.__lucidShim) return; window.__lucidShim = 1;
  // Links cannot navigate the opaque preview or its host. Ask the host to confirm an external
  // HTTP(S) open; a postMessage is only a request, never permission to bypass the egress gate.
  function link(e){
    if ((e.type==='click' && e.button!==0) || (e.type==='auxclick' && e.button!==1)) return;
    var node=e.target, a=null;
    if (node && node.nodeType===3) node=node.parentElement;
    if (node && node.closest) a=node.closest('a[href],area[href]');
    if (!a) return;
    var raw=a.getAttribute('href') || '', base=document.querySelector('base[target]');
    var target=(a.getAttribute('target') || (base && base.getAttribute('target')) || '').toLowerCase();
    var url=null;
    try { url=new URL(raw,document.baseURI); } catch(_) {}
    // Ordinary in-document TOC links still scroll. Targets cannot turn a fragment into a popup
    // or a parent navigation, and empty hrefs cannot reload the frame.
    if ((!target || target==='_self') && e.type==='click' && !e.ctrlKey && !e.metaKey && !e.shiftKey
      && raw.indexOf('#')!==-1 && url && url.href.split('#')[0]===window.location.href.split('#')[0]) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    if (target && target!=='_self' && target!=='_blank') return;
    // The frame's own server. A file beside the page: the preview shows one file, so the host is told and says so.
    // A place in this page, or an address written out in full: nothing is told, however the link was opened.
    if (url && url.protocol===window.location.protocol && url.host===window.location.host) {
      if (url.href.split('#')[0]===window.location.href.split('#')[0] || /^\s*(?:[a-z][a-z0-9+.-]*:|[\/\\]{2})/i.test(raw)) return;
      try { window.parent.postMessage({__lucid:'preview-local-link',href:raw.slice(0,200)},'*'); } catch(_) {}
      return;
    }
    if (!url || !raw || /[\u0000-\u0020\u007f\\]/.test(raw)
      || (url.protocol!=='http:' && url.protocol!=='https:') || !url.hostname || url.username || url.password) return;
    try { window.parent.postMessage({__lucid:'preview-external-link',url:url.href},'*'); } catch(_) {}
  }
  window.addEventListener('click',link,true);
  window.addEventListener('auxclick',link,true);

  // Shared, bounded error buffer. The inspect bridge ADOPTS this array, so preview_inspect's
  // { what: 'errors' } reports failures that happened before the bridge existed.
  var errs = window.__lucidErrs = window.__lucidErrs || [];
  function push(s){ try{ errs.push(String(s)); if(errs.length>60) errs.shift(); }catch(_){} }
  window.addEventListener('error', function(e){ push('error: ' + ((e && e.message) || e)); flag(); });
  window.addEventListener('unhandledrejection', function(e){ push('unhandledrejection: ' + (e && e.reason)); flag(); });

  // In-memory Storage, used ONLY when the real one is unreachable (opaque origin). Implements the
  // surface real code uses; index access (storage[0]) is not emulated, which no practical page needs.
  function memStorage(){
    var m = Object.create(null);
    var api = {
      getItem: function(k){ k=String(k); return Object.prototype.hasOwnProperty.call(m,k) ? m[k] : null; },
      setItem: function(k,v){ m[String(k)] = String(v); },
      removeItem: function(k){ delete m[String(k)]; },
      clear: function(){ m = Object.create(null); },
      key: function(i){ var ks=Object.keys(m); return i>=0 && i<ks.length ? ks[i] : null; }
    };
    Object.defineProperty(api, 'length', { get: function(){ return Object.keys(m).length; } });
    return api;
  }
  ['localStorage','sessionStorage'].forEach(function(name){
    var ok = false;
    // Touching the getter is what throws, so the probe itself has to be guarded.
    try { var s = window[name]; if (s) { s.getItem('__lucid_probe'); ok = true; } } catch(_) { ok = false; }
    if (ok) return; // a real Storage is available (top-level open, or a future allow-same-origin): leave it
    try {
      Object.defineProperty(window, name, { value: memStorage(), configurable: true, writable: false });
      push('note: ' + name + ' is in-memory for this preview (the frame is sandboxed, so nothing persists)');
    } catch(e) { push('error: could not polyfill ' + name + ': ' + ((e && e.message) || e)); }
  });

  // A dead page must SAY it is dead. One compact banner, first error only, dismissible, inline-styled
  // (no stylesheet reaches this frame). Invariant 11: the text is ONE block child, and the close button
  // is positioned, so nothing shatters a sentence into flex slivers.
  var shown = false;
  function flag(){
    if (shown) return; shown = true;
    var first = null;
    for (var i=0;i<errs.length;i++){ if (errs[i].indexOf('error:')===0 || errs[i].indexOf('unhandledrejection:')===0){ first = errs[i]; break; } }
    if (!first) { shown = false; return; }
    function paint(){
      if (!document.body || document.getElementById('lucid-script-error')) return;
      var d = document.createElement('div');
      d.id = 'lucid-script-error';
      d.setAttribute('style','position:fixed;left:0;right:0;top:0;z-index:2147483647;padding:9px 34px 9px 12px;'
        + 'background:#2b1116;color:#ffd9df;border-bottom:1px solid #7d2233;font:12px/1.5 ui-sans-serif,system-ui,sans-serif;'
        + 'text-align:left');
      var p = document.createElement('div');
      p.textContent = 'This preview stopped early: ' + String(first).slice(0,180)
        + ' - the page rendered but its script did not finish, so parts of it may be blank.';
      var x = document.createElement('button');
      x.textContent = '\u00d7';
      x.setAttribute('style','position:absolute;right:6px;top:5px;width:22px;height:22px;cursor:pointer;'
        + 'background:transparent;border:0;color:#ffd9df;font-size:16px;line-height:1');
      x.onclick = function(){ d.remove(); };
      d.appendChild(p); d.appendChild(x);
      document.body.appendChild(d);
    }
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', paint); else paint();
  }
})();(function(){
  if (window.__lucidMute) return;
  var on=false, ref=function(o){ return typeof WeakRef==='function' ? new WeakRef(o) : { deref:function(){ return o; } }; };
  function each(list,f){ for(var i=list.length-1;i>=0;i--){ var o=list[i].deref(); if(o) f(o); else list.splice(i,1); } }

  // Media elements: the real flag is ours while muted, the page reads and writes its own.
  var M=window.HTMLMediaElement&&HTMLMediaElement.prototype, media=[], own=new WeakMap(), seen=new WeakSet();
  var flag=M&&Object.getOwnPropertyDescriptor(M,'muted');
  function hush(el){
    if(!seen.has(el)){ seen.add(el); media.push(ref(el)); }
    if(on&&!own.has(el)){ own.set(el,flag.get.call(el)); flag.set.call(el,true); }
  }
  if(flag&&flag.get&&flag.set){
    Object.defineProperty(M,'muted',{ configurable:true, enumerable:flag.enumerable,
      get:function(){ return own.has(this) ? own.get(this) : flag.get.call(this); },
      set:function(v){ if(own.has(this)) own.set(this,!!v); else flag.set.call(this,v); } });
    var play=M.play;
    M.play=function(){ hush(this); return play.apply(this,arguments); };
    ['loadstart','play'].forEach(function(t){ document.addEventListener(t,function(e){ if(e.target instanceof HTMLMediaElement) hush(e.target); },true); });
  }

  // Web Audio: everything headed for the speakers passes one gain per context. A context that was wired up before this
  // script ran has no such gain; it is suspended instead, the first time it is seen making a sound.
  var ctxs=[], gains=new WeakMap(), known=new WeakSet(), held=new WeakSet();
  function level(c){
    var g=gains.get(c);
    if(g){ g.gain.value=on?0:1; return; }
    if(on&&c.state==='running'){ held.add(c); c.suspend(); }
    else if(!on&&held.has(c)){ held.delete(c); c.resume(); }
  }
  function meet(c){ if(!known.has(c)){ known.add(c); ctxs.push(ref(c)); } }
  if(window.AudioNode&&window.AudioContext){
    var N=AudioNode.prototype, connect=N.connect, cut=N.disconnect;
    var speakers=function(n){ return n instanceof AudioDestinationNode && n.context instanceof AudioContext; };
    N.connect=function(to,out){
      if(!speakers(to)) return connect.apply(this,arguments);
      var c=to.context, g=gains.get(c);
      if(!g){ g=c.createGain(); gains.set(c,g); connect.call(g,to); meet(c); level(c); }
      if(this!==g) connect.call(this,g,out||0);
      return to;
    };
    N.disconnect=function(to){
      if(arguments.length&&to instanceof AudioNode&&speakers(to)&&gains.has(to.context)){
        var a=Array.prototype.slice.call(arguments); a[0]=gains.get(to.context); return cut.apply(this,a);
      }
      return cut.apply(this,arguments);
    };
    if(window.AudioScheduledSourceNode){
      var S=AudioScheduledSourceNode.prototype, B=window.AudioBufferSourceNode&&AudioBufferSourceNode.prototype;
      [S,B].forEach(function(p){
        if(!p||!Object.prototype.hasOwnProperty.call(p,'start')) return;
        var start=p.start;
        p.start=function(){ if(this.context instanceof AudioContext){ meet(this.context); if(on) level(this.context); } return start.apply(this,arguments); };
      });
    }
  }

  var speech=window.speechSynthesis;
  if(speech&&speech.speak){
    var speak=speech.speak.bind(speech);
    try{ speech.speak=function(u){ if(on) u.volume=0; return speak(u); }; }catch(_){}
  }

  window.__lucidMute=function(v){
    on=v===true;
    Array.prototype.forEach.call(document.querySelectorAll('audio,video'),hush);
    each(media,function(el){ if(on) hush(el); else if(own.has(el)){ var was=own.get(el); own.delete(el); flag.set.call(el,was); } });
    each(ctxs,level);
    if(on&&speech) speech.cancel();
  };
})();(function(){
  if(window.parent===window) return;
  window.addEventListener('message',function(ev){
    var d=ev.data;
    if(ev.source===window.parent && d && d.__lucid==='preview-mute' && typeof d.on==='boolean') window.__lucidMute(d.on);
  });
  window.parent.postMessage({__lucid:'preview-mute-ready'},'*');
})();