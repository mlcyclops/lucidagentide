// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/remote-pwa/push_client.ts - P-PWAPUSH.1 (ADR-0793): the phone side of "ping me when an agent needs me".
//
// The Notify me row in the status panel. On a full-link (EDIT) session the app asks the desktop (`push` status frame,
// sealed like every collab frame) for its VAPID key and whether it already holds this phone's subscription; the answer
// (`push-info`) decides the row. Notify me asks for notification permission FROM THE TAP (iOS refuses it otherwise),
// subscribes with the desktop's key and hands the subscription over the encrypted collab channel, never to the relay in
// clear. Turn off drops it on both ends. The row states the limits plainly: iPhone needs the app on the Home Screen
// (iOS 16.4 or later), and a notice only comes while the desktop is running and online.

import type { CollabGuest } from "../../desktop/collab/guest.ts";
import type { PushInfoFrame } from "../../desktop/collab/frames.ts";

/** ok: this browser can subscribe; ios-home-screen: an iPhone/iPad tab, which gets Web Push only as a Home Screen app;
 *  unsupported: no Push API here; denied: the user blocked notifications for this app. */
export type PushSupport = "ok" | "ios-home-screen" | "unsupported" | "denied";

const LIMITS = "Works while the desktop is running and online.";

export function pushSupport(): PushSupport {
  let sw: ServiceWorkerContainer | null = null;
  try { sw = navigator.serviceWorker ?? null; } catch { sw = null; } // a sandboxed frame throws on the read
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.userAgent.includes("Macintosh") && navigator.maxTouchPoints > 1);
  const standalone = window.matchMedia?.("(display-mode: standalone)").matches === true;
  if (!sw || !("PushManager" in window) || !("Notification" in window)) return ios && !standalone ? "ios-home-screen" : "unsupported";
  return Notification.permission === "denied" ? "denied" : "ok";
}

/** What the row shows. Null info = the desktop never answered (an older desktop, or a view-only link): no row. */
export function pushRow(info: PushInfoFrame | null, support: PushSupport, readOnly: boolean): { hidden: boolean; note: string; button: "Notify me" | "Turn off" | null } {
  if (readOnly || !info) return { hidden: true, note: "", button: null };
  const extra = info.message ? ` ${info.message}` : "";
  if (!info.available) return { hidden: false, note: info.message ?? "This desktop cannot send phone notifications right now.", button: null };
  if (info.subscribed) {
    const paused = info.paused ? " Phone push is switched off on the desktop right now (Settings, Notifications)." : "";
    return { hidden: false, note: `Notifications are on for this phone.${paused} ${LIMITS}${extra}`, button: "Turn off" };
  }
  switch (support) {
    case "ios-home-screen":
      return { hidden: false, note: `To get notifications on iPhone, add LUCID Remote to your Home Screen (Share, then Add to Home Screen; iOS 16.4 or later), open it from there and tap Notify me. ${LIMITS}`, button: null };
    case "unsupported":
      return { hidden: false, note: "This browser cannot receive push notifications.", button: null };
    case "denied":
      return { hidden: false, note: "Notifications are blocked for this app. Allow them in your phone's settings, then come back.", button: null };
    case "ok":
      return { hidden: false, note: `Get a notification on this phone when an agent needs you, even with this app closed. ${LIMITS}${extra}`, button: "Notify me" };
  }
}

/** The service worker registration, or null when there is none within a few seconds (never hangs the row). The timer
 *  uses the executor form on purpose: Promise.withResolvers is missing before iOS 17.4, and push works from 16.4. */
async function registration(): Promise<ServiceWorkerRegistration | null> {
  try {
    return await Promise.race([navigator.serviceWorker.ready, new Promise<null>((resolve) => setTimeout(() => resolve(null), 4000))]);
  } catch { return null; }
}

/** This phone's current push subscription, if any. */
export async function currentSubscription(): Promise<PushSubscription | null> {
  const reg = await registration();
  if (!reg) return null;
  try { return await reg.pushManager.getSubscription(); } catch { return null; }
}

function keyBytes(b64u: string): Uint8Array<ArrayBuffer> {
  const bin = atob(b64u.replace(/-/g, "+").replace(/_/g, "/") + "=".repeat((4 - (b64u.length % 4)) % 4));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function sameKey(a: ArrayBuffer | null, b: Uint8Array): boolean {
  if (!a || a.byteLength !== b.byteLength) return false;
  const x = new Uint8Array(a);
  return x.every((v, i) => v === b[i]);
}

/** The label the desktop lists for this phone in Settings. */
function deviceLabel(): string {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return "iPhone";
  if (/iPad/.test(ua) || (ua.includes("Macintosh") && navigator.maxTouchPoints > 1)) return "iPad";
  if (/Android/.test(ua)) return /Mobile/.test(ua) ? "Android phone" : "Android tablet";
  return "Browser";
}

/** Notify me. MUST be called straight from the tap: the permission prompt is the first thing it does. Returns a message
 *  for the row when it could not finish, else null (the desktop's push-info then repaints the row). */
export async function enablePush(guest: CollabGuest, vapidKey: string): Promise<string | null> {
  const permission = await Notification.requestPermission();
  if (permission !== "granted") return "Notifications were not allowed. Allow them for this app in your phone's settings, then tap Notify me again.";
  const reg = await registration();
  if (!reg) return "This app has no service worker running, so it cannot receive notifications. Reload it and try again.";
  const key = keyBytes(vapidKey);
  try {
    let sub = await reg.pushManager.getSubscription();
    // A subscription made for another desktop's key cannot carry this one's pushes: replace it.
    if (sub && !sameKey(sub.options.applicationServerKey, key)) { await sub.unsubscribe().catch(() => false); sub = null; }
    sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
    const j = sub.toJSON();
    const p256dh = j.keys?.p256dh;
    const auth = j.keys?.auth;
    if (!j.endpoint || !p256dh || !auth) return "This browser gave an incomplete push subscription.";
    if (!guest.pushSubscribe({ endpoint: j.endpoint, keys: { p256dh, auth } }, deviceLabel())) return "Phone notifications need the full link from the desktop.";
    return null;
  } catch (e) {
    return `Could not turn on notifications: ${String((e as Error)?.message ?? e).slice(0, 120)}`;
  }
}

/** Turn off: the desktop forgets the subscription, then this phone drops it. */
export async function disablePush(guest: CollabGuest): Promise<void> {
  const sub = await currentSubscription();
  if (!sub) { guest.pushStatus(); return; }
  guest.pushUnsubscribe(sub.endpoint);
  await sub.unsubscribe().catch(() => false);
}
