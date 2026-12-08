// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/updater.ts - in-app auto-update via electron-updater.
//
// Packaged builds check an update feed, selected by managed-config (ADR-A009, #74) so ONE binary behaves correctly
// in any environment:
//   - "github"  (default): the public GitHub Releases feed (publish provider in package.json).
//   - "feed":   electron-updater's GENERIC provider against a customer-hosted mirror (updateFeedUrl), so
//                intranet / no-internet in-app update still works.
//   - "managed": IT owns the version (MSI/MSIX/rpm/deb/pkg via SCCM/Intune/YUM/Jamf), so the in-app check is
//                DISABLED: never nag or hang offline.
// P-UPDATE.1 (ADR-0741): it checks on launch, every 4 hours, on resume from sleep and from "Check for updates" (About,
// and on macOS the Help menu); update_schedule.ts decides when a check runs and when a prompt may open. A new version downloads
// in the background behind the in-app update card (renderer/update_card.ts: Download, Verify, Ready, with the
// forward-only bar and estimate from update_progress.ts); when it is ready the card asks to restart. No-op in dev
// and safe when offline or when no newer release exists.
//
// macOS auto-update requires a SIGNED build (Squirrel.Mac refuses unsigned); Windows (NSIS) updates unsigned but
// SmartScreen may warn. See desktop/README.

import { app, BrowserWindow, dialog, ipcMain, Menu, MenuItem, powerMonitor } from "electron";
import { autoUpdater } from "electron-updater";
import { cpus } from "node:os";
import { updatePolicy } from "./managed_config.ts";
import type { UpdateLaneDeps } from "./update_lanes.ts";
import { chooseOverIpc, runUpdateLoop } from "./update_loop.ts";
import type { UpdateCardState } from "./renderer/update_card.ts";

/** Add "Check for Updates" to the app menu's Help menu (Electron's default menu, or a Help menu of its own). Shown on
 *  macOS only: the main window is frameless (main.ts) and sets no menu, so Windows and Linux never display it there;
 *  About carries the in-app entry on every platform. */
function addMenuItem(run: () => void): void {
  const menu = Menu.getApplicationMenu();
  if (!menu) return;
  const help = menu.items.find((i) => i.role === "help" || i.label === "Help")?.submenu;
  if (help) help.append(new MenuItem({ label: "Check for Updates", click: run }));
  else menu.append(new MenuItem({ label: "Help", role: "help", submenu: [{ label: "Check for Updates", click: run }] }));
  Menu.setApplicationMenu(menu);
}

export function initAutoUpdate(getWindow: () => BrowserWindow | null, lanes?: UpdateLaneDeps): void {
  const notice = (text: string): void => getWindow()?.webContents.send("lucid:updateNotice", text);
  let manualCheck: () => Promise<void> = async () => notice("Updates are checked in the installed app.");
  let possible = false; // About shows its Check for updates button only when a check can run
  ipcMain.handle("lucid:checkForUpdates", () => manualCheck());
  ipcMain.handle("lucid:canCheckForUpdates", () => possible);
  if (!app.isPackaged) return; // dev: no feed, would throw on missing config

  // ADR-A009 (#74): the managed-config update channel. "managed" disables the in-app check entirely so
  // a policy-managed / air-gapped fleet never makes an outbound update call or hangs waiting on one.
  const policy = updatePolicy();
  if (policy.channel === "managed") {
    console.log("[updater] channel=managed: in-app update check disabled (IT owns the version)");
    manualCheck = async () => notice("Your organization manages LUCID updates.");
    return;
  }

  autoUpdater.autoDownload = true;
  // P-HOLDER.2 (ADR-0574): never a silent install on quit. It ran with no look at the lanes, and a silent install
  // over files a running process holds can fail halfway (a local install on 2026-11-10 removed the old version and
  // left none). The update installs from the card; "Later" leaves it for a later prompt.
  autoUpdater.autoInstallOnAppQuit = false;
  autoUpdater.logger = { info: console.log, warn: console.warn, error: console.error, debug: () => {} } as never;

  // ADR-A009 (#74): "feed" points electron-updater's GENERIC provider at the customer-hosted mirror;
  // "github" leaves the package.json publish provider untouched.
  if (policy.channel === "feed" && policy.feedUrl) {
    try {
      autoUpdater.setFeedURL({ provider: "generic", url: policy.feedUrl });
      console.log(`[updater] channel=feed: internal mirror ${policy.feedUrl}`);
    } catch (e) {
      console.warn("[updater] feed URL rejected, falling back to default provider:", (e as Error)?.message ?? e);
    }
  }

  possible = true;
  let lastCard: UpdateCardState | null = null; // re-sent when the renderer reloads under an open card
  const loop = runUpdateLoop(autoUpdater, {
    now: Date.now,
    version: app.getVersion(),
    every: (ms, fn) => { setInterval(fn, ms).unref?.(); },
    onResume: (fn) => powerMonitor.on("resume", fn),
    show: (s) => { lastCard = s; getWindow()?.webContents.send("lucid:updateCard", s); },
    choose: () => chooseOverIpc(ipcMain, getWindow() ?? null, () => getWindow()?.webContents.send("lucid:updateCard", lastCard)),
    notice,
    waits: (text) => { void dialog.showMessageBox(getWindow() ?? undefined!, { type: "warning", buttons: ["OK"], title: "Update waits", message: "The update did not install.", detail: text }); },
    install: () => setImmediate(() => autoUpdater.quitAndInstall()),
    onWindowReady: (fn) => app.on("browser-window-created", (_e, w) => w.webContents.on("did-finish-load", fn)),
    cpus,
    lanes,
  });
  manualCheck = () => loop.check("manual");
  addMenuItem(() => void loop.check("manual"));
}
