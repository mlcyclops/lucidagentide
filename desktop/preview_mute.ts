// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/preview_mute.ts - P-PREVIEW.MUTE1 (ADR-0861): silence what the Preview panel plays, and only that.
//
// Electron can mute a whole window, which would also silence LUCID reading a reply aloud. So the mute runs inside each
// previewed page: one script that turns down its media elements, Web Audio and speech, and turns them back up. The page
// keeps running and keeps seeing its own values (a page that sets `muted = false` reads false back), so a game or a
// test the agent drives behaves the same with the sound off.
//
// Two ways in, one script: a page LUCID serves carries it from its first line (preview_bridge.ts injects it) and is
// told over postMessage; a plugin app or a site has its own origin, so Electron main runs it in the frame
// (muteFrames) as it commits. A page that starts an endless sound from an inline script in its first bytes can be ahead of
// that and stay audible until it is reloaded; one that loads its code from a file is not. PURE strings plus a frame filter; no imports, so main, engine and renderer can all load it.

/** The page's half. Defines `window.__lucidMute(on)`; idempotent. */
export const PREVIEW_MUTE_JS = `(function(){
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
})();`;

/** For a page LUCID serves: take the mute from the window that frames it, and ask for the current one on load. */
export const PREVIEW_MUTE_LISTEN_JS = `(function(){
  if(window.parent===window) return;
  window.addEventListener('message',function(ev){
    var d=ev.data;
    if(ev.source===window.parent && d && d.__lucid==='preview-mute' && typeof d.on==='boolean') window.__lucidMute(d.on);
  });
  window.parent.postMessage({__lucid:'preview-mute-ready'},'*');
})();`;

/** The bits of Electron's WebFrameMain muteFrames needs. */
export interface MutableFrame { url: string; executeJavaScript(code: string): Promise<unknown> }

/** Mute or unmute the frames that show something from another origin: plugin apps and approved sites. The app's own
 *  frames are left alone (a served preview has its own listener). A frame that navigated away meanwhile is skipped. */
export function muteFrames(frames: readonly MutableFrame[], appOrigin: string, on: boolean): void {
  for (const f of frames) {
    let url: URL;
    try { url = new URL(f.url); } catch { continue; }
    if ((url.protocol !== "http:" && url.protocol !== "https:") || url.origin === appOrigin) continue;
    void f.executeJavaScript(`${PREVIEW_MUTE_JS}window.__lucidMute(${on});`).catch(() => { /* the frame is gone */ });
  }
}
