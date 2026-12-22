// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Vendored from ~/.agents/skills/frame-stepped-capture/scripts/overlay.js (TechLead 187 LLC), trimmed to the stills path: no recording, no review.
// Demo overlay for frame-stepped capture (init script, top frame only; install after vclock.js). A visible cursor that
// eases to targets, a click ripple, a highlight ring that tracks its element every frame, a chapter pill and a title
// card. Everything animates from requestAnimationFrame + performance.now, so the virtual clock drives it frame by frame.
// Adapted from the owner's tradewinds-video-kit frame-stepped-demo-video overlay.
(() => {
  if (window.top !== window || window.__demo) return;
  const css = `
  #dm-root{position:fixed;inset:0;pointer-events:none;z-index:2147483600;font-family:Inter,system-ui,sans-serif}
  #dm-ring{position:absolute;border:2.5px solid #f5c542;border-radius:12px;box-shadow:0 0 0 5px rgba(245,197,66,.18),0 0 26px rgba(245,197,66,.45);opacity:0}
  #dm-cursor{position:absolute;width:26px;height:26px;margin:-3px 0 0 -4px;opacity:0;filter:drop-shadow(0 2px 4px rgba(0,0,0,.6))}
  .dm-ripple{position:absolute;width:12px;height:12px;margin:-6px 0 0 -6px;border-radius:50%;border:2px solid #f5c542}
  #dm-chap{position:absolute;left:28px;bottom:28px;padding:9px 20px;border-radius:999px;background:rgba(8,14,26,.88);border:1px solid rgba(70,200,220,.65);color:#e8eef8;font-size:19px;font-weight:600;letter-spacing:.3px;box-shadow:0 6px 24px rgba(0,0,0,.45);opacity:0;white-space:nowrap}
  #dm-card{position:absolute;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;background:radial-gradient(ellipse at center,rgba(8,14,26,.82) 0%,rgba(5,8,16,.95) 70%);color:#e8eef8;text-align:center;opacity:0}
  #dm-card .a{font-size:84px;font-weight:700;background:linear-gradient(90deg,#46c8dc,#e07bf0);-webkit-background-clip:text;background-clip:text;color:transparent}
  #dm-card .b{font-size:28px;font-weight:500;margin-top:12px;color:#cfd8e6}`;
  const boot = () => {
    if (document.getElementById("dm-root")) return;
    const st = document.createElement("style"); st.textContent = css; document.head.appendChild(st);
    const root = document.createElement("div"); root.id = "dm-root";
    root.innerHTML = `<div id="dm-ring"></div><div id="dm-chap"></div><div id="dm-card"><div class="a"></div><div class="b"></div></div>
      <svg id="dm-cursor" viewBox="0 0 24 24"><path d="M3 2l7.5 19 2.6-7.9 7.9-2.6z" fill="#fff" stroke="#0b1220" stroke-width="1.4" stroke-linejoin="round"/></svg>`;
    document.body.appendChild(root);
  };
  if (document.body) boot(); else document.addEventListener("DOMContentLoaded", boot);
  const $ = (id) => document.getElementById(id);
  const ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
  const tweens = new Set();
  const tween = (ms, fn) => new Promise((res) => { const t0 = performance.now(); const tw = { fn: (now) => { const t = Math.min(1, (now - t0) / ms); fn(ease(t), t); if (t >= 1) { tweens.delete(tw); res(); } } }; tweens.add(tw); });
  let ring = null; // { resolve: () => rect|null, until, pad, vis }
  const cur = { x: innerWidth / 2, y: innerHeight + 40, shown: false };
  const loop = (now) => {
    for (const tw of [...tweens]) tw.fn(now);
    const r = $("dm-ring");
    if (r) {
      if (ring) {
        const rect = ring.resolve();
        const alive = now < ring.until;
        if (rect && rect.width > 0 && rect.height > 0 && alive) {
          const p = ring.pad;
          r.style.left = (rect.left - p) + "px"; r.style.top = (rect.top - p) + "px";
          r.style.width = (rect.width + 2 * p) + "px"; r.style.height = (rect.height + 2 * p) + "px";
          ring.vis = Math.min(1, ring.vis + 0.12);
        } else ring.vis = Math.max(0, ring.vis - 0.12);
        r.style.opacity = String(ring.vis);
        if (!alive && ring.vis <= 0) ring = null;
      } else r.style.opacity = "0";
    }
    const c = $("dm-cursor");
    if (c) { c.style.left = cur.x + "px"; c.style.top = cur.y + "px"; c.style.opacity = cur.shown ? "1" : "0"; }
    requestAnimationFrame(loop);
  };
  requestAnimationFrame(loop);
  // Element lookup that also reaches into same-origin iframes: "iframe.app >>> .deploy".
  const find = (sel) => {
    const [outer, inner] = String(sel).split(">>>").map((s) => s && s.trim());
    if (!inner) { const el = document.querySelector(outer); return el ? { el, frame: null } : null; }
    const fr = document.querySelector(outer);
    let d = null; try { d = fr && fr.contentDocument; } catch {}
    const el = d && d.querySelector(inner);
    return el ? { el, frame: fr } : null;
  };
  const rectOf = (hit) => {
    if (!hit) return null;
    const r = hit.el.getBoundingClientRect();
    if (!hit.frame) return r;
    const fr = hit.frame, f = fr.getBoundingClientRect(), cs = getComputedStyle(fr); // content box = border + padding in
    const left = f.left + fr.clientLeft + parseFloat(cs.paddingLeft), top = f.top + fr.clientTop + parseFloat(cs.paddingTop);
    return { left: left + r.left, top: top + r.top, width: r.width, height: r.height };
  };
  /** Center of `sel` in top-frame viewport pixels, or null when it is missing or outside the viewport. */
  const center = (sel) => {
    const r = rectOf(find(sel));
    if (!r || r.width <= 0 || r.height <= 0) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    return x >= 0 && y >= 0 && x < innerWidth && y < innerHeight ? { x, y } : null;
  };
  window.__demo = {
    find, rectOf, center,
    /** Ring that follows `sel` for `ms`. */
    ring(sel, ms = 2600, pad = 6) { if (!center(sel)) return false; ring = { resolve: () => rectOf(find(sel)), until: performance.now() + ms, pad, vis: 0 }; return true; },
    clearRing() { if (ring) ring.until = 0; },
    chap(text) { const c = $("dm-chap"); if (!c) return; if (!text) { tween(400, (e) => { c.style.opacity = String(1 - e); }); return; } c.textContent = text; tween(450, (e) => { c.style.opacity = String(e); c.style.transform = `translateY(${(1 - e) * 10}px)`; }); },
    card(show, title, subtitle, ms = 900) { const el = $("dm-card"); if (!el) return; if (show) { el.querySelector(".a").textContent = title || ""; el.querySelector(".b").textContent = subtitle || ""; } const from = Number(el.style.opacity || 0); tween(ms, (e) => { el.style.opacity = String(from + ((show ? 1 : 0) - from) * e); }); },
    /** Start easing the cursor to (x, y) over ms; the virtual clock moves it as frames are stepped. */
    cursorTo(x, y, ms = 800) { cur.shown = true; const x0 = cur.x, y0 = cur.y; tween(ms, (e) => { cur.x = x0 + (x - x0) * e; cur.y = y0 + (y - y0) * e; }); },
    cursor() { return { x: cur.x, y: cur.y, shown: cur.shown }; },
    hideCursor() { cur.shown = false; },
    ripple(x, y) { const d = document.createElement("div"); d.className = "dm-ripple"; d.style.left = x + "px"; d.style.top = y + "px"; $("dm-root").appendChild(d); tween(500, (e) => { d.style.transform = `scale(${1 + e * 3.5})`; d.style.opacity = String(1 - e); }).then(() => d.remove()); },
  };
})();
