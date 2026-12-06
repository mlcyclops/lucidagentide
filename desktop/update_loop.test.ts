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

// Fix round 1 (P1Review): the loop's prompt bookkeeping, driven through a fake AppUpdater's events.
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
  f.answer(null);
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

test("chooseOverIpc settles when the renderer crashes and re-sends the card when it reloads", async () => {
  const ipc = new EventEmitter();
  const win = Object.assign(new EventEmitter(), { webContents: new EventEmitter() });
  let resent = 0;
  const p = chooseOverIpc(ipc, win, () => resent++);
  win.webContents.emit("did-finish-load");
  expect(resent).toBe(1);
  ipc.emit("lucid:updateChoice", { sender: {} }, 0); // another window's message is ignored
  win.webContents.emit("render-process-gone", {}, { reason: "crashed" });
  expect(await p).toBeNull();
  expect(ipc.listenerCount("lucid:updateChoice") + win.listenerCount("closed") + win.webContents.listenerCount("did-finish-load")).toBe(0);

  const q = chooseOverIpc(ipc, win, () => {});
  ipc.emit("lucid:updateChoice", { sender: win.webContents }, 1);
  expect(await q).toBe(1);
  expect(await chooseOverIpc(ipc, null, () => {})).toBeNull();
});
