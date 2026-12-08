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

/** Wait for the card's choice from `win`. No window, or a closed one, settles null (the loop treats it as dismiss and
 *  offers the card again once a window loads). A crashed renderer is reloaded by main.ts and gets the card again
 *  through `resend`, so the prompt never stays open with no card. */
export function chooseOverIpc(ipc: Emitter, win: ChoiceWindow | null, resend: () => void): Promise<number | null> {
  const { promise, resolve } = Promise.withResolvers<number | null>();
  if (!win) { resolve(null); return promise; }
  const wc = win.webContents;
  const onChoice = (e: { sender: unknown }, i: unknown): void => {
    if (e.sender === wc) done(typeof i === "number" && Number.isInteger(i) ? i : null);
  };
  const onClosed = (): void => done(null);
  const done = (i: number | null): void => {
    ipc.removeListener("lucid:updateChoice", onChoice);
    win.removeListener("closed", onClosed);
    wc.removeListener("did-finish-load", resend);
    resolve(i);
  };
  ipc.on("lucid:updateChoice", onChoice);
  win.on("closed", onClosed);
  wc.on("did-finish-load", resend);
  return promise;
}

/** How often the timer asks the schedule whether 4 hours have passed (resume and sleep make a long timer drift). */
export const TICK_MS = 15 * 60_000;
/** Failed background checks retried at the next tick before the 4 hour wait starts again. */
const RETRIES = 3;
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
  /** Run `fn` each time a window finishes loading: a card dismissed for lack of a window is offered again. */
  onWindowReady?(fn: () => void): void;
  notice(text: string): void;
  waits(text: string): void;
  install(): void;
  cpus(): { times: { user: number; nice: number; sys: number; idle: number; irq: number } }[];
  lanes?: UpdateLaneDeps;
}

/** The check, download and prompt loop. Returns the check entry point (launch, timer, resume, manual). */
export function runUpdateLoop(u: Updater, deps: UpdateLoopDeps): { check(trigger: CheckTrigger): Promise<void> } {
  const schedule = createUpdateSchedule(deps.now);
  let manual = false; // a person asked and that request is not yet answered: prompt during a snooze, take focus
  let visible = false; // this download shows its progress on the card
  let downloading = false;
  let failures = 0; // background checks in a row that did not reach the feed
  let progress: UpdateProgress | null = null;
  let last: UpdateCardState | null = null; // the latest download or verify state
  let cpuPrev = deps.cpus();
  let version = "";
  let openCard: UpdateCardState | null = null; // the Ready card while it waits for a choice
  let deferred: string | null = null; // a Ready card dismissed for lack of a window, offered when one loads

  const busy = (): number => { const next = deps.cpus(); const b = cpuBusy(cpuPrev, next); cpuPrev = next; return b; };
  const paint = (phase: "download" | "verify", done: number, total: number): void => {
    const v = progress!.report(phase, done, total, deps.now(), busy());
    last = { phase: v.phase, version, fraction: v.fraction, eta: v.eta, choices: [] };
    if (visible) deps.show(last);
  };

  u.on("update-available", ((info: { version: string }) => {
    version = info.version;
    progress = null;
    last = null;
    // ADR-0741: only a check the person asked for shows its download; a background download stays silent until Ready.
    visible = manual && schedule.canPrompt(true);
    downloading = true;
    schedule.downloadStarted();
  }) as never);

  u.on("download-progress", ((p: { transferred: number; total: number }) => {
    if (!progress) progress = new UpdateProgress({ download: p.total, verify: p.total * VERIFY_SHARE, ready: 0 }, deps.now());
    if (p.transferred < p.total) paint("download", p.transferred, p.total);
    else paint("verify", 0, p.total * VERIFY_SHARE); // every byte is in: electron-updater checks the sha512 next
  }) as never);

  async function offer(next: string): Promise<void> {
    const asked = manual;
    manual = false;
    if (!schedule.canPrompt(asked)) { if (visible) deps.show(null); visible = false; return; }
    visible = false;
    schedule.promptOpened();
    let label: "later" | "install" | "dismiss" = "later";
    try {
      // A fleet that cannot be read is "unavailable", never "no lanes" (fail-closed: the update waits).
      const p = updatePrompt(next, deps.lanes ? ((await deps.lanes.check().catch(() => null)) ?? "unavailable") : null);
      openCard = { phase: "ready", version: next, fraction: 1, eta: null, detail: p.detail, choices: p.choices.map((c) => ({ label: c.label })), manual: asked };
      deps.show(openCard);
      const i = await deps.choose();
      const shown = openCard.version; // a newer download may have renamed the open card
      openCard = null;
      deps.show(null);
      if (i === null) { label = "dismiss"; deferred = shown; return; } // no window saw it: no snooze, offered again
      const choice = p.choices[i];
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
  }

  u.on("update-downloaded", ((info: { version: string }) => {
    downloading = false;
    schedule.downloadEnded();
    // An older release never replaces a newer one; the same version again (after a snooze) is offered again.
    if (!schedule.offerPending(info.version) && schedule.pending() !== info.version) return;
    // A newer release downloaded under the open card: quitAndInstall installs the newest file, so the card names it.
    if (openCard && compareVersions(info.version, openCard.version) > 0) { openCard = { ...openCard, version: info.version }; deps.show(openCard); }
    deferred = null;
    return offer(info.version);
  }) as never);

  deps.onWindowReady?.(() => {
    if (deferred === null || openCard) return;
    const v = deferred;
    deferred = null;
    void offer(v);
  });

  u.on("error", ((err: Error) => {
    console.warn("[updater] ", err?.message ?? err);
    // Checks never run during a download (see check), so an error while one runs is the download failing. A failed
    // check outside a download is reported by check() itself and leaves this state alone.
    if (!downloading) return;
    downloading = false;
    schedule.downloadEnded();
    manual = false; // a failed manual download never lets a later background one prompt through the snooze
    if (visible) { deps.show(null); deps.notice(`The download of LUCID ${version} failed. Try Check for updates again later.`); }
    visible = false;
  }) as never);

  async function check(trigger: CheckTrigger): Promise<void> {
    if (trigger === "manual") {
      // The person asked while a card is up or a download runs: answer with that instead of a new request.
      if (openCard) { openCard = { ...openCard, manual: true }; deps.show(openCard); return; }
      if (downloading) {
        manual = true;
        visible = true;
        deps.show(last ?? { phase: "download", version, fraction: 0, eta: null, choices: [] });
        return;
      }
    } else if (downloading || openCard) return;
    if (!schedule.shouldCheck(trigger)) return;
    if (trigger === "manual") manual = true;
    // Best-effort: a failed check (offline, no release yet) must never block launch.
    const r = await u.checkForUpdates().catch((e) => { console.warn("[updater] check failed:", e?.message ?? e); return undefined; });
    // Only a check that reached the feed starts the 4 hour wait; a failed one is retried at the next tick, up to RETRIES.
    if (r !== undefined || ++failures >= RETRIES) { failures = 0; schedule.noteChecked(); }
    if (trigger !== "manual") return;
    if (r === undefined) { manual = false; deps.notice("The update check did not reach the update feed. Try again later."); }
    else if (!r?.isUpdateAvailable) { manual = false; deps.notice(`LUCID ${deps.version} is the latest version.`); }
  }

  deps.every(TICK_MS, () => void check("timer"));
  deps.onResume(() => void check("resume"));
  void check("launch");
  return { check };
}
