// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_fishing.ts - P-WORLDS.KG7 (ADR-0713): fishing's HUD. While the avatar stands at the fishing spot
// a compact panel sits at the bottom center of the stage (above the hint line, clear of the water): a cue line that
// always says what to do next, the Cast button (hold it or Space to wind up, let go to throw) with a power bar, Strike
// (it pulses when the bobber goes under; a click or Space), Reel (hold it or Space) with the line's tension meter, its
// safe band and the fish's distance, and Cut the line (or C). When a predator comes for the fish a red alert row shows
// its warning and a big Cut the line button with the time left. A catch shows a card at the top center (the fish, its
// weight, rarity, a fun note, New! for a first catch, Keep fishing); the Catch book (a side panel at the right) shows
// every fish of this place: caught ones with their count and best weight, the others as a silhouette and "?".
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
// P-WORLDS.KG11 (ADR-0716): with the "bite-sense" perk the fish is picked (pickSpecies) and weighed when the bite comes,
// kept, and hooked at the strike, so the bite cue can honestly tell its size class ("Something huge!", "A big one!",
// "A good one", "A small nibble"). Without the perk the strike picks the fish as before (strike()).
//
// The rules live in kgw_fishing_model.ts; this module owns the state, steps it in tick(dt), plays the sounds
// (kgw_sound.ts) and drives the three.js half (kgw_fishing_gfx.ts) when one is given. Keys while open (a window
// listener in the capture phase, ignored while typing): Space (cast, strike, reel; it also closes the catch card) and C
// (cut the line); Esc goes through the world's handler, which calls escape(): the lure picker, the book, then the card,
// then fishing.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { KgwFishingGfx } from "./kgw_fishing_gfx.ts";
import {
  cast, castDistance, CHARGE_T, cut, CUT_WINDOW, lostLure, MONSTERS, newFishing, PREDATOR_NAME, reelIn, SAFE_HI, SAFE_LO, size01, SLACK_WARN, SPECIES,
  hook, pickSpecies, step, strike, weighFish,
  type CatchLog, type FishCatch, type FishPhase, type FishSpecies, type FishState, type FishStyle, type PredatorKind, type PredatorPhase,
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
  /** A fish was landed: the owner records it (recordCatch) and saves. */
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
}

const PLACE: Readonly<Record<FishStyle, string>> = { florida: "Cypress lake", ozarks: "Spring hollow", island: "The reef" };
const RARITY_LABEL: Readonly<Record<FishSpecies["rarity"], string>> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };

type Tone = "" | "go" | "warn" | "bad" | "good";

const hex = (c: number): string => `#${(c & 0xffffff).toString(16).padStart(6, "0")}`;
const lbText = (lb: number): string => `${lb >= 100 ? Math.round(lb) : lb.toFixed(1)} lb`;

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
  const rand = Math.random;

  const reeling = (): boolean => reelKey || reelPointer;
  const predName = (): string => PREDATOR_NAME[s.predator?.kind ?? "alligator"];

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
    panel.innerHTML = `
      <header class="kgw-fish-h">
        <span class="kgw-fish-mark" aria-hidden="true"></span>
        <b class="kgw-fish-title" title="Fishing">Fishing</b>
        <span class="kgw-fish-place" title="${esc(PLACE[style])}">${esc(PLACE[style])}</span>
        <button type="button" class="btn-mini kgw-fish-bookbtn" data-fish-book aria-expanded="false" title="Catch book"><span>Catch book</span><b data-fish-count>0/${total}</b></button>
        <button type="button" class="viz-panel-btn" data-fish-close aria-label="Stop fishing" title="Stop fishing (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-fish-tackle" data-fish-tackle>
        <div class="kgw-fish-tackle-info" data-fish-tackle-info></div>
        <button type="button" class="btn-mini kgw-fish-tackle-btn" data-fish-change aria-expanded="false" title="Change your lure"><span>Change</span></button>
      </div>
      <div class="kgw-fish-pick" data-fish-pick role="group" aria-label="Your lures" hidden></div>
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
        <span class="kgw-fish-gauge"><span class="kgw-fish-fill power" data-fish-charge-fill></span></span>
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
      <div class="kgw-fish-acts">
        <button type="button" class="btn-mini ok primary kgw-fish-big" data-fish-cast><span>Hold to cast</span></button>
        <button type="button" class="btn-mini kgw-fish-big kgw-fish-strike" data-fish-strike hidden><span>Strike!</span></button>
        <button type="button" class="btn-mini ok primary kgw-fish-big" data-fish-reel hidden><span>Hold to reel</span></button>
        <button type="button" class="btn-mini" data-fish-in hidden><span>Reel in</span></button>
        <button type="button" class="btn-mini kgw-fish-cut" data-fish-cut hidden><span>Cut the line</span></button>
      </div>
      <p class="kgw-fish-keys" title="Space: cast, strike and reel. C: cut the line. Esc: stop fishing.">Space: cast, strike and reel. C: cut the line. Esc: stop fishing.</p>`;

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
    };
  }

  const show = (el: HTMLElement, on: boolean): void => { if (el.hidden === on) el.hidden = !on; };
  const text = (el: HTMLElement, v: string): void => { if (el.textContent !== v) el.textContent = v; };
  const width = (el: HTMLElement, k: number): void => {
    const v = `${(Math.max(0, Math.min(1, k)) * 100).toFixed(1)}%`;
    if (el.style.width !== v) el.style.width = v;
  };

  function say(t: string, tone: Tone): void {
    note = { text: t, tone };
    noteT = 0;
  }

  /** What the cue line says now. */
  function cue(): { text: string; tone: Tone } {
    if (charging) return { text: charge >= 1 ? "Full power! Let go to cast." : "Winding up... let go to cast!", tone: "go" };
    switch (s.phase) {
      case "idle":
      case "landed":
      case "lost":
        return note ?? { text: "Hold Cast (or Space) to wind up, then let go to throw.", tone: "" };
      case "waiting":
        if (flight > 0) return { text: "Whoosh!", tone: "" };
        if (note && noteT < 2.5) return note;
        return { text: "Watch the bobber. Strike when it gets pulled under!", tone: "" };
      case "nibble":
        return { text: "A nibble... not yet! Wait for the big tug.", tone: "warn" };
      case "bite": {
        if (!kept) return { text: "Strike! Click Strike or press Space!", tone: "go" };
        const k = kept.f.monster ? "Something huge!"
          : kept.f.rarity === "rare" || kept.f.rarity === "legendary" || size01(kept.f, kept.lb) > 0.7 ? "A big one!"
          : kept.f.rarity === "common" && size01(kept.f, kept.lb) < 0.35 ? "A small nibble." : "A good one.";
        return { text: `${k} Strike! Click Strike or press Space!`, tone: "go" };
      }
      default: {
        const p = s.predator;
        if (p?.phase === "near") return { text: `The ${predName()} wants your fish! Cut the line, or reel it in fast!`, tone: "bad" };
        if (p?.phase === "warn") return { text: "Uh oh. Something big is moving in the water...", tone: "warn" };
        if (s.tension >= SAFE_HI) return { text: "Too tight! Let go of Reel!", tone: "bad" };
        // a warning said during the fight (the fish is too strong for the rod) shows for a moment
        if (note && noteT < 3) return note;
        if (s.slack >= SLACK_WARN) return { text: "Keep reeling, the line is going slack!", tone: "warn" };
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

  function render(): void {
    const u = ui;
    if (!u) return;
    renderTackle(u);
    const change = canChange();
    if (u.changeBtn.disabled === change) u.changeBtn.disabled = !change;
    if (!change && !u.pick.hidden) setPicker(false);
    show(u.lureNote, lureNote !== null);
    text(u.lureNote, lureNote ?? "");
    if (lureNote !== null && u.lureNote.title !== lureNote) u.lureNote.title = lureNote;
    const c = cue();
    text(u.cue, c.text);
    if (u.panel.dataset.tone !== c.tone) u.panel.dataset.tone = c.tone;
    const ready = s.phase === "idle" || s.phase === "landed" || s.phase === "lost";
    const out = s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite";
    const hooked = s.phase === "hooked";
    const pred = hooked ? s.predator : null;

    show(u.castBtn, ready);
    u.castBtn.classList.toggle("held", charging !== null);
    show(u.strikeBtn, out);
    u.strikeBtn.classList.toggle("primary", s.phase === "bite");
    u.strikeBtn.classList.toggle("ok", s.phase === "bite");
    u.strikeBtn.classList.toggle("go", s.phase === "bite");
    show(u.inBtn, out && s.phase !== "bite");
    show(u.reelBtn, hooked);
    u.reelBtn.classList.toggle("held", reeling());
    show(u.cutBtn, hooked && !pred);

    show(u.chargeRow, ready && charging !== null);
    if (charging) {
      width(u.chargeFill, charge);
      text(u.chargeVal, `${castDistance(charge).toFixed(0)} m`);
    }
    show(u.lineRow, hooked);
    if (hooked) {
      width(u.lineFill, s.tension);
      const zone = s.tension >= SAFE_HI ? "hot" : s.tension < SAFE_LO ? "slack" : "ok";
      if (u.lineFill.dataset.zone !== zone) u.lineFill.dataset.zone = zone;
      text(u.lineVal, `${s.dist.toFixed(1)} m`);
    }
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

  function showCard(f: FishSpecies, lb: number, isNew: boolean): void {
    const u = ui;
    if (!u) return;
    const e = d.log()[f.id];
    const best = e && !isNew ? `Your best: ${lbText(Math.max(e.best, lb))}. Caught ${e.count} ${e.count === 1 ? "time" : "times"}.` : "";
    // a monster's card: its own title, the name big, a Monster tag (kgw_fishing_hud.css)
    const monster = f.monster === true;
    u.card.innerHTML = `
      <span class="kgw-fish-pic ${monster ? "legendary" : f.rarity}" style="color:${hex(f.color)}">${fishSvg("kgw-fish-svg")}</span>
      <div class="kgw-fish-card-t">
        <span class="kgw-fish-k">${monster ? "Legend of the deep!" : "You caught"}</span>
        <b class="kgw-fish-name" title="${esc(f.name)}">${esc(f.name)}</b>
        <div class="kgw-fish-tags">
          <span class="kgw-rar ${monster ? "legendary" : f.rarity}">${monster ? "Monster" : esc(RARITY_LABEL[f.rarity])}</span>
          ${isNew ? `<span class="kgw-fish-new">New!</span>` : ""}
          <b class="kgw-fish-lb">${esc(lbText(lb))}</b>
        </div>
        <p class="kgw-fish-note">${esc(f.note)}</p>
        ${best ? `<p class="kgw-fish-best">${esc(best)}</p>` : ""}
        <div class="kgw-fish-card-acts">
          <button type="button" class="btn-mini ok primary" data-fish-keep><span>Keep fishing</span></button>
          <button type="button" class="btn-mini" data-fish-book><span>Catch book</span></button>
        </div>
      </div>`;
    u.card.classList.toggle("legendary", f.rarity === "legendary" && !monster);
    u.card.classList.toggle("monster", monster);
    u.card.hidden = false;
    u.card.querySelector<HTMLElement>("[data-fish-keep]")?.focus({ preventScroll: true });
  }

  function hideCard(): void {
    const u = ui;
    if (!u || u.card.hidden) return;
    const had = u.card.contains(document.activeElement);
    u.card.hidden = true;
    u.card.innerHTML = "";
    if (had) u.castBtn.focus({ preventScroll: true });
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
  }

  function release(): void {
    if (!charging) return;
    charging = null;
    throwAt(charge);
  }

  function throwAt(c: number): void {
    const t = d.tackle();
    drawTackle(t);
    const next = cast(s, c, rand, { tackle: tackleFor(t), night: d.night() });
    if (!next.ev.includes("cast")) return;
    s = next;
    note = null;
    lureNote = null;
    lossDone = false;
    kept = null;
    playCast();
    const ms = 500 + 40 * s.cast;
    flight = ms / 1000;
    const g = d.gfx;
    if (g) g.cast(g.target(s.cast), ms);
  }

  function doStrike(): void {
    if (!(s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite")) return;
    // bite-sense: hook the fish the cue told about (strike() would pick a new one); an early strike stays strike()
    s = s.phase === "bite" && kept ? hook(s, kept.f, kept.lb, rand) : strike(s, rand);
    kept = null;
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
            const f = pickSpecies(s.style, rand, s.charge, s.tackle);
            kept = { f, lb: weighFish(f, rand, s.tackle.mods.sizeBias) };
          }
          break;
        case "early": say("Too early! The fish got shy. Wait for the big tug.", "warn"); break;
        case "hook": playSplash(0.7); if (g) g.splash(g.bobberAt(), 0.7); break;
        case "missed": kept = null; playPlop(0.5); g?.reset(); say("Too slow! The fish stole the bait. Cast again.", "warn"); break;
        case "warn": if (kind) playPredator(kind, "warn"); break;
        case "snap": playSnap(); g?.reset(); say("Snap! The line broke. Let go of Reel when the line turns red.", "bad"); break;
        case "slack": playPlop(0.5); g?.reset(); say("The line went slack and the fish slipped off. Keep reeling!", "warn"); break;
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
    d.onCatch({ species: f.id, lb: s.lb });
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
    showCard(f, s.lb, isNew);
    if (ui && !ui.book.hidden) renderBook();
  }

  // ---------------------------------------------------------------------------------------------- input

  function spaceDown(): void {
    if (ui && !ui.card.hidden) { hideCard(); return; }
    if (s.phase === "idle" || s.phase === "landed" || s.phase === "lost") startCharge("key");
    else if (s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite") doStrike();
    else if (s.phase === "hooked") reelKey = true;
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

    const onClick = (e: MouseEvent): void => {
      const t = e.target instanceof Element ? e.target : null;
      if (!t || ui !== u) return;
      // Enter on a focused button (a click with no pointer): Cast throws at a medium power, Strike strikes
      const kb = e.detail === 0;
      if (t.closest("[data-fish-close]")) { close(); return; }
      const item = t.closest<HTMLElement>("[data-fish-pick-id]");
      if (item) { pickLure(item.dataset.fishPickId ?? ""); return; }
      if (t.closest("[data-fish-change]")) { setPicker(u.pick.hidden === true); return; }
      if (t.closest("[data-fish-book-close]")) { setBook(false); return; }
      if (t.closest("[data-fish-book]")) { setBook(u.book.hidden === true); return; }
      if (t.closest("[data-fish-keep]")) { hideCard(); return; }
      if (t.closest("[data-fish-cut]")) { doCut(); return; }
      if (t.closest("[data-fish-in]")) { doReelIn(); return; }
      if (kb && t.closest("[data-fish-cast]")) { hideCard(); throwAt(0.65); return; }
      if (kb && t.closest("[data-fish-strike]")) doStrike();
    };
    u.panel.addEventListener("click", onClick);
    u.card.addEventListener("click", onClick);
    u.book.addEventListener("click", onClick);
  }

  // ---------------------------------------------------------------------------------------------- open, close, tick

  function open(): void {
    if (ui) { ui.panel.focus({ preventScroll: true }); return; }
    s = newFishing(d.style());
    charge = 0;
    charging = null;
    reelKey = reelPointer = false;
    flight = 0;
    note = null;
    lureNote = null;
    lossDone = false;
    kept = null;
    tackleKey = "";
    const a = document.activeElement;
    returnTo = a instanceof HTMLElement ? a : null;
    ui = build();
    wire(ui);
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
    s = newFishing(s.style);
    if (d.gfx) { d.gfx.reset(true); d.gfx.setRod(null); }
    if (had && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
    returnTo = null;
    d.onClose();
  }

  function tick(dt: number): void {
    if (!ui) return;
    const h = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), 0.1);
    noteT += h;
    if (charging) charge = Math.min(1, charge + h / CHARGE_T);
    if (flight > 0) {
      flight -= h;
      if (flight <= 0 && (s.phase === "waiting" || s.phase === "nibble")) playPlop(1);
    }
    s = step(s, h, reeling(), rand);
    handle();
    const g = d.gfx;
    if (g) {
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
      };
    },
  };
}
