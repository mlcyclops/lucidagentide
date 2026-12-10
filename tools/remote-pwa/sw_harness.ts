// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/remote-pwa/sw_harness.ts - P-PUSHOPEN.1 (ADR-0797): runs the REAL sw.js in a fake ServiceWorkerGlobalScope so
// the tests (sw.test.ts) and the demo (desktop/scripts/demo_p_pushopen_1.ts) exercise the file the site ships (it is
// plain JS, copied verbatim by build.ts) without a browser. Only what the push and notificationclick handlers touch is
// faked: registration.showNotification, clients.matchAll / openWindow, and a window's focus / postMessage.

type Handler = (e: unknown) => void;

/** What the worker passed to showNotification. */
export interface ShownNotice { title: string; options: { body: string; tag: string; data?: { laneId: string | null } } }

/** An open LUCID Remote window as clients.matchAll reports it. */
export interface FakeWindow { url: string; focused: number; messages: unknown[]; focus(): Promise<void>; postMessage(m: unknown): void }

export function fakeWindow(url: string): FakeWindow {
  const w: FakeWindow = {
    url, focused: 0, messages: [],
    async focus() { w.focused++; },
    postMessage(m) { w.messages.push(m); },
  };
  return w;
}

/** sw.js evaluated with its script at `swUrl` and these open windows. `push` delivers a payload (the object the browser
 *  decrypted); `tap` clicks a notice the worker showed. `opened` lists every URL openWindow was asked for. */
export async function loadServiceWorker(swUrl: string, windows: FakeWindow[] = []) {
  const listeners = new Map<string, Handler>();
  const shown: ShownNotice[] = [];
  const opened: string[] = [];
  const self = {
    location: new URL(swUrl),
    addEventListener: (type: string, fn: Handler) => { listeners.set(type, fn); },
    registration: { showNotification: async (title: string, options: ShownNotice["options"]) => { shown.push({ title, options }); } },
    clients: {
      matchAll: async () => windows,
      openWindow: async (url: string) => { opened.push(url); return null; },
      claim: async () => {},
    },
    skipWaiting: async () => {},
  };
  const src = await Bun.file(new URL("./sw.js", import.meta.url)).text();
  new Function("self", "caches", src)(self, {});
  const fire = async (type: string, e: object): Promise<void> => {
    const fn = listeners.get(type);
    if (!fn) throw new Error(`sw.js has no ${type} listener`);
    let done: Promise<unknown> = Promise.resolve();
    fn({ ...e, waitUntil: (p: Promise<unknown>) => { done = p; } });
    await done;
  };
  const push = (payload: unknown) => fire("push", { data: { json: () => payload } });
  const tap = (n: ShownNotice) => fire("notificationclick", { notification: { data: n.options.data, close() {} } });
  return { shown, opened, push, tap };
}
