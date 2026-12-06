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
