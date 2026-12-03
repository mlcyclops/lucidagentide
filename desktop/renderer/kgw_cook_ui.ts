// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_cook_ui.ts - P-WORLDS.KG16 (ADR-0721): the cook panel by the campfire. While the avatar sits at
// the fire and the camera frames the spit, a panel sits at the bottom center of the stage (section.kgw-cook, the
// harmonica panel's place and size, data-cook-* hooks; every button carries data-cook-act), two columns:
// - the basket: what the larder holds (a small fish or game glyph, the name, the weight, the rarity), one picked;
//   empty, it says "Nothing to cook yet. Catch a fish or go hunting.";
// - the spit: a doneness strip of the 8 sectors around the spit (raw pink or pale, golden, then dark; the one over
//   the coals marked), a big grade word, the cue line (it always says what to do next), a flare-up warning and the
//   actions.
// Phases: pick (choose, then "Put it on the spit"; with the fire out, "Light the fire first" and Light the fire),
// cooking ("Turn it for me" on by default: auto turn and no flare-ups; off, hold Turn or Space to turn and Raise or R
// to lift the spit through flare-ups; "Take it off" or Enter any time), ready (the grade, "Eat it" or Enter, and for
// raw food "Put it back in the basket"), eating (d.onEat says how long; bites crunch meanwhile, then d.onEaten tells
// the find and the points) and result ("Delicious!", the find in its rarity color, "Cook another", "Done").
// P-WORLDS.KG18 (ADR-0733): food on the spit stays there until it is taken off. Closing the panel while it cooks
// ("Leave it roasting", the X, Esc, or walking off) leaves it roasting: the world's roast (d.roast(), kept by
// kgw_roast_hud.ts) keeps going, and the panel opens again at it, in the cooking phase, when the player comes back.
// The food leaves the larder only when it is eaten, so closing after taking it off keeps it in the basket. The rules live in
// kgw_cook.ts (the panel owns one CookState), the sounds in kgw_sound_camp.ts; the scene draws the spit from
// d.view() every tick. Keys are captured on the window in the capture phase while the panel is open, never while
// typing: Space turn (by hand), R raise, Enter take off or eat. Esc goes through the world's handler (escape()).

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { COOK_SECTORS, type CookGrade, type GameSpecies, type LarderItem, type SpitView } from "./kgw_camp_types.ts";
import {
  BURN_WARN, doneness, facingSector, LARDER_MAX, newCook, PERFECT_HI, RAW_UNDER, spitView, stepCook, takeFood, takeOff,
  type CookPrefs, type CookState, type Doneness, type LarderSave,
} from "./kgw_cook.ts";
import { speciesById } from "./kgw_fishing_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";
import { playBite, playFind, playFlare, startSizzle } from "./kgw_sound_camp.ts";

export interface KgwCookFind { label: string; rarity: KgwRarity; blurb: string }

export interface KgwCookDeps {
  stage: HTMLElement;
  /** The larder as saved. */
  larder(): LarderSave;
  /** The larder changed here (food eaten): the owner saves it. */
  setLarder(s: LarderSave): void;
  /** The fire pit is lit. */
  lit(): boolean;
  /** Light the fire (the panel's Light the fire button). */
  light(): void;
  /** Draw the spit (every tick while open; null: an empty spit). */
  view(v: SpitView | null, dt: number): void;
  /** The meal begins (the food already left the larder): returns how many seconds the eating takes. */
  onEat(food: LarderItem, grade: CookGrade): number;
  /** The meal is over: the owner rolls the find (eatFind), grants it and the points, and says what was found. */
  onEaten(food: LarderItem, grade: CookGrade): { find: KgwCookFind | null; points: number };
  /** The panel closed (its X, Done, Esc, or close()). */
  onClose(): void;
  /** The auto-turn switch, as saved. */
  prefs(): CookPrefs;
  setPrefs(p: CookPrefs): void;
  /** P-WORLDS.KG18: the roast already on the spit (the panel opens at it), or null. */
  roast(): CookState | null;
  /** Food went on the spit (the roast), or came off it (null); while the panel is closed the owner keeps it roasting. */
  setRoast(c: CookState | null): void;
}

export type KgwCookPhase = "pick" | "cooking" | "ready" | "eating" | "result";

export interface KgwCookProbe {
  open: boolean;
  phase: KgwCookPhase | null;
  /** The food on the spit, being eaten or just eaten; in the pick phase the picked item (larder ids). */
  food: string | null;
  /** The live grade while cooking, the final one after; null in the pick phase. */
  grade: CookGrade | null;
  /** The mean doneness (0 raw, 1 done). */
  mean: number;
  auto: boolean;
  /** A flare-up is burning. */
  flare: boolean;
  /** 0..1 how hard it sizzles. */
  sizzle: number;
}

export interface KgwCookPanel {
  /** The avatar sits at the fire to cook: the panel shows its basket. */
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the panel (true); false when it is closed. */
  escape(): boolean;
  /** Step the roast (call every frame while open, with seconds since the last frame). */
  tick(dt: number): void;
  probe(): KgwCookProbe;
}

type Tone = "" | "go" | "warn" | "bad" | "good";

const RARITY_LABEL: Readonly<Record<KgwRarity, string>> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };
const GRADE_LABEL: Readonly<Record<CookGrade, string>> = { raw: "Raw", rare: "Rare", done: "Done", perfect: "Perfect", charred: "Charred" };
const GAME_COLOR: Readonly<Record<GameSpecies, number>> = { deer: 0x9a5a35, turkey: 0xb5773d, rabbit: 0xb08463, boar: 0x7b4a33, fowl: 0xc07a3e };
const EMPTY_TEXT = "Nothing to cook yet. Catch a fish or go hunting.";
/** Seconds between bites while eating. */
const BITE_S = 0.9;
/** The mean dose past which the cue says "Almost there". */
const ALMOST = 0.8;

const hex = (c: number): string => `#${(c & 0xffffff).toString(16).padStart(6, "0")}`;
const lbText = (lb: number): string => `${lb >= 100 ? Math.round(lb) : lb.toFixed(1)} lb`;
const article = (w: string): string => (/^[aeiou]/i.test(w) ? "an" : "a");
/** "the largemouth bass", but a legendary fish's own name as it is ("Old Moss"). */
const theName = (f: LarderItem): string =>
  f.kind === "fish" && speciesById(f.species)?.rarity === "legendary" ? f.name : `the ${f.name.toLowerCase()}`;

/** A side-on fish, filled with currentColor; the eye stays dark (kgw_fishing's glyph). */
function fishSvg(): string {
  return `<svg class="kgw-cook-svg" viewBox="0 0 64 32" aria-hidden="true" focusable="false"><path fill="currentColor" d="M4 16C13 5 34 2 47 13l12-8-2 11 2 11-12-8C34 30 13 27 4 16z"/><path fill="currentColor" opacity=".55" d="M24 6c4-4 10-5 14-3l-3 5zM26 26c3 3 8 4 11 2l-4-4z"/><circle cx="13" cy="14" r="2.2" fill="#0b1630"/></svg>`;
}

/** A drumstick: the roast in currentColor, a pale bone with its knuckle. */
function gameSvg(): string {
  return `<svg class="kgw-cook-svg" viewBox="0 0 64 32" aria-hidden="true" focusable="false"><path fill="#efe6d2" d="M11 15h20v6H11z"/><circle cx="9.5" cy="14" r="3.6" fill="#efe6d2"/><circle cx="9.5" cy="22" r="3.6" fill="#efe6d2"/><ellipse cx="42" cy="17" rx="18" ry="12" transform="rotate(-12 42 17)" fill="currentColor"/><ellipse cx="39" cy="11.5" rx="8" ry="3.2" fill="#fff" opacity=".22"/></svg>`;
}

/** The color of a dose: raw (pale for fish, pink for game), golden at done, brown, then char. Stops are [dose, r, g, b]. */
const FISH_STOPS: readonly (readonly [number, number, number, number])[] = [[0, 0xee, 0xe3, 0xcf], [1, 0xd3, 0x9a, 0x3e], [1.3, 0x9a, 0x5a, 0x22], [1.6, 0x3a, 0x24, 0x14], [2, 0x1a, 0x12, 0x0c]];
const GAME_STOPS: readonly (readonly [number, number, number, number])[] = [[0, 0xe7, 0xa3, 0xa0], [1, 0xc8, 0x86, 0x2e], [1.3, 0x8a, 0x4f, 0x1f], [1.6, 0x3a, 0x24, 0x14], [2, 0x1a, 0x12, 0x0c]];

function doseColor(dose: number, game: boolean): string {
  const st = game ? GAME_STOPS : FISH_STOPS;
  const v = Math.min(2, Math.max(0, dose));
  for (let i = 1; i < st.length; i++) {
    const b = st[i]!;
    if (v > b[0] && i < st.length - 1) continue;
    const a = st[i - 1]!;
    const k = Math.min(1, Math.max(0, (v - a[0]) / (b[0] - a[0])));
    return `rgb(${Math.round(a[1] + (b[1] - a[1]) * k)} ${Math.round(a[2] + (b[2] - a[2]) * k)} ${Math.round(a[3] + (b[3] - a[3]) * k)})`;
  }
  return "rgb(26 18 12)";
}

function typing(t: EventTarget | null): boolean {
  return t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
}

function btn(act: string, label: string, o: { primary?: boolean; disabled?: boolean; title?: string; kbd?: string; hold?: boolean } = {}): string {
  return `<button type="button" class="btn-mini${o.primary ? " ok primary" : ""}${o.hold ? " kgw-cook-hold" : ""}" data-cook-act="${esc(act)}"${o.disabled ? " disabled" : ""} title="${esc(o.title ?? label)}"><span>${esc(label)}</span>${o.kbd ? `<kbd>${esc(o.kbd)}</kbd>` : ""}</button>`;
}

interface Ui {
  panel: HTMLElement;
  sub: HTMLElement;
  auto: HTMLButtonElement;
  count: HTMLElement;
  list: HTMLElement;
  food: HTMLElement;
  cells: HTMLElement[];
  grade: HTMLElement;
  cue: HTMLElement;
  flare: HTMLElement;
  result: HTMLElement;
  acts: HTMLElement;
  keys: HTMLElement;
}

export function createCookPanel(d: KgwCookDeps): KgwCookPanel {
  let ui: Ui | null = null;
  let phase: KgwCookPhase = "pick";
  let auto = true;
  let sel: string | null = null;
  let cook: CookState | null = null;
  let grade: CookGrade | null = null;
  const dn: Doneness = { min: 0, max: 0, mean: 0, grade: "raw" };
  let sizzle: { set(level: number): void; stop(): void } | null = null;
  let flaresSeen = 0;
  let turnKey = false, turnPtr = false, raiseKey = false, raisePtr = false;
  /** The input handed to stepCook (reused every frame). */
  const inp = { lit: false, turn: false, raised: false };
  /** Eating: seconds left, and until the next bite. */
  let eatLeft = 0, biteT = 0;
  /** What the cue says outside the cooking phase (set when something changes). */
  let staticCue = "";
  let staticTone: Tone = "";
  let lastLit: boolean | null = null;
  let lastSave: LarderSave | null = null;
  let lastTone: Tone | null = null;
  let lastHot = -1;
  let lastHeld = "";
  /** Each cell's last drawn dose (quantized), -1 when empty. */
  const lastQ = new Array<number>(COOK_SECTORS).fill(-2);
  let returnTo: HTMLElement | null = null;

  // ---------------------------------------------------------------------------------------------- the DOM

  function build(): Ui {
    const panel = document.createElement("section");
    panel.className = "kgw-cook";
    panel.tabIndex = -1;
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-modal", "false");
    panel.setAttribute("aria-label", "Cooking at the fire");
    let cells = "";
    for (let k = 0; k < COOK_SECTORS; k++) cells += `<span class="kgw-cook-sec" data-cook-sec="${k}"></span>`;
    panel.innerHTML = `
      <header class="kgw-cook-h">
        <span class="kgw-cook-mark" aria-hidden="true"></span>
        <b class="kgw-cook-title" title="Campfire cooking">Campfire cooking</b>
        <span class="kgw-cook-sub" data-cook-sub></span>
        <button type="button" class="kgw-cook-switch" role="switch" aria-checked="true" data-cook-act="auto" title="Turn it for me: the spit turns itself and nothing flares up"><i aria-hidden="true"></i><span>Turn it for me</span></button>
        <button type="button" class="viz-panel-btn" data-cook-act="close" aria-label="Close" title="Close (Esc). Food on the spit keeps roasting.">${icon("close", 12)}</button>
      </header>
      <div class="kgw-cook-grid">
        <div class="kgw-cook-basket">
          <p class="kgw-cook-lbl"><span>Your basket</span><b data-cook-count></b></p>
          <div class="kgw-cook-list" data-cook-list role="radiogroup" aria-label="Your basket"></div>
        </div>
        <div class="kgw-cook-spit">
          <p class="kgw-cook-food" data-cook-food></p>
          <div class="kgw-cook-strip" aria-hidden="true">${cells}</div>
          <b class="kgw-cook-grade" data-cook-grade></b>
          <p class="kgw-cook-cue" data-cook-cue aria-live="polite"></p>
          <p class="kgw-cook-flare" data-cook-flare role="alert" hidden></p>
          <div class="kgw-cook-result" data-cook-result hidden></div>
          <div class="kgw-cook-acts" data-cook-acts></div>
          <p class="kgw-cook-keys" data-cook-keys></p>
        </div>
      </div>`;
    d.stage.append(panel);
    const q = <E extends HTMLElement>(sel: string): E => {
      const el = panel.querySelector<E>(sel);
      if (!el) throw new Error(`kgw_cook_ui: missing ${sel}`);
      return el;
    };
    return {
      panel,
      sub: q("[data-cook-sub]"), auto: q("[data-cook-act=auto]"), count: q("[data-cook-count]"), list: q("[data-cook-list]"),
      food: q("[data-cook-food]"), cells: Array.from(panel.querySelectorAll<HTMLElement>("[data-cook-sec]")),
      grade: q("[data-cook-grade]"), cue: q("[data-cook-cue]"), flare: q("[data-cook-flare]"), result: q("[data-cook-result]"),
      acts: q("[data-cook-acts]"), keys: q("[data-cook-keys]"),
    };
  }

  const show = (el: HTMLElement, on: boolean): void => { if (el.hidden === on) el.hidden = !on; };
  const text = (el: HTMLElement, v: string): void => { if (el.textContent !== v) el.textContent = v; };

  const items = (): readonly LarderItem[] => d.larder().items;
  const selected = (): LarderItem | null => items().find((i) => i.id === sel) ?? null;

  /** The basket, redrawn when the larder, the pick or the phase changes. */
  function renderBasket(): void {
    const u = ui;
    if (!u) return;
    const save = d.larder();
    lastSave = save;
    const list = save.items;
    if (sel === null || !list.some((i) => i.id === sel)) sel = phase === "pick" ? (list[0]?.id ?? null) : sel;
    text(u.count, `${list.length}/${LARDER_MAX}`);
    if (!list.length) {
      u.list.innerHTML = `<p class="kgw-cook-empty" title="${esc(EMPTY_TEXT)}">${esc(EMPTY_TEXT)}</p>`;
      return;
    }
    const onSpit = phase !== "pick" ? cook?.food.id ?? null : null;
    u.list.innerHTML = list.map((it) => {
      const color = it.kind === "fish" ? speciesById(it.species)?.color ?? 0x8fb4d8 : GAME_COLOR[it.species as GameSpecies] ?? 0xb5773d;
      const on = it.id === (onSpit ?? sel);
      const tag = it.id === onSpit ? `<span class="kgw-cook-on">On the spit</span>` : `<span class="kgw-rar ${it.rarity}">${esc(RARITY_LABEL[it.rarity])}</span>`;
      return `<button type="button" class="kgw-cook-item" role="radio" aria-checked="${on}" data-cook-id="${esc(it.id)}"${phase !== "pick" ? " disabled" : ""} title="${esc(`${it.name}, ${lbText(it.lb)}`)}">
        <span class="kgw-cook-glyph ${it.kind} ${it.rarity}" style="color:${hex(color)}">${it.kind === "fish" ? fishSvg() : gameSvg()}</span>
        <span class="kgw-cook-name">${esc(it.name)}</span>
        <span class="kgw-cook-lb">${esc(lbText(it.lb))}</span>${tag}</button>`;
    }).join("");
  }

  /** The actions, the keys line and the cue outside cooking, redrawn on a phase, fire, switch or pick change. */
  function renderActs(focus = false): void {
    const u = ui;
    if (!u) return;
    const lit = d.lit();
    lastLit = lit;
    text(u.sub, lit ? "The fire is lit" : "The fire is out");
    u.auto.setAttribute("aria-checked", String(auto));
    u.auto.disabled = phase !== "pick" && phase !== "cooking";
    const food = cook?.food ?? null;
    let acts = "";
    let keys = "Esc: stop cooking.";
    staticTone = "";
    switch (phase) {
      case "pick": {
        const it = selected();
        if (!lit) {
          acts = btn("light", "Light the fire", { primary: true }) + btn("put", "Light the fire first", { disabled: true });
          staticCue = items().length ? "Light the fire first, then put something on the spit." : "Light the fire, then catch a fish or go hunting.";
          staticTone = "warn";
        } else {
          acts = btn("put", "Put it on the spit", { primary: true, disabled: !it });
          staticCue = it ? `Put ${theName(it)} on the spit.` : "Catch a fish or go hunting, then come back to cook.";
        }
        text(u.food, it ? `${it.name}, ${lbText(it.lb)}` : "The spit is empty");
        break;
      }
      case "cooking":
        acts = (auto ? "" : btn("turn", "Turn", { hold: true, kbd: "Space", title: "Hold to turn the spit" }))
          + btn("raise", "Raise", { hold: true, kbd: "R", title: "Hold to lift the spit away from the coals" })
          + (lit ? "" : btn("light", "Light the fire"))
          + btn("off", "Take it off", { primary: true, kbd: "Enter" })
          + btn("leave", "Leave it roasting", { title: "Close this and let it roast. Come back to the fire to check on it." }); // P-WORLDS.KG18
        keys = auto ? "Hold R to raise the spit. Enter: take it off. Esc: leave it roasting." : "Hold Space to turn, R to raise. Enter: take it off. Esc: leave it roasting.";
        break;
      case "ready":
        acts = btn("eat", "Eat it", { primary: true, kbd: "Enter" }) + (grade === "raw" ? btn("back", "Put it back in the basket") : "");
        staticCue = grade === "raw" ? "Still raw inside. Eat it anyway, or put it back for later."
          : grade === "rare" ? "A little underdone, but it will do."
          : grade === "charred" ? "Oops, a bit burnt. Still good to eat."
          : grade === "perfect" ? "Cooked to perfection!" : "Nicely done. Time to eat!";
        staticTone = grade === "perfect" ? "good" : grade === "raw" || grade === "charred" ? "warn" : "go";
        keys = "Enter: eat it. Esc: stop cooking.";
        break;
      case "eating":
        staticCue = food ? `Mmm... eating ${theName(food)}.` : "Mmm...";
        break;
      case "result":
        acts = btn("again", "Cook another", { primary: true }) + btn("done", "Done");
        break;
    }
    if (phase !== "pick" && food) text(u.food, `${food.name}, ${lbText(food.lb)}`);
    u.acts.innerHTML = acts;
    text(u.keys, keys);
    lastHeld = "";
    show(u.result, phase === "result");
    if (phase !== "cooking") show(u.flare, false);
    if (phase === "pick") {
      for (let k = 0; k < COOK_SECTORS; k++) { u.cells[k]!.style.background = ""; lastQ[k] = -1; }
      text(u.grade, "");
    } else if (grade && phase !== "cooking") text(u.grade, GRADE_LABEL[grade]);
    u.grade.dataset.grade = phase === "pick" ? "" : grade ?? "";
    if (focus) {
      u.acts.querySelector<HTMLButtonElement>(".primary:not(:disabled)")?.focus({ preventScroll: true });
      revealActs(u);
    }
  }

  /** P-WORLDS.KG18: a phase's actions are never left below the fold of the spit column (or, narrow, the grid) that
   *  scrolls inside the panel: the scroller moves just enough to show them. Only the panel's own scrollers move. */
  function revealActs(u: Ui): void {
    for (let a = u.acts.parentElement; a && a !== u.panel; a = a.parentElement) {
      if (a.scrollHeight <= a.clientHeight + 1) continue;
      const over = u.acts.getBoundingClientRect().bottom - a.getBoundingClientRect().bottom;
      if (over > 0) a.scrollTop += over + 4;
    }
  }

  function setPhase(p: KgwCookPhase): void {
    phase = p;
    renderBasket();
    renderActs(true);
  }

  /** The cooking cue (constant strings: it runs every frame). */
  function cookCue(c: CookState, lit: boolean): Tone {
    const u = ui!;
    let t: string, tone: Tone;
    if (!lit) { t = "The fire went out. Light it to keep cooking."; tone = "bad"; }
    else if (c.flare > 0 && !c.raised) { t = "Flare-up! Hold Raise (R) to lift the spit."; tone = "bad"; }
    else if (dn.grade === "charred" || dn.max > BURN_WARN) { t = "It's burning!"; tone = "bad"; }
    else if (dn.grade === "perfect") { t = "Perfect, take it off!"; tone = "good"; }
    else if (dn.max > PERFECT_HI && dn.min < RAW_UNDER) { t = "One side is done. Turn it so the rest cooks."; tone = "warn"; }
    else if (dn.max > PERFECT_HI) { t = "Done. Take it off before it burns."; tone = "warn"; }
    else if (dn.mean >= ALMOST) { t = "Almost there"; tone = "warn"; }
    else if (c.manual && !inp.turn) { t = "Hold Turn (or Space) to turn it so it cooks evenly."; tone = ""; }
    else if (c.manual) { t = "Keep it turning. Watch for flare-ups!"; tone = "go"; }
    else { t = "Roasting over the coals. It turns by itself."; tone = "go"; }
    text(u.cue, t);
    return tone;
  }

  /** The strip: each sector's color (redrawn when its dose moves a notch) and the one over the coals. */
  function drawStrip(c: CookState): void {
    const u = ui!;
    const game = c.food.kind === "game";
    for (let k = 0; k < COOK_SECTORS; k++) {
      const v = c.sectors[k]!;
      const q = Math.round(Math.min(2, v) * 50);
      if (q !== lastQ[k]) {
        lastQ[k] = q;
        u.cells[k]!.style.background = doseColor(v, game);
      }
    }
    const hot = phase === "cooking" ? facingSector(c) : -1;
    if (hot !== lastHot) {
      u.cells[lastHot]?.classList.remove("hot");
      u.cells[hot]?.classList.add("hot");
      lastHot = hot;
    }
  }

  // ---------------------------------------------------------------------------------------------- actions

  function putOn(): void {
    const it = selected();
    if (!it || !d.lit() || phase !== "pick") return;
    cook = newCook(it, { manual: !auto });
    grade = null;
    flaresSeen = 0;
    turnKey = turnPtr = raiseKey = raisePtr = false;
    sizzle?.stop();
    sizzle = startSizzle();
    d.setRoast(cook); // P-WORLDS.KG18: on the spit until it is taken off, the panel open or not
    setPhase("cooking");
  }

  function doTakeOff(): void {
    if (phase !== "cooking" || !cook) return;
    grade = takeOff(cook);
    cook.flare = 0;
    sizzle?.stop();
    sizzle = null;
    d.setRoast(null);
    setPhase("ready");
  }

  function doEat(): void {
    const c = cook;
    if (phase !== "ready" || !c || !grade) return;
    const t = takeFood(d.larder(), c.food.id);
    if (t.item) d.setLarder(t.save);
    const secs = d.onEat(c.food, grade);
    eatLeft = Number.isFinite(secs) && secs > 0 ? secs : 3;
    biteT = 0.25;
    setPhase("eating");
  }

  /** The meal is over: what was found, and the points. */
  function finishEating(): void {
    const c = cook;
    if (!c || !grade) return;
    const r = d.onEaten(c.food, grade);
    setPhase("result");
    const u = ui;
    if (!u) return;
    const head = grade === "charred" ? "A bit burnt, but tasty." : grade === "raw" || grade === "rare" ? "Still warm." : "Delicious!";
    staticCue = r.find ? "Something was hidden inside!" : "All gone. Cook another?";
    staticTone = "good";
    const pts = r.points > 0 ? `<p class="kgw-cook-pts">+${Math.round(r.points)} points</p>` : "";
    const f = r.find;
    const findHtml = f
      ? `<div class="kgw-cook-find ${f.rarity}">
          <p class="kgw-cook-find-t" title="${esc(`You found ${article(f.label)} ${f.label} inside!`)}">You found ${article(f.label)} <b>${esc(f.label)}</b> inside!</p>
          <span class="kgw-rar ${f.rarity}">${esc(RARITY_LABEL[f.rarity])}</span>
          ${f.blurb ? `<p class="kgw-cook-find-b">${esc(f.blurb)}</p>` : ""}
          <p class="kgw-cook-find-c">It is in your Chest of Wonders.</p>
        </div>`
      : `<p class="kgw-cook-nofind">Nothing hidden inside this time.</p>`;
    u.result.innerHTML = `<p class="kgw-cook-head">${esc(head)}</p>${pts}${findHtml}`;
    revealActs(u); // the find card pushed Cook another and Done down
    if (f) playFind(f.rarity);
  }

  function again(): void {
    cook = null;
    grade = null;
    sel = null;
    setPhase("pick");
  }

  function putBack(): void {
    if (phase !== "ready") return;
    sel = cook?.food.id ?? sel;
    cook = null;
    grade = null;
    setPhase("pick");
  }

  function toggleAuto(): void {
    if (phase !== "pick" && phase !== "cooking") return;
    auto = !auto;
    d.setPrefs({ v: 1, auto });
    if (cook && phase === "cooking") cook.manual = !auto;
    turnKey = turnPtr = false;
    renderActs();
  }

  // ---------------------------------------------------------------------------------------------- input

  function onKey(e: KeyboardEvent): void {
    if (!ui || typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
    const down = e.type === "keydown";
    if (e.code === "Space" || e.key === " ") {
      if (phase !== "cooking") return; // a focused button still clicks
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) turnKey = down && !!cook?.manual;
      return;
    }
    if (e.key === "r" || e.key === "R") {
      if (phase !== "cooking") return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) raiseKey = down;
      return;
    }
    if (e.key === "Enter" && down && !e.repeat && (phase === "cooking" || phase === "ready")) {
      e.preventDefault();
      e.stopPropagation();
      if (phase === "cooking") doTakeOff();
      else doEat();
    }
  }

  function onBlur(): void {
    turnKey = turnPtr = raiseKey = raisePtr = false;
  }

  function wire(u: Ui): void {
    u.panel.addEventListener("pointerdown", (e) => {
      const t = e.target instanceof Element ? e.target.closest<HTMLButtonElement>(".kgw-cook-hold") : null;
      if (!t || t.disabled || e.button !== 0) return;
      e.preventDefault();
      t.setPointerCapture(e.pointerId);
      if (t.dataset.cookAct === "turn") turnPtr = true;
      else raisePtr = true;
    });
    const up = (): void => { turnPtr = raisePtr = false; };
    u.panel.addEventListener("pointerup", up);
    u.panel.addEventListener("pointercancel", up);
    u.panel.addEventListener("lostpointercapture", up);
    u.panel.addEventListener("click", (e) => {
      const t = e.target instanceof Element ? e.target : null;
      if (!t || ui !== u) return;
      const item = t.closest<HTMLButtonElement>("[data-cook-id]");
      if (item) {
        if (phase === "pick" && !item.disabled) { sel = item.dataset.cookId ?? null; renderBasket(); renderActs(); }
        return;
      }
      const b = t.closest<HTMLButtonElement>("[data-cook-act]");
      if (!b || b.disabled) return;
      switch (b.dataset.cookAct) {
        case "close": case "done": case "leave": close(); break;
        case "auto": toggleAuto(); break;
        case "light": d.light(); renderActs(); break;
        case "put": putOn(); break;
        case "off": doTakeOff(); break;
        case "eat": doEat(); break;
        case "back": putBack(); break;
        case "again": again(); break;
        default: break;
      }
    });
  }

  // ---------------------------------------------------------------------------------------------- open, close, tick

  function open(): void {
    if (ui) { ui.panel.focus({ preventScroll: true }); return; }
    auto = d.prefs().auto;
    phase = "pick";
    cook = null;
    grade = null;
    sel = null;
    // P-WORLDS.KG18: back at a roast left on the spit: the panel opens at it, as it is now
    const left = d.roast();
    if (left) {
      cook = left;
      phase = "cooking";
      auto = !left.manual;
      sel = left.food.id;
      flaresSeen = left.flares;
      sizzle?.stop();
      sizzle = startSizzle();
    }
    turnKey = turnPtr = raiseKey = raisePtr = false;
    lastTone = null;
    lastHot = -1;
    lastHeld = "";
    lastQ.fill(-2);
    const a = document.activeElement;
    returnTo = a instanceof HTMLElement ? a : null;
    ui = build();
    wire(ui);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    window.addEventListener("blur", onBlur);
    renderBasket();
    renderActs(true);
    if (!ui.panel.contains(document.activeElement)) ui.panel.focus({ preventScroll: true });
  }

  function close(): void {
    const u = ui;
    if (!u) return;
    // a meal cut short still counts: the food already left the basket
    if (phase === "eating") finishEating();
    ui = null;
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("keyup", onKey, true);
    window.removeEventListener("blur", onBlur);
    sizzle?.stop();
    sizzle = null;
    const had = u.panel.contains(document.activeElement);
    u.panel.remove();
    // P-WORLDS.KG18: still cooking, it is left roasting (the owner keeps stepping and drawing it); else the spit empties
    const roasting = phase === "cooking" && cook !== null;
    cook = null;
    grade = null;
    phase = "pick";
    turnKey = turnPtr = raiseKey = raisePtr = false;
    if (!roasting) d.view(null, 0);
    if (had && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
    returnTo = null;
    d.onClose();
  }

  function tick(dt: number): void {
    const u = ui;
    if (!u) return;
    const h = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), 0.1);
    const lit = d.lit();
    if (lit !== lastLit) renderActs();
    if (d.larder() !== lastSave) renderBasket();
    let tone: Tone = staticTone;
    const c = cook;
    if (phase === "cooking" && c) {
      inp.lit = lit;
      inp.turn = c.manual && (turnKey || turnPtr);
      inp.raised = raiseKey || raisePtr;
      stepCook(c, h, inp, Math.random);
      if (c.flares !== flaresSeen) { flaresSeen = c.flares; playFlare(); }
      doneness(c, dn);
      sizzle?.set(c.sizzle);
      d.view(spitView(c, lit), h);
      drawStrip(c);
      text(u.grade, GRADE_LABEL[dn.grade]);
      if (u.grade.dataset.grade !== dn.grade) u.grade.dataset.grade = dn.grade;
      tone = cookCue(c, lit);
      const flaring = lit && c.flare > 0;
      show(u.flare, flaring);
      if (flaring) text(u.flare, c.raised ? "Flare-up! The spit is raised, it is safe." : "Flare-up! Raise the spit (R)!");
      const held = inp.turn ? (inp.raised ? "tr" : "t") : inp.raised ? "r" : "";
      if (held !== lastHeld) {
        lastHeld = held;
        u.acts.querySelector("[data-cook-act=turn]")?.classList.toggle("held", inp.turn);
        u.acts.querySelector("[data-cook-act=raise]")?.classList.toggle("held", inp.raised);
      }
    } else {
      text(u.cue, staticCue);
      if (phase === "ready" && c) {
        // off the fire: it stops sizzling
        c.sizzle = Math.max(0, c.sizzle - h * 1.5);
        c.flare = 0;
        doneness(c, dn);
        drawStrip(c);
        d.view(spitView(c, lit), h);
      } else d.view(null, h);
      if (phase === "eating") {
        biteT -= h;
        if (biteT <= 0) { playBite(); biteT += BITE_S; }
        eatLeft -= h;
        if (eatLeft <= 0) finishEating();
      }
    }
    if (tone !== lastTone) {
      lastTone = tone;
      u.panel.dataset.tone = tone;
    }
  }

  return {
    open,
    close,
    isOpen: () => ui !== null,
    escape() {
      if (!ui) return false;
      close();
      return true;
    },
    tick,
    probe() {
      const c = cook;
      if (c) doneness(c, dn);
      return {
        open: ui !== null,
        phase: ui ? phase : null,
        food: c?.food.id ?? (phase === "pick" ? sel : null),
        grade: phase === "cooking" && c ? dn.grade : grade,
        mean: c ? dn.mean : 0,
        auto,
        flare: !!c && phase === "cooking" && c.flare > 0 && c.lit,
        sizzle: c && (phase === "cooking" || phase === "ready") ? c.sizzle : 0,
      };
    },
  };
}
