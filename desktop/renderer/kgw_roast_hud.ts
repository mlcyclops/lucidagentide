// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_roast_hud.ts - P-WORLDS.KG18 (ADR-0733): the roast left on the spit, in the world. This owns the
// roast once it is on the spit (the cook panel puts it on with put() and takes it off with clear(); while the panel is
// open the panel steps it, as before). With the panel closed it keeps roasting on the world's clock (kgw_roast
// roastAlone), the scene keeps drawing the spit from it (turning, browning, drips, steam, flare-ups), and the sizzle
// plays softer the farther the avatar or the camera is from the fire (earGain).
//
// Near the fire (within about 6 m) a label floats over the spit (button.kgw-roast-tag: the stage and the percent, a
// bar, and "Press E to check it" when the avatar stands or sits by the fire); it fades out with distance and steps
// aside when it would sit under a card or an activity's panel. Anywhere else (walking off, indoors, in the harmonica's
// close-up) a compact chip at the stage's top right says how it is doing (button.kgw-roast-chip, "Roasting: 62%"); a
// click on it walks the avatar back to the fire, where the cook panel opens at the roast as it is. Entering the perfect
// window and starting to burn each nudge once (the world's notice line, a soft call from kgw_sound_camp, the chip and
// the label pulse); nothing here ever takes focus.
//
// The roast is saved (kgw_roast roastSave) every few seconds and when it goes on, comes off or the world closes, and
// resumed when the world opens (resume()). tick() runs every frame: no allocation unless what is shown changes.

import { cssZoom } from "./dom.ts";
import type { SpitView } from "./kgw_camp_types.ts";
import { spitView, type CookState, type LarderSave } from "./kgw_cook.ts";
import {
  CHECK_R, earGain, labelAlpha, nextCue, resumeRoast, roastAlone, roastSave, roastStatus,
  type RoastCue, type RoastCues, type RoastSave, type RoastSight, type RoastStage, type RoastStatus,
} from "./kgw_roast.ts";
import { playFlare, playRoastCue, startSizzle } from "./kgw_sound_camp.ts";

export interface KgwRoastHudDeps {
  stage: HTMLElement;
  /** The cook panel is open: it steps the roast and draws the spit itself. */
  panelOpen(): boolean;
  /** An activity's panel has the keys (the harmonica, fishing, the hunt): E is not ours. */
  busy(): boolean;
  /** The fire pit is lit. */
  lit(): boolean;
  /** The scene's roastSight (null without a scene). */
  sight(): RoastSight | null;
  /** Draw the spit (the scene's spit()). */
  view(v: SpitView): void;
  /** A one-line notice in the world (it never takes focus). */
  notice(text: string, ms: number): void;
  /** Check the roast: walk back to the fire (or, seated there, open the cook panel at it). */
  check(): void;
  /** Save the roast (null: nothing on the spit). */
  store(s: RoastSave | null): void;
}

export interface KgwRoastProbe {
  on: boolean;
  food: string | null;
  stage: RoastStage | null;
  pct: number;
  lit: boolean;
  manual: boolean;
  /** Seconds on the spit. */
  t: number;
  label: { shown: boolean; text: string; alpha: number; check: boolean };
  chip: { shown: boolean; text: string };
  /** Meters from the fire (the nearer of the avatar and the camera), and the sizzle's loudness there. */
  dist: number;
  ear: number;
  /** The nudges given for this roast, in order. */
  cues: RoastCue[];
}

export interface KgwRoastHud {
  /** The roast on the spit, or null. */
  roast(): CookState | null;
  /** Food went on the spit (the cook panel's Put it on the spit). */
  put(c: CookState): void;
  /** It came off the spit (taken off, or its food left the larder). */
  clear(): void;
  /** The world opened: the saved roast back on the spit (nothing when its food is gone). */
  resume(s: RoastSave | null, larder: LarderSave): void;
  tick(dt: number): void;
  /** E would check the roast now (on the spit, the avatar by the fire, no panel with the keys). */
  canCheck(): boolean;
  /** The world closes: save it, hush the sizzle, hide the label and the chip (resume() brings it back). */
  detach(): void;
  probe(): KgwRoastProbe;
}

/** Seconds between saves while it roasts. */
const SAVE_S = 3;
/** Seconds the chip and the label pulse after a nudge, and the notice stays. */
const PULSE_S = 4;
const NOTICE_MS = 6000;
/** Seconds between looks at where the cards and panels are (the label steps aside from them). */
const BLOCK_S = 0.25;
/** The cards and panels the label must not sit under. */
const BLOCKERS = ".kgw-guide:not([hidden]),.kgw-harp,.kgw-fish:not([hidden]),.kgw-hunt,.kgw-leaf:not([hidden]),.kgw-found:not([hidden]),.kgw-asks:not([hidden]),.kgw-groom-hud:not([hidden])";
/** Pixels kept between the label and the stage's edges or a panel, and between the label and the food. */
const MARGIN = 8;
const LIFT = 10;

const STAGES: readonly RoastStage[] = ["raw", "rare", "done", "perfect", "burning", "charred"];
const WORD: Readonly<Record<RoastStage, string>> = { raw: "Raw", rare: "Rare", done: "Done", perfect: "Perfect", burning: "Burning", charred: "Charred" };

function labelText(st: RoastStatus, lit: boolean): string {
  if (st.stage === "charred") return "Charred";
  if (st.stage === "burning") return "Burning! Take it off";
  if (st.stage === "perfect") return lit ? "Perfect! Take it off" : "Perfect, fire out";
  return lit ? `${WORD[st.stage]} ${st.pct}%` : `Fire out, ${st.pct}%`;
}

function chipText(st: RoastStatus, lit: boolean): string {
  if (st.stage === "charred") return "Roast is charred";
  if (st.stage === "burning") return "Roast is burning!";
  if (st.stage === "perfect") return "Roast is perfect!";
  return lit ? `Roasting: ${st.pct}%` : `Fire out: ${st.pct}%`;
}

interface Els {
  tag: HTMLButtonElement;
  tagT: HTMLElement;
  fill: HTMLElement;
  tagK: HTMLElement;
  chip: HTMLButtonElement;
  chipT: HTMLElement;
  chipBar: HTMLElement;
}

export function createRoastHud(d: KgwRoastHudDeps): KgwRoastHud {
  let cur: CookState | null = null;
  let cues: RoastCues = { perfect: false, burning: false };
  let given: RoastCue[] = [];
  const st: RoastStatus = { stage: "raw", pct: 0, risk: 0, min: 0, max: 0, mean: 0 };
  let sizzle: { set(level: number): void; stop(): void } | null = null;
  let flaresSeen = 0;
  let saveT = SAVE_S;
  let pulseT = 0;
  let els: Els | null = null;
  // what is shown now (redrawn only on a change)
  let tagOn = false, chipOn = false, checkOn = false, pulsing = false;
  let shownKey = -1, shownFood = "";
  let tagText = "", chipTxt = "";
  let tagW = 0, tagH = 0, alpha = -1, sized = false, tagX = Number.NaN, tagY = Number.NaN;
  let dist = Infinity, ear = 0;
  // the panels' rects, looked at every BLOCK_S (left, top, right, bottom per panel)
  const blk: number[] = [];
  let blkT = 0;

  function build(): Els {
    const tag = document.createElement("button");
    tag.type = "button";
    tag.className = "kgw-roast-tag";
    tag.hidden = true;
    tag.innerHTML = `<span class="kgw-roast-t" data-roast-t></span><span class="kgw-roast-bar" aria-hidden="true"><span class="kgw-roast-fill" data-roast-fill></span></span><span class="kgw-roast-k" data-roast-k hidden>Press E to check it</span>`;
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = "kgw-roast-chip";
    chip.hidden = true;
    chip.innerHTML = `<i class="kgw-roast-mark" aria-hidden="true"></i><span data-roast-c></span><i class="kgw-roast-cbar" aria-hidden="true" data-roast-cbar></i>`;
    tag.addEventListener("click", () => d.check());
    chip.addEventListener("click", () => d.check());
    d.stage.append(tag, chip);
    const q = (root: HTMLElement, sel: string): HTMLElement => root.querySelector<HTMLElement>(sel)!;
    return {
      tag, tagT: q(tag, "[data-roast-t]"), fill: q(tag, "[data-roast-fill]"), tagK: q(tag, "[data-roast-k]"),
      chip, chipT: q(chip, "[data-roast-c]"), chipBar: q(chip, "[data-roast-cbar]"),
    };
  }

  function hide(): void {
    if (!els) return;
    if (tagOn) { els.tag.hidden = true; tagOn = false; }
    if (chipOn) { els.chip.hidden = true; chipOn = false; }
  }

  function hush(): void {
    sizzle?.stop();
    sizzle = null;
  }

  function flush(): void {
    d.store(cur ? roastSave(cur, cues) : null);
    saveT = SAVE_S;
  }

  function nudge(cue: RoastCue): void {
    d.notice(cue === "perfect" ? "The roast is perfect. Back to the fire to take it off!" : "The roast is starting to burn! Back to the fire to take it off.", NOTICE_MS);
    playRoastCue(cue);
    pulseT = PULSE_S;
  }

  /** The rects of the panels the label must not sit under (client px), refreshed every BLOCK_S. */
  function blockers(h: number): void {
    blkT -= h;
    if (blkT > 0) return;
    blkT = BLOCK_S;
    blk.length = 0;
    for (const p of d.stage.querySelectorAll<HTMLElement>(BLOCKERS)) {
      const r = p.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) blk.push(r.left, r.top, r.right, r.bottom);
    }
  }

  /** Place the label over the spit; false when it is off the stage or would sit under a panel. */
  function place(u: Els, sg: RoastSight): boolean {
    const r = d.stage.getBoundingClientRect(), z = cssZoom(d.stage);
    const w = tagW * z, hh = tagH * z;
    let x = sg.x, bottom = sg.y - LIFT * z;
    x = Math.min(Math.max(x, r.left + w / 2 + MARGIN), r.right - w / 2 - MARGIN);
    bottom = Math.min(Math.max(bottom, r.top + hh + MARGIN), r.bottom - MARGIN);
    const l = x - w / 2, t = bottom - hh, rt = x + w / 2;
    for (let i = 0; i < blk.length; i += 4) {
      if (l < blk[i + 2]! + MARGIN && rt > blk[i]! - MARGIN && t < blk[i + 3]! + MARGIN && bottom > blk[i + 1]! - MARGIN) return false;
    }
    const px = Math.round(((l - r.left) / z) * 2) / 2, py = Math.round(((t - r.top) / z) * 2) / 2;
    if (px !== tagX || py !== tagY) { tagX = px; tagY = py; u.tag.style.transform = `translate(${px}px, ${py}px)`; }
    return true;
  }

  function paint(c: CookState, open: boolean, lit: boolean, sg: RoastSight | null, h: number): void {
    if (!els || !els.tag.isConnected) {
      els = build();
      tagOn = chipOn = checkOn = pulsing = sized = false;
      shownKey = -1;
      shownFood = "";
      alpha = -1;
      tagX = tagY = Number.NaN;
    }
    const u = els;
    if (shownFood !== c.food.id) {
      shownFood = c.food.id;
      u.tag.title = `${c.food.name} on the spit. Click to check it.`;
      u.chip.title = `${c.food.name} on the spit. Click to walk back to the fire.`;
      shownKey = -1;
    }
    const key = STAGES.indexOf(st.stage) * 1000 + st.pct * 2 + (lit ? 1 : 0);
    if (key !== shownKey) {
      shownKey = key;
      tagText = labelText(st, lit);
      chipTxt = chipText(st, lit);
      u.tagT.textContent = tagText;
      u.chipT.textContent = chipTxt;
      u.tag.dataset.stage = st.stage;
      u.chip.dataset.stage = st.stage;
      u.tag.dataset.lit = String(lit);
      u.chip.dataset.lit = String(lit);
      const p = (st.stage === "burning" || st.stage === "charred" ? 1 : st.pct / 100).toFixed(2);
      u.fill.style.transform = `scaleX(${p})`;
      u.chipBar.style.transform = `scaleX(${p})`;
      sized = false;
    }
    const check = !open && checkable(sg);
    if (check !== checkOn) { checkOn = check; u.tagK.hidden = !check; sized = false; }
    const pulse = pulseT > 0;
    if (pulse !== pulsing) { pulsing = pulse; u.tag.classList.toggle("nudge", pulse); u.chip.classList.toggle("nudge", pulse); }

    // the label: near the fire, on the stage, clear of the panels (measured shown, only after its text changed)
    const a = sg && sg.on && !open ? labelAlpha(Math.min(sg.avatar, sg.camera)) : 0;
    let showTag = a > 0.05;
    if (showTag) {
      if (!sized) {
        if (!tagOn) { u.tag.hidden = false; tagOn = true; }
        tagW = u.tag.offsetWidth;
        tagH = u.tag.offsetHeight;
        sized = true;
      }
      blockers(h);
      showTag = place(u, sg!);
    }
    if (showTag !== tagOn) { tagOn = showTag; u.tag.hidden = !showTag; }
    if (showTag && Math.abs(a - alpha) > 0.02) { alpha = a; u.tag.style.opacity = a.toFixed(2); }
    // the chip: anywhere the label is not
    const showChip = !open && !showTag;
    if (showChip !== chipOn) { chipOn = showChip; u.chip.hidden = !showChip; }
  }

  /** E would check the roast: it is on the spit, no panel has the keys, the avatar is by the fire. */
  function checkable(sg: RoastSight | null): boolean {
    return !!cur && !!sg && (sg.seated || sg.avatar < CHECK_R) && !d.panelOpen() && !d.busy();
  }

  return {
    roast: () => cur,
    put(c) {
      cur = c;
      cues = { perfect: false, burning: false };
      given = [];
      flaresSeen = c.flares;
      pulseT = 0;
      flush();
    },
    clear() {
      if (!cur) return;
      cur = null;
      hush();
      hide();
      flush();
    },
    resume(s, larder) {
      if (cur || !s) return;
      const c = resumeRoast(s, larder);
      if (!c) { d.store(null); return; }
      cur = c;
      cues = { perfect: s.cues.perfect, burning: s.cues.burning };
      given = [];
      flaresSeen = c.flares;
      pulseT = 0;
    },
    tick(dt) {
      const c = cur;
      if (!c) { if (sizzle) hush(); hide(); return; }
      const h = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), 0.1);
      const open = d.panelOpen(), lit = d.lit();
      if (!open) {
        roastAlone(c, h, lit, Math.random);
        d.view(spitView(c, lit));
      }
      roastStatus(c, st);
      const cue = nextCue(cues, st);
      if (cue) { given.push(cue); if (!open) nudge(cue); } // the open panel says it in its own cue line
      const sg = d.sight();
      dist = sg ? Math.min(sg.avatar, sg.camera) : Infinity;
      ear = earGain(dist);
      // left alone: its own sizzle (the open panel has one) and the flare-ups' whoosh when near enough to hear
      if (c.flares !== flaresSeen) { flaresSeen = c.flares; if (!open && ear > 0.25) playFlare(); }
      const hear = !open && lit && ear > 0.01;
      if (hear && !sizzle) sizzle = startSizzle();
      else if (!hear && sizzle) hush();
      sizzle?.set(c.sizzle * ear);
      if (pulseT > 0) pulseT = Math.max(0, pulseT - h);
      saveT -= h;
      if (saveT <= 0) flush();
      paint(c, open, lit, sg, h);
    },
    canCheck: () => checkable(d.sight()),
    detach() {
      if (cur) flush();
      cur = null;
      hush();
      hide();
    },
    probe() {
      const c = cur;
      if (c) roastStatus(c, st);
      return {
        on: !!c, food: c ? c.food.id : null, stage: c ? st.stage : null, pct: c ? st.pct : 0, lit: d.lit(), manual: !!c?.manual, t: c ? c.t : 0,
        label: { shown: tagOn, text: tagOn ? tagText : "", alpha: tagOn ? alpha : 0, check: tagOn && checkOn },
        chip: { shown: chipOn, text: chipOn ? chipTxt : "" },
        dist, ear, cues: given.slice(),
      };
    },
  };
}
