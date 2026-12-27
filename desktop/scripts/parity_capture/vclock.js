// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Vendored from ~/.agents/skills/frame-stepped-capture/scripts/vclock.js (TechLead 187 LLC), trimmed to the stills path: no recording, no review.
// Virtual clock for frame-stepped capture. Install as an init script (runs before page scripts, in every frame).
// Nothing time-based moves until window.__vclock.step(ms) is awaited; one step advances virtual time by exactly ms:
// due timers fire in order, one requestAnimationFrame batch runs, CSS/Web Animations and playing media are seeked.
// Controls: performance.now, Date.now / new Date(), requestAnimationFrame, setTimeout/setInterval, requestIdleCallback,
// document.getAnimations() (CSS animations, CSS transitions, element.animate), <video>/<audio>.
// Not controlled: Web Workers, OffscreenCanvas in a worker, network, audio output, event.timeStamp,
// document.timeline.currentTime, cross-origin frames (they keep real time).
(() => {
  if (window.__vclock) return;
  const RealDate = Date;
  const realSetTimeout = setTimeout;
  // Same origin every run: performance.now() is 0 at load, so absolute rAF timestamps repeat frame for frame.
  // Date starts at the real wall clock floored to a whole second, so second ticks land on the same frames each run.
  const baseDate = Math.floor(RealDate.now() / 1000) * 1000;
  let elapsed = 0;
  const now = () => elapsed;
  const dateNow = () => Math.floor(baseDate + elapsed);

  // Timers: id -> { at (elapsed ms), every (interval ms or null), fn, args }. Map order = id order = tie-break.
  const timers = new Map();
  let nextId = 1;
  let firing = false;
  const report = (e) => (self.reportError || console.error)(e);
  const addTimer = (fn, delay, args, repeat) => {
    const id = nextId++;
    // A timer created while timers fire waits at least 1 ms, so a setTimeout(0) chain cannot spin forever in one step;
    // intervals repeat no faster than 4 ms, the browser's own clamp.
    const d = Math.max(firing ? 1 : 0, Number(delay) || 0);
    timers.set(id, { at: elapsed + d, every: repeat ? Math.max(4, d) : null, fn, args });
    return id;
  };
  const clearTimer = (id) => { timers.delete(id); };
  window.setTimeout = (fn, delay, ...args) => addTimer(fn, delay, args, false);
  window.setInterval = (fn, delay, ...args) => addTimer(fn, delay, args, true);
  window.clearTimeout = window.clearInterval = clearTimer;
  window.requestIdleCallback = (fn) => addTimer(() => fn({ didTimeout: false, timeRemaining: () => 10 }), 1, [], false);
  window.cancelIdleCallback = clearTimer;

  let raf = new Map();
  window.requestAnimationFrame = (fn) => { const id = nextId++; raf.set(id, fn); return id; };
  window.cancelAnimationFrame = (id) => { raf.delete(id); };

  performance.now = now;
  function VDate(...a) {
    if (!new.target) return new RealDate(dateNow()).toString();
    return a.length ? new RealDate(...a) : new RealDate(dateNow());
  }
  VDate.prototype = RealDate.prototype;
  VDate.now = dateNow;
  VDate.parse = RealDate.parse;
  VDate.UTC = RealDate.UTC;
  window.Date = VDate;

  // Media: play() only marks the element as playing (paused reads false, play/playing fire); each step seeks it.
  const playing = new Map(); // element -> media time (s)
  const proto = HTMLMediaElement.prototype;
  const realPause = proto.pause;
  const realPaused = Object.getOwnPropertyDescriptor(proto, "paused").get;
  Object.defineProperty(proto, "paused", { configurable: true, get() { return !playing.has(this) && realPaused.call(this); } });
  proto.play = function () {
    if (!playing.has(this)) {
      playing.set(this, this.currentTime);
      realPause.call(this);
      this.dispatchEvent(new Event("play"));
      this.dispatchEvent(new Event("playing"));
    }
    return Promise.resolve();
  };
  proto.pause = function () { const was = playing.delete(this); realPause.call(this); if (was) this.dispatchEvent(new Event("pause")); };

  // A macrotask boundary, so promise chains started by one callback settle before the next one runs.
  const mc = new MessageChannel();
  const waiters = [];
  mc.port1.onmessage = () => waiters.shift()();
  const tick = () => new Promise((r) => { waiters.push(r); mc.port2.postMessage(0); });

  // Animations: paused on first sight, then driven from the clock. One the page paused itself (pause(), or CSS
  // animation-play-state) is left alone until it plays again; play() or reverse() after the end re-adopts it.
  const DONE = Symbol("done");
  const anims = new WeakMap(); // Animation -> local time we drive it at, or DONE
  const seeds = new WeakMap(); // Animation -> local time to resume from when (re)adopted
  const pagePaused = new WeakSet();
  const AP = Animation.prototype;
  const realAnimPause = AP.pause;
  AP.pause = function () { pagePaused.add(this); return realAnimPause.call(this); };
  // play() after the end restarts from the start (the default seed); resuming a page-paused one continues from there.
  const adopt = (a) => {
    const t = anims.get(a);
    if (t === DONE) anims.delete(a);
    else if (t === undefined && pagePaused.has(a)) seeds.set(a, a.currentTime);
    pagePaused.delete(a);
  };
  const realPlay = AP.play;
  AP.play = function () { adopt(this); return realPlay.call(this); };
  // Native reverse() defers the rate flip to the next real frame, which the clock never waits for: flip it now.
  AP.reverse = function () { adopt(this); this.playbackRate = -this.playbackRate; return realPlay.call(this); };

  function seekAnimations(ms) {
    if (!document.getAnimations) return;
    for (const a of document.getAnimations()) {
      if (a.timeline && a.timeline !== document.timeline) continue; // scroll-driven: follows scroll, not time
      if (pagePaused.has(a)) continue;
      let t = anims.get(a);
      if (t === DONE) continue;
      if (t === undefined && a.playState === "paused") continue; // CSS animation-play-state: paused
      if (a.playState !== "paused") realAnimPause.call(a);
      const rate = a.playbackRate;
      const end = a.effect ? a.effect.getComputedTiming().endTime : Infinity;
      if (t === undefined) { t = seeds.get(a) ?? (rate < 0 && Number.isFinite(end) ? end : 0); seeds.delete(a); } // first seen: starts now
      else t += ms * rate;
      if ((rate > 0 && t >= end) || (rate < 0 && t <= 0)) {
        a.finish(); // fires finish events and resolves anim.finished; a forwards fill keeps its end state
        anims.set(a, DONE);
        continue;
      }
      a.currentTime = t;
      anims.set(a, t);
    }
  }

  function seekMedia(ms) {
    for (const el of document.querySelectorAll("video, audio")) {
      if (!realPaused.call(el) && !playing.has(el)) { playing.set(el, el.currentTime); realPause.call(el); } // autoplay
    }
    const seeks = [];
    for (const [el, t0] of playing) {
      if (!el.isConnected) { playing.delete(el); continue; }
      let t = t0 + (ms / 1000) * (el.playbackRate || 1);
      const dur = el.duration;
      if (Number.isFinite(dur) && t >= dur) {
        if (el.loop) t %= dur;
        else { t = dur; playing.delete(el); el.dispatchEvent(new Event("pause")); el.dispatchEvent(new Event("ended")); }
      }
      if (playing.has(el)) playing.set(el, t);
      if (el.readyState >= 1) {
        seeks.push(new Promise((r) => { el.addEventListener("seeked", r, { once: true }); realSetTimeout(r, 1000); }));
        el.currentTime = t;
      }
    }
    return Promise.all(seeks);
  }

  let busy = false;
  async function step(ms) {
    if (busy) throw new Error("__vclock.step: a step is already running; await it first");
    busy = true;
    try {
      return await advance(ms);
    } finally {
      busy = false;
    }
  }

  async function advance(ms) {
    // 1 ns tolerance: 24 float steps of 1000/30 may sum to 799.9999999, and a timer due at 800 belongs to that frame.
    const target = elapsed + ms;
    const limit = target + 1e-6;
    firing = true;
    try {
      for (;;) {
        let due = null;
        for (const [id, t] of timers) if (t.at <= limit && (!due || t.at < due[1].at)) due = [id, t];
        if (!due) break;
        const [id, t] = due;
        elapsed = Math.max(elapsed, Math.min(t.at, target));
        if (t.every == null) timers.delete(id);
        else t.at = elapsed + t.every;
        try { typeof t.fn === "function" ? t.fn(...t.args) : (0, eval)(String(t.fn)); } catch (e) { report(e); }
        await tick();
      }
    } finally {
      firing = false;
    }
    elapsed = target;
    const batch = raf;
    raf = new Map();
    const ts = now();
    for (const fn of batch.values()) { try { fn(ts); } catch (e) { report(e); } }
    await tick();
    seekAnimations(ms);
    await seekMedia(ms);
    for (let i = 0; i < window.frames.length; i++) {
      let child = null;
      try { child = window.frames[i].__vclock; } catch {} // cross-origin: keeps real time
      if (child) await child.step(ms);
    }
    return elapsed;
  }

  Object.defineProperty(window, "__vclock", {
    value: Object.freeze({ step, now, frozen: true }),
  });
})();
