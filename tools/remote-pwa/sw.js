// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// tools/remote-pwa/sw.js - P-REMOTE.3 (ADR-0226/0227): the PWA service worker (installability + offline shell).
//
// Caches ONLY the static app shell so "Add to Home Screen" works and a cold launch paints instantly. It NEVER
// caches session data: the relay WebSocket, Firebase auth, and Google's CDN are always network (a stale token
// or a cached session would be wrong AND a data-at-rest surface). Same-origin shell requests are NETWORK-FIRST
// so a deployed fix reaches an installed phone immediately; the cache is offline fallback only.

const CACHE = "lucid-remote-v9"; // P-PWAPUSH.1 (ADR-0793): the Notify me row + push handlers
const SHELL = ["./", "./index.html", "./app.js", "./firebase_auth.js", "./config.js", "./manifest.webmanifest", "./icon.svg?v=3"];

// P-REMOTE.13 (the "sometimes I get the OLD app" bug): "network-first" was really HTTP-CACHE-first.
// The shell files ship under STABLE names (app.js, index.html) and the hosting CDN serves them with a
// nonzero max-age, so a plain fetch() here could be answered by the browser's HTTP cache with a WEEKS-old
// app.js - no network involved - and the ok-response branch below then wrote that stale copy back into
// the SW cache, extending the rot. `cache: "no-cache"` forces a conditional revalidation (ETag) all the
// way to the CDN, so a deployed fix reaches the phone on the next launch; the SW cache stays what it was
// meant to be: OFFLINE fallback only.
const freshen = (request) => new Request(request, { cache: "no-cache" });

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches.keys().then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k)))).then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  // Same-origin contains only the static shell. Session/auth/checkout traffic is cross-origin and never cached.
  if (e.request.method !== "GET" || url.origin !== self.location.origin) return;
  e.respondWith(
    fetch(freshen(e.request)).then((response) => {
      if (response.ok) {
        const copy = response.clone();
        e.waitUntil(caches.open(CACHE).then((cache) => cache.put(e.request, copy)));
      }
      return response;
    }).catch(() => caches.match(e.request, { ignoreSearch: true }).then((hit) => hit || Response.error())),
  );
});

// P-PWAPUSH.1 (ADR-0793): "ping me when an agent needs me". The desktop engine sends Web Push straight to this phone's
// push service; the browser decrypts it (RFC 8291) and hands this worker `{ kind, lane }`, nothing else: no transcript,
// no room key, no link. The notification names the agent and what it needs. A payload that does not parse still shows
// a generic notice (a push the user subscribed to must never be silent).
const PUSH_TEXT = {
  "needs-approval": (lane) => [`Agent "${lane}" needs your approval`, "Open LUCID Remote to allow or deny the request."],
  "needs-input": (lane) => [`Agent "${lane}" is waiting on you`, "Open LUCID Remote to send the next prompt."],
  stuck: (lane) => [`Agent "${lane}" is likely stuck`, "A running tool call shows no activity."],
  done: (lane) => [`Agent "${lane}" finished its turn`, "Open LUCID Remote to review the result."],
};

function pushNotice(data) {
  const kind = data && typeof data.kind === "string" && Object.hasOwn(PUSH_TEXT, data.kind) ? data.kind : null;
  const lane = data && typeof data.lane === "string" ? data.lane.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 80) : "";
  if (!kind || !lane) return { title: "An agent needs you", body: "Open LUCID Remote to see which one.", tag: "lucid-attention" };
  const [title, body] = PUSH_TEXT[kind](lane);
  return { title, body, tag: `lucid-attention:${lane}` };
}

self.addEventListener("push", (e) => {
  let data = null;
  try { data = e.data ? e.data.json() : null; } catch { data = null; }
  const n = pushNotice(data);
  e.waitUntil(self.registration.showNotification(n.title, { body: n.body, tag: n.tag, renotify: true, icon: "./icon.svg?v=3", badge: "./icon.svg?v=3" }));
});

// A tap focuses the open LUCID Remote window (its URL still holds the invite fragment), else opens the app's start
// page. The room key never rides a notification: the start page offers the out-of-band reconnect, or the user opens
// the invite again from the desktop.
self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  e.waitUntil((async () => {
    const start = new URL("./", self.location.href).href;
    const wins = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    const mine = wins.find((c) => c.url.startsWith(start));
    if (mine) { await mine.focus(); return; }
    await self.clients.openWindow(start);
  })());
});
