// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The Linux feed of a Rust release, read by the real updaters of the Electron app. The file is the one the feed
// writer's own test (`native/xtask/src/package/feed.rs`) compares its output with. An old AppImage must get no file:
// AppImageUpdater deletes the running app before the new one has run, and the Rust app needs glibc 2.35.

import { afterAll, expect, test } from "bun:test";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { type ClientRequest, request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { HttpExecutor } from "builder-util-runtime";
import { AppImageUpdater, type AppUpdater, DebUpdater } from "electron-updater";
import { runUpdateLoop } from "./update_loop.ts";

class NodeHttp extends HttpExecutor<ClientRequest> {
  createRequest(options: object, callback: (res: unknown) => void) { return request(options, callback); }
  // What the updaters ask Electron's executor for, without its hash check: the feed's hashes are of the bytes below.
  async download(url: URL, destination: string) {
    writeFileSync(destination, Buffer.from(await (await fetch(url)).arrayBuffer()));
    return destination;
  }
}

const FEED = readFileSync(new URL("../native/xtask/src/package/testdata/latest-linux.yml", import.meta.url), "utf8");
const dir = mkdtempSync(join(tmpdir(), "lucid-appimage-feed-"));
const requested: string[] = [];
const server = Bun.serve({
  port: 0,
  fetch(req) {
    const path = new URL(req.url).pathname;
    requested.push(path);
    if (path === "/latest-linux.yml") return new Response(FEED);
    // The bytes the feed's hashes name, so a listed file would download.
    if (path === "/LucidAgent.deb") return new Response("deb");
    if (path === "/LucidAgent.AppImage") return new Response("app");
    return new Response("not found", { status: 404 });
  },
});
const old = process.env.APPIMAGE;
afterAll(() => {
  server.stop(true);
  if (old === undefined) delete process.env.APPIMAGE;
  else process.env.APPIMAGE = old;
  rmSync(dir, { recursive: true, force: true });
});

function installed<U extends AppUpdater>(Updater: new (options: null, app: never) => U, name: string): U {
  const base = join(dir, name);
  mkdirSync(base);
  // Names the download folder; without it no updater gets as far as a download.
  writeFileSync(join(base, "app-update.yml"), "updaterCacheDirName: pending\n");
  const u = new Updater(null, {
    version: "2.8.4", name: `lucid-${name}`, isPackaged: true, appUpdateConfigPath: join(base, "app-update.yml"),
    userDataPath: base, baseCachePath: base, whenReady: async () => {}, relaunch() {}, quit() {}, onQuit() {},
  } as never);
  Object.assign(u, { httpExecutor: new NodeHttp() });
  u.setFeedURL({ provider: "generic", url: `http://127.0.0.1:${server.port}/` });
  u.autoInstallOnAppQuit = false;
  u.logger = null;
  return u;
}

test("an old AppImage keeps its file: nothing is downloaded or offered, and a check by hand says so", async () => {
  const app = join(dir, "LucidAgentIDE.AppImage");
  writeFileSync(app, "2.8.4");
  process.env.APPIMAGE = app;
  const u = installed(AppImageUpdater, "appimage");
  const check = u.checkForUpdates.bind(u);
  u.checkForUpdates = async () => {
    const result = await check();
    result?.downloadPromise?.catch(() => {}); // the 'error' event reports it, as in the app
    return result;
  };
  const notices: string[] = [];
  const cards: unknown[] = [];

  const first = once(u, "error");
  const loop = runUpdateLoop(u, {
    now: Date.now, version: "2.8.4", every: () => {}, onResume: () => {}, show: (card) => cards.push(card),
    choose: async () => null, notice: (text) => notices.push(text), waits: () => {}, install: () => {}, cpus: () => [],
  });
  await first;
  expect(notices).toEqual([]); // the check at launch says nothing
  const second = once(u, "error");
  await loop.check("manual");
  await second;

  expect(notices).toEqual(["The download of LUCID 2.9.0 failed. Try Check for updates again later."]);
  expect(cards.filter((card) => card !== null)).toEqual([]);
  expect(requested.filter((path) => path !== "/latest-linux.yml")).toEqual([]);
  expect(readFileSync(app, "utf8")).toBe("2.8.4");
});

test("an old deb still gets the new package", async () => {
  const u = installed(DebUpdater, "deb");
  u.autoDownload = false;
  await u.checkForUpdates();
  const [file] = await u.downloadUpdate();
  expect(readFileSync(file!, "utf8")).toBe("deb");
});
