// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.1 (ADR-0741): the periodic check, proven end to end against a local generic feed. A real electron-updater
// AppUpdater (generic provider, the "feed" channel's provider) runs the update loop; the feed starts at the running
// version, then publishes a newer one while the "app" runs, and the timer's next check after 4 hours finds it.

import { afterAll, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { type ClientRequest, request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { HttpExecutor } from "builder-util-runtime";
import { NsisUpdater } from "electron-updater";
import { runUpdateLoop, TICK_MS } from "./update_loop.ts";

class NodeHttp extends HttpExecutor<ClientRequest> {
  createRequest(options: object, callback: (res: unknown) => void) { return request(options, callback); }
}

const dir = mkdtempSync(join(tmpdir(), "p-update-1-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

test("a timer check 4 hours later finds a release published while the app runs", async () => {
  let published = "2.8.0";
  let feedHits = 0;
  const feed = Bun.serve({
    port: 0,
    fetch(req) {
      if (!new URL(req.url).pathname.endsWith(".yml")) return new Response("not found", { status: 404 });
      feedHits++;
      const file = `LUCID-${published}.exe`;
      return new Response(`version: ${published}\nfiles:\n  - url: ${file}\n    sha512: AAAA\n    size: 10\npath: ${file}\nsha512: AAAA\nreleaseDate: '2026-12-06T00:00:00.000Z'\n`);
    },
  });
  try {
    const u = new NsisUpdater(null, {
      version: "2.8.0", name: "lucid-test", isPackaged: true, appUpdateConfigPath: join(dir, "app-update.yml"),
      userDataPath: dir, baseCachePath: dir, whenReady: async () => {}, relaunch() {}, quit() {}, onQuit() {},
    });
    (u as unknown as { httpExecutor: NodeHttp }).httpExecutor = new NodeHttp();
    u.setFeedURL({ provider: "generic", url: `http://127.0.0.1:${feed.port}/` });
    u.autoDownload = false; // the check is under test; the download path is electron-updater's own
    u.logger = null;

    let t = 1_000_000;
    let tick: (() => void) | null = null;
    const found: string[] = [];
    const available = () => new Promise<string>((resolve) => u.once("update-available", (i: { version: string }) => resolve(i.version)));
    u.on("update-available", (i: { version: string }) => found.push(i.version));
    const notices: string[] = [];
    const loop = runUpdateLoop(u, {
      now: () => t, version: "2.8.0", every: (ms, fn) => { expect(ms).toBe(TICK_MS); tick = fn; }, onResume: () => {},
      show: () => {}, choose: async () => null, notice: (s) => notices.push(s), waits: () => {}, install: () => {}, cpus: () => [],
    });

    // launch check (already running) and a manual one: the feed serves the running version, nothing is newer
    await loop.check("manual");
    expect(found).toEqual([]);
    expect(notices.at(-1)).toBe("LUCID 2.8.0 is the latest version.");
    const hitsAfterLaunch = feedHits;

    // a newer release is published; a tick before 4 hours does not reach the feed
    published = "2.9.0";
    t += TICK_MS;
    tick!(); // the schedule says no before any request starts, so the count is final here
    expect(feedHits).toBe(hitsAfterLaunch);

    // 4 hours after the last check, the timer checks and finds it
    const next = available();
    t += 4 * 3600_000;
    tick!();
    expect(await next).toBe("2.9.0");
  } finally {
    feed.stop(true);
  }
});

// The loop's prompt bookkeeping, driven through a fake AppUpdater's events.
import { EventEmitter } from "node:events";
import type { UpdateCardState } from "./renderer/update_card.ts";
import { chooseOverIpc } from "./update_loop.ts";

function fakeLoop(found: string | null) {
  const u = Object.assign(new EventEmitter(), {
    autoDownload: true, autoInstallOnAppQuit: false,
    checkForUpdates: async () => (found ? { isUpdateAvailable: true, updateInfo: { version: found } } : null),
  });
  const shown: (UpdateCardState | null)[] = [];
  let answer: (i: number | null) => void = () => {};
  const installs: number[] = [];
  const loop = runUpdateLoop(u as never, {
    now: () => 0, version: "2.8.0", every: () => {}, onResume: () => {}, show: (s) => shown.push(s),
    choose: () => new Promise((r) => { answer = r; }), notice: () => {}, waits: () => {}, install: () => installs.push(1), cpus: () => [],
  });
  const flush = () => new Promise((r) => setTimeout(r, 0));
  return { u, shown, loop, flush, answer: (i: number | null) => answer(i), installs };
}

test("a background download shows no progress card; a manual one does", async () => {
  const f = fakeLoop(null);
  await f.flush();
  f.u.emit("update-available", { version: "2.9.0" });
  f.u.emit("download-progress", { transferred: 5, total: 10 });
  expect(f.shown).toEqual([]);
  f.u.emit("update-downloaded", { version: "2.9.0" });
  await f.flush();
  expect(f.shown.at(-1)?.phase).toBe("ready");
  expect(f.shown.at(-1)?.manual).toBe(false); // a background Ready card never takes focus
  f.answer(2);
  await f.flush();

  const m = fakeLoop("2.9.0");
  await m.loop.check("manual");
  m.u.emit("update-available", { version: "2.9.0" });
  m.u.emit("download-progress", { transferred: 5, total: 10 });
  expect(m.shown.at(-1)?.phase).toBe("download");
});

test("a failed manual download does not let a later background one prompt through the snooze", async () => {
  const f = fakeLoop("2.9.0");
  await f.flush();
  f.u.emit("update-downloaded", { version: "2.9.0" }); // the launch download: prompt, then Later (snooze)
  await f.flush();
  f.answer(f.shown.at(-1)!.choices.length - 1); // Later
  await f.flush();
  const before = f.shown.length;
  await f.loop.check("manual");
  f.u.emit("update-available", { version: "3.0.0" });
  f.u.emit("error", new Error("network"));
  f.u.emit("update-available", { version: "3.0.0" }); // a timer download later
  f.u.emit("update-downloaded", { version: "3.0.0" });
  await f.flush();
  expect(f.shown.slice(before).some((s) => s?.phase === "ready")).toBe(false);
});

test("a newer release downloaded under the open card renames the card to the version that installs", async () => {
  const f = fakeLoop(null);
  await f.flush();
  f.u.emit("update-downloaded", { version: "2.9.0" });
  await f.flush();
  expect(f.shown.at(-1)?.version).toBe("2.9.0");
  f.u.emit("update-available", { version: "3.0.0" });
  f.u.emit("update-downloaded", { version: "3.0.0" });
  await f.flush();
  expect(f.shown.at(-1)).toMatchObject({ phase: "ready", version: "3.0.0" });
  f.u.emit("update-downloaded", { version: "2.9.5" }); // an older one never renames it back
  await f.flush();
  expect(f.shown.at(-1)?.version).toBe("3.0.0");
});

test("chooseOverIpc re-sends the card when a crashed renderer reloads and settles when the window closes", async () => {
  const ipc = new EventEmitter();
  const win = Object.assign(new EventEmitter(), { webContents: new EventEmitter() });
  let resent = 0;
  const p = chooseOverIpc(ipc, win, () => resent++);
  win.webContents.emit("did-finish-load");
  expect(resent).toBe(1);
  ipc.emit("lucid:updateChoice", { sender: {} }, 0); // another window's message is ignored
  win.webContents.emit("render-process-gone", {}, { reason: "crashed" });
  win.webContents.emit("did-finish-load"); // main.ts reloads it: the card is back, the prompt still open
  expect(resent).toBe(2);
  win.emit("closed");
  expect(await p).toBeNull();
  expect(ipc.listenerCount("lucid:updateChoice") + win.listenerCount("closed") + win.webContents.listenerCount("did-finish-load")).toBe(0);

  const q = chooseOverIpc(ipc, win, () => {});
  ipc.emit("lucid:updateChoice", { sender: win.webContents }, 1);
  expect(await q).toBe(1);
  expect(await chooseOverIpc(ipc, null, () => {})).toBeNull();
});

// PR #769 review: manual checks during a download or an open card, check retries, dismissed cards, failed downloads.
function loopWith(opts: { check?: () => Promise<{ isUpdateAvailable: boolean; updateInfo: { version: string } } | null> } = {}) {
  const u = Object.assign(new EventEmitter(), {
    autoDownload: true, autoInstallOnAppQuit: false,
    checkForUpdates: opts.check ?? (async () => null),
  });
  const shown: (UpdateCardState | null)[] = [];
  const notices: string[] = [];
  let answer: (i: number | null) => void = () => {};
  let tick: () => void = () => {};
  let ready: () => void = () => {};
  let t = 1_000_000;
  const loop = runUpdateLoop(u as never, {
    now: () => t, version: "2.8.0", every: (_ms, fn) => { tick = fn; }, onResume: () => {}, show: (s) => shown.push(s),
    choose: () => new Promise((r) => { answer = r; }), notice: (s) => notices.push(s), waits: () => {}, install: () => {}, cpus: () => [],
    onWindowReady: (fn: () => void) => { ready = fn; },
  } as never);
  const flush = () => new Promise((r) => setTimeout(r, 0));
  return { u, shown, notices, loop, flush, answer: (i: number | null) => answer(i), tick: () => tick(), ready: () => ready(), advance: (ms: number) => { t += ms; } };
}

test("S3: a manual check during a background download shows the progress card", async () => {
  const f = loopWith();
  await f.flush();
  f.u.emit("update-available", { version: "2.9.0" });
  f.u.emit("download-progress", { transferred: 5, total: 10 });
  expect(f.shown).toEqual([]);
  await f.loop.check("manual");
  f.u.emit("download-progress", { transferred: 6, total: 10 });
  expect(f.shown.at(-1)?.phase).toBe("download");
});

test("S3: a manual check while a background Ready card is open re-sends it as manual, then the flag is spent", async () => {
  const f = loopWith();
  await f.flush();
  f.u.emit("update-downloaded", { version: "2.9.0" });
  await f.flush();
  expect(f.shown.at(-1)?.manual).toBe(false);
  await f.loop.check("manual");
  expect(f.shown.at(-1)).toMatchObject({ phase: "ready", manual: true });
  f.answer(2); // Later: snoozed
  await f.flush();
  const before = f.shown.length;
  f.u.emit("update-available", { version: "3.0.0" });
  f.u.emit("update-downloaded", { version: "3.0.0" });
  await f.flush();
  expect(f.shown.slice(before).some((s) => s?.phase === "ready")).toBe(false);
});

test("S5: a failed check is retried at the next tick instead of waiting 4 hours", async () => {
  let calls = 0;
  const f = loopWith({ check: async () => { calls++; throw new Error("offline"); } });
  await f.flush();
  expect(calls).toBe(1);
  f.advance(TICK_MS);
  f.tick();
  await f.flush();
  expect(calls).toBe(2);
});

test("S6: a card closed without a choice is not snoozed and is offered again when the window is back", async () => {
  const f = loopWith();
  await f.flush();
  f.u.emit("update-downloaded", { version: "2.9.0" });
  await f.flush();
  f.answer(null);
  await f.flush();
  const before = f.shown.length;
  f.ready();
  await f.flush();
  expect(f.shown.slice(before).some((s) => s?.phase === "ready" && s.version === "2.9.0")).toBe(true);
});

test("S7: a failed visible download says so; a failed check during a download does not end it", async () => {
  const f = loopWith({ check: async () => ({ isUpdateAvailable: true, updateInfo: { version: "2.9.0" } }) });
  await f.flush();
  await f.loop.check("manual");
  f.u.emit("update-available", { version: "2.9.0" });
  f.u.emit("download-progress", { transferred: 5, total: 10 });
  f.u.emit("error", new Error("socket hang up"));
  expect(f.shown.at(-1)).toBeNull();
  expect(f.notices.some((n) => /download/i.test(n))).toBe(true);

  let fail = false;
  const g = loopWith({ check: async () => { if (fail) { g.u.emit("error", new Error("offline")); throw new Error("offline"); } return { isUpdateAvailable: true, updateInfo: { version: "2.9.0" } }; } });
  await g.flush();
  await g.loop.check("manual");
  g.u.emit("update-available", { version: "2.9.0" });
  g.u.emit("download-progress", { transferred: 2, total: 10 });
  fail = true;
  await g.loop.check("manual");
  g.u.emit("download-progress", { transferred: 7, total: 10 });
  expect(g.shown.at(-1)).toMatchObject({ phase: "download", fraction: expect.any(Number) });
  g.u.emit("update-downloaded", { version: "2.9.0" });
  await g.flush();
  expect(g.shown.at(-1)?.phase).toBe("ready");
});
