// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_hunt.ts - P-WORLDS.KG16 (ADR-0721): bow hunting's HUD. While the avatar hunts in the woods behind
// the cabin a reticle follows the pointer over the stage (a crosshair that tightens as the bow draws and turns gold
// when easy aim locks onto an animal); holding the left button or Space draws the bow and letting go shoots. The right
// button is left alone, so the scene's right-drag still turns the camera. A compact panel at the bottom center holds
// the cue line (it always says what to do next), the draw meter, three small switches (Easy aim, Arrow path, Slow
// motion; saved by the owner through options() and setOptions()), the tally of animals bagged this trip and Done (Esc).
// A hit shows a card at the top center ("You bagged a wild turkey! 14.2 lb", the rarity, whether it went into the
// basket) that hides itself after CARD_S seconds; an animal off the screen gets an arrow at the stage's edge.
//
// The rules live in kgw_hunt_model.ts; this module owns the state and steps it in tick(dt): the aim from the last
// pointer position (d.aim), easy aim's snap (aimAssist), the model step, then the frame's HuntView for the scene
// (d.view). Slow motion: while the bow is fully drawn, time runs at SLOW_K for at most SLOW_MAX real seconds (the
// scaled dt goes to the model and the view). Keys while open (a window listener in the capture phase, ignored while
// typing): Space draws and shoots; Esc goes through the world's handler, which calls escape(): a draw is let down,
// then the card closes, then hunting.

import { esc } from "./format.ts";
import { GAME_BODY, type AnimalState, type GameSpecies, type HuntArea, type HuntView, type Vec3 } from "./kgw_camp_types.ts";
import type { FishStyle } from "./kgw_fishing_model.ts";
import {
  aimAssist, animalById, ARROW_FADE_S, gameDef, huntView, loose, MIN_DRAW, newHunt, pathOf, seededRand, startDraw, stepHunt, stopDraw,
  type HuntAnimal, type HuntEvent, type HuntOptions, type HuntState, type Rand,
} from "./kgw_hunt_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";
import { playArrowHit, playBowDraw, playBowRelease } from "./kgw_sound_camp.ts";

export interface KgwHuntDeps {
  stage: HTMLElement;
  style(): FishStyle;
  /** Where the animals live (read when hunting opens). */
  area(): HuntArea;
  /** The avatar (the hunter) now. */
  hunter(): { x: number; z: number; moving: boolean };
  /** The scene's ray from the camera through a client point, turned into a shot from the bow; null when it has none. */
  aim(clientX: number, clientY: number): { origin: Vec3; dir: Vec3 } | null;
  /** A world point in stage pixels; `on` is false off the screen or behind the camera (then x, y still point the way). */
  project(p: Vec3): { x: number; y: number; on: boolean };
  /** The frame to draw (null clears it), with the (slow motion scaled) seconds it covers. */
  view(v: HuntView | null, dt: number): void;
  /** An animal was bagged: the owner keeps it for the fire (or not, when the basket is full) and gives the points. */
  onBag(a: { species: GameSpecies; name: string; lb: number; rarity: KgwRarity }): "kept" | "full";
  /** Hunting closed (Done, Esc, or close()). */
  onClose(): void;
  options(): HuntOptions;
  setOptions(o: HuntOptions): void;
  /** Seeds the woods (tests, the demo); a fresh hunt otherwise. */
  seed?: number;
  /** P-WORLDS.KG19 (ADR-0734): something no arrow hurts (the Sasquatch) sees a flying arrow's next step: the cue line
   *  to say when it reacts, and whether the arrow is used up (caught, glanced off); null when the arrow misses it. */
  ward?(id: number, x0: number, y0: number, z0: number, x1: number, y1: number, z1: number): { cue: string; stop: boolean } | null;
}

export interface KgwHuntProbe {
  open: boolean;
  draw: number;
  drawing: boolean;
  animals: { id: number; species: GameSpecies; state: AnimalState; x: number; z: number }[];
  arrows: number;
  target: number | null;
  bagged: number;
  /** The last shot: "hit:<species>:<kept|full>" or "miss"; null before the first. */
  last: string | null;
}

export interface KgwHunt {
  /** The avatar is at the hunting spot with the bow: the HUD shows and the woods fill. */
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: lets a draw down, else closes the card, else hunting (true); false when hunting is closed. */
  escape(): boolean;
  /** Step the hunt (every frame while open, seconds since the last frame). */
  tick(dt: number): void;
  probe(): KgwHuntProbe;
}

/** Seconds the bag card stays up. */
const CARD_S = 4;
/** Seconds a said line (a hit, a miss, a flight) holds the cue. */
const NOTE_S = 2.5;
/** Slow motion: the time scale and its longest stretch (real seconds). */
const SLOW_K = 0.5;
const SLOW_MAX = 2;
/** Points on the predicted path. */
const PATH_N = 36;
/** The bow creaks at these draw levels. */
const CREAKS: readonly number[] = [0, 0.5, 1];
/** Edge arrows: how many, and their inset from the stage's edge (px). */
const EDGES = 5;
const EDGE_M = 22;

const PLACE: Readonly<Record<FishStyle, string>> = { florida: "The pine woods", ozarks: "The oak hollow", island: "The jungle edge" };
const RARITY_LABEL: Readonly<Record<KgwRarity, string>> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };
const EMPTY_AREA: HuntArea = { cx: 0, cz: 0, r: 0, canStand: () => false };

type Tone = "" | "go" | "warn" | "good";

const lbText = (lb: number): string => `${lb >= 100 ? Math.round(lb) : lb.toFixed(1)} lb`;
/** "wild turkey", "trophy white-tailed deer". */
const nameOf = (a: HuntAnimal): string => `${a.trophy ? "trophy " : ""}${gameDef(a.species).name.toLowerCase()}`;

function typing(t: EventTarget | null): boolean {
  return t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
}

/** The pointer is over the world itself (not the HUD or another control on the stage). */
function onField(t: EventTarget | null): boolean {
  // (the whole world view is a dialog, so dialogs are named by the stage's own panels, not by role)
  return t instanceof Element && !t.closest(".kgw-hunt, .kgw-hunt-card, button, a, input, select, textarea, .kgw-guide, .kgw-leaf, .kgw-chest, [role='menu']");
}

/** A small arrowhead, filled with currentColor. */
const ARROW_SVG = `<svg class="kgw-hunt-glyph" viewBox="0 0 32 32" aria-hidden="true" focusable="false"><path fill="currentColor" d="M27 5l-3 10-3-3L8 25l-1.5-1.5L19.5 10.5l-3-3z"/><path fill="currentColor" opacity=".55" d="M8 25l-3 2 1-4zM6 21l-2-2 3-1zM11 26l-2 2 1-3z"/></svg>`;

function switchHtml(key: keyof Omit<HuntOptions, "v">, label: string, tip: string): string {
  return `<button type="button" class="kgw-hunt-sw" role="switch" aria-checked="false" data-hunt-opt="${key}" title="${esc(tip)}"><span>${esc(label)}</span></button>`;
}

interface Ui {
  panel: HTMLElement;
  card: HTMLElement;
  reticle: HTMLElement;
  edges: HTMLElement[];
  cue: HTMLElement;
  fill: HTMLElement;
  val: HTMLElement;
  tally: HTMLElement;
  sws: HTMLButtonElement[];
  slowSw: HTMLButtonElement;
}

export function createHunt(d: KgwHuntDeps): KgwHunt {
  let ui: Ui | null = null;
  let s: HuntState = newHunt("florida", EMPTY_AREA, 1);
  let rand: Rand = Math.random;
  let opts: HuntOptions = d.options();
  let holding: "key" | "pointer" | null = null;
  /** The click that ends a pointer draw is the bow's, not the scene's. */
  let swallow = false;
  /** The pointer: client and stage coordinates, and whether it is over the world. */
  const ptr = { cx: 0, cy: 0, x: 0, y: 0, over: true };
  let slowT = 0;
  let slow = false;
  let creak = 0;
  let note: { text: string; tone: Tone } | null = null;
  let noteT = 0;
  let cardT = 0;
  let bagged = 0;
  let last: string | null = null;
  let target: number | null = null;
  let returnTo: HTMLElement | null = null;
  /** The frame's aim (the scene's, with easy aim's dir) and the predicted path. */
  const aimBuf: { origin: Vec3; dir: Vec3 } = { origin: [0, 0, 0], dir: [0, 0, 1] };
  const pathBuf: number[] = [];
  const ctr: [number, number, number] = [0, 0, 0];
  /** What the cue says now, and the "Locked on" line cached for its animal. */
  let cueText = "";
  let cueTone: Tone = "";
  let lockId: number | null = null;
  let lockText = "";
  let lockFull = "";
  /** What the DOM shows now (written only when these change). */
  let rx = NaN, ry = NaN, rg = NaN, rl = false;
  let shownDraw = -1, shownPct = -1;
  const edgeAt = new Float64Array(EDGES * 3).fill(NaN);

  // ---------------------------------------------------------------------------------------------- the DOM

  function build(): Ui {
    const style = s.style;
    const panel = document.createElement("section");
    panel.className = "kgw-hunt";
    panel.tabIndex = -1;
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-modal", "false");
    panel.setAttribute("aria-label", `Hunting in ${PLACE[style]}`);
    const keys = "Hold the left button or Space to draw, let go to shoot. Right-drag turns the camera. Esc: done.";
    panel.innerHTML = `
      <header class="kgw-hunt-h">
        <span class="kgw-hunt-mark" aria-hidden="true"></span>
        <b class="kgw-hunt-title" title="Hunting">Hunting</b>
        <span class="kgw-hunt-place" title="${esc(PLACE[style])}">${esc(PLACE[style])}</span>
        <span class="kgw-hunt-tally" data-hunt-tally title="Animals bagged this trip">Bagged 0</span>
        <button type="button" class="btn-mini kgw-hunt-done" data-hunt-done title="Stop hunting (Esc)"><span>Done</span></button>
      </header>
      <p class="kgw-hunt-cue" data-hunt-cue aria-live="polite"></p>
      <div class="kgw-hunt-meter">
        <span class="kgw-hunt-ml">Draw</span>
        <span class="kgw-hunt-gauge"><span class="kgw-hunt-fill" data-hunt-fill></span></span>
        <b class="kgw-hunt-mv" data-hunt-val>0%</b>
      </div>
      <div class="kgw-hunt-opts" role="group" aria-label="Hunting options">
        ${switchHtml("easy", "Easy aim", "Easy aim: your aim snaps toward a nearby animal and hits are easier")}
        ${switchHtml("path", "Arrow path", "Arrow path: shows where the arrow will fly while you draw")}
        ${switchHtml("slow", "Slow motion", "Slow motion: time slows for a moment at full draw")}
      </div>
      <p class="kgw-hunt-keys" title="${esc(keys)}">${esc(keys)}</p>`;

    const card = document.createElement("section");
    card.className = "kgw-hunt-card";
    card.hidden = true;
    card.setAttribute("role", "status");
    card.setAttribute("aria-live", "polite");

    const reticle = document.createElement("div");
    reticle.className = "kgw-hunt-reticle";
    reticle.setAttribute("aria-hidden", "true");
    reticle.innerHTML = "<i></i><i></i><i></i><i></i><b></b>";

    const edges: HTMLElement[] = [];
    for (let i = 0; i < EDGES; i++) {
      const e = document.createElement("div");
      e.className = "kgw-hunt-edge";
      e.setAttribute("aria-hidden", "true");
      e.hidden = true;
      edges.push(e);
    }

    d.stage.append(reticle, ...edges, panel, card);
    const q = <E extends HTMLElement>(sel: string): E => {
      const el = panel.querySelector<E>(sel);
      if (!el) throw new Error(`kgw_hunt: missing ${sel}`);
      return el;
    };
    const sws = [...panel.querySelectorAll<HTMLButtonElement>("[data-hunt-opt]")];
    return {
      panel, card, reticle, edges,
      cue: q("[data-hunt-cue]"), fill: q("[data-hunt-fill]"), val: q("[data-hunt-val]"), tally: q("[data-hunt-tally]"),
      sws, slowSw: q("[data-hunt-opt='slow']"),
    };
  }

  function renderOpts(u: Ui): void {
    for (const b of u.sws) {
      const k = b.dataset.huntOpt;
      const on = k === "easy" ? opts.easy : k === "path" ? opts.path : k === "slow" ? opts.slow : false;
      b.setAttribute("aria-checked", String(on));
    }
  }

  function toggle(k: string | undefined): void {
    if (k === "easy") opts = { ...opts, easy: !opts.easy };
    else if (k === "path") opts = { ...opts, path: !opts.path };
    else if (k === "slow") opts = { ...opts, slow: !opts.slow };
    else return;
    d.setOptions(opts);
    if (ui) renderOpts(ui);
  }

  function say(text: string, tone: Tone): void {
    note = { text, tone };
    noteT = 0;
  }

  // ---------------------------------------------------------------------------------------------- the card

  function showCard(a: HuntAnimal, res: "kept" | "full"): void {
    const u = ui;
    if (!u) return;
    const n = nameOf(a);
    const line = `You bagged ${/^[aeiou]/.test(n) ? "an" : "a"} ${n}!`;
    const rar = a.trophy ? "Trophy" : RARITY_LABEL[a.rarity];
    const basket = res === "kept" ? "Added to your basket" : "Your basket is full. Cook something first.";
    u.card.innerHTML = `
      <span class="kgw-hunt-card-pic ${a.rarity}">${ARROW_SVG}</span>
      <div class="kgw-hunt-card-t">
        <p class="kgw-hunt-card-line" title="${esc(`${line} ${lbText(a.lb)}`)}"><b class="kgw-hunt-card-name">${esc(line)}</b><b class="kgw-hunt-card-lb">${esc(lbText(a.lb))}</b></p>
        <div class="kgw-hunt-card-tags"><span class="kgw-rar ${a.rarity}">${esc(rar)}</span></div>
        <p class="kgw-hunt-card-basket${res === "full" ? " full" : ""}" title="${esc(basket)}">${esc(basket)}</p>
      </div>`;
    u.card.classList.toggle("legendary", a.rarity === "legendary");
    u.card.hidden = false;
    cardT = 0;
  }

  function hideCard(): void {
    const u = ui;
    if (!u || u.card.hidden) return;
    u.card.hidden = true;
    u.card.innerHTML = "";
  }

  // ---------------------------------------------------------------------------------------------- the bow

  /** The aim through the pointer now (into aimBuf, with easy aim's snap; the target too); false when there is none. */
  function aimNow(): boolean {
    target = null;
    const a = d.aim(ptr.cx, ptr.cy);
    if (!a) return false;
    aimBuf.origin = a.origin;
    aimBuf.dir = a.dir;
    if (opts.easy) {
      const as = aimAssist(s, a, opts);
      aimBuf.dir = as.dir;
      target = as.target;
    }
    return true;
  }

  function begin(by: "key" | "pointer"): void {
    if (holding) return;
    holding = by;
    startDraw(s);
    slowT = 0;
    creak = 0;
  }

  function cancel(): void {
    holding = null;
    stopDraw(s);
  }

  function shoot(): void {
    if (!holding) return;
    holding = null;
    if (!s.drawing) return;
    const drawn = s.draw;
    if (!aimNow()) { stopDraw(s); return; }
    if (loose(s, aimBuf, opts)) playBowRelease();
    else if (drawn < MIN_DRAW) say("Draw a little longer to shoot.", "warn");
  }

  function bag(a: HuntAnimal): void {
    const g = gameDef(a.species);
    const res = d.onBag({ species: a.species, name: g.name, lb: a.lb, rarity: a.rarity });
    bagged++;
    last = `hit:${a.species}:${res}`;
    if (ui) ui.tally.textContent = `Bagged ${bagged}`;
    showCard(a, res);
    say("Got it! Nice shot.", "good");
  }

  function handle(e: HuntEvent): void {
    switch (e.kind) {
      case "hit": {
        playArrowHit("animal");
        const a = animalById(s, e.animal);
        if (a) bag(a);
        break;
      }
      case "miss": {
        // an arrow that flew out of range is gone without a sound
        const r = s.arrows.find((x) => x.id === e.arrow);
        if (r) playArrowHit("ground");
        if (last === "sasquatch" && noteT < NOTE_S) break; // P-WORLDS.KG19: what it did to the arrow stays said
        last = "miss";
        say("Missed. Aim a little higher for far shots.", "warn");
        break;
      }
      case "flee":
        if (!((note?.tone === "good" || last === "sasquatch") && noteT < NOTE_S)) say("It ran off. Wait for it to settle.", "warn");
        break;
      default:
        break;
    }
  }

  // ---------------------------------------------------------------------------------------------- render

  /** What the cue line says now (into cueText and cueTone). */
  function cue(visible: number): void {
    if (note && noteT < NOTE_S) { cueText = note.text; cueTone = note.tone; return; }
    const t = animalById(s, target);
    if (t) {
      if (lockId !== t.id) {
        lockId = t.id;
        lockText = `Locked on: ${nameOf(t)}`;
        lockFull = `${lockText}. Let go to shoot!`;
      }
      cueText = s.drawing && s.draw >= 1 ? lockFull : lockText;
      cueTone = "go";
      return;
    }
    if (s.drawing) {
      cueText = s.draw >= 1 ? "Full draw! Let go to shoot." : "Drawing... let go to shoot.";
      cueTone = s.draw >= 1 ? "go" : "";
      return;
    }
    cueText = visible > 0 ? "Hold to draw, let go to shoot" : "Find an animal in the woods";
    cueTone = "";
  }

  /** Edge arrows for the animals off the screen; returns how many live animals are on it. */
  function markers(u: Ui, w: number, h: number): number {
    let visible = 0;
    let k = 0;
    const hw = w / 2, hh = h / 2;
    for (let i = 0; i < s.animals.length; i++) {
      const a = s.animals[i]!;
      if (a.state === "down" || a.state === "gone") continue;
      ctr[0] = a.x;
      ctr[1] = GAME_BODY[a.species].cy * a.scale;
      ctr[2] = a.z;
      const p = d.project(ctr);
      if (p.on && p.x >= EDGE_M && p.x <= w - EDGE_M && p.y >= EDGE_M && p.y <= h - EDGE_M) { visible++; continue; }
      const el = u.edges[k];
      if (!el) continue;
      const dx = p.x - hw, dy = p.y - hh;
      const ax = Math.abs(dx), ay = Math.abs(dy);
      const f = Math.min(ax > 1e-6 ? (hw - EDGE_M) / ax : Infinity, ay > 1e-6 ? (hh - EDGE_M) / ay : Infinity);
      const ex = Math.round(hw + dx * (Number.isFinite(f) ? f : 0));
      const ey = Math.round(hh + dy * (Number.isFinite(f) ? f : 0));
      const ang = Math.round(Math.atan2(dy, dx) * 50) / 50;
      if (el.hidden) el.hidden = false;
      if (edgeAt[k * 3] !== ex || edgeAt[k * 3 + 1] !== ey || edgeAt[k * 3 + 2] !== ang) {
        edgeAt[k * 3] = ex; edgeAt[k * 3 + 1] = ey; edgeAt[k * 3 + 2] = ang;
        el.style.transform = `translate(${ex}px, ${ey}px) rotate(${ang}rad)`;
      }
      k++;
    }
    for (; k < u.edges.length; k++) {
      const el = u.edges[k]!;
      if (!el.hidden) el.hidden = true;
    }
    return visible;
  }

  function render(u: Ui, w: number, h: number): void {
    cue(markers(u, w, h));
    if (u.cue.textContent !== cueText) { u.cue.textContent = cueText; u.cue.title = cueText; }
    if (u.panel.dataset.tone !== cueTone) u.panel.dataset.tone = cueTone;
    // the draw meter
    const dr = s.drawing ? s.draw : 0;
    if (Math.abs(dr - shownDraw) > 0.004) {
      shownDraw = dr;
      u.fill.style.width = `${(dr * 100).toFixed(1)}%`;
      u.fill.classList.toggle("full", dr >= 1);
    }
    const pct = Math.round(dr * 100);
    if (pct !== shownPct) { shownPct = pct; u.val.textContent = `${pct}%`; }
    if (u.slowSw.classList.contains("live") !== slow) u.slowSw.classList.toggle("live", slow);
    // the reticle
    const show = ptr.over;
    if (u.reticle.hidden === show) u.reticle.hidden = !show;
    if (!show) return;
    const x = Math.round(ptr.x), y = Math.round(ptr.y);
    if (x !== rx || y !== ry) { rx = x; ry = y; u.reticle.style.transform = `translate(${x}px, ${y}px)`; }
    const g = Math.round(s.drawing ? 4 + 14 * (1 - s.draw) : 18);
    if (g !== rg) { rg = g; u.reticle.style.setProperty("--g", `${g}px`); }
    const lk = target !== null;
    if (lk !== rl) { rl = lk; u.reticle.classList.toggle("locked", lk); }
  }

  // ---------------------------------------------------------------------------------------------- input

  function track(e: PointerEvent): void {
    const r = d.stage.getBoundingClientRect();
    ptr.cx = e.clientX;
    ptr.cy = e.clientY;
    ptr.x = e.clientX - r.left;
    ptr.y = e.clientY - r.top;
    ptr.over = onField(e.target);
  }

  function onMove(e: PointerEvent): void {
    if (ui) track(e);
  }

  function onLeave(): void {
    ptr.over = false;
  }

  function onDown(e: PointerEvent): void {
    // the right button (and any other) stays the scene's: its drag turns the camera
    if (!ui || e.button !== 0 || !onField(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    track(e);
    swallow = true;
    begin("pointer");
  }

  function onUp(e: PointerEvent): void {
    if (e.button !== 0 || holding !== "pointer") return;
    if (onField(e.target)) e.stopPropagation();
    shoot();
  }

  function onClick(e: MouseEvent): void {
    if (!swallow || e.button !== 0) return;
    swallow = false;
    if (!onField(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
  }

  function onCancel(): void {
    if (holding === "pointer") cancel();
  }

  function onKey(e: KeyboardEvent): void {
    if (!ui || typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.code !== "Space" && e.key !== " ") return;
    e.preventDefault();
    e.stopPropagation();
    if (e.type === "keyup") { if (holding === "key") shoot(); }
    else if (!e.repeat) begin("key");
  }

  function onBlur(): void {
    if (holding) cancel();
  }

  function onPanelClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || !ui) return;
    if (t.closest("[data-hunt-done]")) { close(); return; }
    const sw = t.closest<HTMLElement>("[data-hunt-opt]");
    if (sw) toggle(sw.dataset.huntOpt);
  }

  // ---------------------------------------------------------------------------------------------- open, close, tick

  function open(): void {
    if (ui) { ui.panel.focus({ preventScroll: true }); return; }
    const seed = d.seed ?? (Math.floor(Math.random() * 0x7fffffff) ^ Date.now()) >>> 0;
    s = newHunt(d.style(), d.area(), seed);
    rand = seededRand((seed + 0x9e3779b9) >>> 0);
    opts = d.options();
    holding = null;
    swallow = false;
    slowT = 0;
    slow = false;
    creak = 0;
    note = null;
    noteT = 0;
    cardT = 0;
    bagged = 0;
    last = null;
    target = null;
    lockId = null;
    rx = ry = rg = NaN;
    rl = false;
    shownDraw = shownPct = -1;
    edgeAt.fill(NaN);
    pathBuf.length = 0;
    const r = d.stage.getBoundingClientRect();
    ptr.cx = r.left + r.width / 2;
    ptr.cy = r.top + r.height / 2;
    ptr.x = r.width / 2;
    ptr.y = r.height / 2;
    ptr.over = true;
    const a = document.activeElement;
    returnTo = a instanceof HTMLElement ? a : null;
    const u = build();
    ui = u;
    renderOpts(u);
    u.panel.addEventListener("click", onPanelClick);
    d.stage.addEventListener("pointermove", onMove, { capture: true, passive: true });
    d.stage.addEventListener("pointerleave", onLeave);
    d.stage.addEventListener("pointerdown", onDown, true);
    d.stage.addEventListener("click", onClick, true);
    window.addEventListener("pointerup", onUp, true);
    window.addEventListener("pointercancel", onCancel, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    window.addEventListener("blur", onBlur);
    d.stage.classList.add("kgw-hunting");
    render(u, d.stage.clientWidth, d.stage.clientHeight);
    u.panel.focus({ preventScroll: true });
  }

  function close(): void {
    const u = ui;
    if (!u) return;
    ui = null;
    d.stage.removeEventListener("pointermove", onMove, { capture: true });
    d.stage.removeEventListener("pointerleave", onLeave);
    d.stage.removeEventListener("pointerdown", onDown, true);
    d.stage.removeEventListener("click", onClick, true);
    window.removeEventListener("pointerup", onUp, true);
    window.removeEventListener("pointercancel", onCancel, true);
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("keyup", onKey, true);
    window.removeEventListener("blur", onBlur);
    d.stage.classList.remove("kgw-hunting");
    const had = u.panel.contains(document.activeElement) || u.card.contains(document.activeElement);
    u.panel.remove();
    u.card.remove();
    u.reticle.remove();
    for (const e of u.edges) e.remove();
    holding = null;
    stopDraw(s);
    target = null;
    d.view(null, 0);
    if (had && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
    returnTo = null;
    d.onClose();
  }

  function tick(dt: number): void {
    const u = ui;
    if (!u) return;
    const raw = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), 0.1);
    // read the layout before anything writes to the DOM this frame
    const w = d.stage.clientWidth, hgt = d.stage.clientHeight;
    slow = opts.slow && s.drawing && s.draw >= 1 && slowT < SLOW_MAX;
    if (slow) slowT += raw;
    const h = slow ? raw * SLOW_K : raw;
    noteT += raw;
    if (!u.card.hidden) {
      cardT += raw;
      if (cardT >= CARD_S) hideCard();
    }
    const aimed = aimNow();
    if (d.ward) { // P-WORLDS.KG19: a used-up arrow fades out at once (stepHunt drops it)
      for (let i = 0; i < s.arrows.length; i++) {
        const r = s.arrows[i]!;
        if (r.state !== "fly") continue;
        const wd = d.ward(r.id, r.x, r.y, r.z, r.x + r.vx * h, r.y + r.vy * h, r.z + r.vz * h);
        if (!wd) continue;
        say(wd.cue, "warn");
        last = "sasquatch";
        if (wd.stop) { r.state = "stuck"; r.t = ARROW_FADE_S; }
      }
    }
    const ev = stepHunt(s, h, d.hunter(), rand);
    for (let i = 0; i < ev.length; i++) handle(ev[i]!);
    if (ui !== u) return;
    if (s.drawing) {
      while (creak < CREAKS.length && s.draw >= CREAKS[creak]!) { playBowDraw(CREAKS[creak]!); creak++; }
    }
    if (aimed && opts.path && s.drawing) pathOf(aimBuf, Math.max(s.draw, MIN_DRAW), PATH_N, pathBuf);
    else pathBuf.length = 0;
    d.view(huntView(s, aimed ? aimBuf : null, target, pathBuf), h);
    render(u, w, hgt);
  }

  return {
    open,
    close,
    isOpen: () => ui !== null,
    escape() {
      if (!ui) return false;
      if (holding || s.drawing) { cancel(); return true; }
      if (!ui.card.hidden) { hideCard(); return true; }
      close();
      return true;
    },
    tick,
    probe() {
      return {
        open: ui !== null,
        draw: s.draw,
        drawing: s.drawing,
        animals: s.animals.map((a) => ({ id: a.id, species: a.species, state: a.state, x: a.x, z: a.z })),
        arrows: s.arrows.length,
        target,
        bagged,
        last,
      };
    },
  };
}
