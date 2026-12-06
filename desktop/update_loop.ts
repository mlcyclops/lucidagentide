// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/update_loop.ts - P-UPDATE.1 (ADR-0741): the check, download and prompt loop around electron-updater's
// AppUpdater. No electron import: updater.ts supplies the window, timers and power events, and
// update_loop.test.ts drives a real AppUpdater against a local generic feed.

import type { UpdateCardState } from "./renderer/update_card.ts";
import { decideInstall, updatePrompt, type UpdateLaneDeps } from "./update_lanes.ts";
import { cpuBusy, UpdateProgress } from "./update_progress.ts";
import { compareVersions, createUpdateSchedule, type CheckTrigger } from "./update_schedule.ts";

/** The slices of Electron's ipcMain and BrowserWindow that chooseOverIpc listens on. */
// any: Electron types each listener per event; any lets one slice cover them
type Listener = (...a: any[]) => void;
interface Emitter { on(event: string, fn: Listener): unknown; removeListener(event: string, fn: Listener): unknown }
export interface ChoiceWindow extends Emitter { webContents: Emitter }

/** Wait for the card's choice from `win`. Always settles: a closed window or a crashed renderer is null ("Later"),
 *  and a reloaded renderer gets the card again through `resend`, so the prompt never stays open with no card. */
export function chooseOverIpc(ipc: Emitter, win: ChoiceWindow | null, resend: () => void): Promise<number | null> {
  const { promise, resolve } = Promise.withResolvers<number | null>();
  if (!win) { resolve(null); return promise; }
  const wc = win.webContents;
  const onChoice = (e: { sender: unknown }, i: unknown): void => {
    if (e.sender === wc) done(typeof i === "number" && Number.isInteger(i) ? i : null);
  };
  const onGone = (): void => done(null);
  const done = (i: number | null): void => {
    ipc.removeListener("lucid:updateChoice", onChoice);
    win.removeListener("closed", onGone);
    wc.removeListener("render-process-gone", onGone);
    wc.removeListener("did-finish-load", resend);
    resolve(i);
  };
  ipc.on("lucid:updateChoice", onChoice);
  win.on("closed", onGone);
  wc.on("render-process-gone", onGone);
  wc.on("did-finish-load", resend);
  return promise;
}

/** How often the timer asks the schedule whether 4 hours have passed (resume and sleep make a long timer drift). */
export const TICK_MS = 15 * 60_000;
/** Verify (electron-updater's sha512 over the download) weighs this share of the download's bytes. */
const VERIFY_SHARE = 0.1;

/** The slice of electron-updater's AppUpdater the loop drives, so a test can drive a real one against a local feed. */
export interface Updater {
  autoDownload: boolean;
  autoInstallOnAppQuit: boolean;
  on(event: string, fn: (...args: never[]) => void): unknown;
  checkForUpdates(): Promise<{ isUpdateAvailable: boolean; updateInfo: { version: string } } | null>;
}

export interface UpdateLoopDeps {
  now(): number;
  /** The running app's version, for "LUCID x is the latest version". */
  version: string;
  every(ms: number, fn: () => void): void;
  onResume(fn: () => void): void;
  /** Paint (or with null, hide) the update card. */
  show(state: UpdateCardState | null): void;
  /** The index the person chose on the card, or null when there is no window to ask. */
  choose(): Promise<number | null>;
  notice(text: string): void;
  waits(text: string): void;
  install(): void;
  cpus(): { times: { user: number; nice: number; sys: number; idle: number; irq: number } }[];
  lanes?: UpdateLaneDeps;
}

/** The check, download and prompt loop. Returns the check entry point (launch, timer, resume, manual). */
export function runUpdateLoop(u: Updater, deps: UpdateLoopDeps): { check(trigger: CheckTrigger): Promise<void> } {
  const schedule = createUpdateSchedule(deps.now);
  let manual = false; // a person asked: prompt during a snooze, and say so when nothing is newer
  let visible = false; // this download shows its progress on the card
  let progress: UpdateProgress | null = null;
  let cpuPrev = deps.cpus();
  let version = "";
  let openCard: UpdateCardState | null = null; // the Ready card while it waits for a choice

  const busy = (): number => { const next = deps.cpus(); const b = cpuBusy(cpuPrev, next); cpuPrev = next; return b; };
  const paint = (phase: "download" | "verify", done: number, total: number): void => {
    const v = progress!.report(phase, done, total, deps.now(), busy());
    if (visible) deps.show({ phase: v.phase, version, fraction: v.fraction, eta: v.eta, choices: [] });
  };

  u.on("update-available", ((info: { version: string }) => {
    version = info.version;
    progress = null;
    // ADR-0741: only a check the person asked for shows its download; a background download stays silent until Ready.
    visible = manual && schedule.canPrompt(true);
    schedule.downloadStarted();
  }) as never);

  u.on("download-progress", ((p: { transferred: number; total: number }) => {
    if (!progress) progress = new UpdateProgress({ download: p.total, verify: p.total * VERIFY_SHARE, ready: 0 }, deps.now());
    if (p.transferred < p.total) paint("download", p.transferred, p.total);
    else paint("verify", 0, p.total * VERIFY_SHARE); // every byte is in: electron-updater checks the sha512 next
  }) as never);

  u.on("update-downloaded", (async (info: { version: string }) => {
    schedule.downloadEnded();
    // An older release never replaces a newer one; the same version again (after a snooze) is offered again.
    if (!schedule.offerPending(info.version) && schedule.pending() !== info.version) return;
    // A newer release downloaded under the open card: quitAndInstall installs the newest file, so the card names it.
    if (openCard && compareVersions(info.version, openCard.version) > 0) { openCard = { ...openCard, version: info.version }; deps.show(openCard); }
    const asked = manual;
    if (!schedule.canPrompt(asked)) { if (visible) deps.show(null); visible = false; return; }
    manual = false;
    visible = false;
    schedule.promptOpened();
    let label: "later" | "install" | "dismiss" = "later";
    try {
      // A fleet that cannot be read is "unavailable", never "no lanes" (fail-closed: the update waits).
      const p = updatePrompt(info.version, deps.lanes ? ((await deps.lanes.check().catch(() => null)) ?? "unavailable") : null);
      openCard = { phase: "ready", version: info.version, fraction: 1, eta: null, detail: p.detail, choices: p.choices.map((c) => ({ label: c.label })), manual: asked };
      deps.show(openCard);
      const i = await deps.choose();
      openCard = null;
      deps.show(null);
      const choice = i === null ? undefined : p.choices[i];
      label = !choice || i === p.choices.length - 1 ? "later" : choice.install ? "install" : "dismiss";
      // Every install choice reads the lanes one final time (a lane may have started while the prompt was open), with
      // new held lanes kept off the install folder from then on; any doubt, and the update waits.
      const d = await decideInstall(choice, p.stop, deps.lanes);
      if (!d.install) { if (d.waits) deps.waits(d.waits); return; }
      deps.install();
    } finally {
      openCard = null;
      schedule.promptClosed(label);
    }
  }) as never);

  u.on("error", ((err: Error) => {
    console.warn("[updater] ", err?.message ?? err);
    schedule.downloadEnded();
    manual = false; // a failed manual download never lets a later background one prompt through the snooze
    if (visible) deps.show(null);
    visible = false;
  }) as never);

  async function check(trigger: CheckTrigger): Promise<void> {
    if (!schedule.shouldCheck(trigger)) return;
    if (trigger === "manual") manual = true;
    schedule.noteChecked();
    // Best-effort: a failed check (offline, no release yet) must never block launch.
    const r = await u.checkForUpdates().catch((e) => { console.warn("[updater] check failed:", e?.message ?? e); return undefined; });
    if (trigger !== "manual") return;
    if (r === undefined) { manual = false; deps.notice("The update check did not reach the update feed. Try again later."); }
    else if (!r?.isUpdateAvailable) { manual = false; deps.notice(`LUCID ${deps.version} is the latest version.`); }
  }

  deps.every(TICK_MS, () => void check("timer"));
  deps.onResume(() => void check("resume"));
  void check("launch");
  return { check };
}

