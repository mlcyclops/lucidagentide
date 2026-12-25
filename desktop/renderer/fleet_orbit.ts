// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/fleet_orbit.ts - P-FLEET.L17: the Fleet Orbit view (hub and spoke) + the spoke takeover
// banner. The HUB is the master session; every lane is a SPOKE on an ellipse around it, connected by a
// live SVG line that carries the lane's state color (the fleet grid's own color language: only blue
// awaiting-input and red needs-approval or likely-stuck animate, because those block on a human). Clicking a spoke
// PROMOTES that lane into the main composer (the P-FLEET.L8 attach - the full IDE prompt window now
// drives the lane), and a fixed banner at the top of the screen names the spoke and carries the switch
// menu: Main, the whole fleet, or any other spoke by the name the user gave it.
//
// This file owns DOM, SVG and polling only. Geometry, glance wording and the switch-menu model live in
// orbit_layout.ts (pure, unit-tested). Like the grid, this view is a VIEWPORT, not a lifecycle owner:
// closing it never touches the lanes. The classic grid dock stays fully available ("Grid view") - the
// orbit is the map, the grid is the workbench.

import { $, el } from "./dom.ts";
import { gitAuthHint, parseGitRemote, providerLabel } from "../git_url.ts"; // P-FLEET.L18: the on-orbit form clones too
import { cleared, onAddressChanged, onTokenTyped, readTokenState, tokenForSubmit, writeTokenState } from "./clone_token_host.ts"; // P-FLEET.L21 (ADR-0846)
import { ageStr, esc } from "./format.ts";
import { icon, piMark } from "./icons.ts";
import { webglRenderer } from "./gpu_probe.ts"; // P-VIZ.GPU1 (ADR-0651): one shared GPU probe
import { popover, setTip, showToast } from "./ui.ts";
import { tipEsc } from "./tip_text.ts"; // P-TIP.1 (ADR-0599)
import { openRepoDetails, paintRepoChip } from "./repo_chip.ts"; // P-REPO.1 (ADR-0406): repo + push target per spoke
import { githubPickNote, mountRepoPicker, repoPickerHtml } from "./repo_picker.ts"; // P-REPO.1: pick a repo instead of typing a URL
import type { ApprovalScope, FleetStatusView, LaneView, LucidBridge, PendingApproval, TimelineEntry } from "./bridge.ts";
import { isLaneTarget, type ComposerTarget } from "./composer_target.ts";
import { cycleSpoke, ghostKey, ghostSpokes, hubLanes, ORBIT_FPS_FLOOR, ORBIT_NODE_H, ORBIT_NODE_W, hubEntries, orbitMode, orbitSlots, readAllPages, spokeClose, spokeGlance, switchEntries, type GhostLists, type GhostMark, type GhostSpoke, type HubEntry, type OrbitMode, type SpokeClose, type SwitchEntry } from "./orbit_layout.ts";
import { spokeRepo, type SpokeRepo } from "./spoke_repo.ts"; // P-HUB-PICK.1 (ADR-0516): one codebase name + color per spoke
import { mountOrbitCanvas, type OrbitCanvasHandle, type OrbitRing, type OrbitSpoke } from "./orbit_canvas.ts"; // P-ORBIT-CANVAS.1 (ADR-0522)
import { fleetModelOptions, rememberedSpokeModel, rememberSpokeModel, spawnModelDefault } from "./spoke_prefs.ts"; // P-SCROLL.1: new spokes open on the last spoke's model; colliding names show the route
import { statusEta } from "./status_prefs.ts"; // P-PROGRESS.3: the experimental estimate is opt-in
import { ASK_CHANGED, LANE_STATUS_ORDER, LANE_STATUS_WORDS, displayStatus } from "../collab/fleet_status.ts"; // P-STUCK-SHOW.1 (ADR-0519)
import { askPress } from "../collab/ask_press.ts";
import { laneChipHostHtml, paintPreviewChip } from "./preview_chip.ts"; // P-PREVIEW.CHIP1: the one preview chip
import type { ChipState } from "./preview_curtain.ts"; // P-PREVIEW-CURTAIN.1 (ADR-0621)
import { closeDeployPanel, closeRemotePanel, initOrbitRemote, layoutRemote, onDeployPanelClick, onRemoteHubClick, onRemotePanelClick, paintDeployPanel, paintRemotePanel, reconcileRemote, refreshDeployPanel, refreshRemote, refreshRemotePanel, orbitRemoteList, remoteCounts, remoteDeployVisible, remoteHubSectionHtml, remoteHubVisible, remotePanelNode, type OrbitRemoteDeps } from "./orbit_remote.ts"; // P-IDE-SPOKES.1 (ADR-0506), ADR-0508, P-RS-VIEW.1 (ADR-0539)
import { beatLine, goalButtonHtml, goalButtonTip, goalPanelHtml, goalSnapshot, onGoalPanelClick, paintHubGoal, refreshGoal, stalledLanes, taskFormHtml, type OrbitGoalDeps } from "./orbit_goal.ts"; // P-AOS.1 (ADR-0452), P-AOS.2 (ADR-0453)
import { openViz } from "./viz_view.ts"; // P-VIZ.1 (ADR-0622): the header's Visualize swaps to the 3D view

export interface FleetOrbitDeps extends OrbitGoalDeps, OrbitRemoteDeps {
  fleetStatus: LucidBridge["fleetStatus"];
  fleetAnswer: LucidBridge["fleetAnswer"];
  fleetRespawn: LucidBridge["fleetRespawn"];
  /** P-FLEET.L20: the spoke's close gesture (stop, then dismiss) from the orbit node and the banner. */
  fleetStop: LucidBridge["fleetStop"];
  fleetRemove: LucidBridge["fleetRemove"];
  /** P-FLEET.L17 recovery: respawn a historical spoke under its old name/folder/model. */
  fleetSpawn: LucidBridge["fleetSpawn"];
  /** P-FLEET.L17 recovery: the durable lane-session ledger (P-FLEET.L5) - the memory ghosts rise from. */
  timelineList: LucidBridge["timelineList"];
  /** P-REPO.1 (ADR-0406): the New spoke picker's lists, Main's repo for the hub, and the details card's
   *  "Open on GitHub" (the OS browser in the desktop app). */
  repoChoices: LucidBridge["repoChoices"];
  repoGithub: LucidBridge["repoGithub"];
  repoContext: LucidBridge["repoContext"];
  openUrl: (url: string) => void;
  /** P-PREVIEW-CURTAIN.1 (ADR-0621): the spoke's ready mini "Preview" chip was clicked; swing the Preview panel
   *  out on this lane's tab, from `from` (the orbit closes right after, since it covers the panel). */
  openLanePreview?: (laneId: string, from: HTMLElement) => void;
  /** P-PREVIEW.CHIPX1: the spoke chip's red x (the same hide as the fleet card's). */
  dismissLanePreview?: (laneId: string) => void;
  /** The P-FLEET.L8 attach/release pair, owned by app.ts (thread park/seed lives there). */
  promoteLane: (laneId: string) => void;
  demoteLane: () => void;
  /** Open the classic grid dock (the workbench: per-lane composers, queues and transcripts). */
  openGrid: () => void;
  /** Close the grid dock. One fleet view at a time: opening the orbit, by any route, closes the grid, so
   *  an orbit-first user never finds a grid left behind that they did not ask for. */
  closeGrid: () => void;
  /** P-RS-VIEW.1 (ADR-0539): close the Remote spokes view. It and the orbit share one per-spoke panel, so opening
   *  either closes the other. */
  closeRemoteView: () => void;
  /** The REAL OS folder dialog (fleet_grid's contract). Resolves null on cancel - never re-prompt. */
  pickFolder: (opts?: { title?: string; confirm?: string }) => Promise<string | null>;
  /** The master model picker's options, for the on-orbit spawn form's model select. */
  getModelOptions: () => { value: string; label: string }[];
  /** P-FLEET.L18: the grid form's vault pair, reused verbatim so a PAT typed here lands in the SAME
   *  per-host encrypted ref (git_pat_<host>) the grid writes. */
  saveGitToken: (input: { host: string; token: string; label: string }) => Promise<{ ok: boolean; error?: string }>;
  vaultAvailable: () => boolean;
  /** What the main composer is driving right now - the banner and the hub both read it. */
  getTarget: () => ComposerTarget;
  getMasterModel: () => string;
  getMasterCwd: () => string;
  /** The attached lane's OWN measured context fill (P-FLEET.L8 routes lane usage into state.liveUsage
   *  while promoted; P-FLEET.L19 seeds it on attach from the engine's last sample, and `size` is the
   *  same window the status ring divides by). null only for a lane that has never reported. */
  getLaneUsage: () => { used: number; size: number; cost: number } | null;
  /** P-SWITCH.3 (ADR-0410): a session's sidebar title, for the hub core and the Hubs panel. null when the
   *  sidebar has not listed it (a session that has not flushed to disk yet). */
  sessionTitle: (sessionId: string) => string | null;
  /** P-SWITCH.3: make another hub's session Main, through the guarded switch (P-SWITCH.1: a busy Main
   *  gets the sheet, never a silent stop). Owned by app.ts. */
  openSession: (sessionId: string) => void;
}

const POLL_MS = 2500;
/** How long an exiting card's fall-back-to-hub transition runs before the node is dropped. */
const EXIT_MS = 420;

// ---------------------------------------------------- P-FLEET.L18: which view the Fleet button opens
//
// The grid is the default face of the fleet (operator, 2026-09-27); an orbit-first user pins the orbit
// once and is never detoured again. One persisted choice, set by the pin in either view's header;
// app.ts routes the ctFleet button through it. Shared from here (the grid imports it) so there is
// exactly one storage key. Only an explicit "orbit" pin opens the orbit.

const HOME_KEY = "lucid.fleetHome.v1";

export function fleetHome(): "orbit" | "grid" {
  try { return localStorage.getItem(HOME_KEY) === "orbit" ? "orbit" : "grid"; } catch { return "grid"; }
}

export function setFleetHome(v: "orbit" | "grid"): void {
  try { localStorage.setItem(HOME_KEY, v); } catch { /* degrade to per-session default */ }
  paintHomePin();
}

/** Repaint the orbit header's pin. The grid paints its own on the same call path. */
export function paintHomePin(): void {
  const pin = view ? ($("[data-orbit-pin]", view) as HTMLElement | null) : null;
  if (!pin) return;
  const on = fleetHome() === "orbit";
  pin.classList.toggle("on", on);
  pin.innerHTML = `${icon("star", 13)}${on ? " Default" : ""}`;
}

// ---------------------------------------------------------------- P-FLEET.L17: motion vs Lite mode
//
// The DECISION lives in orbit_layout.orbitMode (pure, spec-tested); this section only gathers the
// evidence: the WebGL renderer string (a software rasterizer means no GPU compositor is coming),
// prefers-reduced-motion, navigator.deviceMemory, the persisted user override, and - the honest gate -
// a measured frame rate from the first seconds the orbit is actually open. A verdict from measurement
// is persisted, so a machine that failed the floor once opens straight into Lite next time instead of
// stuttering for two seconds first. The header button lets the user overrule everything, both ways.

const MODE_KEY = "lucid.orbitMode.v1";

function readModeStore(): { user?: OrbitMode; measured?: number } {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(MODE_KEY) ?? "{}");
    if (!raw || typeof raw !== "object") return {};
    const out: { user?: OrbitMode; measured?: number } = {};
    if ("user" in raw && (raw.user === "motion" || raw.user === "static")) out.user = raw.user;
    if ("measured" in raw && typeof raw.measured === "number") out.measured = raw.measured;
    return out;
  } catch { return {}; }
}
function writeModeStore(patch: { user?: OrbitMode | null; measured?: number }): void {
  const next = readModeStore();
  if (patch.user === null) delete next.user;
  else if (patch.user) next.user = patch.user;
  if (patch.measured !== undefined) next.measured = patch.measured;
  try { localStorage.setItem(MODE_KEY, JSON.stringify(next)); } catch { /* degrade to per-session memory */ }
}

function resolveMode(): OrbitMode {
  const stored = readModeStore();
  const gl = webglRenderer(); // P-VIZ.GPU1 (ADR-0651): the shared, once-per-session probe (gpu_probe.ts)
  return orbitMode({
    override: stored.user ?? null,
    reducedMotion: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false,
    webglRenderer: gl.missing ? null : (gl.renderer ?? ""), // no WebGL at all is itself a software signal
    deviceMemoryGB: "deviceMemory" in navigator && typeof navigator.deviceMemory === "number" ? navigator.deviceMemory : undefined,
    measuredFps: stored.measured,
  });
}

let mode: OrbitMode = "motion";
/** "done" only once a measurement COMPLETES. An interrupted one (orbit closed, or Lite chosen, mid-
 *  window) re-arms, so the next open measures again instead of silently skipping the guard forever. */
let fpsGuard: "armed" | "measuring" | "done" = "armed";
/** Bumped when closeFleetOrbit abandons a measurement: its pending timer and rAF chain see a stale
 *  generation and stop, so frames from before a close/reopen never mix into the next window. */
let fpsGen = 0;

function applyMode(next: OrbitMode): void {
  mode = next;
  canvas?.setMode(next);
  view?.classList.toggle("static", next === "static");
  banner?.classList.toggle("static", next === "static");
  const btn = view ? ($("[data-orbit-mode]", view) as HTMLElement | null) : null;
  if (btn) btn.innerHTML = next === "static" ? `${icon("spark", 13)} Lite` : `${icon("bolt", 13)} Motion`;
}

/** Measure ~2s of real frames once the entrance settles; a sustained miss of the floor persists the
 *  verdict and re-resolves the mode (so an explicit user "Motion" still wins, per orbitMode's spec).
 *  Completes once per session and only in motion mode - Lite has nothing left to measure. */
function runFpsGuard(): void {
  if (fpsGuard !== "armed" || mode !== "motion") return;
  fpsGuard = "measuring";
  const gen = fpsGen;
  // Still ours and still meaningful? A close bumps fpsGen (and re-arms there); a switch to Lite re-arms here.
  const live = (): boolean => {
    if (gen !== fpsGen) return false;
    if (!view || view.hidden || mode !== "motion") { fpsGuard = "armed"; return false; }
    return true;
  };
  window.setTimeout(() => {
    if (!live()) return;
    let frames = 0;
    const t0 = performance.now();
    const tick = (): void => {
      if (!live()) return;
      frames++;
      const dt = performance.now() - t0;
      if (dt < 2000) { requestAnimationFrame(tick); return; }
      fpsGuard = "done";
      const fps = (frames / dt) * 1000;
      if (fps < ORBIT_FPS_FLOOR) { writeModeStore({ measured: Math.round(fps) }); applyMode(resolveMode()); }
    };
    requestAnimationFrame(tick);
  }, 900); // let the staggered entrance finish; measuring the fly-out would indict the spring, not the machine
}

// ------------------------------------------------------- P-FLEET.L17: historical spokes (recovery)
//
// The durable lane-session ledger (P-FLEET.L5 timeline) remembers every lane that ever ran; the fleet
// itself forgets on engine restart. Ghosts bridge the two: any logical spoke (name + folder) the ledger
// knows and the live fleet does not is retrievable - respawned under its old name, folder and model -
// FOREVER. Two marks, both timestamped so a fresh run always resurfaces the spoke, and both reversible
// renderer-local view state: ARCHIVE tucks it into a collapsed section; HIDE takes it off the list into
// the collapsed Hidden section, where Unhide brings it back. Neither deletes anything - the ledger and
// the Timeline keep every run - so neither needs a confirmation. The list is an IN-ORBIT PANEL, not a
// floating popover: it lives inside the view's own DOM and stacking context, so nothing between overlay
// layers can swallow it.

const HIDE_KEY = "lucid.orbitHidden.v1";
const ARCH_KEY = "lucid.orbitArchive.v1";
let ghostLists: GhostLists = { active: [], archived: [], hidden: [] };
let archOpen = false;
let hidOpen = false;
/** The last complete ledger read. Reads can overlap (open, census change, a recover); only the newest
 *  may land. */
let ghostLedger: TimelineEntry[] = [];
let ghostGen = 0;

function readMarks(storageKey: string): GhostMark[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(storageKey) ?? "[]");
    if (!Array.isArray(raw)) return [];
    const out: GhostMark[] = [];
    for (const t of raw) {
      if (t && typeof t === "object" && "key" in t && "at" in t && typeof t.key === "string" && typeof t.at === "number") {
        out.push({ key: t.key, at: t.at });
      }
    }
    return out;
  } catch { return []; }
}
function writeMarks(storageKey: string, marks: GhostMark[]): void {
  try { localStorage.setItem(storageKey, JSON.stringify(marks)); } catch { /* degrade to per-session marks */ }
}
function placeMark(storageKey: string, g: GhostSpoke): void {
  // The mark covers everything up to the CLICK, not up to the last ledger row this renderer had seen:
  // a lane still flushing rows (or one running under another engine on a shared ledger) would otherwise
  // out-race its own archive/hide within seconds. Future runs still resurface the spoke.
  writeMarks(storageKey, [...readMarks(storageKey).filter((t) => t.key !== g.key), { key: g.key, at: Math.max(g.lastAt, Date.now()) }]);
}
function dropMark(storageKey: string, g: GhostSpoke): void {
  writeMarks(storageKey, readMarks(storageKey).filter((m) => m.key !== g.key));
}

async function refreshGhosts(): Promise<void> {
  if (!deps || !view) return;
  const gen = ++ghostGen;
  const d = deps;
  // The WHOLE ledger, every page: a spoke whose latest run sits past page one is still recoverable.
  // Lane rows only (ghostSpokes reads nothing else): paging the full corpus cost ~18 engine-side scans.
  const entries = await readAllPages((limit, offset) => d.timelineList(limit, offset, false, "lane").catch(() => null));
  // A failed read keeps the ledger we had (a partial one would silently drop ghosts); a newer read wins.
  if (!entries || gen !== ghostGen) return;
  ghostLedger = entries;
  paintGhosts();
}

/** Re-derive the lists from the cached ledger + the live fleet + the marks. A row action (archive,
 *  hide, unhide) changes only the marks, so it repaints from here without re-reading the ledger. */
function paintGhosts(): void {
  if (!view) return;
  ghostLists = ghostSpokes(ghostLedger, lastStatus?.lanes ?? [], readMarks(HIDE_KEY), readMarks(ARCH_KEY));
  const n = ghostLists.active.length + ghostLists.archived.length;
  // Hidden spokes are not counted, but they still keep the button reachable: Unhide lives in the panel.
  const any = n + ghostLists.hidden.length > 0;
  for (const b of view.querySelectorAll("[data-orbit-recover]")) {
    const badge = b.querySelector("[data-orbit-ghostn]") as HTMLElement | null;
    if (badge) {
      if (badge.textContent !== String(n)) badge.textContent = String(n);
      badge.hidden = n === 0;
    }
    (b as HTMLElement).hidden = !any;
  }
  paintGhostPanel();
}

// ---------------------------------------------------------------------- the in-orbit side panels
// One panel at a time: "ghosts" (historical spokes), "spawn" (new spoke), or "hubs" (the other sessions'
// spokes, P-SWITCH.3). All are children of the stage, so the fleet stays visible behind them and no
// popover positioning is involved.

type OrbitPanel = "ghosts" | "spawn" | "hubs" | "goal" | "remote" | "deploy";
let openedPanel: OrbitPanel | null = null;
/** P-IDE-SPOKES.1: the remote spoke the "remote" panel shows next. */
let remoteTarget: string | null = null;

function togglePanel(which: OrbitPanel): void {
  openedPanel = openedPanel === which ? null : which;
  const host = view ? ($("[data-orbit-panel]", view) as HTMLElement | null) : null;
  if (!host) return;
  host.hidden = openedPanel === null;
  host.classList.toggle("show", openedPanel !== null);
  // A closed panel keeps no DOM: the spawn form's password input must not hold a token while hidden.
  if (openedPanel === null) { const body = $("[data-orbit-panel-body]", host); if (body) body.innerHTML = ""; }
  if (openedPanel !== "remote") closeRemotePanel();
  if (openedPanel !== "deploy") closeDeployPanel();
  if (openedPanel === "ghosts") { paintGhostPanel(); void refreshGhosts(); }
  if (openedPanel === "spawn") paintSpawnPanel();
  if (openedPanel === "hubs") paintHubsPanel();
  if (openedPanel === "goal") { goalSig = ""; paintGoalPanel(); }
  if (openedPanel === "remote") paintRemote();
  if (openedPanel === "deploy") { const body = $("[data-orbit-panel-body]", host) as HTMLElement | null; if (body) paintDeployPanel(body, `<button class="orbit-ghost-x" data-orbit-panel-close>${icon("close", 12)}</button>`); }
}

// ------------------------------------------------------ P-IDE-SPOKES.1 (ADR-0506): remote spokes
//
// The nodes, the hub picker section and the per-spoke panel live in orbit_remote.ts; this section only opens the
// panel. A click on the spoke already shown closes it, like every other panel toggle.

function openRemote(node: string): void {
  if (openedPanel === "remote" && remotePanelNode() === node) { togglePanel("remote"); return; }
  remoteTarget = node;
  if (openedPanel === "remote") paintRemote(); else togglePanel("remote");
}

function paintRemote(): void {
  const box = view ? ($("[data-orbit-panel-body]", view) as HTMLElement | null) : null;
  if (box && remoteTarget) paintRemotePanel(box, remoteTarget, `<button class="orbit-ghost-x" data-orbit-panel-close>${icon("close", 12)}</button>`);
}

/** The remote half of a poll: nodes, their slots, the hub picker and an open remote panel. */
function paintRemoteAll(first: boolean): void {
  if (!view || view.hidden) return;
  reconcileRemote($("[data-orbit-stage]", view) as HTMLElement, first);
  ($("[data-orbit-empty]", view) as HTMLElement).hidden = lastMine.length + orbitRemoteList().length > 0;
  layoutStage(lastMine);
  paintHubsBadge();
  // ADR-0508: the Start-a-task selector's header button, only for a hub that may drive and has spokes.
  for (const b of view.querySelectorAll<HTMLElement>("[data-orbit-deploy]")) b.hidden = !remoteDeployVisible();
  const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
  if (box && openedPanel === "remote") refreshRemotePanel(box);
  if (box && openedPanel === "deploy") refreshDeployPanel(box);
}

// ------------------------------------------------------ P-SWITCH.3 (ADR-0410): the other hubs' spokes
//
// The orbit is ONE session's hub and spoke. A spoke born under another session keeps running under that
// hub; this panel lists every such hub with its spokes, and "Open" makes that session Main through the
// guarded switch, so its orbit shows them. The model (hubLanes / hubEntries) is pure and tested.
// P-HUB-PICK.1 (ADR-0516): the header button names the hub on screen and is the hub picker; the panel lists
// every hub, this one first, each with the codebases its spokes work on.

/** Every hub from the last poll, the current one first (P-HUB-PICK.1). Repainted per poll only while the
 *  panel is open. */
let hubList: HubEntry[] = [];

/** The sidebar title, else the id's TAIL: session ids are Snowflakes, so two sessions minted close together
 *  share their leading digits and only differ at the end (found live: two hubs both read "Session fake-ses"). */
function hubTitle(sessionId: string): string {
  return deps?.sessionTitle(sessionId) || `Session \u2026${sessionId.slice(-6)}`;
}

/** P-HUB-PICK.1 (ADR-0516): a codebase tag, colored by its stable hue (spoke_repo.ts). One text child. */
const repoTag = (r: SpokeRepo): string => `<span class="spoke-repo-tag" style="--repo-hue:${r.hue}" data-tip="Codebase|${esc(r.key)}">${esc(r.name)}</span>`;

function paintHubsBadge(): void {
  if (!view) return;
  const others = hubList.filter((h) => !h.current);
  const n = others.length;
  const spokes = others.reduce((a, h) => a + h.lanes.length, 0);
  // P-IDE-SPOKES.1 (ADR-0506): the remote hub is a hub too; its parked asks wait on you and its alerts show.
  const remote = remoteCounts();
  const remoteOn = remoteHubVisible();
  const elsewhere = n + (remoteOn ? 1 : 0);
  const waiting = others.reduce((a, h) => a + h.waiting, 0) + remote.waiting;
  const cur = hubList.find((h) => h.current);
  for (const b of view.querySelectorAll("[data-orbit-hubs]")) {
    const label = b.querySelector("[data-orbit-hubl]") as HTMLElement | null;
    const t = cur ? hubTitle(cur.sessionId) : "Hubs";
    if (label && label.textContent !== t) label.textContent = t;
    const badge = b.querySelector("[data-orbit-hubsn]") as HTMLElement | null;
    if (badge) {
      // ADR-0509: alert lines not dismissed yet (a remote spoke gone silent, crashed, restarted, a turn cut off).
      const bt = elsewhere
        ? [`${elsewhere + 1} hubs`, waiting ? `${waiting} waiting` : "", remote.alerts ? `${remote.alerts} ${remote.alerts === 1 ? "alert" : "alerts"}` : ""].filter(Boolean).join(" \u00b7 ")
        : "";
      if (badge.textContent !== bt) badge.textContent = bt;
      badge.hidden = elsewhere === 0;
    }
    // The header always names the hub on screen; the empty-ring shortcut only appears when spokes run elsewhere.
    (b as HTMLElement).hidden = b.closest(".orbit-head") ? hubList.length === 0 && !remoteOn : elsewhere === 0;
    (b as HTMLElement).classList.toggle("waiting", waiting > 0 || remote.alerts > 0);
  }
  // An empty ring with spokes elsewhere must say so, or a new session reads as "my spokes are gone".
  const msg = $("[data-orbit-empty-msg]", view) as HTMLElement | null;
  const text = n === 0
    ? "No agents yet. The hub is all alone out here."
    : `No agents under this session yet. ${spokes} ${spokes === 1 ? "agent keeps" : "agents keep"} running under ${n === 1 ? "your other session" : `${n} other sessions`}.`;
  if (msg && msg.textContent !== text) msg.textContent = text;
  if (openedPanel === "hubs") paintHubsPanel();
}

function paintHubsPanel(): void {
  if (openedPanel !== "hubs" || !view) return;
  const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
  if (!box) return;
  // P-IDE-SPOKES.1 (ADR-0506): the add-on's remote hub is listed first, with its spokes as pips.
  const remote = remoteHubSectionHtml();
  const head = `<div class="orbit-panel-h">${icon("share", 14)}<b>Hubs</b><span>${hubList.length + (remote ? 1 : 0)}</span><button class="orbit-ghost-x" data-orbit-panel-close>${icon("close", 12)}</button></div>`;
  const note = hubList.length < 2
    ? `<div class="orbit-ghosts-empty">Every running local agent belongs to this hub. A new session starts its own hub; agents started there stay with it and show up here.</div>`
    : "";
  box.innerHTML = head + remote + hubList.map((h, i) => `<div class="orbit-hubrow${h.current ? " current" : ""}" data-hub-i="${i}" data-tip="${esc(tipEsc(h.sessionId))}">
      <span class="orbit-ghost-id"><b>${esc(hubTitle(h.sessionId))}</b><small>${h.lanes.length} ${h.lanes.length === 1 ? "agent" : "agents"}${h.waiting ? ` \u00b7 ${h.waiting} waiting on you` : ""}</small></span>
      ${h.current
        ? `<i class="spoke-sw-here">this hub</i>`
        : `<button class="btn-mini orbit-btn" data-hub-open data-tip="Open this hub|Makes this session Main and shows its agents on the orbit. Nothing here stops: if Main is busy you get the choice first.">${icon("restore", 12)} Open</button>`}
    </div>
    ${h.repos.length ? `<div class="orbit-hubrow-repos">${h.repos.map(repoTag).join("")}</div>` : ""}
    <div class="orbit-hubrow-lanes">${h.lanes.map((l) => `<span class="fleet-pip lane-${esc(l.status)}" style="--repo-hue:${l.repo.hue}" data-tip="${esc(l.name)}|${esc(l.status)} \u00b7 ${esc(l.repo.name)}"><i></i>${esc(l.name)}</span>`).join("")}</div>`).join("") + note;
}

/** Which list a row belongs to: active, archived ("z"), or hidden. */
type GhostList = "a" | "z" | "h";
const HIDE_BTN = `<button class="orbit-ghost-x" data-ghost-hide data-tip="Hide|Takes this agent off the Recover list. Nothing is deleted: its conversation stays in the Timeline, and the Hidden section below brings it back. A future run also resurfaces it.">${icon("minus", 12)}</button>`;

/** A ghost row. Addressed by list + INDEX, never by key: the key embeds a NUL separator, and the HTML
 *  parser rewrites U+0000 in attribute values to U+FFFD, so a key round-tripped through the DOM would
 *  never match its own model again (found live: every row action silently no-opped). */
function ghostRow(g: GhostSpoke, i: number, list: GhostList): string {
  const actions = list === "h"
    ? `<button class="btn-mini orbit-btn" data-ghost-unhide data-tip="Unhide|Back on the Recover list.">${icon("eye", 12)} Unhide</button>`
    : `<button class="btn-mini orbit-btn" data-ghost-recover data-tip="Recover|Brings this agent back with its old name, folder, model and conversation: it loads the recorded session and continues where it left off.">${icon("restore", 12)} Recover</button>
      ${list === "z"
        ? `<button class="orbit-ghost-x" data-ghost-unarchive data-tip="Unarchive|Back to the main list.">${icon("archive", 12)}</button>`
        : `<button class="orbit-ghost-x" data-ghost-archive data-tip="Archive|Tucks this agent into the archived section. Reversible; a future run also resurfaces it.">${icon("archive", 12)}</button>`}
      ${HIDE_BTN}`;
  return `<div class="orbit-ghost${list === "a" ? "" : " archived"}" data-ghost-i="${i}" data-ghost-list="${list}" data-tip="${esc(tipEsc(g.cwd))}\n${esc(tipEsc(g.model))}">
      <i class="orbit-ghost-dot"></i>
      <span class="orbit-ghost-id"><b>${esc(g.name)}</b><small>${esc(folderTail(g.cwd))} \u00b7 ${g.turns} ${g.turns === 1 ? "turn" : "turns"} \u00b7 ${ageStr(g.lastAt)}</small><small class="orbit-ghost-err" data-ghost-err></small></span>
      ${actions}
    </div>`;
}

/** A collapsed section (Archived, Hidden): its toggle, then its rows only while open. */
function ghostSection(label: string, rows: GhostSpoke[], list: GhostList, open: boolean, toggleAttr: string): string {
  if (rows.length === 0) return "";
  return `<button class="orbit-arch-toggle${open ? " open" : ""}" ${toggleAttr}>${icon("chevron", 11)} ${label} <span>${rows.length}</span></button>`
    + (open ? rows.map((g, i) => ghostRow(g, i, list)).join("") : "");
}

function paintGhostPanel(): void {
  if (openedPanel !== "ghosts" || !view) return;
  const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
  if (!box) return;
  const { active, archived, hidden } = ghostLists;
  const head = `<div class="orbit-panel-h">${icon("restore", 14)}<b>Past agents</b><span>${active.length + archived.length}</span><button class="orbit-ghost-x" data-orbit-panel-close>${icon("close", 12)}</button></div>`;
  if (active.length === 0 && archived.length === 0 && hidden.length === 0) {
    box.innerHTML = `${head}<div class="orbit-ghosts-empty">No past agents yet. Every agent that runs is remembered here, and hiding one is always reversible.</div>`;
    return;
  }
  box.innerHTML = head
    + active.map((g, i) => ghostRow(g, i, "a")).join("")
    + ghostSection("Archived", archived, "z", archOpen, "data-ghost-archopen")
    + ghostSection("Hidden", hidden, "h", hidOpen, "data-ghost-hidopen");
}

/** Respawn the spoke under its recorded identity AND its recorded session: the engine asks omp to load
 *  the old session (its history and model come back with it) and seeds the composer from the on-disk
 *  transcript, so the recovered spoke continues the conversation instead of starting a blank one.
 *  Found live: the earlier fresh-session recover read as "restored, but the whole history is gone". */
async function recoverGhost(g: GhostSpoke, row: HTMLElement): Promise<void> {
  if (!deps) return;
  const btn = row.querySelector("[data-ghost-recover]") as HTMLButtonElement | null;
  if (btn) { btn.disabled = true; btn.textContent = "Recovering\u2026"; }
  const r = await deps.fleetSpawn({ cwd: g.cwd, name: g.name, sessionId: g.sessionId, ...(g.model ? { model: g.model } : {}) }).catch(() => null);
  if (!r?.ok) {
    // The folder may be gone, or pressure may refuse admission: say WHY, on the row, and let go.
    const err = row.querySelector("[data-ghost-err]") as HTMLElement | null;
    if (err) err.textContent = r?.reason ?? "The engine did not confirm the spawn.";
    if (btn) { btn.disabled = false; btn.innerHTML = `${icon("restore", 12)} Recover`; }
    return;
  }
  await refresh(false); // the recovered spoke flies out of the hub like any newborn lane
  void refreshGhosts();
}

/** Panel-internal clicks, routed from onViewClick. Returns true when the click was a panel action. */
function onPanelClick(t: HTMLElement): boolean {
  if (t.closest("[data-orbit-panel-close]")) { togglePanel(openedPanel ?? "ghosts"); return true; }
  if (t.closest("[data-ghost-archopen]")) { archOpen = !archOpen; paintGhostPanel(); return true; }
  if (t.closest("[data-ghost-hidopen]")) { hidOpen = !hidOpen; paintGhostPanel(); return true; }
  if (openedPanel === "goal" && deps && view) {
    const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
    if (box && onGoalPanelClick(t, box, deps, () => { goalSig = ""; paintGoal(); })) return true;
  }
  // P-IDE-SPOKES.1: a remote spoke's panel, and the remote hub's row in the hub picker.
  if (openedPanel === "remote" && view) {
    const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
    if (box && onRemotePanelClick(t, box)) return true;
  }
  // ADR-0508: the Start-a-task selector; a started task opens its spoke's panel.
  if (openedPanel === "deploy" && view) {
    const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
    if (box && onDeployPanelClick(t, box, openRemote)) return true;
  }
  // P-RS-VIEW.1 (ADR-0539): the remote hub's row offers Start, Set up, Open (the Remote spokes view) and Start a task.
  if (openedPanel === "hubs") {
    const hit = onRemoteHubClick(t);
    if (hit === "deploy") { togglePanel("deploy"); return true; }
    if (hit) return true;
  }
  const row = t.closest("[data-ghost-i]") as HTMLElement | null;
  if (row) {
    const kind = row.dataset.ghostList;
    const list = kind === "z" ? ghostLists.archived : kind === "h" ? ghostLists.hidden : ghostLists.active;
    const g = list[Number(row.dataset.ghostI)];
    if (!g) return true;
    if (t.closest("[data-ghost-hide]")) {
      placeMark(HIDE_KEY, g);
      dropMark(ARCH_KEY, g); // hide beats archive; an unhidden spoke comes back to the main list
      paintGhosts();
    } else if (t.closest("[data-ghost-unhide]")) {
      dropMark(HIDE_KEY, g);
      paintGhosts();
    } else if (t.closest("[data-ghost-archive]")) {
      placeMark(ARCH_KEY, g);
      paintGhosts();
    } else if (t.closest("[data-ghost-unarchive]")) {
      dropMark(ARCH_KEY, g);
      paintGhosts();
    } else if (t.closest("[data-ghost-recover]")) {
      void recoverGhost(g, row);
    }
    return true;
  }
  // P-SWITCH.3: open another hub. The guarded switch owns what happens to a busy Main.
  const hubRow = t.closest("[data-hub-i]") as HTMLElement | null;
  if (hubRow && t.closest("[data-hub-open]")) {
    const h = hubList[Number(hubRow.dataset.hubI)];
    if (h) { closeFleetOrbit(); deps?.openSession(h.sessionId); }
    return true;
  }
  // Spawn-panel controls.
  if (t.closest("[data-spawnp-browse]")) { void browseSpawnPanelFolder(); return true; }
  if (t.closest("[data-spawnp-go]")) { void submitSpawnPanel(); return true; }
  return t.closest("[data-orbit-panel]") !== null; // clicks on panel chrome stay in the panel
}

// ---------------------------------------------------------------------------- the on-orbit + Spoke form

function paintSpawnPanel(): void {
  if (openedPanel !== "spawn" || !view || !deps) return;
  const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
  if (!box) return;
  const offered = deps.getModelOptions();
  // P-SCROLL.1 (ADR-0405): preselect the model the last spoke ran, else the master's. A default the
  // catalog does not list (not loaded yet) is still shown, so the form never silently lands on row one.
  const pick = spawnModelDefault(offered, rememberedSpokeModel(), deps.getMasterModel());
  const models = fleetModelOptions(!pick || offered.some((o) => o.value === pick) ? offered : [{ value: pick, label: pick }, ...offered]);
  box.innerHTML = `<div class="orbit-panel-h">${icon("plus", 14)}<b>New agent</b><button class="orbit-ghost-x" data-orbit-panel-close>${icon("close", 12)}</button></div>
    <label class="orbit-spawn-l"><span data-spawnp-cwd-lbl>folder</span><span class="orbit-spawn-row"><input type="text" data-spawnp-cwd value="${esc(deps.getMasterCwd())}" placeholder="the folder this agent works in">
      <button class="btn-mini orbit-btn" data-spawnp-browse data-tip="Browse|Open the OS folder dialog - browse anywhere on this machine, or create a new folder">${icon("folder", 12)} Browse</button></span></label>
    ${repoPickerHtml()}
    <small class="orbit-spawn-note" data-spawnp-repo-note hidden></small>
    <small class="orbit-spawn-note bad" data-spawnp-pat-note role="status" hidden></small>
    <details class="orbit-spawn-more">
      <summary>Clone from a URL</summary>
      <label class="orbit-spawn-l">repo url <i>optional</i><input type="text" data-spawnp-repo spellcheck="false" autocomplete="off" placeholder="https://github.com/org/repo.git or git@host:org/repo"></label>
    </details>
    <div class="orbit-spawn-auth" data-spawnp-auth hidden>
      <input type="password" data-spawnp-pat autocomplete="off" spellcheck="false" placeholder="Personal access token (private repos)">
      <label class="orbit-spawn-save"><input type="checkbox" data-spawnp-save checked><span data-spawnp-save-txt>Remember this token for this host</span></label>
    </div>
    <label class="orbit-spawn-save orbit-spawn-wt" data-tip="Own worktree|The worktree is created next to the repo, starts at its last commit (uncommitted edits in this folder are not copied), and is kept when the agent closes."><input type="checkbox" data-spawnp-wt><span>Own worktree: this agent gets a new branch and its own copy of the repo, so it runs beside other agents here. I accept that merging it back can conflict.</span></label>
    <label class="orbit-spawn-l">name <i>optional</i><input type="text" data-spawnp-name placeholder="what this agent is for (defaults to the folder name)" maxlength="64"></label>
    <label class="orbit-spawn-l">model<select data-spawnp-model>${models.map((m) => `<option value="${esc(m.value)}"${m.value === pick ? " selected" : ""}>${esc(m.label)}</option>`).join("") || `<option value="">master's model</option>`}</select></label>
    <div class="orbit-spawn-row"><button class="btn-mini orbit-btn orbit-spawn-go" data-spawnp-go>${icon("bolt", 13)} Create agent</button></div>
    <small class="orbit-ghost-err" data-spawnp-err></small>`;
  // P-REPO.1 (ADR-0406): the folder field (prefilled, with Browse) is enough to create a spoke; "Find repos"
  // is opt-in and fetches nothing until its Search button. A pick fills the same folder / URL fields the
  // panel always submitted, and Create spoke never waits on a search.
  const cwdIn = $("[data-spawnp-cwd]", box) as HTMLInputElement | null;
  revealOrbitPathEnd(cwdIn);
  const repoIn = $("[data-spawnp-repo]", box) as HTMLInputElement | null;
  const nameIn = $("[data-spawnp-name]", box) as HTMLInputElement | null;
  const d = deps;
  mountRepoPicker(box, d, () => cwdIn?.value ?? "", (pick) => {
    if (!cwdIn || !repoIn) return;
    if (pick.kind === "local") { cwdIn.value = pick.path; repoIn.value = ""; }
    else { repoIn.value = pick.cloneUrl; cwdIn.value = d.getMasterCwd(); }
    revealOrbitPathEnd(cwdIn);
    if (nameIn) nameIn.placeholder = pick.name;
    paintOrbitRepoHint();
    const signIn = githubPickNote(pick, cwdIn.value.trim());
    const note = $("[data-spawnp-repo-note]", box) as HTMLElement | null;
    const auth = $("[data-spawnp-auth]", box) as HTMLElement | null;
    if (signIn && note) { note.textContent = signIn; note.classList.remove("bad"); if (auth) auth.hidden = true; }
  });
  cwdIn?.focus();
}

/** P-FLEET.L18: the live hint under the repo field - what was recognized, where the clone lands, and
 *  which credential the remote actually needs (an ssh remote hides the PAT row entirely; asking for a
 *  token there is a lie the user debugs for twenty minutes - the grid form's own rule). */
function paintOrbitRepoHint(): void {
  if (!view || openedPanel !== "spawn") return;
  const raw = ($("[data-spawnp-repo]", view) as HTMLInputElement | null)?.value.trim() ?? "";
  const note = $("[data-spawnp-repo-note]", view) as HTMLElement | null;
  const auth = $("[data-spawnp-auth]", view) as HTMLElement | null;
  const lbl = $("[data-spawnp-cwd-lbl]", view) as HTMLElement | null;
  const remote = raw ? parseGitRemote(raw) : null;
  // P-FLEET.L21 (ADR-0846): a typed token belongs to the host it was typed for; another address clears it.
  const patIn = $("[data-spawnp-pat]", view) as HTMLInputElement | null;
  if (patIn) {
    const r = onAddressChanged(readTokenState(patIn), raw);
    writeTokenState(patIn, r.state);
    if (r.note) showOrbitPatNote(r.note);
  }
  if (lbl) lbl.textContent = remote ? "clone into" : "folder";
  if (!raw) { if (note) { note.hidden = true; note.textContent = ""; } if (auth) auth.hidden = true; return; }
  if (!remote) {
    if (auth) auth.hidden = true;
    if (note) { note.hidden = false; note.classList.add("bad"); note.textContent = "Not a repo URL. Paste an https:// link, or a git@host:org/repo remote."; }
    return;
  }
  const parent = ($("[data-spawnp-cwd]", view) as HTMLInputElement | null)?.value.trim() || "the shared LUCID workspaces folder";
  if (note) {
    note.hidden = false;
    note.classList.remove("bad");
    note.textContent = `${providerLabel(remote.provider)}: ${remote.owner ? `${remote.owner}/` : ""}${remote.repo} - clones into ${parent}, reusing it if already there. ${gitAuthHint(remote)}`;
  }
  if (auth) auth.hidden = remote.scheme !== "https";
  const vault = deps?.vaultAvailable() === true;
  const saveTxt = $("[data-spawnp-save-txt]", view) as HTMLElement | null;
  if (saveTxt) saveTxt.textContent = vault ? `Remember this token for ${remote.host}, encrypted by this machine` : "This build cannot store tokens - it will be used for this clone only";
  const save = $("[data-spawnp-save]", view) as HTMLInputElement | null;
  if (save) { save.disabled = !vault; if (!vault) save.checked = false; }
}

/** P-FLEET.L21: the one line that says a token was cleared, and for which host it was typed. "" hides it. */
function showOrbitPatNote(text: string): void {
  const el = view ? ($("[data-spawnp-pat-note]", view) as HTMLElement | null) : null;
  if (el) { el.textContent = text; el.hidden = !text; }
}

/** Same as the grid form: a long folder path must show its ending inside the panel. */
function revealOrbitPathEnd(input: HTMLInputElement | null): void {
  if (!input) return;
  setTip(input, input.value);
  const show = (): void => {
    const end = input.value.length;
    try { input.setSelectionRange(end, end); } catch { /* detached, or a type that has no selection */ }
    input.scrollLeft = input.scrollWidth;
  };
  show();
  requestAnimationFrame(show);
}

async function browseSpawnPanelFolder(): Promise<void> {
  if (!deps || !view) return;
  const picked = await deps.pickFolder({ title: "Choose or create the folder this agent works in", confirm: "Use this folder" }).catch(() => null);
  if (!picked) return; // cancel leaves whatever is typed alone - never clear, never re-prompt
  const input = $("[data-spawnp-cwd]", view) as HTMLInputElement | null;
  if (input) input.value = picked;
  revealOrbitPathEnd(input);
}

async function submitSpawnPanel(): Promise<void> {
  if (!deps || !view) return;
  const cwd = ($("[data-spawnp-cwd]", view) as HTMLInputElement | null)?.value.trim() ?? "";
  const name = ($("[data-spawnp-name]", view) as HTMLInputElement | null)?.value.trim() ?? "";
  const model = ($("[data-spawnp-model]", view) as HTMLSelectElement | null)?.value ?? "";
  const repoRaw = ($("[data-spawnp-repo]", view) as HTMLInputElement | null)?.value.trim() ?? "";
  const patInput = $("[data-spawnp-pat]", view) as HTMLInputElement | null;
  const remember = ($("[data-spawnp-save]", view) as HTMLInputElement | null)?.checked === true;
  const worktree = ($("[data-spawnp-wt]", view) as HTMLInputElement | null)?.checked === true; // P-FLEET.WT1
  const err = $("[data-spawnp-err]", view) as HTMLElement | null;
  // Same rules as the grid form: a repo makes the folder optional (it clones into the shared
  // workspaces folder), and a repo that does not parse is refused before anything runs.
  const remote = repoRaw ? parseGitRemote(repoRaw) : null;
  if (repoRaw && !remote) { if (err) err.textContent = "That is not a repo URL. Paste an https:// link, or a git@host:org/repo remote."; return; }
  if (!repoRaw && !cwd) { if (err) err.textContent = "Pick the folder this agent works in, or paste a repo URL to clone."; return; }
  // P-FLEET.L21: the same host check as typing, so an address pasted and sent in one step is covered too.
  const sub = patInput ? tokenForSubmit(readTokenState(patInput), repoRaw) : { note: "" };
  if (sub.note && patInput) { writeTokenState(patInput, { token: "", host: null }); showOrbitPatNote(sub.note); return; }
  if (err) err.textContent = "";
  const go = $("[data-spawnp-go]", view) as HTMLButtonElement | null;
  if (go) { go.disabled = true; go.innerHTML = remote ? `${icon("git", 12)} Cloning\u2026` : `${icon("bolt", 13)} Spawning\u2026`; }
  // Vault the token BEFORE the clone (a slow clone must not be able to lose it), under the host it was
  // typed for - the same per-host ref the grid form writes. Failing to STORE is a warning, not a stop.
  let warn = "";
  // Remember stores the host the token was typed for, port included; the vault name keeps its form, without it.
  if (remote && sub.pat && sub.patHost && remember) {
    const s = await deps.saveGitToken({ host: sub.patHost, token: sub.pat, label: `${providerLabel(remote.provider)} token (${remote.host})` })
      .catch((e: unknown) => ({ ok: false, error: e instanceof Error ? e.message : String(e) }));
    if (!s.ok) warn = `Token not saved (${s.error ?? "vault unavailable"}) - used for this clone only. `;
  }
  const r = await deps.fleetSpawn({ cwd, ...(name ? { name } : {}), ...(model ? { model } : {}), ...(remote ? { repoUrl: repoRaw } : {}), ...(remote && sub.pat ? { pat: sub.pat, patHost: sub.patHost } : {}), ...(worktree ? { worktree: true } : {}) }).catch(() => null);
  // The request is done with the token either way: never leave the plaintext sitting in the DOM (a
  // retry pastes it again; a remembered one is already in the vault).
  if (patInput) writeTokenState(patInput, { token: "", host: null });
  if (!r?.ok) {
    if (err) err.textContent = warn + (r?.reason ?? "The engine did not confirm the spawn.");
    if (go) { go.disabled = false; go.innerHTML = `${icon("bolt", 13)} Create agent`; }
    return;
  }
  rememberSpokeModel(model); // the picker's value, which is what the next form matches against
  // Close; the newborn flies out of the hub on the refresh below. Only if the form is still the open
  // panel: togglePanel would otherwise REOPEN it (the user closed it, or switched to Recover, mid-clone).
  if (openedPanel === "spawn") togglePanel("spawn");
  await refresh(false);
  void refreshGhosts();
}

const folderTail = (p: string): string => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;

let deps: FleetOrbitDeps | null = null;
let view: HTMLElement | null = null;
/** P-FLEET.DOCK1: open as far as the user is concerned. `view.hidden` lags a close by its 220 ms fade, so it cannot
 *  answer "is the orbit up": a press during the fade closed the closing view again and opened nothing. */
let shown = false;
/** The fade's pending hide, cancelled by a reopen: left running, it hid the orbit that had just opened. */
let hideTimer = 0;
let pollTimer: number | null = null;
let lastStatus: FleetStatusView | null = null;
/** This hub's lanes from the last poll (the ring's local half; remote spokes take the slots after them). */
let lastMine: LaneView[] = [];
/** Card per lane id. Cards are reconciled, never rebuilt, so state-glow animations don't restart
 *  on every poll (the fleet grid's pill lesson). */
const nodes = new Map<string, { card: HTMLElement }>();
/** P-ORBIT-CANVAS.1 (ADR-0522): the spokes and rings, painted on one canvas under the cards. */
let canvas: OrbitCanvasHandle | null = null;

export function initFleetOrbit(d: FleetOrbitDeps): void {
  deps = d;
  initOrbitRemote(d); // P-IDE-SPOKES.1 (ADR-0506)
  // P-FLEET.L17: fleet navigation from the keyboard, anywhere in the app. Ctrl/Cmd+Alt is free of the
  // app's Ctrl/Cmd bindings (zoom, mic, hands-free) and arrows cannot be produced by AltGr layouts, so
  // typing text can never trigger a spoke hop.
  //   Ctrl/Cmd+Alt+Right / Left  -> next / previous promotable spoke (wraps; from Main enters the ring)
  //   Ctrl/Cmd+Alt+Up            -> back to Main (release the composer)
  //   Ctrl/Cmd+Alt+Down          -> toggle the orbit map
  window.addEventListener("keydown", onSpokeHotkey);
}

function onSpokeHotkey(e: KeyboardEvent): void {
  if (!deps || !(e.ctrlKey || e.metaKey) || !e.altKey || e.shiftKey) return;
  if (e.key === "ArrowDown") { e.preventDefault(); toggleFleetOrbit(); return; }
  if (e.key === "ArrowUp") {
    e.preventDefault();
    const t = deps.getTarget();
    if (isLaneTarget(t)) deps.demoteLane();
    closeFleetOrbit();
    return;
  }
  if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
  e.preventDefault();
  const dir: 1 | -1 = e.key === "ArrowRight" ? 1 : -1;
  void (async () => {
    const s = await deps!.fleetStatus();
    if (!s) return;
    const t = deps!.getTarget();
    const next = cycleSpoke(hubLanes(s.lanes, s.hub), isLaneTarget(t) ? t.laneId : null, dir); // P-SWITCH.3: this hub's ring
    if (next) takeover(next);
  })();
}

export function toggleFleetOrbit(): void {
  if (shown) closeFleetOrbit(); else openFleetOrbit();
}

/** P-FLEET.DOCK1: whether the orbit is up (or opening), for the Fleet button's decision in app.ts. */
export function fleetOrbitShown(): boolean {
  return shown;
}

export function openFleetOrbit(): void {
  if (!deps) return;
  deps.closeGrid();
  deps.closeRemoteView();
  if (!view) view = buildView();
  if (!view.isConnected) document.body.appendChild(view);
  window.clearTimeout(hideTimer); hideTimer = 0;
  shown = true;
  view.hidden = false;
  canvas?.setVisible(true);
  applyMode(resolveMode());
  paintHomePin();
  runFpsGuard();
  // Entrance replays: the overlay fades/scales in as one unit, then spokes fly out staggered.
  view.classList.remove("open");
  requestAnimationFrame(() => view?.classList.add("open"));
  void refresh(true);
  if (pollTimer == null) pollTimer = window.setInterval(() => void refresh(false), POLL_MS);
  // P-AOS.1: liveness is recomputed locally every second from the last beat, so a frozen engine (whose
  // poll never answers) still turns the heartbeat late, then dead, without waiting on that engine.
  if (beatTimer == null) beatTimer = window.setInterval(paintBeat, 1000);
  window.addEventListener("resize", onResize);
  window.addEventListener("keydown", onKey, true);
}

export function closeFleetOrbit(): void {
  if (!view || !shown) return;
  shown = false;
  if (openedPanel) togglePanel(openedPanel); // a hidden map keeps no half-filled form (or typed token) behind
  if (fpsGuard === "measuring") { fpsGuard = "armed"; fpsGen++; } // abandon a straddling measurement; the next open re-measures
  view.classList.remove("open");
  const v = view;
  hideTimer = window.setTimeout(() => { hideTimer = 0; v.hidden = true; canvas?.setVisible(false); }, 220);
  if (pollTimer != null) { window.clearInterval(pollTimer); pollTimer = null; }
  if (beatTimer != null) { window.clearInterval(beatTimer); beatTimer = null; }
  window.removeEventListener("resize", onResize);
  window.removeEventListener("keydown", onKey, true);
  // Cards are kept (cheap, and reopening repaints instantly); only the census reconcile mutates them.
}

const onResize = (): void => { if (lastStatus) layoutStage(lastMine); };
const onKey = (e: KeyboardEvent): void => {
  if (e.key !== "Escape" || !view || view.hidden) return;
  e.preventDefault(); e.stopPropagation();
  if (openedPanel) { togglePanel(openedPanel); return; } // one Esc per layer: panel first, then the map
  closeFleetOrbit();
};

// ---------------------------------------------------------------------------------------------- chrome

function buildView(): HTMLElement {
  const v = el(`<div id="orbitView" class="orbit-view" hidden>
    <div class="orbit-nebula" aria-hidden="true"></div>
    <header class="orbit-head">
      <div class="orbit-title">${icon("share", 17)}<b>LUCID Fleet</b><span class="orbit-sub">hub and agents</span></div>
      <div class="orbit-census" data-orbit-census></div>
      <div class="orbit-hud" data-orbit-hud data-tip="Fleet pressure|CPU and memory right now. A metric sustained over the line refuses NEW agents; running ones are never touched."></div>
      <span class="orbit-headgap"></span>
      <button class="btn-mini orbit-btn orbit-hubpick" data-orbit-hubs hidden data-tip="Hubs|The hub on screen, and every other hub with agents running. Each session is its own hub: a new session starts empty, and the agents you started before stay with the session that started them. Pick a hub to make that session Main and see its agents here.">${icon("share", 13)}<span class="orbit-hubpick-l" data-orbit-hubl>Hubs</span><b class="orbit-ghost-n" data-orbit-hubsn hidden></b>${icon("chevron", 10)}</button>
      <button class="btn-mini orbit-btn" data-orbit-deploy hidden data-tip="Start a task on a remote agent|Every remote agent with how fast it answers, its models, free agent slots and certificate region; pick one and start a task there.">${icon("bolt", 13)} Remote task</button>
      <button class="btn-mini orbit-btn" data-orbit-recover hidden data-tip="Past agents|Every agent that ever ran, remembered by the durable ledger. Recover one and it rejoins the orbit under its old name, folder and model, with its conversation loaded; hide one and it waits in the Hidden section.">${icon("restore", 13)} Recover <b class="orbit-ghost-n" data-orbit-ghostn></b></button>
      <button class="btn-mini orbit-btn orbit-goal-btn" data-orbit-goal></button>
      <button class="btn-mini orbit-btn" data-orbit-spawn data-tip="New agent|Create it right here: name, folder (real OS browser) and model, or paste a repo URL to clone it first.">${icon("plus", 13)} Agent</button>
      <button class="btn-mini orbit-btn" data-orbit-mode data-tip="Motion vs Lite|Lite is the SAME hub and agents as a still page: no motion, no blur - for machines without GPU compositing. Auto-picked (reduced-motion, software renderer, low memory, or a measured frame rate under 30); your click here overrules the probe both ways."></button>
      <button class="btn-mini orbit-btn" data-ask-lucid data-tip="Ask Lucid (Ctrl+Shift+L)|Ask about anything on this map. He can read what is on your screen, every agent and the orbit goal, and he opens on top of this view.">${icon("spark", 13)} Ask Lucid</button>
      <button class="btn-mini orbit-btn" data-orbit-viz data-tip="Visualize|This same hub and its agents in 2D or 3D, with their subagents and estimated tokens flowing between them. Close it to come back to this map.">${icon("visualize", 13)} Visualize</button>
      <button class="btn-mini orbit-btn" data-orbit-grid data-tip="Grid view|The classic fleet dashboard: streaming mini agent windows with their own composers, queues and transcripts.">${icon("layout", 13)} Grid</button>
      <button class="btn-mini orbit-btn orbit-pin" data-orbit-pin data-tip="Default view|Make ORBIT what the Fleet button opens instead of the grid. The grid header has the same pin to switch back."></button>
      <button class="btn-mini orbit-btn orbit-x" data-orbit-close data-tip="Close (Esc)|The agents keep running; this view is a map, not a lifecycle owner.">${icon("close", 13)}</button>
    </header>
    <div class="orbit-stage" data-orbit-stage>
      <div class="orbit-hub" data-orbit-hub role="button" tabindex="0">
        <span class="orbit-hub-ping" aria-hidden="true"></span><span class="orbit-hub-ping p2" aria-hidden="true"></span>
        <span class="orbit-hub-goal" aria-hidden="true"></span>
        <div class="orbit-hub-core">
          <span class="orbit-hub-mark">${piMark}</span>
          <b>Main</b>
          <span class="orbit-hub-sess" data-orbit-hub-sess></span>
          <span class="orbit-hub-model" data-orbit-hub-model></span>
          <span class="repo-chip orbit-hub-repo" data-orbit-hub-repo hidden></span>
          <span class="orbit-hub-here" data-orbit-hub-here></span>
        </div>
      </div>
      <div class="orbit-empty" data-orbit-empty hidden>
        <p data-orbit-empty-msg>No agents yet. The hub is all alone out here.</p>
        <button class="btn-mini orbit-btn" data-orbit-spawn>${icon("plus", 13)} Start your first agent</button>
        <button class="btn-mini orbit-btn orbit-hubpick" data-orbit-hubs hidden>${icon("share", 13)}<span class="orbit-hubpick-l" data-orbit-hubl>Hubs</span><b class="orbit-ghost-n" data-orbit-hubsn hidden></b>${icon("chevron", 10)}</button>
        <button class="btn-mini orbit-btn" data-orbit-recover hidden>${icon("restore", 13)} Recover a past agent <b class="orbit-ghost-n" data-orbit-ghostn></b></button>
      </div>
      <aside class="orbit-panel" data-orbit-panel hidden><div class="orbit-panel-body" data-orbit-panel-body></div></aside>
    </div>
  </div>`);
  v.addEventListener("click", onViewClick);
  // P-FLEET.L18: typing a remote (or changing the destination) re-derives the provider, the clone
  // path, and whether a token is even relevant - the grid form's own live-hint rule.
  v.addEventListener("input", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.matches?.("[data-spawnp-repo], [data-spawnp-cwd]")) paintOrbitRepoHint();
    // P-FLEET.L21: a token binds to the https host in the address field as it is typed or pasted.
    if (t instanceof HTMLInputElement && t.matches("[data-spawnp-pat]")) {
      const addr = ($("[data-spawnp-repo]", v) as HTMLInputElement | null)?.value ?? "";
      const was = readTokenState(t).host;
      const s = onTokenTyped(readTokenState(t), t.value, addr);
      const off = s.token !== t.value && was; // the address moved without an input event: the token starts over
      writeTokenState(t, s);
      showOrbitPatNote(off ? cleared(off) : "");
    }
  });
  ($("[data-orbit-hub]", v) as HTMLElement).addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") { e.preventDefault(); goHome(); }
  });
  canvas = mountOrbitCanvas($("[data-orbit-stage]", v) as HTMLElement, mode);
  return v;
}

function onViewClick(ev: Event): void {
  const t = ev.target as HTMLElement;
  if (t.closest("[data-orbit-close]")) { closeFleetOrbit(); return; }
  if (t.closest("[data-orbit-mode]")) {
    // An explicit choice, persisted: the probe proposes, the user disposes - in BOTH directions.
    writeModeStore({ user: mode === "motion" ? "static" : "motion" });
    applyMode(resolveMode());
    return;
  }
  if (t.closest("[data-orbit-pin]")) { setFleetHome("orbit"); return; }
  if (t.closest("[data-orbit-recover]")) { togglePanel("ghosts"); return; }
  if (t.closest("[data-orbit-hubs]")) { togglePanel("hubs"); return; }
  if (t.closest("[data-orbit-deploy]")) { togglePanel("deploy"); return; } // ADR-0508
  // The on-orbit panel spawns (folder or repo clone + vault PAT, P-FLEET.L18), so creating a spoke never
  // leaves the screen; the grid stays one click away as the workbench.
  if (t.closest("[data-orbit-grid]")) { closeFleetOrbit(); deps?.openGrid(); return; }
  // P-VIZ.1 (ADR-0622): swap to the 3D view of the same fleet; closing it brings this map back.
  if (t.closest("[data-orbit-viz]")) { closeFleetOrbit(); openViz({ onClose: openFleetOrbit }); return; }
  if (t.closest("[data-orbit-goal]")) { togglePanel("goal"); return; }
  if (t.closest("[data-orbit-spawn]")) { togglePanel("spawn"); return; }
  if (t.closest("[data-orbit-panel]")) { onPanelClick(t); return; }
  if (t.closest("[data-orbit-hub]")) { goHome(); return; }
  if (t.closest(".orbit-approve button") && askPress.clickHeld()) return; // one press, one answer
  const askId = (t.closest(".orbit-approve") as HTMLElement | null)?.dataset.askId ?? "";
  const approveSession = t.closest("[data-orbit-allow-session]") as HTMLElement | null;
  if (approveSession) { void answer(approveSession.dataset.orbitAllowSession!, askId, true, "session"); return; }
  const approve = t.closest("[data-orbit-allow]") as HTMLElement | null;
  if (approve) { void answer(approve.dataset.orbitAllow!, askId, true, "once"); return; }
  const deny = t.closest("[data-orbit-deny]") as HTMLElement | null;
  if (deny) { void answer(deny.dataset.orbitDeny!, askId, false); return; }
  const respawn = t.closest("[data-orbit-respawn]") as HTMLElement | null;
  if (respawn) { void deps?.fleetRespawn(respawn.dataset.orbitRespawn!); window.setTimeout(() => void refresh(false), 400); return; }
  // P-PREVIEW-CURTAIN.1 (ADR-0621): the ready preview chip opens the lane's preview, never a takeover. The orbit
  // covers the panel, so it closes once the swing has its origin.
  // P-PREVIEW.CHIPX1: the chip's x, checked before the card so it is never a takeover click.
  const chipX = t.closest("[data-pchip-close]") as HTMLElement | null;
  if (chipX) {
    const laneId = chipX.closest<HTMLElement>(".orbit-node")?.dataset.laneId;
    if (laneId) deps?.dismissLanePreview?.(laneId);
    return;
  }
  const preview = t.closest("[data-orbit-preview]") as HTMLElement | null;
  if (preview) {
    if (preview.dataset.phase === "ready" && deps?.openLanePreview) { deps.openLanePreview(preview.dataset.orbitPreview!, preview); closeFleetOrbit(); }
    return;
  }
  // P-FLEET.L20: the node's own close. Checked BEFORE the card, or the X would also be a takeover click.
  const close = t.closest("[data-orbit-stop]") as HTMLElement | null;
  if (close) { void closeSpoke(close.dataset.orbitStop!, close.dataset.act === "dismiss" ? "dismiss" : "stop"); return; }
  // P-IDE-SPOKES.1: a remote spoke opens its panel; it is another machine, never promoted into the composer.
  const remoteCard = t.closest("[data-remote-node]") as HTMLElement | null;
  if (remoteCard?.dataset.remoteNode) { openRemote(remoteCard.dataset.remoteNode); return; }
  const card = t.closest(".orbit-node") as HTMLElement | null;
  if (card?.dataset.laneId) { takeover(card.dataset.laneId); return; }
}

/** P-FLEET.L20: close a spoke from wherever it is shown (its orbit node, the takeover banner). The step is
 *  spokeClose's two-step: STOP a live spoke, DISMISS a stopped one. Dismissing a spoke the composer drives
 *  detaches the composer FIRST (fleet_grid's dismissLane lesson: the engine demotes server-side, but the
 *  composer's target lives in app.ts and would keep pointing at a lane id that no longer resolves). A
 *  refusal (a turn started between the click and the call) is returned so the caller can show it. */
async function closeSpoke(laneId: string, act: SpokeClose["act"]): Promise<{ ok: boolean; reason?: string }> {
  if (!deps) return { ok: false, reason: "The fleet is not ready." };
  const target = deps.getTarget();
  const driving = isLaneTarget(target) && target.laneId === laneId;
  let out: { ok: boolean; reason?: string };
  if (act === "dismiss") {
    if (driving) deps.demoteLane();
    out = (await deps.fleetRemove(laneId).catch(() => null)) ?? { ok: false, reason: "The engine did not answer." };
  } else {
    out = (await deps.fleetStop(laneId).catch(() => null)) ?? { ok: false, reason: "The engine did not answer." };
  }
  // A refusal lands on the node's glance line (the next poll repaints it); the banner's caller shows its own.
  if (!out.ok) { const card = nodes.get(laneId)?.card; if (card) setText(card, ".orbit-glance", out.reason ?? "could not close this agent"); }
  void refresh(false); // the authority: a dismissed node falls back into the hub, a refused one stays
  void bannerRefresh();
  return out;
}

/** Hub click: come home. Attached to a spoke -> release the composer; already on Main -> just land. */
function goHome(): void {
  const target = deps?.getTarget();
  if (target && isLaneTarget(target)) deps?.demoteLane();
  closeFleetOrbit();
}

/** Spoke click: the takeover. Attach the main composer to this lane and leave the map - the banner at
 *  the top of the screen (renderSpokeBanner) now names where you are. Re-clicking the spoke you are
 *  already driving just returns you to the composer. */
function takeover(laneId: string): void {
  const target = deps?.getTarget();
  if (!(target && isLaneTarget(target) && target.laneId === laneId)) deps?.promoteLane(laneId);
  closeFleetOrbit();
}

/** The request that took the place of the one just answered here: the card showing it says so (ASK_CHANGED). */
let changedAsk = "";

/** P-FLEET.L19: every surface offers the grid's scope choice. "session" also allows every same-kind ask
 *  for the rest of the lane's session; the engine ignores scope on a deny (fail-closed). */
async function answer(laneId: string, askId: string, allow: boolean, scope: ApprovalScope = "once"): Promise<void> {
  const r = await deps?.fleetAnswer(laneId, askId, allow, scope);
  // changed: the request is still open (the engine may give the same one back), so the composer's box shows it again
  if (r?.changed) { changedAsk = r.pendingApproval?.id ?? ""; answeredAsk = null; askPress.changed(); }
  void refresh(false);
  void bannerRefresh(); // the composer's ask dock and the banner chip settle now, not at the next poll
}

// ------------------------------------------------------------------------------------------ reconcile

async function refresh(first: boolean): Promise<void> {
  if (!deps || !view || view.hidden) return;
  void refreshGoal(deps).then(paintGoal); // P-AOS.1: its own request, so a slow status never delays the beat
  const s = await deps.fleetStatus();
  if (!s || !view || view.hidden) return;
  lastStatus = s;
  // P-SWITCH.3 (ADR-0410): this orbit is the CURRENT session's hub. Spokes born under another session
  // stay off the ring (and out of the census) and are reachable through the Hubs panel; the ghost census
  // below still counts them as live, so none of them is ever offered as a ghost to recover.
  const mine = hubLanes(s.lanes, s.hub);
  lastMine = mine;
  hubList = hubEntries(s.lanes, s.hub);
  paintHead({ ...s, lanes: mine });
  reconcile(mine, first);
  layoutStage(mine);
  paintHub();
  paintHubsBadge();
  // P-IDE-SPOKES.1 (ADR-0506): remote spokes join the ring when the hub plugin answers; its own request, so a
  // slow plugin never holds the local ring back.
  void refreshRemote().then(() => paintRemoteAll(first));
  // Ghosts read the durable ledger, which only changes when a lane runs or dies - the open-time fetch
  // plus every census change keeps the Recover badge honest without hammering the ledger per poll.
  if (first || censusSig(s.lanes) !== ghostCensus) { ghostCensus = censusSig(s.lanes); void refreshGhosts(); }
}

/** The live identities that suppress ghosts; a spawn/stop/remove changes it, a status flip does not. */
let ghostCensus = "";
const censusSig = (lanes: LaneView[]): string => lanes.map((l) => ghostKey(l.name, l.cwd)).sort().join("\u0001");

function paintHead(s: FleetStatusView): void {
  const census = $("[data-orbit-census]", view!) as HTMLElement;
  // P-STUCK-SHOW.1 (ADR-0519): the shared order and the display status, so a likely-stuck spoke is its own red count.
  const html = LANE_STATUS_ORDER
    .map((st) => ({ st, of: s.lanes.filter((l) => displayStatus(l) === st) }))
    .filter((r) => r.of.length > 0)
    .map((r) => `<span class="fleet-pip lane-${r.st}" data-tip="${esc(LANE_STATUS_WORDS[r.st] ?? r.st)}|${r.of.map((l) => esc(l.name)).join(", ")}"><i></i><b>${r.of.length}</b></span>`)
    .join("");
  const next = html || `<span class="orbit-census-zero">quiet skies</span>`;
  if (census.innerHTML !== next) census.innerHTML = next;
  const hud = $("[data-orbit-hud]", view!) as HTMLElement;
  const pct = (v: number | null): string => (v == null ? "--%" : `${Math.round(v)}%`);
  const hot = s.resources.cpuHotMs > 0 || s.resources.memHotMs > 0;
  const hudNext = `cpu ${pct(s.resources.cpuPct)} \u00b7 mem ${pct(s.resources.memPct)}`;
  if (hud.textContent !== hudNext) hud.textContent = hudNext;
  hud.classList.toggle("hot", hot);
}

// ------------------------------------------------------------ P-AOS.1 (ADR-0452): the fleet goal
//
// The model and the panel live in orbit_goal.ts; this section only places them: the header button, the
// hub ring, the stalled marks on spokes, and the side panel.

let beatTimer: number | null = null;
/** Spokes the heartbeat reaped as stalled, read by paintNode. */
let stalled = new Set<string>();
/** What the open goal panel last painted; an unchanged poll leaves the panel (and its focus) alone. */
let goalSig = "";

function paintGoal(): void {
  if (!view) return;
  stalled = stalledLanes();
  for (const [id, entry] of nodes) entry.card.classList.toggle("aos-stalled", stalled.has(id));
  paintBeat();
  if (openedPanel === "goal") paintGoalPanel();
}

/** Every second: the header dot and the hub ring follow the heartbeat's age; the panel's beat line too. */
function paintBeat(): void {
  if (!view) return;
  const now = Date.now();
  const btn = $("[data-orbit-goal]", view) as HTMLElement | null;
  if (btn) {
    const html = goalButtonHtml(now);
    if (btn.innerHTML !== html) btn.innerHTML = html;
    const tip = goalButtonTip(now);
    if (btn.dataset.tip !== tip) btn.dataset.tip = tip;
  }
  const hub = $("[data-orbit-hub]", view) as HTMLElement | null;
  if (hub) paintHubGoal(hub, now);
  const line = $("[data-goal-beat]", view) as HTMLElement | null;
  if (line) { const t = beatLine(now); if (line.textContent !== t) line.textContent = t; }
}

function paintGoalPanel(): void {
  if (openedPanel !== "goal" || !view) return;
  const box = $("[data-orbit-panel-body]", view) as HTMLElement | null;
  if (!box) return;
  const s = goalSnapshot();
  const g = s?.goal;
  const close = `<button class="orbit-ghost-x" data-orbit-panel-close>${icon("close", 12)}</button>`;
  // No goal: the set form, painted once per opening, so a poll never wipes what the user is typing (and
  // a "reading" line until the engine first answers).
  if (!g || !s) {
    const want = s ? "form" : "loading";
    if (goalSig === want) return;
    goalSig = want;
    box.dataset.goalId = "";
    box.innerHTML = goalPanelHtml(Date.now(), close);
    (box.querySelector("[data-goal-title]") as HTMLInputElement | null)?.focus();
    return;
  }
  // P-AOS.2: the goal and its board repaint on change; the add-task form keeps its own host, painted
  // once per goal, so the same rule holds for a task being typed while the board moves.
  let main = box.querySelector("[data-goal-main]") as HTMLElement | null;
  if (!main || box.dataset.goalId !== `${g.id}:${g.status}`) {
    box.dataset.goalId = `${g.id}:${g.status}`;
    box.innerHTML = `<div class="orbit-goal-main" data-goal-main></div><div data-task-form-host>${taskFormHtml()}</div>`;
    main = box.querySelector("[data-goal-main]") as HTMLElement;
    goalSig = "";
  }
  const sig = JSON.stringify([g.updatedAt, g.status, g.blockedReason, s.heartbeat.status, s.spentUsd.toFixed(2), Math.floor(s.elapsedS / 60), s.agents.map((a) => `${a.laneId}:${a.status}`)]);
  if (sig === goalSig) return;
  goalSig = sig;
  main.innerHTML = goalPanelHtml(Date.now(), close);
}

/** P-REPO.1: when the hub last asked for Main's repo. */
let hubRepoAt = 0;
function paintHub(): void {
  const model = $("[data-orbit-hub-model]", view!) as HTMLElement;
  const next = deps?.getMasterModel() || "";
  if (model.textContent !== next) model.textContent = next;
  // P-SWITCH.3: which session this hub IS, so two hubs are never told apart by their model alone.
  const sess = $("[data-orbit-hub-sess]", view!) as HTMLElement;
  const hub = lastStatus?.hub ?? null;
  const title = hub ? hubTitle(hub) : "new session";
  if (sess.textContent !== title) { sess.textContent = title; setTip(sess, hub ?? ""); }
  const here = $("[data-orbit-hub-here]", view!) as HTMLElement;
  const target = deps?.getTarget();
  const onLane = !!target && isLaneTarget(target);
  const t = onLane ? "click to return" : "you are here";
  if (here.textContent !== t) here.textContent = t;
  $("[data-orbit-hub]", view!)?.classList.toggle("here", !onLane);
  // P-REPO.1 (ADR-0406): the hub names Main's repo like every spoke names its own. Re-read at most every
  // 10 s (the engine caches git for 15 s anyway); the orbit polls every 2.5 s.
  // A freshly built view has an empty (hidden) node, so it asks at once.
  const hubRepo = $("[data-orbit-hub-repo]", view!) as HTMLElement;
  if (deps && (hubRepo.hidden || Date.now() - hubRepoAt > 10_000)) {
    hubRepoAt = Date.now();
    void deps.repoContext().then((ctx) => { if (ctx && hubRepo.isConnected) paintRepoChip(hubRepo, ctx, "compact"); });
  }
}

/** Census reconcile: create cards for new lanes (they fly OUT of the hub), update the rest in place,
 *  and let removed lanes fall back INTO the hub before their nodes drop. */
function reconcile(lanes: LaneView[], first: boolean): void {
  const stage = $("[data-orbit-stage]", view!) as HTMLElement;
  const seen = new Set<string>();
  lanes.forEach((lane, i) => {
    seen.add(lane.id);
    let entry = nodes.get(lane.id);
    if (!entry) {
      const card = buildNode(lane);
      stage.appendChild(card);
      entry = { card };
      nodes.set(lane.id, entry);
      // Born at the hub, flown to the slot: the var flip happens in layoutStage after this frame.
      entry.card.style.setProperty("--tx", "0px");
      entry.card.style.setProperty("--ty", "0px");
      entry.card.style.transitionDelay = first ? `${Math.min(i * 60, 600)}ms` : "0ms";
      entry.card.classList.add("orbit-enter");
      requestAnimationFrame(() => entry!.card.classList.remove("orbit-enter"));
    }
    paintNode(entry.card, lane);

  });
  for (const [id, entry] of nodes) {
    if (seen.has(id)) continue;
    nodes.delete(id);
    entry.card.classList.add("orbit-exit");
    entry.card.style.setProperty("--tx", "0px");
    entry.card.style.setProperty("--ty", "0px");
    window.setTimeout(() => entry.card.remove(), EXIT_MS);
  }
  ($("[data-orbit-empty]", view!) as HTMLElement).hidden = lanes.length + orbitRemoteList().length > 0;
}

function buildNode(lane: LaneView): HTMLElement {
  const card = el(`<div class="orbit-node" data-lane-id="${esc(lane.id)}" role="button" tabindex="0" style="--fd:${(Math.abs(hash(lane.id)) % 40) / 10}s;--fdur:${5 + (Math.abs(hash(lane.id)) % 3)}s">
    <div class="orbit-node-float">
      <div class="orbit-node-card">
        <div class="orbit-node-head"><i class="orbit-led"></i><b class="orbit-name"></b><span class="orbit-incomposer" hidden>${icon("arrowRight", 11)} composer</span><button class="orbit-node-x" data-orbit-stop="${esc(lane.id)}">${icon("close", 11)}</button></div>
        ${laneChipHostHtml("spoke", `data-orbit-preview="${esc(lane.id)}"`)}
        <div class="orbit-glance"></div>
        <div class="repo-chip orbit-repo" hidden></div>
        <div class="orbit-meta"><span class="spoke-repo-tag orbit-repo-tag"></span><span class="orbit-model"></span></div>
        <div class="orbit-approve" hidden>
          <span class="orbit-approve-sum"></span>
          <span class="orbit-approve-note" role="status" hidden>${ASK_CHANGED}</span>
          <span class="orbit-approve-btns">
            <button class="btn-mini orbit-allow" data-orbit-allow="${esc(lane.id)}" data-tip="Allow once|Approve only this ask. The next one asks again.">${icon("check", 12)} Once</button>
            <button class="btn-mini orbit-allow" data-orbit-allow-session="${esc(lane.id)}" data-tip="Allow for session|Approve this ask and every same-kind ask for the rest of this agent's session.">${icon("check", 12)} Session</button>
            <button class="btn-mini orbit-deny" data-orbit-deny="${esc(lane.id)}">${icon("close", 12)} Deny</button>
          </span>
        </div>
        <div class="orbit-revive" hidden><button class="btn-mini" data-orbit-respawn="${esc(lane.id)}">${icon("refresh", 12)} Respawn</button></div>
        <div class="orbit-cta">${icon("arrowRight", 12)} open in composer</div>
      </div>
    </div>
  </div>`);
  // role=button semantics for the CARD itself: Enter and Space open it. Keys aimed at the nested native
  // buttons (Allow, Deny, Respawn) bubble through here and must be left to activate those buttons.
  card.addEventListener("keydown", (e) => {
    if (e.target !== card || (e.key !== "Enter" && e.key !== " ")) return;
    e.preventDefault();
    takeover(lane.id);
  });
  return card;
}

/** Repaint a card in place. Text writes are guarded so an unchanged poll costs nothing and never
 *  restarts a running glow animation. */
function paintNode(card: HTMLElement, lane: LaneView): void {
  // P-STUCK-SHOW.1 (ADR-0519): a likely-stuck call turns the spoke red; a call flat for half the threshold, amber.
  const shown = displayStatus(lane);
  const doubt = shown === "likely-stuck" || (lane.status === "working" && lane.progress?.liveness.flatMs !== undefined);
  const cls = `orbit-node lane-${shown}${doubt && shown === "working" ? " flat" : ""}${lane.promoted ? " promoted" : ""}${stalled.has(lane.id) ? " aos-stalled" : ""}`;
  const keep = card.classList.contains("orbit-enter") ? " orbit-enter" : "";
  if (card.getAttribute("class") !== cls + keep) card.setAttribute("class", cls + keep);
  setText(card, ".orbit-name", lane.name);
  setTip(card, lane.name, `${lane.cwd}\n${lane.model}${doubt && lane.progress ? `\n\n${lane.progress.liveness.label}\n${lane.progress.liveness.detail}` : ""}`);
  setText(card, ".orbit-glance", spokeGlance(lane, statusEta())); // P-PROGRESS.3: the percent is opt-in
  setText(card, ".orbit-model", lane.model);
  // P-HUB-PICK.1 (ADR-0516): every spoke names its codebase (hosted repo, git folder, or plain folder) in
  // that codebase's color, so spokes on different repos never read alike.
  const sr = spokeRepo(lane);
  setText(card, ".orbit-repo-tag", sr.name);
  if (card.style.getPropertyValue("--repo-hue") !== String(sr.hue)) card.style.setProperty("--repo-hue", String(sr.hue));
  // P-REPO.1 (ADR-0406): which repo this spoke works in and where it pushes; hidden until probed.
  const repo = card.querySelector(".orbit-repo") as HTMLElement;
  // The card title is the spoke name (usually the folder), so the row leads with where commits go; a
  // spoke whose repo differs from its name gets the repo named too.
  if (lane.repo) paintRepoChip(repo, lane.repo, lane.repo.repo && lane.repo.repo.name.toLowerCase() !== lane.name.toLowerCase() ? "full" : "push");
  else repo.hidden = true;
  (card.querySelector(".orbit-incomposer") as HTMLElement).hidden = !lane.promoted;
  const ap = card.querySelector(".orbit-approve") as HTMLElement;
  ap.hidden = !lane.pendingApproval;
  ap.dataset.askId = lane.pendingApproval?.id ?? "";
  if (lane.pendingApproval) setText(card, ".orbit-approve-sum", lane.pendingApproval.summary);
  (card.querySelector(".orbit-approve-note") as HTMLElement).hidden = !changedAsk || lane.pendingApproval?.id !== changedAsk;
  (card.querySelector(".orbit-revive") as HTMLElement).hidden = !(lane.status === "error" || lane.status === "stopped");
  // P-FLEET.L20: the X RELABELS with the state (stop, then dismiss), so the same glyph never does two
  // different things silently. The act rides on the button, so the click needs no status lookup.
  const x = card.querySelector("[data-orbit-stop]") as HTMLElement;
  const step = spokeClose(lane.status);
  if (x.dataset.act !== step.act) { x.dataset.act = step.act; x.setAttribute("aria-label", step.label); x.dataset.tip = step.tip; }
  paintSpokeMini(card, lane.id); // P-PREVIEW-CURTAIN.1
}

// P-PREVIEW-CURTAIN.1 (ADR-0621): the spoke's preview chip, the same one the fleet card carries. app.ts owns the
// verdict; a blank or failed page leaves no entry, so the spoke shows nothing. P-PREVIEW.CHIP1: the composer's own
// chip (preview_chip.ts), floating over the card's upper-right corner instead of crowding its header row.
const spokePreviews = new Map<string, ChipState>();
export function paintSpokePreview(laneId: string, v: ChipState | null): void {
  if (v) spokePreviews.set(laneId, v); else spokePreviews.delete(laneId);
  const card = nodes.get(laneId)?.card;
  if (card) paintSpokeMini(card, laneId);
}
function paintSpokeMini(card: HTMLElement, laneId: string): void {
  const btn = card.querySelector("[data-orbit-preview]") as HTMLElement | null; if (!btn) return;
  paintPreviewChip(btn, deps?.openLanePreview ? spokePreviews.get(laneId) ?? null : null);
}

function setText(root: HTMLElement, sel: string, text: string): void {
  const n = root.querySelector(sel) as HTMLElement | null;
  if (n && n.textContent !== text) n.textContent = text;
}

/** Deterministic tiny hash: seeds each spoke's idle-float phase so the constellation drifts out of
 *  sync (uniform bobbing reads as a glitch, not weather). */
function hash(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0;
  return h;
}

/** Px the ring gives up at its top (and, to stay centered, its bottom) for a spoke's floating preview chip and x. */
const SPOKE_CHIP_ROOM = 14;

/** Position every card from the pure layout and hand the spokes and rings to the canvas. Cards transition
 *  on --tx/--ty; lines land at once, which is invisible in practice because the poll repositions both together. */
function layoutStage(lanes: LaneView[]): void {
  if (!view || view.hidden) return;
  const stage = $("[data-orbit-stage]", view) as HTMLElement;
  const w = stage.clientWidth, h = stage.clientHeight;
  if (w === 0 || h === 0) return;
  // P-PREVIEW.CHIPX1: a spoke's preview chip floats above its card (and its red x above the chip), so the ring is a
  // little flatter: the top spoke's chip and x stay clear of the orbit header (they sat under it at 12 o'clock).
  const slots = orbitSlots(lanes.length + orbitRemoteList().length, w, h - 2 * SPOKE_CHIP_ROOM); // P-IDE-SPOKES.1: remote spokes share the ring; P-RS-VIEW.1: only those holding a task
  // Decorative ring ellipses for each occupied ring, dash-drifting slowly (pure ornament, one per ring).
  // One sample slot per occupied ring carries that ring's radii (orbit_layout.ts ringRx/ringRy), so the canvas
  // draws each ring exactly on its spokes, and a stage resize re-sizes it on the next pass.
  const rings: OrbitRing[] = [...new Map(slots.map((s) => [s.ring, s] as const)).values()].map((s) => ({ rx: s.ringRx, ry: s.ringRy }));
  const spokes: OrbitSpoke[] = [];
  lanes.forEach((lane, i) => {
    const entry = nodes.get(lane.id);
    const slot = slots[i];
    if (!entry || !slot) return;
    entry.card.style.setProperty("--tx", `${Math.round(slot.x)}px`);
    entry.card.style.setProperty("--ty", `${Math.round(slot.y)}px`);
    // P-STUCK-SHOW.1: a likely-stuck spoke's line is red
    spokes.push({ x: slot.x, y: slot.y, status: displayStatus(lane) === "likely-stuck" ? "likely-stuck" : lane.status, promoted: lane.promoted });
  });
  spokes.push(...layoutRemote(slots.slice(lanes.length)));
  canvas?.setScene({ spokes, rings });
}

// ------------------------------------------------------------------------- the spoke takeover banner
//
// P-FLEET.L17: while the main composer drives a spoke, the TOP of the screen says so, loudly enough
// that "which agent gets my next Enter" is never a memory test. The banner complements the composer's
// own P-FLEET.L8 chip (that one sits AT the prompt; this one is visible even scrolled into a long
// transcript) and carries the switch menu.

let banner: HTMLElement | null = null;
let menuPop: { close: () => void } | null = null;
let vitalsPop: { node: HTMLElement; close: () => void; reposition: () => void } | null = null;
let bannerTimer: number | null = null;
/** The banner's freshest LaneView for the attached lane, from its own 2.5s poll. Only ever the lane
 *  the banner NAMES (bannerLaneId): the vitals Allow/Deny answer this lane. */
let bannerLane: LaneView | null = null;
/** The lane the banner names, and a generation bumped whenever that changes or the banner goes away. A
 *  poll captures the generation before its await and drops its answer if it moved: a poll started for
 *  spoke A must never become bannerLane while the banner names spoke B. */
let bannerLaneId: string | null = null;
let bannerGen = 0;

let bannerDockWatch: MutationObserver | null = null;
/** The banner repo chip's details card: anchored to the chip, so it closes whenever the banner moves. */
let repoPop: { close: () => void } | null = null;
/** Measures the CUI notice over the chat column: its text wraps at narrow widths, so the floating banner's
 *  offset comes from its real height (`--cui-h` on main.center), never a one-line constant. */
let cuiWatch: ResizeObserver | null = null;
function watchCuiBanner(): void {
  const cui = document.querySelector<HTMLElement>("#cuiBanner");
  const col = cui?.parentElement;
  if (!cui || !col || typeof ResizeObserver === "undefined") return;
  const sync = (): void => { col.style.setProperty("--cui-h", `${cui.offsetHeight}px`); };
  cuiWatch = new ResizeObserver(sync);
  cuiWatch.observe(cui);
  sync();
}
/** The full-screen views whose own header owns the top strip. Each header is an `.orbit-head` with an
 *  `.orbit-headgap` spacer. */
const DOCK_VIEWS = "#orbitView, .viz-view";

/** Where the banner lives. A full-screen view open on top: inside that view's header, before its spacer, so
 *  the header wraps around it instead of the banner floating over its buttons. Otherwise: floating at the top
 *  of the chat column (`main.center`), so a side panel or the right rail beside the chat is never under it.
 *  Moving the node keeps its listeners; an open vitals card follows it. */
function placeBanner(): void {
  if (!banner) return;
  let top: HTMLElement | null = null;
  let topZ = -Infinity;
  for (const v of document.querySelectorAll<HTMLElement>(DOCK_VIEWS)) {
    if (v.hidden) continue;
    const z = Number(getComputedStyle(v).zIndex) || 0;
    if (z >= topZ) { top = v; topZ = z; } // equal z: the later one in the document paints on top
  }
  const head = top?.querySelector<HTMLElement>(":scope > .orbit-head") ?? null;
  const host = head ?? document.querySelector<HTMLElement>("main.center") ?? document.body;
  const before = head?.querySelector(":scope > .orbit-headgap") ?? null;
  if (banner.parentElement !== host || (before !== null && banner.nextElementSibling !== before)) {
    host.insertBefore(banner, before);
    menuPop?.close(); menuPop = null; // opened for the view that just went away; it would hang where the banner was
    repoPop?.close(); repoPop = null; // same for the repo details card: its anchor just moved
  }
  banner.classList.toggle("docked", head !== null);
  vitalsPop?.reposition();
}

/** Called by app.ts renderComposerTarget on every attach/detach. Master target = no banner. */
export function renderSpokeBanner(target: ComposerTarget): void {
  if (!isLaneTarget(target)) {
    menuPop?.close(); menuPop = null;
    vitalsPop?.close(); vitalsPop = null;
    repoPop?.close(); repoPop = null;
    if (bannerTimer != null) { window.clearInterval(bannerTimer); bannerTimer = null; }
    bannerDockWatch?.disconnect(); bannerDockWatch = null;
    cuiWatch?.disconnect(); cuiWatch = null;
    bannerGen++; bannerLaneId = null; bannerLane = null;
    paintAskDock(null, "", undefined); // the ask stays on the spoke's orbit/grid card; the composer left it
    if (banner) { banner.classList.remove("show"); const b = banner; banner = null; window.setTimeout(() => b.remove(), 260); }
    return;
  }
  if (!banner) {
    banner = el(`<div id="spokeBanner" class="spoke-banner" role="status">
      <span class="spoke-beacon" aria-hidden="true"></span>
      <span class="spoke-kicker">on agent</span>
      <b class="spoke-name"></b>
      <button class="repo-chip spoke-repo" type="button" hidden aria-label="This agent's repository and push target"></button>
      <span class="spoke-vitals">
        <button class="spoke-chip spoke-chip-mem" data-tip="Agent memory|THIS agent's own measured context fill and session cost - never the master's. Click for the full vitals.">${icon("brain", 12)}<b class="spoke-ctx">ctx --</b></button>
        <button class="spoke-chip spoke-chip-sec" data-tip="Agent security|Approval mode, pending asks and session-allowed tools for THIS agent. Click for the full vitals.">${icon("shield", 12)}<b class="spoke-sec">\u2026</b></button>
      </span>
      <button class="spoke-menu-btn" data-tip="Switch|Back to Main, the whole fleet in orbit, or any other agent by name. Keyboard: Ctrl+Alt+Left/Right cycles agents, Ctrl+Alt+Up returns to Main, Ctrl+Alt+Down opens the orbit.">${icon("share", 13)} Switch ${icon("chevronDown", 11)}</button>
      <button class="spoke-close-btn" data-spoke-close aria-label="Close this agent" data-tip="Close agent|Stop this agent and return the composer to Main. Its card stays in the orbit and the grid, readable, with Respawn; a second close there dismisses it. Just leaving? Switch, or Ctrl+Alt+Up.">${icon("close", 13)}</button>
    </div>`);
    ($(".spoke-menu-btn", banner) as HTMLElement).addEventListener("click", () => void openSwitchMenu());
    ($(".spoke-close-btn", banner) as HTMLElement).addEventListener("click", () => void closeFromBanner());
    for (const chip of banner.querySelectorAll(".spoke-chip")) chip.addEventListener("click", () => void openVitals());
    const repoBtn = $(".spoke-repo", banner) as HTMLElement;
    repoBtn.addEventListener("click", () => {
      if (repoPop) { repoPop.close(); repoPop = null; return; }
      if (bannerLane?.repo) repoPop = openRepoDetails(repoBtn, bannerLane.repo, `agent ${bannerLane.name}`, (u) => deps?.openUrl(u), () => { repoPop = null; });
    });
    banner.classList.toggle("static", resolveMode() === "static"); // Lite reaches the banner's ornaments too
    placeBanner();
    // The Orbit, Visualize and the Knowledge World each open and close in their own module; watching their
    // `hidden` flips here keeps the banner in the right place without every view calling back into this one.
    bannerDockWatch = new MutationObserver((recs) => {
      if (recs.some((r) => (r.target as Element).matches(DOCK_VIEWS))) placeBanner();
    });
    bannerDockWatch.observe(document.body, { subtree: true, attributes: true, attributeFilter: ["hidden"] });
    watchCuiBanner();
    requestAnimationFrame(() => banner?.classList.add("show"));
  }
  const switched = target.laneId !== bannerLaneId;
  if (switched) {
    // A different spoke: nothing it reported yet is on screen. Every poll in flight belongs to the old
    // one (the generation drops it), the old spoke's ask and menu leave with it, and the chips and the
    // vitals read "not reported" until this spoke's own poll lands - immediately, below.
    bannerGen++;
    bannerLaneId = target.laneId;
    bannerLane = null;
    menuPop?.close(); menuPop = null;
    repoPop?.close(); repoPop = null; // the old spoke's repo card
    if (askDock && askDock.dataset.laneId !== target.laneId) paintAskDock(null, "", undefined);
    ($(".spoke-repo", banner) as HTMLElement).hidden = true; // the old spoke's repo never shows under the new name
    paintVitalChips();
    if (vitalsPop) { paintVitals(vitalsPop.node); vitalsPop.reposition(); }
  }
  const name = $(".spoke-name", banner) as HTMLElement;
  if (name.textContent !== target.name) name.textContent = target.name;
  setTip(banner, target.name, `${target.cwd}\n${target.model}`);
  // The banner runs its OWN status poll (grid cadence) so the security chip reacts to an approval ask
  // even when neither the orbit nor the grid is open.
  if (bannerTimer == null) bannerTimer = window.setInterval(() => void bannerRefresh(), POLL_MS);
  if (switched) void bannerRefresh();
}

/** P-FLEET.L20: the banner's X. Closing the spoke you are driving means you are done with it here: the
 *  spoke takes spokeClose's step (stop; dismiss if it was already stopped) and the composer returns to Main.
 *  A refusal keeps the composer where it is and says why, so a click never fails silently. */
async function closeFromBanner(): Promise<void> {
  if (!deps || bannerLaneId === null) return;
  const laneId = bannerLaneId;
  const before = deps.getTarget();
  const name = isLaneTarget(before) ? before.name : "this agent";
  const r = await closeSpoke(laneId, spokeClose(bannerLane?.status ?? "working").act);
  if (!r.ok) { showToast({ tone: "warn", title: `Couldn't close ${name}`, desc: r.reason ?? "The engine refused.", actions: [{ label: "OK" }], timeout: 9000 }); return; }
  const after = deps.getTarget();
  if (isLaneTarget(after) && after.laneId === laneId) deps.demoteLane(); // a dismiss already detached
}

async function bannerRefresh(): Promise<void> {
  if (!deps || !banner || bannerLaneId === null) return;
  const gen = bannerGen;
  const laneId = bannerLaneId;
  const s = await deps.fleetStatus();
  // Stale: the banner moved to another spoke (or went away) while this poll was in flight. Its answer
  // describes a lane the banner no longer names, so it may neither paint nor arm an Allow.
  if (gen !== bannerGen || !banner) return;
  const t = deps.getTarget();
  if (!isLaneTarget(t) || t.laneId !== laneId) return;
  bannerLane = s?.lanes.find((l) => l.id === laneId) ?? null;
  // A failed poll (null status) says nothing about the ask, so it never clears a docked prompt.
  if (s) paintAskDock(laneId, t.name, bannerLane?.pendingApproval);
  if (bannerLane?.repo) paintRepoChip($(".spoke-repo", banner) as HTMLElement, bannerLane.repo); // P-REPO.1
  paintVitalChips();
  if (vitalsPop) { paintVitals(vitalsPop.node); vitalsPop.reposition(); } // an ask arriving grows the card
}

/** The two glance chips: context fill (escalates at the composer's own 70/90 lines) and security
 *  posture (red pending ask > amber full-auto > quiet ask-me). */
function paintVitalChips(): void {
  if (!banner) return;
  const u = deps?.getLaneUsage() ?? null;
  const pct = u && u.size > 0 ? Math.round((u.used / u.size) * 100) : null;
  const mem = $(".spoke-chip-mem", banner) as HTMLElement;
  const ctx = $(".spoke-ctx", banner) as HTMLElement;
  const ctxTxt = pct == null ? "ctx --" : `ctx ${pct}%`;
  if (ctx.textContent !== ctxTxt) ctx.textContent = ctxTxt;
  mem.classList.toggle("warn", pct != null && pct >= 70 && pct < 90);
  mem.classList.toggle("hot", pct != null && pct >= 90);
  const sec = $(".spoke-chip-sec", banner) as HTMLElement;
  const st = $(".spoke-sec", banner) as HTMLElement;
  const l = bannerLane;
  const label = !l ? "\u2026" : l.pendingApproval ? "1 ask" : l.autoApprove ? "auto" : "ask me";
  if (st.textContent !== label) st.textContent = label;
  sec.classList.toggle("hot", !!l?.pendingApproval);
  sec.classList.toggle("warn", !l?.pendingApproval && !!l?.autoApprove);
}

// ------------------------------------------------------------------ P-FLEET.L19: the spoke's ask dock
//
// While the composer drives a spoke, that spoke's pending approval is DOCKED above the prompt bar (the
// master's own exec/egress cards live in the same place and share the styling). It is not a popover: no
// outside click, Esc or scroll can dismiss it, because a lane blocks on the answer and a prompt the user
// cannot get back is a lane stuck forever. It leaves only when the ask is answered (here, the orbit, the
// grid, or the vitals popover), when the lane stops asking, or when the composer leaves the spoke.
// Sources: the banner's 2.5s status poll (truth) plus noteSpokeAsk from app.ts for the instant paint.

let askDock: HTMLElement | null = null;
let askKey = "";
/** The ask just answered here. A status poll already in flight can still report it, and repainting it for
 *  one poll would read as "my click did nothing"; a genuinely new ask carries a different key. */
let answeredAsk: { key: string; at: number } | null = null;
const ASK_ECHO_MS = 3000;

/** app.ts calls this when a lane stream (prompt or watch) reports a permission ask, so the dock appears
 *  with the ask instead of up to one poll later. Asks from lanes the composer is not driving are ignored;
 *  their cards in the orbit and the grid carry them. */
export function noteSpokeAsk(laneId: string, ask: PendingApproval): void {
  const t = deps?.getTarget();
  if (!t || !isLaneTarget(t) || t.laneId !== laneId) return;
  paintAskDock(laneId, t.name, ask);
}

function paintAskDock(laneId: string | null, name: string, ask: PendingApproval | undefined): void {
  if (!laneId || !ask) { askDock?.remove(); askDock = null; askKey = ""; return; }
  const key = `${laneId}\u0001${ask.id}`;
  if (answeredAsk && answeredAsk.key === key && performance.now() - answeredAsk.at < ASK_ECHO_MS) return;
  const why = changedAsk && ask.id === changedAsk ? ASK_CHANGED : "Stays here until you answer. Clicking elsewhere never dismisses it.";
  if (askDock?.isConnected && key === askKey) { ($(".spoke-ask-why", askDock) as HTMLElement).textContent = why; return; }
  const wrap = $(".composer-wrap") as HTMLElement | null;
  if (!wrap) return;
  askDock?.remove();
  askKey = key;
  const node = el(`<div id="spokeAskDock" role="alertdialog" aria-label="Agent approval">
    <div class="perm perm-egress perm-exec">
      <div class="perm-eg-head">${icon("shield", 13)}<span class="spoke-ask-title"></span></div>
      <div class="perm-egress-target"><code class="perm-url spoke-ask-sum"></code></div>
      <div class="perm-exec-why"><code class="perm-prog spoke-ask-kind"></code><span class="spoke-ask-why">${why}</span></div>
      <div class="perm-actions perm-actions-col">
        <button class="perm-btn eg-allow" data-spoke-ask="once">Allow once</button>
        <button class="perm-btn eg-allow" data-spoke-ask="session">Allow for this session (every ${esc(ask.kind)} ask on this agent)</button>
        <button class="perm-btn eg-block" data-spoke-ask="deny">Deny</button>
      </div>
    </div>
  </div>`);
  node.dataset.laneId = laneId; // a spoke switch removes a dock that belongs to another lane
  ($(".spoke-ask-title", node) as HTMLElement).textContent = `${name} wants to run a gated action`;
  ($(".spoke-ask-sum", node) as HTMLElement).textContent = ask.summary;
  ($(".spoke-ask-kind", node) as HTMLElement).textContent = ask.kind;
  node.addEventListener("click", (ev) => {
    const b = (ev.target as HTMLElement).closest("[data-spoke-ask]") as HTMLElement | null;
    if (!b || askPress.clickHeld()) return;
    const v = b.dataset.spokeAsk;
    for (const btn of node.querySelectorAll("button")) (btn as HTMLButtonElement).disabled = true;
    answeredAsk = { key, at: performance.now() };
    if (askDock === node) { askDock = null; askKey = ""; }
    node.remove();
    void answer(laneId, ask.id, v !== "deny", v === "session" ? "session" : "once");
  });
  (wrap.querySelector(".composer-row") ?? wrap.firstElementChild)?.before(node);
  askDock = node;
}

/** The full vitals popover: THIS spoke's security posture and memory figures, live while open. */
async function openVitals(): Promise<void> {
  if (!deps || !banner) return;
  if (vitalsPop) { vitalsPop.close(); vitalsPop = null; return; }
  menuPop?.close(); menuPop = null;
  await bannerRefresh();
  const anchor = $(".spoke-vitals", banner) as HTMLElement;
  const p = popover(anchor, `<div class="spoke-vit"></div>`, () => { vitalsPop = null; });
  vitalsPop = p;
  paintVitals(p.node);
  // popover() measured the EMPTY shell and capped max-height to it; the painted card is ~340px taller.
  // Without this the vitals opened as a 10px sliver, so its Allow/Deny could not be reached at all.
  p.reposition();
  p.node.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest("[data-vit-answer]") as HTMLElement | null;
    // Fail closed: answer only the lane the banner names AND the composer drives right now.
    const l = bannerLane;
    const t = deps?.getTarget();
    if (!btn || askPress.clickHeld() || !l || l.id !== bannerLaneId || !t || !isLaneTarget(t) || t.laneId !== l.id) return;
    const v = btn.dataset.vitAnswer;
    void answer(l.id, (btn.closest(".spoke-vit-ask") as HTMLElement | null)?.dataset.askId ?? "", v !== "deny", v === "session" ? "session" : "once");
  });
}

function paintVitals(node: HTMLElement): void {
  const box = $(".spoke-vit", node) as HTMLElement | null;
  if (!box) return;
  const l = bannerLane;
  if (!l) { box.innerHTML = `<div class="spoke-vit-dim">The fleet has not reported this agent yet.</div>`; return; }
  const u = deps?.getLaneUsage() ?? null;
  const pct = u && u.size > 0 ? Math.min(100, Math.round((u.used / u.size) * 100)) : null;
  const fmtK = (n: number): string => (n >= 1e6 ? `${(n / 1e6).toFixed(2)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : String(n));
  const allow = l.sessionAllow.length
    ? l.sessionAllow.map((k) => `<i class="spoke-vit-kind">${esc(k)}</i>`).join("")
    : `<span class="spoke-vit-dim">none</span>`;
  box.innerHTML = `
    <div class="spoke-vit-h"><b>${esc(l.name)}</b><span>${esc(l.model || "model not reported")}</span></div>
    <div class="spoke-vit-s"><h4>${icon("shield", 13)} Security \u00b7 this agent</h4>
      <div class="spoke-vit-row"><span>approval mode</span><b>${l.autoApprove ? "full auto (risk accepted)" : "ask me each time"}</b></div>
      ${l.pendingApproval ? `<div class="spoke-vit-ask" data-ask-id="${esc(l.pendingApproval.id)}"><span>${esc(l.pendingApproval.summary)}</span>${l.pendingApproval.id === changedAsk ? `<span class="spoke-vit-dim" role="status">${ASK_CHANGED}</span>` : ""}
        <span class="spoke-vit-btns"><button class="btn-mini orbit-allow" data-vit-answer="once">${icon("check", 12)} Allow once</button>
        <button class="btn-mini orbit-allow" data-vit-answer="session">${icon("check", 12)} Allow for session</button>
        <button class="btn-mini orbit-deny" data-vit-answer="deny">${icon("close", 12)} Deny</button></span></div>` : ""}
      <div class="spoke-vit-row"><span>allowed for session</span><b class="spoke-vit-kinds">${allow}</b></div>
      <div class="spoke-vit-row"><span>open tool calls</span><b>${l.openCalls}</b></div>
      ${l.lastHealth ? `<div class="spoke-vit-row"><span>harness ${esc(l.lastHealth.action)}</span><b>${esc(l.lastHealth.reason)} \u00b7 ${ageStr(l.lastHealth.at)}</b></div>` : ""}
    </div>
    <div class="spoke-vit-s"><h4>${icon("brain", 13)} Memory &amp; context \u00b7 this agent</h4>
      <div class="spoke-vit-row"><span>context window</span><b>${pct == null ? "no sample yet" : `${pct}% \u00b7 ${fmtK(u!.used)} / ${fmtK(u!.size)}`}</b></div>
      <div class="spoke-vit-bar"><i style="width:${pct ?? 0}%" class="${pct != null && pct >= 90 ? "hot" : pct != null && pct >= 70 ? "warn" : ""}"></i></div>
      <div class="spoke-vit-row"><span>session spend</span><b>${u ? `$${u.cost.toFixed(2)}` : "no sample yet"}</b></div>
      <div class="spoke-vit-row"><span>turns \u00b7 respawns \u00b7 queued</span><b>${l.turns} \u00b7 ${l.respawns} \u00b7 ${l.queued.length}</b></div>
      ${l.sessionId ? `<div class="spoke-vit-row"><span>session</span><b class="spoke-vit-mono">${esc(l.sessionId.slice(0, 18))}\u2026</b></div>` : ""}
    </div>`;
}

/** The switch menu, fetched fresh on open so a lane spawned seconds ago is already listed. */
async function openSwitchMenu(): Promise<void> {
  if (!deps || !banner) return;
  if (menuPop) { menuPop.close(); menuPop = null; return; }
  const anchor = $(".spoke-menu-btn", banner) as HTMLElement;
  const s = await deps.fleetStatus();
  const target = deps.getTarget();
  const current = isLaneTarget(target) ? target.laneId : null;
  // P-SWITCH.3: this hub's spokes. The attached spoke is always listed, even when the guarded switch
  // promoted it from another hub, so the menu never hides where the composer is.
  const mine = s ? hubLanes(s.lanes, s.hub) : [];
  if (current && s && !mine.some((l) => l.id === current)) { const cur = s.lanes.find((l) => l.id === current); if (cur) mine.push(cur); }
  const rows = switchEntries(mine, current);
  // P-HUB-PICK.1 (ADR-0516): each spoke row names its codebase, and the other hubs are one click away.
  const repoById = new Map(mine.map((l) => [l.id, spokeRepo(l)]));
  const others = s ? hubEntries(s.lanes, s.hub).filter((h) => !h.current) : [];
  const hubRows = others.length
    ? `<div class="spoke-sw-div" aria-hidden="true"></div><div class="spoke-sw-sec">Other hubs</div>${others.map((h) => `<button class="spoke-sw-row" data-sw="hub" data-hub-id="${esc(h.sessionId)}" data-tip="Open this hub|Makes this session Main and shows its agents. If Main is busy you get the choice first.">${icon("share", 14)}<span>${esc(hubTitle(h.sessionId))}</span><i class="spoke-sw-st">${h.lanes.length} ${h.lanes.length === 1 ? "agent" : "agents"}${h.waiting ? ` \u00b7 ${h.waiting} waiting` : ""}</i></button>${h.repos.length ? `<div class="spoke-sw-repos">${h.repos.map(repoTag).join("")}</div>` : ""}`).join("")}`
    : "";
  const html = `<div class="spoke-switch">${rows.map((r) => rowHtml(r, repoById)).join("")}${hubRows}
    <div class="spoke-sw-div" aria-hidden="true"></div>
    <div class="spoke-sw-keys">Ctrl+Alt+\u2190/\u2192 cycle agents \u00b7 Ctrl+Alt+\u2191 Main \u00b7 Ctrl+Alt+\u2193 orbit</div></div>`;
  const p = popover(anchor, html, () => { menuPop = null; });
  menuPop = p;
  p.node.addEventListener("click", (ev) => {
    const r = (ev.target as HTMLElement).closest("[data-sw]") as HTMLElement | null;
    if (!r || r.classList.contains("current")) return;
    const kind = r.dataset.sw!;
    p.close(); menuPop = null;
    if (kind === "master") deps!.demoteLane();
    else if (kind === "orbit") openFleetOrbit();
    else if (kind === "lane") deps!.promoteLane(r.dataset.laneId!);
    else if (kind === "hub") deps!.openSession(r.dataset.hubId!);
  });
}

function rowHtml(e: SwitchEntry, repoById: ReadonlyMap<string, SpokeRepo>): string {
  if (e.kind === "master") {
    return `<button class="spoke-sw-row${e.current ? " current" : ""}" data-sw="master">${piMark}<span>${esc(e.label)}</span>${e.current ? `<i class="spoke-sw-here">you are here</i>` : ""}</button>`;
  }
  if (e.kind === "orbit") {
    return `<button class="spoke-sw-row" data-sw="orbit">${icon("share", 14)}<span>${esc(e.label)}</span></button><div class="spoke-sw-div" aria-hidden="true"></div>`;
  }
  const repo = repoById.get(e.laneId);
  return `<button class="spoke-sw-row lane-${e.status}${e.current ? " current" : ""}" data-sw="lane" data-lane-id="${esc(e.laneId)}"><i class="spoke-sw-dot"></i><span>${esc(e.label)}</span>${repo ? repoTag(repo) : ""}${e.current ? `<i class="spoke-sw-here">you are here</i>` : `<i class="spoke-sw-st">${esc(e.status)}</i>`}</button>`;
}
