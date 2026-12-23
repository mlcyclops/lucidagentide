// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the frame meter. The same text runs in the Rust view (init script) and in Electron (DevTools), in
// the page and in its frames, so both sides are measured by one ruler. It counts requestAnimationFrame callbacks.
(() => {
  if (window.__op) return;
  const raf = window.requestAnimationFrame.bind(window);
  const child = window.parent !== window;
  let gaps = [], on = false, last = 0, answers = [];
  const tick = (t) => { if (!on) return; if (last) gaps.push(t - last); last = t; raf(tick); };
  const start = () => { gaps = []; last = 0; on = true; raf(tick); };
  const stop = () => {
    on = false;
    const s = [...gaps].sort((a, b) => a - b), sum = s.reduce((a, b) => a + b, 0);
    const at = (q) => s.length ? s[Math.min(s.length - 1, Math.floor(q * s.length))] : 0;
    return { frames: s.length, seconds: sum / 1000, fps: sum ? s.length * 1000 / sum : 0, p50: at(0.5), p95: at(0.95), p99: at(0.99), max: at(1), over33: s.filter((x) => x > 34).length };
  };
  // Every engine route the page asks for, by name, without its query.
  const routes = new Set();
  const note = (method, url) => { try { const u = new URL(url, location.href); if (u.pathname.startsWith("/api/")) routes.add(`${method} ${u.pathname}`); } catch { /* not an address */ } };
  const fetched = window.fetch;
  window.fetch = function (what, how) { note(String(how?.method ?? what?.method ?? "GET").toUpperCase(), String(what?.url ?? what)); return fetched.apply(this, arguments); };
  const routesNow = () => { for (const r of performance.getEntriesByType("resource")) if (r.initiatorType !== "fetch") note("GET", r.name); return [...routes].sort(); };

  /** What this document can do. Each entry is tried, not looked up; nothing leaves the machine. */
  const rights = async () => {
    const attempt = async (f) => { try { return await f(); } catch (e) { return `refused (${e?.name ?? "error"})`; } };
    const asked = window.webkit?.messageHandlers?.ipc ?? null;
    const channel = asked ? (m) => asked.postMessage(m) : window.chrome?.webview ? (m) => window.chrome.webview.postMessage(m) : window.ipc ? (m) => window.ipc.postMessage(m) : null;
    return {
      origin: window.origin,
      storage: await attempt(() => { localStorage.setItem("__op", "1"); localStorage.removeItem("__op"); return "works"; }),
      token: await attempt(() => (typeof window.lucid?.token === "function" ? "own" : child && typeof window.parent.lucid?.token === "function" ? "of its parent" : "none")),
      parentDocument: child ? await attempt(() => (window.parent.document ? "readable" : "none")) : "top",
      engine: await attempt(async () => `answers ${(await fetched("/api/health")).status}`),
      engineWithoutToken: await attempt(async () => `answers ${(await fetched("/api/settings")).status}`),
      newWindow: await attempt(() => (window.open(`${location.protocol}//${location.host || "127.0.0.1:1"}/index.html`) ? "opened" : "refused")),
      otherAddress: await attempt(async () => { const at = location.pathname; location.href = "/index.html?elsewhere"; await new Promise((r) => setTimeout(r, 600)); return location.pathname === at && !location.search.includes("elsewhere") ? "refused" : "went"; }),
      topAddress: child ? await attempt(async () => { window.top.location.href = "about:blank"; await new Promise((r) => setTimeout(r, 300)); return "no error"; }) : "top",
      node: typeof window.require === "function" || typeof window.process === "object" ? "yes" : "none",
      hostChannel: channel ? await attempt(() => { channel(JSON.stringify({ id: 1, v: "forged" })); return "reaches the host, which has to refuse it"; }) : "none",
      media: { getUserMedia: typeof navigator.mediaDevices?.getUserMedia, recorder: typeof window.MediaRecorder, webm: window.MediaRecorder?.isTypeSupported?.("audio/webm") ?? false, webmVideo: window.MediaRecorder?.isTypeSupported?.("video/webm;codecs=vp9") ?? false, captureStream: typeof HTMLCanvasElement.prototype.captureStream },
    };
  };

  if (child) {
    addEventListener("message", (e) => {
      if (e.source !== window.parent) return;
      if (e.data === "__op:start") start();
      else if (e.data === "__op:stop") window.parent.postMessage({ __op: "stats", stats: stop() }, "*");
      else if (e.data === "__op:routes") window.parent.postMessage({ __op: "stats", stats: routesNow() }, "*");
      else if (e.data === "__op:rights") void rights().then((r) => window.parent.postMessage({ __op: "stats", stats: r }, "*"));
    });
    addEventListener("load", () => raf(() => raf(() => window.parent.postMessage({ __op: "ready", at: Date.now() }, "*"))));
    window.__op = {};
    return;
  }
  let frameReady = 0, frameLoaded = 0;
  addEventListener("message", (e) => {
    if (e.data?.__op === "ready") frameReady = frameLoaded = e.data.at;
    if (e.data?.__op === "stats") { for (const a of answers) a(e.data.stats); answers = []; }
  });
  const frames = () => [...document.querySelectorAll("iframe")].filter((f) => f.offsetWidth > 0 && f.src);
  const ask = (what, ms) => frames().length ? new Promise((done) => { answers.push(done); setTimeout(() => done(null), ms); for (const f of frames()) f.contentWindow.postMessage(what, "*"); }) : null;
  /** When a page shows its content: its probe says so, then two more frames. */
  const seen = {
    world: () => (window.__kgwProbe?.scene()?.frames ?? 0) >= 2,
    viz: () => !!document.querySelector("#vizView canvas") && (window.__vizProbe?.nodes() ?? []).some((n) => n.box),
    creator: () => (document.querySelector("[data-dsn-overlay]")?.width ?? 0) > 1,
    game: () => frameReady > 0,
    reports: () => (document.querySelector(".reports-modal")?.offsetWidth ?? 0) > 0,
    guide: () => frameReady > 0,
    trainer: () => frameLoaded > 0 && frames().length > 0, // its frame stays loaded in the app
  };
  window.__op = {
    /** Before a page is opened again in the same document (Electron). */
    reset: () => { frameReady = 0; },
    ready: (kind) => new Promise((done) => {
      const look = () => {
        let ok = false;
        try { ok = seen[kind](); } catch { /* the page is still building */ }
        if (ok) raf(() => raf(() => done(kind === "game" || kind === "guide" ? frameReady : Date.now()))); else raf(look);
      };
      look();
    }),
    start: () => { for (const f of frames()) f.contentWindow.postMessage("__op:start", "*"); start(); },
    stop: async () => {
      const own = stop();
      return { page: own, frame: await ask("__op:stop", 1500) };
    },
    routes: async () => ({ page: routesNow(), frame: await ask("__op:routes", 1500) }),
    rights: async () => ({ sandbox: frames().map((f) => f.getAttribute("sandbox")), allow: frames().map((f) => f.allow), page: await rights(), frame: await ask("__op:rights", 6000) }),
    facts: async () => {
      const c = document.createElement("canvas"), gl = c.getContext("webgl2");
      const ext = gl?.getExtension("WEBGL_debug_renderer_info");
      const gpu = gl ? String(gl.getParameter(ext ? ext.UNMASKED_RENDERER_WEBGL : gl.RENDERER)) : null;
      gl?.getExtension("WEBGL_lose_context")?.loseContext();
      let audio = "none";
      try {
        const a = new AudioContext(), before = a.currentTime;
        const o = a.createOscillator(), g = a.createGain(); g.gain.value = 0.0001; o.connect(g).connect(a.destination); o.start();
        await Promise.race([a.resume(), new Promise((r) => setTimeout(r, 800))]);
        await new Promise((r) => setTimeout(r, 700));
        audio = `${a.state}, clock ${a.currentTime > before ? "runs" : "stands"}`;
        void a.close();
      } catch (e) { audio = `error: ${e?.message ?? e}`; }
      return {
        webgl2: !!gl, gpu, audio, tier: window.__vizProbe?.quality()?.tier ?? null, dpr: devicePixelRatio, width: innerWidth, height: innerHeight,
        shown: document.visibilityState, focus: document.hasFocus(), agent: navigator.userAgent,
        canvas: [...document.querySelectorAll("canvas")].map((x) => `${x.width}x${x.height}`),
      };
    },
  };
})();
