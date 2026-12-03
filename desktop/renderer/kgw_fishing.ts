// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_fishing.ts - P-WORLDS.KG7 (ADR-0713): fishing's HUD. While the avatar stands at the fishing spot
// a compact panel sits at the bottom center of the stage (above the hint line, clear of the water): a cue line that
// always says what to do next, the Cast button (hold it or Space to wind up, let go to throw) with a power bar, Strike
// (it pulses when the bobber goes under; a click or Space), Reel (hold it or Space) with the line's tension meter, its
// safe band and the fish's distance, and Cut the line (or C). When a predator comes for the fish a red alert row shows
// its warning and a big Cut the line button with the time left. A catch shows a card at the top center (the fish, its
// weight, rarity, a fun note, New! for a first catch); the Catch book (a side panel at the right) shows every fish of
// this place: caught ones with their count and best weight, the others as a silhouette and "?".
//
// P-WORLDS.KG10 (ADR-0715) adds the tackle. A row under the header shows the equipped rod (changed at the cabin's rod
// rack) and the equipped lure (its picture, name and how many are left, or "Bare hook"), with Change opening a small
// picker of the lures that still have a pack (not while the bobber is out or a fish is on). Every cast fishes with
// tackleFor(save) and tells the three.js half which rod and lure to draw. When the line is cut, snaps or a predator
// takes the fish, the lure goes with it (loseLure, saved through setTackle) and a second line says how many are left.
// A fish too heavy for the rod warns once. A monster (hooked only with the Leviathan lure) gets its own catch card;
// landing at night finds the dock carving clue and landing a legendary finds the book scrap clue. The catch book gains
// a Monsters section.
//
// P-WORLDS.KG11 (ADR-0716): with the "bite-sense" perk the fish is picked (pickFor) and weighed when the bite comes,
// kept, and hooked at the strike, so the bite cue can honestly tell its size class ("Something huge!", "A big one!",
// "A good one", "A small nibble"). Without the perk the strike picks the fish as before (strike()).
//
// P-WORLDS.KG16 (ADR-0721): Easy | Advanced in the header (saved by the owner through prefs() and setPrefs(); Easy is
// exactly the rules above). Advanced shows a row of technique chips (chosen before the cast) and the drag (1..5, [ and
// ]); the power bar sweeps up and down while the cast is held, with an aim needle (A and D or the arrow keys) and a
// tick for each hot spot (lit when the aim is on it); the cue names the hot spot to cast near and, while waiting, the
// technique's work: a pulse ring for Twitch and Bottom (Space or the Twitch/Lift button on the beat), a pace band for
// Slow roll (hold Reel), stillness for Float, with a meter of how well the lure is worked. During the fight a row of
// side-pressure arrows shows the fish's run and the steering (A and D). The catch card offers "Keep for the fire"
// (onKeep; a full basket says so and keeps the buttons) and "Let it go"; a monster's card keeps "Keep fishing" only.
//
// The rules live in kgw_fishing_model.ts; this module owns the state, steps it in tick(dt), plays the sounds
// (kgw_sound.ts) and drives the three.js half (kgw_fishing_gfx.ts) when one is given. Keys while open (a window
// listener in the capture phase, ignored while typing): Space (cast, strike, reel, work the lure; it also closes the
// catch card), C (cut the line) and in Advanced A and D or the arrows (aim while charging, steer during the fight) and
// [ and ] (drag); Esc goes through the world's handler, which calls escape(): the lure picker, the book, then the
// card, then fishing.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { KgwFishingGfx } from "./kgw_fishing_gfx.ts";
import {
  AIM_RAD, applyPrefs, cast, castDistance, catchOf, CHARGE_T, cut, CUT_WINDOW, DEFAULT_FISH_PREFS, favoredTechnique, hook, HOT_SPOTS, hotSpotAt,
  LINE_MAX, lostLure, MONSTERS, newFishing, onBeat, PACE_HI, PACE_LO, pickFor, PREDATOR_NAME, PULSE, reelIn, SAFE_HI, SAFE_LO, size01, SLACK_WARN,
  SPECIES, step, strike, suggestSpot, sweep01, tap, TECHNIQUE_NAME, TECHNIQUES, weighFor,
  type CatchLog, type FishCatch, type FishDrag, type FishMode, type FishPhase, type FishPrefs, type FishSpecies, type FishState, type FishStyle,
  type HotSpot, type PredatorKind, type PredatorPhase, type Technique,
} from "./kgw_fishing_model.ts";
import type { PerkId } from "./kgw_points.ts";
import { playCast, playChime, playPlop, playPredator, playReel, playSnap, playSplash } from "./kgw_sound.ts";
import { equipLure, equippedLure, equippedRod, loseLure, tackleFor, type ClueId, type TackleSave } from "./kgw_tackle.ts";
import { lureSvg } from "./kgw_tackle_meshes.ts";

export interface KgwFishingDeps {
  stage: HTMLElement;
  style(): FishStyle;
  gfx: KgwFishingGfx | null;
  /** The catch log as saved (read for "New!" and the book). */
  log(): CatchLog;
  /** A fish was landed: the owner records it (recordCatch) and saves. KG16: with its mode (and in Advanced the
   *  technique and a perfect strike). */
  onCatch(c: FishCatch): void;
  /** Fishing closed (its X, Esc, or close()). */
  onClose(): void;
  /** The player's tier perks (kgw_points.ts); "bite-sense" tells the size class of the fish on the bite. */
  perks?(): ReadonlySet<PerkId>;
  /** The tackle as saved (lures, packs, rods, what is equipped). */
  tackle(): TackleSave;
  /** The tackle changed here (a lure equipped or lost): the owner saves it. */
  setTackle(s: TackleSave): void;
  /** A Leviathan clue was found while fishing (the owner calls findClue and tells the player). */
  onClue(id: ClueId): void;
  /** Night in the world (glow lures bite sooner; a night catch shows the dock carving). */
  night(): boolean;
  /** KG16: the fishing prefs as saved (FISH_PREFS_KEY, parseFishPrefs) and a change made here (the owner saves it). */
  prefs(): FishPrefs;
  setPrefs(p: FishPrefs): void;
  /** KG16: "Keep for the fire" on the catch card: the owner puts the fish in the larder, or answers "full". */
  onKeep(c: FishCatch): "kept" | "full";
}

export interface KgwFishingProbe {
  open: boolean;
  phase: FishPhase | null;
  tension: number;
  distance: number;
  predator: { kind: PredatorKind; phase: PredatorPhase } | null;
  species: string | null;
  charge: number;
  charging: boolean;
  card: boolean;
  book: boolean;
  /** The equipped lure with packs left, null for a bare hook. */
  lure: { id: string; count: number } | null;
  /** The equipped rod's id. */
  rod: string;
  /** The lure picker is open. */
  picker: boolean;
  /** KG16: the prefs in use, the aim (-1..1), the hot spot the bobber is near (its id), how well the lure is worked
   *  (0..1) and the last catch card's choice (true kept, false let go, null none yet or closed without one). */
  mode: FishMode;
  technique: Technique;
  drag: FishDrag;
  aim: number;
  hot: string | null;
  work: number;
  kept: boolean | null;
}

export interface KgwFishing {
  /** The player stands at the fishing spot: the panel shows, ready to cast. */
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the lure picker, else the catch book, else the catch card, else fishing (true); false when fishing is closed. */
  escape(): boolean;
  /** Step the trip (call every frame while open, with seconds since the last frame). */
  tick(dt: number): void;
  probe(): KgwFishingProbe;
  /** P-WORLDS.KG20 (ADR-0735), the sample grove's probe only (the tour's capture): land a fish of this place now
   *  through the same path a won fight takes (the catch card, the lift or a monster surfacing, onCatch). False when
   *  fishing is closed, the species is not of this place or the weight is not positive. */
  forceLand(speciesId: string, lb: number): boolean;
}

const PLACE: Readonly<Record<FishStyle, string>> = { florida: "Cypress lake", ozarks: "Spring hollow", island: "The reef" };
const RARITY_LABEL: Readonly<Record<FishSpecies["rarity"], string>> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };
/** KG16: how each technique is worked (the chip's title and the waiting cue). */
const TECH_HOW: Readonly<Record<Technique, string>> = {
  float: "Keep still and watch the bobber; a tap spooks the fish.",
  twitch: "Tap Space as the ring closes on the pulse.",
  "slow-roll": "Hold Reel so the pace stays in the green band.",
  bottom: "Tap Space as the ring closes to lift it off the bottom.",
};
const TECH_CUE: Readonly<Record<Technique, string>> = {
  float: "Float: keep still and watch the bobber.",
  twitch: "Twitch: tap Space as the ring closes.",
  "slow-roll": "Slow roll: hold Reel, keep the pace in the band.",
  bottom: "Bottom: tap Space as the ring closes to lift it.",
};
const DRAGS: readonly FishDrag[] = [1, 2, 3, 4, 5];
/** KG16: how fast A and D swing the aim (full swing per second). */
const AIM_SPEED = 1.1;
const KEYS_EASY = "Space: cast, strike and reel. C: cut the line. Esc: stop fishing.";
const KEYS_ADV = "Space: cast, work the lure, strike, reel. A and D: aim and steer. [ ]: drag. C: cut. Esc: stop.";

type Tone = "" | "go" | "warn" | "bad" | "good";

const hex = (c: number): string => `#${(c & 0xffffff).toString(16).padStart(6, "0")}`;
const lbText = (lb: number): string => `${lb >= 100 ? Math.round(lb) : lb.toFixed(1)} lb`;
const sideWord = (x: number): string => (x < -0.2 ? "left" : x > 0.2 ? "right" : "straight out");

/** A side-on fish, filled with currentColor; the eye stays dark. */
function fishSvg(cls: string): string {
  return `<svg class="${cls}" viewBox="0 0 64 32" aria-hidden="true" focusable="false"><path fill="currentColor" d="M4 16C13 5 34 2 47 13l12-8-2 11 2 11-12-8C34 30 13 27 4 16z"/><path fill="currentColor" opacity=".55" d="M24 6c4-4 10-5 14-3l-3 5zM26 26c3 3 8 4 11 2l-4-4z"/><circle cx="13" cy="14" r="2.2" fill="#0b1630"/></svg>`;
}

function typing(t: EventTarget | null): boolean {
  return t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
}

interface Ui {
  panel: HTMLElement;
  card: HTMLElement;
  book: HTMLElement;
  cue: HTMLElement;
  chargeRow: HTMLElement;
  chargeFill: HTMLElement;
  chargeVal: HTMLElement;
  lineRow: HTMLElement;
  lineFill: HTMLElement;
  lineVal: HTMLElement;
  alert: HTMLElement;
  alertText: HTMLElement;
  alertTime: HTMLElement;
  castBtn: HTMLButtonElement;
  strikeBtn: HTMLButtonElement;
  reelBtn: HTMLButtonElement;
  inBtn: HTMLButtonElement;
  cutBtn: HTMLButtonElement;
  bookCount: HTMLElement;
  bookBtn: HTMLButtonElement;
  tackleRow: HTMLElement;
  changeBtn: HTMLButtonElement;
  pick: HTMLElement;
  lureNote: HTMLElement;
  keys: HTMLElement;
  // KG16
  modeBtns: HTMLButtonElement[];
  adv: HTMLElement;
  techBtns: HTMLButtonElement[];
  dragVal: HTMLElement;
  ticks: HTMLElement;
  tickEls: HTMLElement[];
  aim: HTMLElement;
  needle: HTMLElement;
  workRow: HTMLElement;
  pulse: HTMLElement;
  pulseRing: HTMLElement;
  pace: HTMLElement;
  paceDot: HTMLElement;
  workFill: HTMLElement;
  workVal: HTMLElement;
  tapBtn: HTMLButtonElement;
  tapLabel: HTMLElement;
  side: HTMLElement;
  sideL: HTMLElement;
  sideR: HTMLElement;
  sideText: HTMLElement;
}

export function createFishing(d: KgwFishingDeps): KgwFishing {
  let ui: Ui | null = null;
  let s: FishState = newFishing("florida");
  let charge = 0;
  let charging: "key" | "pointer" | null = null;
  let reelKey = false, reelPointer = false;
  /** Seconds until the thrown bobber lands (the plop). */
  let flight = 0;
  let reelTick = 0;
  /** The last result to tell (a loss, a reel-in, an early strike), shown until the next cast. */
  let note: { text: string; tone: Tone } | null = null;
  let noteT = 0;
  let returnTo: HTMLElement | null = null;
  /** The lost lure line (under the cue), shown until the next cast. */
  let lureNote: string | null = null;
  /** This trip's loss was already charged a lure (one per loss). */
  let lossDone = false;
  /** Bite-sense: the fish picked and weighed when the bite came, hooked at the strike. */
  let kept: { f: FishSpecies; lb: number } | null = null;
  /** What the tackle row shows now (rebuilt only when this changes). */
  let tackleKey = "";
  /** KG16: the prefs in use; the aim; seconds the cast has been held (the sweep); the rod's cast reach factor for this
   *  charge; A or D (or an arrow) held; the catch on the card (null for a monster or once chosen) and the choice. */
  let prefs: FishPrefs = DEFAULT_FISH_PREFS;
  let aim = 0;
  let chargeT = 0;
  let castK = 1;
  let leftKey = false, rightKey = false;
  let onCard: FishCatch | null = null;
  let keptChoice: boolean | null = null;
  /** What the panel last wrote for the aim needle and the pulse ring (rewritten only when it changes). */
  let needleDeg = Number.NaN;
  let ringK = Number.NaN;
  const rand = Math.random;

  const reeling = (): boolean => reelKey || reelPointer;
  const predName = (): string => PREDATOR_NAME[s.predator?.kind ?? "alligator"];
  const advanced = (): boolean => prefs.mode === "advanced";
  const steerNow = (): number => (rightKey ? 1 : 0) - (leftKey ? 1 : 0);
  /** Where the cast at this charge would land (m), as cast() measures it. */
  const reach = (c: number): number => Math.min(LINE_MAX - 2, castDistance(c) * castK);

  // ---------------------------------------------------------------------------------------------- the DOM

  function build(): Ui {
    const style = s.style;
    const total = SPECIES[style].length;
    const panel = document.createElement("section");
    panel.className = "kgw-fish";
    panel.tabIndex = -1;
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-modal", "false");
    panel.setAttribute("aria-label", `Fishing at ${PLACE[style]}`);
    const techChip = (t: Technique): string => {
      const good = SPECIES[style].filter((f) => favoredTechnique(f) === t && f.rarity !== "legendary").map((f) => f.name);
      const tip = `${TECHNIQUE_NAME[t]}: ${TECH_HOW[t]}${good.length ? ` Good for ${good.join(", ")}.` : ""}`;
      return `<button type="button" class="kgw-fish-chip" data-fish-tech="${t}" aria-pressed="false" title="${esc(tip)}"><span>${esc(TECHNIQUE_NAME[t])}</span></button>`;
    };
    panel.innerHTML = `
      <header class="kgw-fish-h">
        <span class="kgw-fish-mark" aria-hidden="true"></span>
        <b class="kgw-fish-title" title="Fishing">Fishing</b>
        <span class="kgw-fish-place" title="${esc(PLACE[style])}">${esc(PLACE[style])}</span>
        <span class="kgw-fish-mode" role="group" aria-label="Fishing rules" data-joined>
          <button type="button" class="kgw-fish-mode-b" data-fish-mode="easy" aria-pressed="true" title="Easy: simple, forgiving rules">Easy</button>
          <button type="button" class="kgw-fish-mode-b" data-fish-mode="advanced" aria-pressed="false" title="Advanced: aim at hot spots, work the lure, set the drag">Advanced</button>
        </span>
        <button type="button" class="btn-mini kgw-fish-bookbtn" data-fish-book aria-expanded="false" title="Catch book"><span>Catch book</span><b data-fish-count>0/${total}</b></button>
        <button type="button" class="viz-panel-btn" data-fish-close aria-label="Stop fishing" title="Stop fishing (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-fish-tackle" data-fish-tackle>
        <div class="kgw-fish-tackle-info" data-fish-tackle-info></div>
        <button type="button" class="btn-mini kgw-fish-tackle-btn" data-fish-change aria-expanded="false" title="Change your lure"><span>Change</span></button>
      </div>
      <div class="kgw-fish-pick" data-fish-pick role="group" aria-label="Your lures" hidden></div>
      <div class="kgw-fish-adv" data-fish-adv hidden>
        <span class="kgw-fish-techs" role="group" aria-label="Technique">${TECHNIQUES.map(techChip).join("")}</span>
        <span class="kgw-fish-drag" role="group" aria-label="Drag">
          <span class="kgw-fish-drag-l" title="Drag: high reels faster but strains the line; low lets line slip">Drag</span>
          <button type="button" class="kgw-fish-drag-b" data-fish-drag="-1" aria-label="Looser drag" title="Looser drag ([)">-</button>
          <b class="kgw-fish-drag-v" data-fish-drag-val aria-live="polite">3</b>
          <button type="button" class="kgw-fish-drag-b" data-fish-drag="1" aria-label="Tighter drag" title="Tighter drag (])">+</button>
        </span>
      </div>
      <p class="kgw-fish-cue" data-fish-cue aria-live="polite"></p>
      <p class="kgw-fish-tackle-lost" data-fish-lure-note hidden></p>
      <div class="kgw-fish-alert" data-fish-alert role="alert" hidden>
        <p class="kgw-fish-alert-t" data-fish-alert-text></p>
        <div class="kgw-fish-alert-row">
          <span class="kgw-fish-timer" aria-hidden="true"><span data-fish-alert-time></span></span>
          <button type="button" class="kgw-fish-cutbig" data-fish-cut><span>Cut the line</span><kbd>C</kbd></button>
        </div>
      </div>
      <div class="kgw-fish-meter" data-fish-charge hidden>
        <span class="kgw-fish-ml">Power</span>
        <span class="kgw-fish-gauge"><span class="kgw-fish-fill power" data-fish-charge-fill></span><span class="kgw-fish-ticks" data-fish-ticks></span></span>
        <span class="kgw-fish-aim" data-fish-aim title="Aim with A and D" hidden><span class="kgw-fish-needle" data-fish-needle></span></span>
        <b class="kgw-fish-mv" data-fish-charge-val></b>
      </div>
      <div class="kgw-fish-meter" data-fish-line hidden>
        <span class="kgw-fish-ml">Line</span>
        <span class="kgw-fish-gauge" title="Keep the line in the green band">
          <span class="kgw-fish-safe" style="left:${SAFE_LO * 100}%;width:${(SAFE_HI - SAFE_LO) * 100}%"></span>
          <span class="kgw-fish-fill" data-fish-line-fill></span>
        </span>
        <b class="kgw-fish-mv" data-fish-line-val></b>
      </div>
      <div class="kgw-fish-meter kgw-fish-work" data-fish-work hidden>
        <span class="kgw-fish-ml">Lure</span>
        <span class="kgw-fish-pulse" data-fish-pulse aria-hidden="true" hidden><span class="kgw-fish-pulse-r" data-fish-pulse-ring></span></span>
        <span class="kgw-fish-gauge kgw-fish-pace" data-fish-pace title="Keep the pace in the green band" hidden>
          <span class="kgw-fish-safe" style="left:${PACE_LO * 100}%;width:${(PACE_HI - PACE_LO) * 100}%"></span>
          <span class="kgw-fish-pace-dot" data-fish-pace-dot></span>
        </span>
        <span class="kgw-fish-gauge" title="How well the lure is worked"><span class="kgw-fish-fill work" data-fish-work-fill></span></span>
        <b class="kgw-fish-mv" data-fish-work-val></b>
      </div>
      <div class="kgw-fish-side" data-fish-side hidden>
        <span class="kgw-fish-side-a l" data-fish-side-l aria-hidden="true"></span>
        <span class="kgw-fish-side-t" data-fish-side-text></span>
        <span class="kgw-fish-side-a r" data-fish-side-r aria-hidden="true"></span>
      </div>
      <div class="kgw-fish-acts">
        <button type="button" class="btn-mini ok primary kgw-fish-big" data-fish-cast><span>Hold to cast</span></button>
        <button type="button" class="btn-mini kgw-fish-big" data-fish-tap hidden><span data-fish-tap-label>Twitch</span></button>
        <button type="button" class="btn-mini kgw-fish-big kgw-fish-strike" data-fish-strike hidden><span>Strike!</span></button>
        <button type="button" class="btn-mini ok primary kgw-fish-big" data-fish-reel hidden><span>Hold to reel</span></button>
        <button type="button" class="btn-mini" data-fish-in hidden><span>Reel in</span></button>
        <button type="button" class="btn-mini kgw-fish-cut" data-fish-cut hidden><span>Cut the line</span></button>
      </div>
      <p class="kgw-fish-keys" data-fish-keys title="${KEYS_EASY}">${KEYS_EASY}</p>`;

    const card = document.createElement("section");
    card.className = "kgw-fish-card";
    card.hidden = true;
    card.setAttribute("role", "status");
    card.setAttribute("aria-live", "polite");

    const book = document.createElement("section");
    book.className = "kgw-fish-book";
    book.hidden = true;
    book.setAttribute("role", "dialog");
    book.setAttribute("aria-label", "Catch book");

    d.stage.append(panel, card, book);
    const q = <E extends HTMLElement>(sel: string): E => {
      const el = panel.querySelector<E>(sel);
      if (!el) throw new Error(`kgw_fishing: missing ${sel}`);
      return el;
    };
    return {
      panel, card, book,
      cue: q("[data-fish-cue]"),
      chargeRow: q("[data-fish-charge]"), chargeFill: q("[data-fish-charge-fill]"), chargeVal: q("[data-fish-charge-val]"),
      lineRow: q("[data-fish-line]"), lineFill: q("[data-fish-line-fill]"), lineVal: q("[data-fish-line-val]"),
      alert: q("[data-fish-alert]"), alertText: q("[data-fish-alert-text]"), alertTime: q("[data-fish-alert-time]"),
      castBtn: q("[data-fish-cast]"), strikeBtn: q("[data-fish-strike]"), reelBtn: q("[data-fish-reel]"), inBtn: q("[data-fish-in]"),
      cutBtn: q(".kgw-fish-acts [data-fish-cut]"), bookCount: q("[data-fish-count]"), bookBtn: q(".kgw-fish-h [data-fish-book]"),
      tackleRow: q("[data-fish-tackle-info]"), changeBtn: q("[data-fish-change]"), pick: q("[data-fish-pick]"), lureNote: q("[data-fish-lure-note]"),
      keys: q("[data-fish-keys]"),
      modeBtns: [...panel.querySelectorAll<HTMLButtonElement>("[data-fish-mode]")],
      adv: q("[data-fish-adv]"),
      techBtns: [...panel.querySelectorAll<HTMLButtonElement>("[data-fish-tech]")],
      dragVal: q("[data-fish-drag-val]"),
      ticks: q("[data-fish-ticks]"), tickEls: [],
      aim: q("[data-fish-aim]"), needle: q("[data-fish-needle]"),
      workRow: q("[data-fish-work]"), pulse: q("[data-fish-pulse]"), pulseRing: q("[data-fish-pulse-ring]"),
      pace: q("[data-fish-pace]"), paceDot: q("[data-fish-pace-dot]"), workFill: q("[data-fish-work-fill]"), workVal: q("[data-fish-work-val]"),
      tapBtn: q("[data-fish-tap]"), tapLabel: q("[data-fish-tap-label]"),
      side: q("[data-fish-side]"), sideL: q("[data-fish-side-l]"), sideR: q("[data-fish-side-r]"), sideText: q("[data-fish-side-text]"),
    };
  }

  const show = (el: HTMLElement, on: boolean): void => { if (el.hidden === on) el.hidden = !on; };
  const text = (el: HTMLElement, v: string): void => { if (el.textContent !== v) el.textContent = v; };
  const width = (el: HTMLElement, k: number): void => {
    const v = `${(Math.max(0, Math.min(1, k)) * 100).toFixed(1)}%`;
    if (el.style.width !== v) el.style.width = v;
  };
  const disable = (el: HTMLButtonElement, off: boolean): void => { if (el.disabled !== off) el.disabled = off; };
  const flag = (el: HTMLElement, key: string, v: string): void => { if (el.dataset[key] !== v) el.dataset[key] = v; };

  function say(t: string, tone: Tone): void {
    note = { text: t, tone };
    noteT = 0;
  }

  /** KG16: the hot spot the cue suggests for the chosen technique. */
  const suggested = (): HotSpot => suggestSpot(s.style, prefs.technique);

  /** What the cue line says now. */
  function cue(): { text: string; tone: Tone } {
    const adv = advanced();
    if (charging) {
      if (adv) {
        const on = hotSpotAt(s.style, aim, reach(charge));
        return on ? { text: `On the ${on.name}! Let go now!`, tone: "go" } : { text: `A and D to aim, let go on the mark for the ${suggested().name}.`, tone: "go" };
      }
      return { text: charge >= 1 ? "Full power! Let go to cast." : "Winding up... let go to cast!", tone: "go" };
    }
    switch (s.phase) {
      case "idle":
      case "landed":
      case "lost": {
        if (note) return note;
        if (!adv) return { text: "Hold Cast (or Space) to wind up, then let go to throw.", tone: "" };
        const h = suggested();
        return { text: `Cast near the ${h.name} (${sideWord(h.aim)}, ${Math.round(h.dist)} m).`, tone: "" };
      }
      case "waiting":
        if (flight > 0) return { text: "Whoosh!", tone: "" };
        if (note && noteT < 2.5) return note;
        if (s.mode === "advanced") return { text: `${s.hot ? `By the ${s.hot.name}. ` : ""}${TECH_CUE[s.technique]}`, tone: "" };
        return { text: "Watch the bobber. Strike when it gets pulled under!", tone: "" };
      case "nibble":
        if (s.mode === "advanced") return { text: `A nibble! ${s.technique === "float" ? "Keep still" : "Keep working it"}, wait for the big tug.`, tone: "warn" };
        return { text: "A nibble... not yet! Wait for the big tug.", tone: "warn" };
      case "bite": {
        const go = s.mode === "advanced" ? "Strike now! Quick is perfect!" : "Strike! Click Strike or press Space!";
        if (!kept) return { text: go, tone: "go" };
        const k = kept.f.monster ? "Something huge!"
          : kept.f.rarity === "rare" || kept.f.rarity === "legendary" || size01(kept.f, kept.lb) > 0.7 ? "A big one!"
          : kept.f.rarity === "common" && size01(kept.f, kept.lb) < 0.35 ? "A small nibble." : "A good one.";
        return { text: `${k} ${go}`, tone: "go" };
      }
      default: {
        const p = s.predator;
        if (p?.phase === "near") return { text: `The ${predName()} wants your fish! Cut the line, or reel it in fast!`, tone: "bad" };
        if (p?.phase === "warn") return { text: "Uh oh. Something big is moving in the water...", tone: "warn" };
        if (s.slipping) return { text: "The drag is giving line! Ease off Reel.", tone: "warn" };
        if (s.tension >= SAFE_HI) return { text: "Too tight! Let go of Reel!", tone: "bad" };
        // a warning said during the fight (the fish is too strong for the rod) shows for a moment
        if (note && noteT < 3) return note;
        if (s.slack >= SLACK_WARN) {
          return s.mode === "advanced" && !s.perfect
            ? { text: "Keep the line tight, or it shakes the hook!", tone: "warn" }
            : { text: "Keep reeling, the line is going slack!", tone: "warn" };
        }
        if (s.mode === "advanced" && Math.abs(s.run) > 0.3 && steerNow() * s.run >= 0) {
          return { text: `It runs ${s.run < 0 ? "left" : "right"}! Steer ${s.run < 0 ? "right with D" : "left with A"}.`, tone: "warn" };
        }
        if (s.burst) return { text: "It's pulling hard! Ease off when the line turns red.", tone: "warn" };
        return { text: "Fish on! Hold Reel (or Space) to bring it in.", tone: "go" };
      }
    }
  }

  // ---------------------------------------------------------------------------------------------- the tackle

  /** The line is in and nothing is on it: the lure can be changed. */
  const canChange = (): boolean => charging === null && (s.phase === "idle" || s.phase === "landed" || s.phase === "lost");

  /** Tell the three.js half which rod and lure to draw. */
  function drawTackle(t: TackleSave): void {
    d.gfx?.setTackle(equippedRod(t).build, equippedLure(t)?.design.build ?? null);
  }

  /** The tackle row: the rod's name and the lure (picture, name, how many left) or a bare hook. */
  function renderTackle(u: Ui): void {
    const t = d.tackle();
    const rod = equippedRod(t);
    const lure = equippedLure(t);
    const key = `${rod.id}|${rod.name}|${lure ? `${lure.design.id}|${lure.design.name}|${lure.count}` : "-"}`;
    if (key === tackleKey) return;
    tackleKey = key;
    drawTackle(t);
    const lureHtml = lure
      ? `<span class="kgw-fish-tackle-pic" aria-hidden="true">${lureSvg(lure.design.build)}</span>
        <b class="kgw-fish-tackle-lure" title="${esc(lure.design.name)}">${esc(lure.design.name)}</b>
        <span class="kgw-fish-tackle-n">${esc(`x${lure.count} left`)}</span>`
      : `<span class="kgw-fish-tackle-pic bare" aria-hidden="true"></span>
        <b class="kgw-fish-tackle-lure" title="Bare hook">Bare hook</b>`;
    u.tackleRow.innerHTML = `
      <span class="kgw-fish-tackle-rod" title="${esc(`${rod.name}. Change rods at the rod rack in the cabin.`)}">${esc(rod.name)}</span>
      ${lureHtml}`;
    if (!u.pick.hidden) renderPicker(u);
  }

  /** The picker: every lure with some left; the equipped one is marked. */
  function renderPicker(u: Ui): void {
    const t = d.tackle();
    const cur = equippedLure(t)?.design.id ?? null;
    const list = t.lures.filter((l) => (t.packs[l.id] ?? 0) > 0);
    u.pick.innerHTML = `${list.length ? list.map((l) => {
      const n = t.packs[l.id] ?? 0;
      const on = l.id === cur;
      return `<button type="button" class="kgw-fish-pick-item${on ? " on" : ""}" data-fish-pick-id="${esc(l.id)}" aria-pressed="${on}" title="${esc(l.name)}">
        <span class="kgw-fish-tackle-pic" aria-hidden="true">${lureSvg(l.build)}</span>
        <span class="kgw-fish-pick-name">${esc(l.name)}</span>
        <span class="kgw-fish-tackle-n">${esc(`x${n}`)}</span>
      </button>`;
    }).join("") : `<p class="kgw-fish-pick-line" title="No lures left">No lures left. You fish with a bare hook.</p>`}
      <p class="kgw-fish-pick-line" title="Make lures at the workbench, change rods at the rack.">Make lures at the workbench, change rods at the rack.</p>`;
  }

  function setPicker(on: boolean): void {
    const u = ui;
    if (!u || u.pick.hidden === !on) return;
    if (on && !canChange()) return;
    if (on) renderPicker(u);
    const had = u.pick.contains(document.activeElement);
    u.pick.hidden = !on;
    u.changeBtn.setAttribute("aria-expanded", String(on));
    if (on) u.pick.querySelector<HTMLElement>(".kgw-fish-pick-item.on, .kgw-fish-pick-item")?.focus({ preventScroll: true });
    else if (had) u.changeBtn.focus({ preventScroll: true });
  }

  function pickLure(id: string): void {
    if (!canChange()) return;
    const next = equipLure(d.tackle(), id);
    d.setTackle(next);
    setPicker(false);
    if (ui) renderTackle(ui);
  }

  /** A loss that takes the lure (cut, snap, taken): one from the pack, saved, and told under the cue. */
  function chargeLoss(): void {
    if (lossDone || s.phase !== "lost" || !lostLure(s.loss)) return;
    lossDone = true;
    const t = d.tackle();
    const had = equippedLure(t);
    if (!had || had.count <= 0) return;
    const r = loseLure(t);
    d.setTackle(r.save);
    if (ui) renderTackle(ui);
    const name = (r.lost ?? had.design).name;
    lureNote = r.left > 0 ? `The line took your ${name}. ${r.left} left.` : `That was your last ${name}. Forge more at the workbench.`;
  }

  // ---------------------------------------------------------------------------------------------- KG16: the prefs

  /** Save new prefs and apply what the state allows now (the mode and technique only with the line in). */
  function savePrefs(p: FishPrefs): void {
    prefs = p;
    s = applyPrefs(s, p);
    d.setPrefs(p);
    if (ui) renderPrefs(ui);
  }

  function setMode(mode: FishMode): void {
    if (mode === prefs.mode || !canChange()) return;
    savePrefs({ ...prefs, mode });
  }

  function setTechnique(t: Technique | undefined): void {
    if (!t || t === prefs.technique || !canChange()) return;
    savePrefs({ ...prefs, technique: t });
  }

  function nudgeDrag(k: number): void {
    if (!advanced()) return;
    const next = DRAGS[Math.max(0, Math.min(DRAGS.length - 1, prefs.drag - 1 + k))]!;
    if (next !== prefs.drag) savePrefs({ ...prefs, drag: next });
  }

  /** The header switch, the chips, the drag and the keys line for the prefs in use. */
  function renderPrefs(u: Ui): void {
    const adv = advanced();
    for (const b of u.modeBtns) b.setAttribute("aria-pressed", String(b.dataset.fishMode === prefs.mode));
    for (const b of u.techBtns) b.setAttribute("aria-pressed", String(b.dataset.fishTech === prefs.technique));
    text(u.dragVal, String(prefs.drag));
    show(u.adv, adv);
    const keys = adv ? KEYS_ADV : KEYS_EASY;
    text(u.keys, keys);
    if (u.keys.title !== keys) u.keys.title = keys;
  }

  /** The power bar's hot spot ticks for this charge (the rod's reach sets where each one sits). */
  function renderTicks(u: Ui): void {
    if (!advanced()) { u.ticks.innerHTML = ""; u.tickEls = []; return; }
    u.ticks.innerHTML = HOT_SPOTS[s.style].map((h, i) => {
      const c = Math.max(0, Math.min(1, (h.dist / castK - castDistance(0)) / (castDistance(1) - castDistance(0))));
      return `<span class="kgw-fish-tick" data-fish-tick="${i}" style="left:${(c * 100).toFixed(1)}%" title="${esc(h.name)}"></span>`;
    }).join("");
    u.tickEls = [...u.ticks.querySelectorAll<HTMLElement>("[data-fish-tick]")];
  }

  /** Twitch and Bottom: the ring closes on each pulse and lights on the beat; Slow roll: the pace dot in its band. */
  function renderWork(u: Ui): void {
    const pulsed = s.technique === "twitch" || s.technique === "bottom";
    show(u.pulse, pulsed);
    show(u.pace, s.technique === "slow-roll");
    if (s.technique === "twitch" || s.technique === "bottom") {
      const p = PULSE[s.technique];
      const toNext = p.period - (s.workT % p.period);
      // the ring (twice the target's size) closes onto the target circle on the beat
      const k = Math.round((0.5 + 0.5 * (toNext / p.period)) * 50) / 50;
      if (k !== ringK) { ringK = k; u.pulseRing.style.transform = `scale(${k})`; }
      u.pulse.classList.toggle("on", onBeat(s));
    } else if (s.technique === "slow-roll") {
      const v = `${(Math.max(0, Math.min(1, s.pace)) * 100).toFixed(1)}%`;
      if (u.paceDot.style.left !== v) u.paceDot.style.left = v;
      flag(u.pace, "zone", s.pace < PACE_LO ? "slow" : s.pace > PACE_HI ? "fast" : "ok");
    }
    width(u.workFill, s.work);
    text(u.workVal, `${Math.round(s.work * 100)}%`);
  }

  /** The side-pressure arrows: the fish's run lights its side; steering against it lights the other side green. */
  function renderSide(u: Ui): void {
    const run = s.run, st = steerNow();
    const runs = Math.abs(run) > 0.3;
    flag(u.sideL, "on", runs && run < 0 ? "run" : st < 0 ? (st * run < 0 ? "good" : "steer") : "");
    flag(u.sideR, "on", runs && run > 0 ? "run" : st > 0 ? (st * run < 0 ? "good" : "steer") : "");
    const msg = !runs ? "It swims straight at you."
      : st * run < 0 ? "Good! You pull against its run."
      : st * run > 0 ? "Wrong way: the line tightens!"
      : `It runs ${run < 0 ? "left" : "right"}. Steer ${run < 0 ? "right (D)" : "left (A)"}.`;
    text(u.sideText, msg);
  }

  function render(): void {
    const u = ui;
    if (!u) return;
    renderTackle(u);
    const change = canChange();
    disable(u.changeBtn, !change);
    if (!change && !u.pick.hidden) setPicker(false);
    for (const b of u.modeBtns) disable(b, !change);
    for (const b of u.techBtns) disable(b, !change);
    show(u.lureNote, lureNote !== null);
    text(u.lureNote, lureNote ?? "");
    if (lureNote !== null && u.lureNote.title !== lureNote) u.lureNote.title = lureNote;
    const c = cue();
    text(u.cue, c.text);
    if (u.cue.title !== c.text) u.cue.title = c.text;
    if (u.panel.dataset.tone !== c.tone) u.panel.dataset.tone = c.tone;
    const ready = s.phase === "idle" || s.phase === "landed" || s.phase === "lost";
    const out = s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite";
    const hooked = s.phase === "hooked";
    const pred = hooked ? s.predator : null;
    const adv = s.mode === "advanced";
    const working = adv && (s.phase === "waiting" || s.phase === "nibble");

    show(u.castBtn, ready);
    u.castBtn.classList.toggle("held", charging !== null);
    show(u.strikeBtn, out);
    u.strikeBtn.classList.toggle("primary", s.phase === "bite");
    u.strikeBtn.classList.toggle("ok", s.phase === "bite");
    u.strikeBtn.classList.toggle("go", s.phase === "bite");
    show(u.inBtn, out && s.phase !== "bite");
    const pulsed = working && (s.technique === "twitch" || s.technique === "bottom");
    show(u.tapBtn, pulsed);
    if (pulsed) {
      text(u.tapLabel, s.technique === "bottom" ? "Lift" : "Twitch");
      u.tapBtn.classList.toggle("go", onBeat(s));
    }
    show(u.reelBtn, hooked || (working && s.technique === "slow-roll"));
    u.reelBtn.classList.toggle("held", reeling());
    show(u.cutBtn, hooked && !pred);

    show(u.chargeRow, ready && charging !== null);
    const aiming = charging !== null && advanced();
    show(u.aim, aiming);
    if (charging) {
      width(u.chargeFill, charge);
      text(u.chargeVal, `${reach(charge).toFixed(0)} m`);
      if (aiming) {
        const deg = Math.round((aim * AIM_RAD * 180) / Math.PI);
        if (deg !== needleDeg) { needleDeg = deg; u.needle.style.transform = `rotate(${deg}deg)`; }
        const spots = HOT_SPOTS[s.style];
        for (let i = 0; i < u.tickEls.length; i++) {
          const h = spots[i];
          u.tickEls[i]!.classList.toggle("near", !!h && hotSpotAt(s.style, aim, h.dist) === h);
        }
      }
    }
    show(u.workRow, working && flight <= 0);
    if (working && flight <= 0) renderWork(u);
    show(u.lineRow, hooked);
    if (hooked) {
      width(u.lineFill, s.tension);
      const zone = s.tension >= SAFE_HI ? "hot" : s.tension < SAFE_LO ? "slack" : "ok";
      flag(u.lineFill, "zone", zone);
      text(u.lineVal, `${s.dist.toFixed(1)} m`);
    }
    show(u.side, adv && hooked && !pred);
    if (adv && hooked && !pred) renderSide(u);
    show(u.alert, !!pred);
    if (pred) {
      u.alert.classList.toggle("near", pred.phase === "near");
      text(u.alertText, pred.phase === "near"
        ? `The ${predName()} is coming for your fish! Cut the line to let it go free.`
        : `Look out: ${/^[aeiou]/i.test(predName()) ? "an" : "a"} ${predName()} is coming! Land the fish quick, or cut the line.`);
      width(u.alertTime, pred.phase === "near" ? 1 - pred.t / CUT_WINDOW : 1);
    }
    const log = d.log();
    const caught = SPECIES[s.style].filter((f) => log[f.id]).length;
    const monsters = MONSTERS[s.style].filter((f) => log[f.id]).length;
    text(u.bookCount, `${caught}/${SPECIES[s.style].length}${monsters ? ` +${monsters}` : ""}`);
  }

  // ---------------------------------------------------------------------------------------------- the card and the book

  function showCard(f: FishSpecies, lb: number, isNew: boolean, perfect: boolean): void {
    const u = ui;
    if (!u) return;
    const e = d.log()[f.id];
    const best = e && !isNew ? `Your best: ${lbText(Math.max(e.best, lb))}. Caught ${e.count} ${e.count === 1 ? "time" : "times"}.` : "";
    // a monster's card: its own title, the name big, a Monster tag (kgw_fishing_hud.css); it is not kept for the fire
    const monster = f.monster === true;
    const acts = monster
      ? `<button type="button" class="btn-mini ok primary" data-fish-done><span>Keep fishing</span></button>`
      : `<button type="button" class="btn-mini ok primary" data-fish-keep title="Keep for the fire"><span>Keep for the fire</span></button>
         <button type="button" class="btn-mini" data-fish-release title="Let it go"><span>Let it go</span></button>`;
    u.card.innerHTML = `
      <span class="kgw-fish-pic ${monster ? "legendary" : f.rarity}" style="color:${hex(f.color)}">${fishSvg("kgw-fish-svg")}</span>
      <div class="kgw-fish-card-t">
        <span class="kgw-fish-k">${monster ? "Legend of the deep!" : "You caught"}</span>
        <b class="kgw-fish-name" title="${esc(f.name)}">${esc(f.name)}</b>
        <div class="kgw-fish-tags">
          <span class="kgw-rar ${monster ? "legendary" : f.rarity}">${monster ? "Monster" : esc(RARITY_LABEL[f.rarity])}</span>
          ${isNew ? `<span class="kgw-fish-new">New!</span>` : ""}
          ${perfect ? `<span class="kgw-fish-perfect" title="Perfect strike">Perfect strike</span>` : ""}
          <b class="kgw-fish-lb">${esc(lbText(lb))}</b>
        </div>
        <p class="kgw-fish-note">${esc(f.note)}</p>
        ${best ? `<p class="kgw-fish-best">${esc(best)}</p>` : ""}
        ${monster ? "" : `<p class="kgw-fish-full" data-fish-full role="alert" hidden>Your basket is full. Cook something first.</p>`}
        <div class="kgw-fish-card-acts">
          ${acts}
          <button type="button" class="btn-mini" data-fish-book><span>Catch book</span></button>
        </div>
      </div>`;
    u.card.classList.toggle("legendary", f.rarity === "legendary" && !monster);
    u.card.classList.toggle("monster", monster);
    u.card.hidden = false;
    u.card.querySelector<HTMLElement>("[data-fish-keep], [data-fish-done]")?.focus({ preventScroll: true });
  }

  function hideCard(): void {
    const u = ui;
    onCard = null;
    if (!u || u.card.hidden) return;
    const had = u.card.contains(document.activeElement);
    u.card.hidden = true;
    u.card.innerHTML = "";
    if (had) u.castBtn.focus({ preventScroll: true });
  }

  /** KG16: "Keep for the fire": the owner puts it in the larder; a full basket says so and keeps the buttons. */
  function keepFish(): void {
    const c = onCard;
    const u = ui;
    if (!c || !u) return;
    if (d.onKeep(c) === "full") {
      const p = u.card.querySelector<HTMLElement>("[data-fish-full]");
      if (p) p.hidden = false;
      return;
    }
    keptChoice = true;
    const name = SPECIES[s.style].find((f) => f.id === c.species)?.name ?? "fish";
    say(`Kept for the fire: your ${name} is in the basket.`, "good");
    hideCard();
  }

  /** KG16: "Let it go": back into the water with a little splash. */
  function releaseFish(): void {
    if (!onCard) return;
    keptChoice = false;
    playSplash(0.4);
    say("You let it go. It swims off with a flick of its tail.", "");
    hideCard();
  }

  function renderBook(): void {
    const u = ui;
    if (!u) return;
    const log = d.log();
    const list = SPECIES[s.style];
    const caught = list.filter((f) => log[f.id]).length;
    const monsterLine = d.tackle().secret ? "The Leviathan lure can wake it." : "Old anglers whisper of a lure that wakes the deep.";
    u.book.innerHTML = `
      <header class="kgw-fish-book-h">
        <b class="kgw-fish-book-title" title="Catch book">Catch book</b>
        <span class="kgw-fish-book-sum" title="${esc(PLACE[s.style])}">${esc(`${PLACE[s.style]}: ${caught} of ${list.length} found`)}</span>
        <button type="button" class="viz-panel-btn" data-fish-book-close aria-label="Close the catch book" title="Close (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-fish-grid">${list.map((f) => bookEntry(f, log, false)).join("")}
        <div class="kgw-fish-monsters">
          <b class="kgw-fish-monsters-h" title="Monsters">Monsters</b>
          <p class="kgw-fish-monsters-line" title="${esc(monsterLine)}">${esc(monsterLine)}</p>
        </div>
        ${MONSTERS[s.style].map((f) => bookEntry(f, log, true)).join("")}
      </div>`;
  }

  /** One catch book entry: a caught fish with its count and best weight, or a dark silhouette and "?". */
  function bookEntry(f: FishSpecies, log: CatchLog, monster: boolean): string {
    const e = log[f.id];
    const rarity = monster ? "legendary" : f.rarity;
    const tag = `<span class="kgw-rar ${rarity}">${monster ? "Monster" : esc(RARITY_LABEL[f.rarity])}</span>`;
    const cls = `kgw-fish-entry${monster ? " kgw-fish-monster" : ""}`;
    if (!e) {
      return `<div class="${cls} unknown" aria-label="Not caught yet">
        <span class="kgw-fish-pic dark">${fishSvg("kgw-fish-svg")}<b class="kgw-fish-q" aria-hidden="true">?</b></span>
        <b class="kgw-fish-en">?</b>
        ${tag}
      </div>`;
    }
    const sum = `Caught ${e.count}, best ${lbText(e.best)}`;
    return `<div class="${cls}">
      <span class="kgw-fish-pic ${rarity}" style="color:${hex(f.color)}">${fishSvg("kgw-fish-svg")}</span>
      <b class="kgw-fish-en" title="${esc(f.name)}">${esc(f.name)}</b>
      <span class="kgw-fish-es" title="${esc(sum)}">${esc(sum)}</span>
      ${tag}
    </div>`;
  }

  function setBook(on: boolean): void {
    const u = ui;
    if (!u || u.book.hidden === !on) return;
    if (on) renderBook();
    const had = u.book.contains(document.activeElement);
    u.book.hidden = !on;
    u.bookBtn.setAttribute("aria-expanded", String(on));
    if (on) u.book.querySelector<HTMLElement>("[data-fish-book-close]")?.focus({ preventScroll: true });
    else if (had) u.bookBtn.focus({ preventScroll: true });
  }

  // ---------------------------------------------------------------------------------------------- the actions

  function startCharge(by: "key" | "pointer"): void {
    if (charging || !(s.phase === "idle" || s.phase === "landed" || s.phase === "lost")) return;
    hideCard();
    setPicker(false);
    charging = by;
    charge = 0;
    chargeT = 0;
    castK = tackleFor(d.tackle()).rod.castK;
    if (!Number.isFinite(castK) || castK <= 0) castK = 1;
    needleDeg = Number.NaN;
    if (ui) renderTicks(ui);
  }

  function release(): void {
    if (!charging) return;
    charging = null;
    throwAt(charge);
  }

  function throwAt(c: number): void {
    const t = d.tackle();
    drawTackle(t);
    const next = cast(s, c, rand, { tackle: tackleFor(t), night: d.night(), prefs, aim });
    if (!next.ev.includes("cast")) return;
    s = next;
    note = null;
    lureNote = null;
    lossDone = false;
    kept = null;
    ringK = Number.NaN;
    playCast();
    const ms = 500 + 40 * s.cast;
    flight = ms / 1000;
    const g = d.gfx;
    if (g) g.cast(g.target(s.cast, undefined, s.aim), ms);
  }

  function doStrike(): void {
    if (!(s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite")) return;
    // bite-sense: hook the fish the cue told about (strike() would pick a new one); an early strike stays strike()
    s = s.phase === "bite" && kept ? hook(s, kept.f, kept.lb, rand) : strike(s, rand);
    kept = null;
    handle();
  }

  /** KG16: a tap of the lure (Twitch, Bottom; on a float it spooks the fish). */
  function doTap(): void {
    if (!(s.phase === "waiting" || s.phase === "nibble")) return;
    s = tap(s, rand);
    handle();
  }

  function doCut(): void {
    if (s.phase !== "hooked") return;
    s = cut(s);
    handle();
  }

  function doReelIn(): void {
    const next = reelIn(s);
    if (!next.ev.includes("reel-in")) return;
    s = next;
    flight = 0;
    kept = null;
    d.gfx?.reset();
    say("Reeled in. Cast again whenever you like.", "");
  }

  /** Sounds, cues and pictures for what the last model call did. */
  function handle(): void {
    const g = d.gfx;
    const kind = s.predator?.kind;
    for (const e of s.ev) {
      switch (e) {
        case "nibble": playPlop(0.35); break;
        case "bite":
          playPlop(1.4);
          if (g) g.splash(g.bobberAt(), 0.4);
          if (d.perks?.().has("bite-sense")) {
            const f = pickFor(s, rand);
            kept = { f, lb: weighFor(s, f, rand) };
          }
          break;
        case "early": say("Too early! The fish got shy. Wait for the big tug.", "warn"); break;
        case "hook": playSplash(0.7); if (g) g.splash(g.bobberAt(), 0.7); break;
        case "perfect": playChime(); say("Perfect strike! It can't throw the hook now.", "good"); break;
        case "tap": playPlop(0.25); break;
        case "offbeat": say("Off the beat. Tap just as the ring closes.", "warn"); break;
        case "spook": playPlop(0.7); say("Splash! That spooked them. On a float, keep still.", "warn"); break;
        case "slip": playReel(1); break;
        case "missed": kept = null; playPlop(0.5); g?.reset(); say("Too slow! The fish stole the bait. Cast again.", "warn"); break;
        case "warn": if (kind) playPredator(kind, "warn"); break;
        case "snap": playSnap(); g?.reset(); say("Snap! The line broke. Let go of Reel when the line turns red.", "bad"); break;
        case "slack": playPlop(0.5); g?.reset(); say("The line went slack and the fish slipped off. Keep reeling!", "warn"); break;
        case "thrown": playPlop(0.6); g?.reset(); say("It shook its head and threw the hook! Keep the line tight.", "warn"); break;
        case "cut":
          playSnap();
          g?.reset();
          say(kind ? `Line cut: the fish swims free and the ${PREDATOR_NAME[kind]} leaves.` : "Line cut: the fish swims free.", "");
          break;
        case "taken":
          if (kind) playPredator(kind, "strike");
          playSnap();
          if (g && kind) g.predator(kind, "strike", g.bobberAt());
          g?.reset();
          say(`The ${PREDATOR_NAME[kind ?? "alligator"]} took your fish! Next time, cut the line in time.`, "bad");
          break;
        case "overpowered": say(`This fish is too strong for your ${equippedRod(d.tackle()).name}!`, "warn"); break;
        case "land": land(); break;
        default: break;
      }
    }
    chargeLoss();
    // a predator that is done with this fish turns away
    if (g && kind && s.predator?.phase === "leave" && s.predator.t === 0) g.predator(kind, "leave", g.bobberAt());
  }

  function land(): void {
    const f = s.species;
    if (!f) return;
    const g = d.gfx;
    playSplash(Math.min(2, 0.8 + f.fight));
    if (g) {
      g.splash(g.bobberAt(), 1);
      g.lift(f.id, f.color, size01(f, s.lb), s.lb);
      g.reset();
    }
    const isNew = !d.log()[f.id];
    const c = catchOf(s) ?? { species: f.id, lb: s.lb };
    d.onCatch(c);
    if (f.monster) {
      // a legend: a second splash and a double chime
      playChime();
      window.setTimeout(() => { playSplash(2); playChime(); }, 420);
    } else if (isNew || f.rarity === "rare" || f.rarity === "legendary") playChime();
    if (d.night()) d.onClue("dock-carving");
    if (f.rarity === "legendary" && !f.monster) d.onClue("book-scrap");
    const said = f.monster ? `You landed ${f.name}! ${lbText(s.lb)}!`
      : isNew ? `A new fish for your catch book: ${f.name}!` : `Nice catch: a ${lbText(s.lb)} ${f.name}!`;
    note = { text: said, tone: "good" };
    showCard(f, s.lb, isNew, c.perfect === true);
    // a monster is not kept for the fire
    onCard = f.monster ? null : c;
    keptChoice = null;
    if (ui && !ui.book.hidden) renderBook();
  }

  // ---------------------------------------------------------------------------------------------- input

  function spaceDown(): void {
    if (ui && !ui.card.hidden) { hideCard(); return; }
    if (s.phase === "idle" || s.phase === "landed" || s.phase === "lost") startCharge("key");
    else if (s.phase === "bite") doStrike();
    else if (s.phase === "waiting" || s.phase === "nibble") {
      // KG16: in Advanced Space works the lure (Slow roll holds the reel); an early strike is the Strike button's
      if (s.mode !== "advanced") doStrike();
      else if (s.technique === "slow-roll") reelKey = true;
      else doTap();
    } else if (s.phase === "hooked") reelKey = true;
  }

  function spaceUp(): void {
    if (charging === "key") release();
    reelKey = false;
  }

  function onKey(e: KeyboardEvent): void {
    if (!ui || typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.code === "Space" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      if (e.type === "keyup") spaceUp();
      else if (!e.repeat) spaceDown();
      return;
    }
    // KG16: A and D (or the arrows) aim while charging and steer during the fight, in Advanced
    const dir = e.code === "KeyA" || e.key === "ArrowLeft" ? -1 : e.code === "KeyD" || e.key === "ArrowRight" ? 1 : 0;
    if (dir !== 0) {
      if (e.type === "keyup") {
        if (dir < 0) leftKey = false; else rightKey = false;
        return;
      }
      if (!advanced() || !(charging || s.phase === "hooked")) return;
      e.preventDefault();
      e.stopPropagation();
      if (dir < 0) leftKey = true; else rightKey = true;
      return;
    }
    if (e.type === "keydown" && advanced() && (e.code === "BracketLeft" || e.code === "BracketRight" || e.key === "[" || e.key === "]")) {
      e.preventDefault();
      e.stopPropagation();
      nudgeDrag(e.code === "BracketLeft" || e.key === "[" ? -1 : 1);
      return;
    }
    if (e.type === "keydown" && (e.key === "c" || e.key === "C") && s.phase === "hooked") {
      e.preventDefault();
      e.stopPropagation();
      doCut();
    }
  }

  function onBlur(): void {
    charging = null;
    reelKey = false;
    reelPointer = false;
    leftKey = rightKey = false;
  }

  function wire(u: Ui): void {
    const hold = (btn: HTMLButtonElement, down: () => void, up: () => void): void => {
      btn.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        btn.setPointerCapture(e.pointerId);
        down();
      });
      const end = (e: PointerEvent): void => {
        if (btn.hasPointerCapture(e.pointerId)) btn.releasePointerCapture(e.pointerId);
        up();
      };
      btn.addEventListener("pointerup", end);
      btn.addEventListener("pointercancel", end);
      btn.addEventListener("lostpointercapture", () => up());
    };
    hold(u.castBtn, () => startCharge("pointer"), () => { if (charging === "pointer") release(); });
    hold(u.reelBtn, () => { reelPointer = true; }, () => { reelPointer = false; });
    u.strikeBtn.addEventListener("pointerdown", (e) => { if (e.button === 0) { e.preventDefault(); doStrike(); } });
    u.tapBtn.addEventListener("pointerdown", (e) => { if (e.button === 0) { e.preventDefault(); doTap(); } });

    const onClick = (e: MouseEvent): void => {
      const t = e.target instanceof Element ? e.target : null;
      if (!t || ui !== u) return;
      // Enter on a focused button (a click with no pointer): Cast throws at a medium power, Strike strikes, Twitch taps
      const kb = e.detail === 0;
      if (t.closest("[data-fish-close]")) { close(); return; }
      const item = t.closest<HTMLElement>("[data-fish-pick-id]");
      if (item) { pickLure(item.dataset.fishPickId ?? ""); return; }
      const mode = t.closest<HTMLElement>("[data-fish-mode]");
      if (mode) { setMode(mode.dataset.fishMode === "advanced" ? "advanced" : "easy"); return; }
      const tech = t.closest<HTMLElement>("[data-fish-tech]");
      if (tech) { setTechnique(TECHNIQUES.find((x) => x === tech.dataset.fishTech)); return; }
      const drag = t.closest<HTMLElement>("[data-fish-drag]");
      if (drag) { nudgeDrag(Number(drag.dataset.fishDrag) < 0 ? -1 : 1); return; }
      if (t.closest("[data-fish-change]")) { setPicker(u.pick.hidden === true); return; }
      if (t.closest("[data-fish-book-close]")) { setBook(false); return; }
      if (t.closest("[data-fish-book]")) { setBook(u.book.hidden === true); return; }
      if (t.closest("[data-fish-keep]")) { keepFish(); return; }
      if (t.closest("[data-fish-release]")) { releaseFish(); return; }
      if (t.closest("[data-fish-done]")) { hideCard(); return; }
      if (t.closest("[data-fish-cut]")) { doCut(); return; }
      if (t.closest("[data-fish-in]")) { doReelIn(); return; }
      if (kb && t.closest("[data-fish-cast]")) { hideCard(); throwAt(0.65); return; }
      if (kb && t.closest("[data-fish-tap]")) { doTap(); return; }
      if (kb && t.closest("[data-fish-strike]")) doStrike();
    };
    u.panel.addEventListener("click", onClick);
    u.card.addEventListener("click", onClick);
    u.book.addEventListener("click", onClick);
  }

  // ---------------------------------------------------------------------------------------------- open, close, tick

  function open(): void {
    if (ui) { ui.panel.focus({ preventScroll: true }); return; }
    prefs = d.prefs();
    s = newFishing(d.style(), prefs);
    charge = 0;
    chargeT = 0;
    charging = null;
    reelKey = reelPointer = false;
    leftKey = rightKey = false;
    aim = 0;
    flight = 0;
    note = null;
    lureNote = null;
    lossDone = false;
    kept = null;
    onCard = null;
    keptChoice = null;
    tackleKey = "";
    needleDeg = ringK = Number.NaN;
    const a = document.activeElement;
    returnTo = a instanceof HTMLElement ? a : null;
    ui = build();
    wire(ui);
    renderPrefs(ui);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    window.addEventListener("blur", onBlur);
    render();
    ui.castBtn.focus({ preventScroll: true });
  }

  function close(): void {
    const u = ui;
    if (!u) return;
    ui = null;
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("keyup", onKey, true);
    window.removeEventListener("blur", onBlur);
    const had = u.panel.contains(document.activeElement) || u.card.contains(document.activeElement) || u.book.contains(document.activeElement);
    u.panel.remove();
    u.card.remove();
    u.book.remove();
    charging = null;
    reelKey = reelPointer = false;
    leftKey = rightKey = false;
    onCard = null;
    s = newFishing(s.style, prefs);
    if (d.gfx) { d.gfx.reset(true); d.gfx.setRod(null); }
    if (had && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
    returnTo = null;
    d.onClose();
  }

  function tick(dt: number): void {
    if (!ui) return;
    const h = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), 0.1);
    noteT += h;
    if (charging) {
      if (advanced()) {
        // KG16: the power sweeps up and down while held; A and D swing the aim
        chargeT += h;
        charge = sweep01(chargeT);
        aim = Math.max(-1, Math.min(1, aim + steerNow() * AIM_SPEED * h));
      } else charge = Math.min(1, charge + h / CHARGE_T);
    }
    if (flight > 0) {
      flight -= h;
      if (flight <= 0 && (s.phase === "waiting" || s.phase === "nibble")) playPlop(1);
    }
    s = step(s, h, reeling(), rand, steerNow());
    handle();
    const g = d.gfx;
    if (g) {
      g.setAdvanced(advanced() ? HOT_SPOTS[s.style] : null, charging && advanced() ? aim : null, reach(charge), s.phase === "hooked" ? s.run : 0);
      if (s.phase === "waiting" && flight <= 0) g.bobber("idle");
      else if (s.phase === "nibble") g.bobber("nibble");
      else if (s.phase === "bite") g.bobber("bite");
      else if (s.phase === "hooked") {
        g.bobber("hooked");
        g.fish(s.cast > 0 ? s.dist / s.cast : 0, s.tension, s.species?.id ?? "");
        const p = s.predator;
        if (p && (p.phase === "warn" || p.phase === "near")) g.predator(p.kind, "approach", g.bobberAt());
      }
    }
    if (s.phase === "hooked" && reeling()) {
      reelTick -= h;
      if (reelTick <= 0) { playReel(s.tension); reelTick = s.burst ? 0.14 : 0.075; }
    } else if (s.mode === "advanced" && s.technique === "slow-roll" && (s.phase === "waiting" || s.phase === "nibble") && reeling()) {
      // KG16: the slow roll's soft clicks
      reelTick -= h;
      if (reelTick <= 0) { playReel(0.15); reelTick = 0.16; }
    } else reelTick = 0;
    render();
  }

  return {
    open,
    close,
    isOpen: () => ui !== null,
    escape() {
      const u = ui;
      if (!u) return false;
      if (!u.pick.hidden) { setPicker(false); return true; }
      if (!u.book.hidden) { setBook(false); return true; }
      if (!u.card.hidden) { hideCard(); return true; }
      close();
      return true;
    },
    tick,
    probe() {
      const p = s.predator;
      const t = d.tackle();
      const lure = equippedLure(t);
      const near = s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite" || s.phase === "hooked";
      return {
        open: ui !== null,
        phase: ui ? s.phase : null,
        tension: s.tension,
        distance: s.dist,
        predator: p ? { kind: p.kind, phase: p.phase } : null,
        species: s.species?.id ?? null,
        charge,
        charging: charging !== null,
        card: !!ui && !ui.card.hidden,
        book: !!ui && !ui.book.hidden,
        lure: lure ? { id: lure.design.id, count: lure.count } : null,
        rod: equippedRod(t).id,
        picker: !!ui && !ui.pick.hidden,
        mode: prefs.mode,
        technique: prefs.technique,
        drag: prefs.drag,
        aim,
        hot: near ? s.hot?.id ?? null : null,
        work: s.work,
        kept: keptChoice,
      };
    },
    forceLand(speciesId, lb) {
      const f = [...SPECIES[s.style], ...MONSTERS[s.style]].find((x) => x.id === speciesId);
      if (!ui || !f || !(lb > 0)) return false;
      charging = null;
      reelKey = reelPointer = false;
      s = { ...s, phase: "landed", t: 0, species: f, lb, predator: null, loss: null, ev: [] };
      land();
      render();
      return true;
    },
  };
}
