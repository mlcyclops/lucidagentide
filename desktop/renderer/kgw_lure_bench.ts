// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_lure_bench.ts - P-WORLDS.KG10 (ADR-0715): the workbench's lure workshop. A world dialog on the
// frame dialog's shell (section.kgw-frame.kgw-lure, data-lure-* hooks; every button carries data-lure-act) that walks
// one step at a time, with a step row (Box, Kind, Forge, Paint, Rig, Name) above every step but the box:
// - Box: every lure design (its lureSvg side view, name, kind, how many are left) with Equip, Restock, Rename (inline)
//   and Discard (inline confirm, never the starter); New lure; the Old notes panel (each clue found with its title and
//   text, "A missing page" for the rest, N of 5 found).
// - Kind: the eight kinds as tiles with their blurb and the fish each likes (speciesById names, unknown ids skipped);
//   the Leviathan tile shows "???" until the five notes are found (TackleSave.secret).
// - Forge (heat and hammer): a marker sweeps the heat bar left to right and back every HEAT_PERIOD_MS over a glowing
//   center; Strike (or Space) three times. A strike's accuracy is 1 - |pos - 0.5| * 2 (heatPos, strikeAccuracy) and
//   shows as a spark; the running forgeQuality shows after each strike, the quality word and the pack it makes after
//   the third. Again re-strikes. With reduced motion the marker steps 8 times a second instead of sweeping. Restock
//   goes straight from the box to this step and its strikes forge more of that design (restockLure).
// - Paint: body and accent swatches (LURE_SWATCHES), pattern and finish, with a live preview. Rig: size and hooks, one
//   plain line each on what they change.
// - Name: autoLureName(build, n) pre-filled; Reroll (n + 1) always replaces the field (its title says so); the user may
//   type any name (cleanName, one-line error); Forge.
// - Done: "Clang! A pack of N <name>." (the Leviathan lure has its own words) with Equip it / Back to the lure box.
// The model is kgw_tackle.ts: every change goes through d.setTackle (the view saves it), d.onForged follows a forge or a
// restock, and d.onClue("bench-drawer") fires when `forged` first reaches 3 (the view records the clue; the done step
// shows the note when it was new). Esc (escape()): a sub step goes back to the box, the box closes the dialog. The
// heat sweep's requestAnimationFrame stops whenever the heat step is left and on close.
//
// P-WORLDS.KG11 (ADR-0716): optional perks: "pack-plus-one" adds one lure to every pack and "leviathan-pair" forges the
// Leviathan lure two at a time (passed to forgeLure / restockLure, and counted in the pack size the heat step shows).
// After a forge or a restock, when d.offerGroom(item) returns true the view runs the groom offer and the reveal, so the
// dialog closes at once instead of showing the done step (the bench-drawer clue call still happens first).

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { speciesById } from "./kgw_fishing_model.ts";
import type { KgwForged } from "./kgw_groom_offer.ts";
import type { PerkId } from "./kgw_points.ts";
import {
  CLUES, LURE_KINDS, LURE_SWATCHES, LURES_MAX, NAME_MAX, PACK_MAX, STARTER_LURE,
  autoLureName, cleanName, discardLure, equipLure, forgeLure, forgeQuality, packSize, renameLure, restockLure,
  type ClueDef, type ClueId, type LureBuild, type LureDesign, type LureFinish, type LureHooks, type LureKind,
  type LureKindDef, type LurePattern, type LureSize, type TackleSave,
} from "./kgw_tackle.ts";
import { lureSvg } from "./kgw_tackle_meshes.ts";

export interface KgwLureBenchDeps {
  /** The Knowledge World stage: the dialog mounts inside it. */
  stage: HTMLElement;
  /** The tackle as saved now. */
  tackle(): TackleSave;
  /** Keep this tackle (the view saves it and updates the scene). */
  setTackle(s: TackleSave): void;
  /** A forge or a restock landed (the view may play the anvil). */
  onForged(id: string): void;
  /** A clue was earned here ("bench-drawer"): the view records it with findClue and saves. */
  onClue(id: ClueId): void;
  now(): number;
  /** P-WORLDS.KG11: offer grooming for the forged lure; true means the view took over (the dialog closes, no done step). */
  offerGroom?(item: KgwForged): boolean;
  /** P-WORLDS.KG11: the player's perks ("pack-plus-one" adds a lure per pack, "leviathan-pair" forges two Leviathans). */
  perks?(): ReadonlySet<PerkId>;
}

export type KgwLureStep = "box" | "kind" | "heat" | "paint" | "rig" | "name" | "done";

export interface KgwLureBenchProbe {
  open: boolean;
  step: KgwLureStep | null;
  /** The kind being forged (null in the box before New lure). */
  kind: LureKind | null;
  /** Each strike's accuracy so far, 0..1. */
  strikes: number[];
  /** forgeQuality of the strikes so far (null before the first). */
  quality: number | null;
  /** The name field's value. */
  name: string;
  /** The lures the current forge makes (on the done step: the lures it added); 0 before a strike. */
  packs: number;
}

export interface KgwLureBench {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: a sub step goes back to the box, the box closes (true); false when closed. */
  escape(): boolean;
  probe(): KgwLureBenchProbe;
}

const TITLE = "Lure workshop";
/** Strikes per forging. */
const STRIKES = 3;
/** One full sweep of the heat marker, left to right and back (ms). */
const HEAT_PERIOD_MS = 1400;
/** With reduced motion the marker holds each place this long (8 places a second). */
const REDUCED_STEP_MS = 125;
/** The glowing center's width as a share of the bar. */
const ZONE = 0.16;
const NAME_RULE = `A name needs 1 to ${NAME_MAX} letters.`;

const FLOW: readonly { step: KgwLureStep; label: string }[] = [
  { step: "box", label: "Box" },
  { step: "kind", label: "Kind" },
  { step: "heat", label: "Forge" },
  { step: "paint", label: "Paint" },
  { step: "rig", label: "Rig" },
  { step: "name", label: "Name" },
];
const PATTERNS: readonly { id: LurePattern; label: string }[] = [
  { id: "solid", label: "Solid" },
  { id: "stripe", label: "Stripes" },
  { id: "spots", label: "Spots" },
  { id: "scale", label: "Scales" },
  { id: "tiger", label: "Tiger" },
  { id: "glitter", label: "Glitter" },
];
const FINISHES: readonly { id: LureFinish; label: string; line: string }[] = [
  { id: "matte", label: "Matte", line: "No shine. It works the same day and night." },
  { id: "metal", label: "Metal", line: "A bright flash that rare fish notice a little more." },
  { id: "glow", label: "Glow", line: "It glows in the dark, so bites come sooner at night." },
];
const SIZES: readonly { id: LureSize; label: string; line: string }[] = [
  { id: "small", label: "Small", line: "Bites come sooner, but the fish run smaller." },
  { id: "medium", label: "Medium", line: "The everyday size. Nothing changes." },
  { id: "large", label: "Large", line: "Slower bites, but bigger fish and more rare ones." },
];
const HOOKS: readonly { id: LureHooks; label: string; line: string }[] = [
  { id: "single", label: "Single", line: "One plain hook. Nothing changes." },
  { id: "treble", label: "Treble", line: "Three points give you longer to set the hook." },
  { id: "weedless", label: "Weedless", line: "Slides through weeds, and the line forgives more." },
];
const DEPTH: Readonly<Record<LureKindDef["depth"], string>> = { top: "Top water", mid: "Middle water", deep: "Deep water" };

// ------------------------------------------------------------------------------------------------ pure helpers

/** PURE: the heat marker's place on the bar (0 left, 1 right) `ms` after the sweep began: left to right and back every
 *  HEAT_PERIOD_MS. With `reduced` it holds each place REDUCED_STEP_MS (it steps 8 times a second). */
export function heatPos(ms: number, reduced = false): number {
  const t = Math.max(0, Number.isFinite(ms) ? ms : 0);
  const at = reduced ? Math.floor(t / REDUCED_STEP_MS) * REDUCED_STEP_MS : t;
  const p = (at / HEAT_PERIOD_MS) % 1;
  return 1 - Math.abs(2 * p - 1);
}

/** PURE: a strike's accuracy at bar place `pos`: 1 dead center, 0 at either end. */
export function strikeAccuracy(pos: number): number {
  const a = 1 - Math.abs(pos - 0.5) * 2;
  return Number.isFinite(a) ? Math.min(1, Math.max(0, a)) : 0;
}

/** PURE: the word for a forge quality 0..1. */
export function qualityWord(q: number): string {
  return q >= 0.85 ? "Masterwork" : q >= 0.65 ? "Fine" : q >= 0.4 ? "Good" : "Rough";
}

const hitWord = (a: number): string => (a >= 0.9 ? "Perfect" : a >= 0.7 ? "Great" : a >= 0.4 ? "Good" : "Off");
const hitClass = (a: number): string => (a >= 0.9 ? "perfect" : a >= 0.7 ? "great" : a >= 0.4 ? "good" : "off");
const clamp01 = (v: number): number => Math.min(1, Math.max(0, v));
const pct = (v: number): string => `${(clamp01(v) * 100).toFixed(2)}%`;
const pct0 = (v: number): string => `${Math.round(clamp01(v) * 100)}%`;
const hex = (n: number): string => `#${((n >>> 0) & 0xffffff).toString(16).padStart(6, "0")}`;
const kindLabel = (k: LureKind): string => LURE_KINDS.find((x) => x.kind === k)?.label ?? k;

function defaultBuild(kind: LureKind): LureBuild {
  return {
    kind,
    body: LURE_SWATCHES[0]?.hex ?? 0xc0c0c0,
    accent: LURE_SWATCHES[1]?.hex ?? 0xd94a2b,
    pattern: "solid",
    size: "medium",
    hooks: "treble",
    finish: "matte",
  };
}

function btn(act: string, label: string, o: { primary?: boolean; disabled?: boolean; title?: string; ic?: string } = {}): string {
  return `<button type="button" class="btn-mini${o.primary ? " ok primary" : ""}" data-lure-act="${esc(act)}"${o.disabled ? " disabled" : ""} title="${esc(o.title ?? label)}">${o.ic ? icon(o.ic, 12) : ""}<span>${esc(label)}</span></button>`;
}

function iconBtn(act: string, ic: string, label: string): string {
  return `<button type="button" class="viz-panel-btn" data-lure-act="${esc(act)}" aria-label="${esc(label)}" title="${esc(label)}">${icon(ic, 12)}</button>`;
}

function group(label: string, inner: string): string {
  return `<div class="kgw-lure-group" role="radiogroup" aria-label="${esc(label)}"><span class="kgw-lure-sub">${esc(label)}</span><div class="kgw-lure-row">${inner}</div></div>`;
}

function chips<T extends string>(field: string, list: readonly { id: T; label: string; line?: string }[], cur: T): string {
  return list.map((o) => `<button type="button" class="kgw-lure-opt" role="radio" aria-checked="${o.id === cur}" data-lure-act="${field}:${o.id}" title="${esc(o.line ?? o.label)}"><span>${esc(o.label)}</span></button>`).join("");
}

function rigs<T extends string>(field: string, list: readonly { id: T; label: string; line: string }[], cur: T): string {
  return list.map((o) => `<button type="button" class="kgw-lure-rig" role="radio" aria-checked="${o.id === cur}" data-lure-act="${field}:${o.id}" title="${esc(o.line)}"><b>${esc(o.label)}</b><span>${esc(o.line)}</span></button>`).join("");
}

// ------------------------------------------------------------------------------------------------ the workshop

interface Hit { pos: number; acc: number }
interface Landed { id: string; name: string; added: number; restock: boolean; leviathan: boolean; clue: ClueDef | null }

export function createLureBench(d: KgwLureBenchDeps): KgwLureBench {
  let el: HTMLElement | null = null;
  let step: KgwLureStep | null = null;
  let kind: LureKind | null = null;
  let build: LureBuild = defaultBuild("spinner");
  /** The design a restock forges more of (null: a new lure). */
  let restock: string | null = null;
  let hits: Hit[] = [];
  let name = "";
  let nameN = 0;
  /** The user typed their own name (leaving and coming back keeps it). */
  let typed = false;
  let err = "";
  let landed: Landed | null = null;
  let renaming: { id: string; value: string } | null = null;
  let discarding: string | null = null;
  let raf = 0;
  let t0 = -1;
  let pos = 0;
  let marker: HTMLElement | null = null;

  const quality = (): number | null => (hits.length ? forgeQuality(hits.map((h) => h.acc)) : null);
  const isLeviathan = (): boolean => build.kind === "leviathan";
  /** The perk options forgeLure / restockLure take. */
  const forgeOpts = (): { bonus: number; leviathanPack: number } => {
    const p = d.perks?.();
    return { bonus: p?.has("pack-plus-one") ? 1 : 0, leviathanPack: p?.has("leviathan-pair") ? 2 : 1 };
  };
  const makes = (q: number): number => {
    const o = forgeOpts();
    return isLeviathan() ? o.leviathanPack : packSize(q) + o.bonus;
  };
  /** "Makes a pack of 6 (+1 Angler bonus)." or the Leviathan line. */
  const makesText = (q: number): string => {
    const n = makes(q);
    if (isLeviathan()) return n === 1 ? "Makes one Leviathan lure." : `Makes ${n} Leviathan lures.`;
    const bonus = forgeOpts().bonus;
    return `Makes a pack of ${n}${bonus ? ` (+${bonus} Angler bonus)` : ""}.`;
  };
  const clueCount = (s: TackleSave): number => Math.min(CLUES.length, s.clues.length);

  // ---------------------------------------------------------------------------------------------- heat sweep

  function startHeat(): void {
    stopHeat();
    if (typeof requestAnimationFrame !== "function") return;
    const slow = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    t0 = -1;
    const tick = (t: number): void => {
      if (t0 < 0) t0 = t;
      pos = heatPos(t - t0, slow);
      if (marker) marker.style.left = pct(pos);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
  }

  function stopHeat(): void {
    if (raf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(raf);
    raf = 0;
  }

  // ---------------------------------------------------------------------------------------------- painting

  function paint(focusKey: string | null = null): void {
    const root = el;
    if (!root || !step) return;
    const s = d.tackle();
    root.innerHTML = `${header(s)}${step === "box" ? "" : stepsRow()}
      <div class="kgw-frame-body kgw-lure-body" data-lure-step="${step}">${body(s)}</div>
      <footer class="kgw-frame-f">
        <p class="kgw-frame-err" data-lure-err role="alert" title="${esc(err)}"${err ? "" : " hidden"}>${esc(err)}</p>
        <span class="kgw-frame-acts">${footer(s)}</span>
      </footer>`;
    marker = step === "heat" ? root.querySelector<HTMLElement>("[data-lure-marker]") : null;
    focusIn(root, focusKey);
  }

  function focusIn(root: HTMLElement, key: string | null): void {
    const byKey = key ? [...root.querySelectorAll<HTMLElement>("[data-lure-act]")].find((b) => b.dataset.lureAct === key) : undefined;
    const usable = byKey && !(byKey instanceof HTMLButtonElement && byKey.disabled) ? byKey : null;
    const sel = defaultFocus();
    const target = usable ?? (sel ? root.querySelector<HTMLElement>(sel) : null) ?? root;
    target.focus({ preventScroll: true });
    if (target instanceof HTMLInputElement && !usable) target.select();
  }

  function defaultFocus(): string | null {
    switch (step) {
      case "box": return renaming ? "[data-lure-rename]" : discarding ? '[data-lure-act="discard-no"]' : '[data-lure-act="new"]:not(:disabled)';
      case "kind": return '.kgw-lure-tile:not([aria-disabled="true"])';
      case "heat": return hits.length < STRIKES ? '[data-lure-act="strike"]' : '[data-lure-act="next"]:not(:disabled)';
      case "paint": return '[data-lure-act^="body:"][aria-checked="true"]';
      case "rig": return '[data-lure-act="next"]';
      case "name": return "[data-lure-name]";
      case "done": return '[data-lure-act="done-equip"]:not(:disabled), [data-lure-act="box"]';
      default: return null;
    }
  }

  function header(s: TackleSave): string {
    const r = restock;
    const ratio = step === "box" ? `${s.lures.length} of ${LURES_MAX} lures`
      : r ? `Restock: ${s.lures.find((l) => l.id === r)?.name ?? kindLabel(build.kind)}`
      : kind ? `New ${kindLabel(kind).toLowerCase()}` : "New lure";
    return `<header class="kgw-frame-h">
        <span class="kgw-lure-ic" aria-hidden="true">${icon("sparkle", 16)}</span>
        <b class="kgw-frame-title" title="${TITLE}">${TITLE}</b>
        <span class="kgw-frame-ratio" title="${esc(ratio)}">${esc(ratio)}</span>
        <button type="button" class="viz-panel-btn" data-lure-act="close" aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
      </header>`;
  }

  function stepsRow(): string {
    const flow = restock ? FLOW.filter((f) => f.step === "box" || f.step === "heat") : FLOW;
    const at = step === "done" ? flow.length : flow.findIndex((f) => f.step === step);
    return `<ol class="kgw-lure-steps" aria-label="Steps">${flow.map((f, i) =>
      `<li class="${i === at ? "on" : i < at ? "done" : ""}"${i === at ? ' aria-current="step"' : ""}>${f.label}</li>`).join("")}</ol>`;
  }

  function body(s: TackleSave): string {
    switch (step) {
      case "box": return boxBody(s);
      case "kind": return kindBody(s);
      case "heat": return heatBody();
      case "paint": return paintBody();
      case "rig": return rigBody();
      case "name": return nameBody();
      case "done": return doneBody(s);
      default: return "";
    }
  }

  function footer(s: TackleSave): string {
    switch (step) {
      case "box": {
        const full = s.lures.length >= LURES_MAX;
        return btn("close", "Close") + btn("new", "New lure", { primary: true, ic: "plus", disabled: full, title: full ? "The box is full. Discard a lure to make room." : "Forge a new lure" });
      }
      case "kind": return btn("back", "Back");
      case "heat": {
        const ready = hits.length >= STRIKES;
        return btn("back", "Back") + btn("again", "Again", { disabled: !hits.length, title: "Heat it up and strike again" })
          + btn("next", restock ? "Forge" : "Next", { primary: true, disabled: !ready, ...(restock ? { ic: "sparkle" } : {}), title: ready ? (restock ? "Forge more of this lure" : "Next: paint it") : "Strike three times first" });
      }
      case "paint": return btn("back", "Back") + btn("next", "Next", { primary: true, title: "Next: rig it" });
      case "rig": return btn("back", "Back") + btn("next", "Next", { primary: true, title: "Next: name it" });
      case "name": return btn("back", "Back") + btn("forge", "Forge", { primary: true, ic: "sparkle", title: "Forge the lure" });
      case "done": {
        const l = landed;
        const on = !!l && s.lure === l.id;
        const left = l ? s.packs[l.id] ?? 0 : 0;
        return btn("box", "Back to the lure box") + btn("done-equip", on ? "Equipped" : "Equip it", { primary: true, disabled: on || left <= 0, title: on ? "It is on your line" : "Put it on your line" });
      }
      default: return "";
    }
  }

  // ---------------------------------------------------------------------------------------------- the steps

  function boxBody(s: TackleSave): string {
    const notes = CLUES.map((c) => s.clues.includes(c.id)
      ? `<li class="kgw-lure-note"><b title="${esc(c.title)}">${esc(c.title)}</b><p>${esc(c.text)}</p></li>`
      : `<li class="kgw-lure-note missing"><b>A missing page</b></li>`).join("");
    return `<div class="kgw-lure-grid" data-lure-box>${s.lures.map((l) => card(s, l)).join("")}</div>
      <section class="kgw-lure-notes" data-lure-notes aria-label="Old notes">
        <div class="kgw-lure-notes-h"><b>Old notes</b><span>${clueCount(s)} of ${CLUES.length} found</span></div>
        ${s.secret ? `<p class="kgw-lure-notes-s">All five found. The Leviathan lure can be forged now.</p>` : ""}
        <ul>${notes}</ul>
      </section>`;
  }

  function card(s: TackleSave, l: LureDesign): string {
    const count = s.packs[l.id] ?? 0;
    const on = s.lure === l.id;
    const starter = l.id === STARTER_LURE.id;
    let title = `<b title="${esc(l.name)}">${esc(l.name)}</b>`;
    let acts: string;
    if (renaming?.id === l.id) {
      title = `<input class="kgw-frame-in kgw-lure-in" type="text" data-lure-rename maxlength="${NAME_MAX}" value="${esc(renaming.value)}" aria-label="New name" spellcheck="false" autocomplete="off">`;
      acts = btn("rename-save", "Save", { primary: true }) + btn("rename-cancel", "Cancel");
    } else if (discarding === l.id) {
      acts = `<span class="kgw-lure-ask">Discard it?</span>${btn("discard-yes", "Discard")}${btn("discard-no", "Keep")}`;
    } else {
      acts = btn(`equip:${l.id}`, "Equip", { disabled: on || count <= 0, title: on ? "It is on your line" : count <= 0 ? "None left. Restock it first." : "Put it on your line" })
        + btn(`restock:${l.id}`, "Restock", { disabled: count >= PACK_MAX, title: count >= PACK_MAX ? "This pack is full" : "Forge more of this lure" })
        + iconBtn(`rename:${l.id}`, "pen", "Rename")
        + (starter ? "" : iconBtn(`discard:${l.id}`, "trash", "Discard"));
    }
    return `<article class="kgw-lure-card${on ? " on" : ""}" data-lure-card="${esc(l.id)}">
        <span class="kgw-lure-pic" aria-hidden="true">${lureSvg(l.build)}</span>
        <span class="kgw-lure-card-t">${title}<span class="kgw-lure-card-s"><span>${esc(kindLabel(l.build.kind))}</span><span>${count} left</span>${on ? `<span class="kgw-lure-badge">Equipped</span>` : ""}</span></span>
        <span class="kgw-lure-card-acts">${acts}</span>
      </article>`;
  }

  function kindBody(s: TackleSave): string {
    return `<p class="kgw-frame-hint">Each kind swims its own way, and different fish like different lures. Pick one to forge.</p>
      <div class="kgw-lure-grid kgw-lure-kinds">${LURE_KINDS.map((def) => tile(s, def)).join("")}</div>`;
  }

  function tile(s: TackleSave, def: LureKindDef): string {
    if (def.secret && !s.secret) {
      const line = `Find the five old notes (${clueCount(s)} of ${CLUES.length})`;
      return `<button type="button" class="kgw-lure-tile locked" data-lure-act="kind:${def.kind}" aria-disabled="true" title="${esc(line)}">
          <span class="kgw-lure-pic kgw-lure-q" aria-hidden="true">???</span>
          <span class="kgw-lure-tile-t"><b>???</b></span>
          <span class="kgw-lure-likes">${esc(line)}</span>
        </button>`;
    }
    const names = def.likes.map((id) => speciesById(id)?.name).filter((n): n is string => !!n);
    const likes = names.length ? `Likes: ${names.join(", ")}` : def.secret ? "Wakes the monsters of the deep" : "Likes: any fish";
    const on = kind === def.kind;
    return `<button type="button" class="kgw-lure-tile${def.secret ? " secret" : ""}${on ? " on" : ""}" data-lure-act="kind:${def.kind}" aria-pressed="${on}" title="${esc(def.label)}">
        <span class="kgw-lure-pic" aria-hidden="true">${lureSvg({ ...build, kind: def.kind })}</span>
        <span class="kgw-lure-tile-t"><b>${esc(def.label)}</b><span class="kgw-lure-depth">${DEPTH[def.depth]}</span></span>
        <span class="kgw-lure-blurb">${esc(def.blurb)}</span>
        <span class="kgw-lure-likes" title="${esc(likes)}">${esc(likes)}</span>
      </button>`;
  }

  function heatBody(): string {
    const q = quality();
    const last = hits[hits.length - 1];
    const slots = Array.from({ length: STRIKES }, (_, i) => {
      const h = hits[i];
      return h
        ? `<span class="kgw-lure-hit ${hitClass(h.acc)}"><b>${hitWord(h.acc)}</b><span>${pct0(h.acc)}</span></span>`
        : `<span class="kgw-lure-hit"><b>Strike ${i + 1}</b><span>Ready</span></span>`;
    }).join("");
    const read = q === null ? "Watch the glow, then strike."
      : hits.length < STRIKES ? `Quality so far: ${pct0(q)}`
      : `${qualityWord(q)} work (${pct0(q)}). ${makesText(q)}`;
    const hint = isLeviathan()
      ? "The old notes say: strike true three times, and the deep will answer."
      : "Strike when the bright line is in the glowing middle. Three strikes shape the lure.";
    return `<div class="kgw-lure-forge${isLeviathan() ? " lev" : ""}">
        <span class="kgw-lure-pic big" aria-hidden="true">${lureSvg(build)}</span>
        <p class="kgw-frame-hint">${esc(hint)}</p>
        <div class="kgw-lure-bar" data-lure-bar role="img" aria-label="Heat bar">
          <span class="kgw-lure-zone" style="left:${pct(0.5 - ZONE / 2)};width:${pct(ZONE)}"></span>
          ${hits.map((h) => `<span class="kgw-lure-tick" style="left:${pct(h.pos)}"></span>`).join("")}
          <span class="kgw-lure-marker" data-lure-marker style="left:${pct(pos)}"></span>
          ${last ? `<span class="kgw-lure-spark ${hitClass(last.acc)}" data-lure-spark style="left:${pct(last.pos)}" aria-hidden="true"></span>` : ""}
        </div>
        <div class="kgw-lure-hits">${slots}</div>
        <div class="kgw-lure-strike-row">
          <button type="button" class="btn-mini ok primary kgw-lure-strike" data-lure-act="strike"${hits.length >= STRIKES ? " disabled" : ""} title="Strike (Space)">${icon("bolt", 14)}<span>Strike</span></button>
          <span class="kgw-lure-read" data-lure-quality title="${esc(read)}" aria-live="polite">${esc(read)}</span>
        </div>
      </div>`;
  }

  function paintBody(): string {
    const sw = (field: "body" | "accent", cur: number): string => LURE_SWATCHES.map((c) =>
      `<button type="button" class="kgw-lure-sw" role="radio" aria-checked="${c.hex === cur}" data-lure-act="${field}:${c.hex}" style="--sw:${hex(c.hex)}" title="${esc(c.label)}" aria-label="${esc(c.label)}"></button>`).join("");
    const finish = FINISHES.find((f) => f.id === build.finish)?.line ?? "";
    return `<div class="kgw-lure-split">
        <span class="kgw-lure-pic big" aria-hidden="true">${lureSvg(build)}</span>
        <div class="kgw-lure-opts">
          ${group("Body color", sw("body", build.body))}
          ${group("Accent color", sw("accent", build.accent))}
          ${group("Pattern", chips("pattern", PATTERNS, build.pattern))}
          ${group("Finish", chips("finish", FINISHES, build.finish))}
          <p class="kgw-lure-line" title="${esc(finish)}">${esc(finish)}</p>
        </div>
      </div>`;
  }

  function rigBody(): string {
    return `<div class="kgw-lure-split">
        <span class="kgw-lure-pic big" aria-hidden="true">${lureSvg(build)}</span>
        <div class="kgw-lure-opts">
          ${group("Size", rigs("size", SIZES, build.size))}
          ${group("Hooks", rigs("hooks", HOOKS, build.hooks))}
        </div>
      </div>`;
  }

  function nameBody(): string {
    const q = quality() ?? 0;
    const size = SIZES.find((o) => o.id === build.size)?.label ?? build.size;
    const hooks = HOOKS.find((o) => o.id === build.hooks)?.label ?? build.hooks;
    const sum = `${kindLabel(build.kind)}, ${size.toLowerCase()}, ${hooks.toLowerCase()} hooks, ${qualityWord(q).toLowerCase()} work, ${isLeviathan() ? (makes(q) === 1 ? "one lure" : `${makes(q)} lures`) : `a pack of ${makes(q)}`}`;
    return `<div class="kgw-lure-split">
        <span class="kgw-lure-pic big" aria-hidden="true">${lureSvg(build)}</span>
        <div class="kgw-lure-opts">
          <div class="kgw-lure-group">
            <span class="kgw-lure-sub">Lure name</span>
            <div class="kgw-lure-namerow">
              <input class="kgw-frame-in" type="text" data-lure-name maxlength="${NAME_MAX}" value="${esc(name)}" aria-label="Lure name" spellcheck="false" autocomplete="off">
              ${btn("reroll", "Reroll", { ic: "refresh", title: "Roll a new name (replaces what you typed)" })}
            </div>
          </div>
          <p class="kgw-frame-hint">Type any name you like, or keep the one the workbench made up.</p>
          <p class="kgw-lure-line" title="${esc(sum)}">${esc(sum)}</p>
        </div>
      </div>`;
  }

  function doneBody(s: TackleSave): string {
    const l = landed;
    if (!l) return "";
    const design = s.lures.find((x) => x.id === l.id);
    const count = s.packs[l.id] ?? 0;
    const title = l.leviathan ? `The anvil rings like a far-off bell. You made ${l.name}!`
      : l.restock ? `Clang! ${l.added} more ${l.name}.`
      : `Clang! A pack of ${l.added} ${l.name}.`;
    const line = l.leviathan
      ? `This is the Leviathan lure. ${l.added === 1 ? "There is only one" : `You made ${l.added}`}, so guard your line. Cast it where the monsters sleep.`
      : `You have ${count} in the box. Lose them to a cut line and you can forge more here.`;
    const clue = l.clue
      ? `<div class="kgw-lure-clue" data-lure-clue>
          <span class="kgw-lure-sub">The workbench drawer slid open. An old note was inside!</span>
          <b title="${esc(l.clue.title)}">${esc(l.clue.title)}</b>
          <p>${esc(l.clue.text)}</p>
        </div>`
      : "";
    return `<div class="kgw-lure-done${l.leviathan ? " lev" : ""}">
        <span class="kgw-lure-pic big" aria-hidden="true">${lureSvg(design?.build ?? build)}</span>
        <b class="kgw-lure-done-t" title="${esc(title)}">${esc(title)}</b>
        <p class="kgw-frame-hint">${esc(line)}</p>
        ${clue}
      </div>`;
  }

  // ---------------------------------------------------------------------------------------------- actions

  function go(s: KgwLureStep): void {
    if (s !== "heat") stopHeat();
    if (s === "box") { restock = null; landed = null; renaming = null; discarding = null; }
    if (s === "name" && !typed) name = autoLureName(build, nameN);
    step = s;
    err = "";
    paint();
    if (s === "heat" && hits.length < STRIKES) startHeat();
  }

  function back(): void {
    switch (step) {
      case "heat": go(restock ? "box" : "kind"); return;
      case "paint": go("heat"); return;
      case "rig": go("paint"); return;
      case "name": go("rig"); return;
      default: go("box");
    }
  }

  function next(): void {
    if (step === "heat") {
      if (hits.length < STRIKES) return;
      if (restock) restockNow(); else go("paint");
    } else if (step === "paint") go("rig");
    else if (step === "rig") go("name");
  }

  function showErr(msg: string): void {
    err = msg;
    const p = el?.querySelector<HTMLElement>("[data-lure-err]");
    if (p) { p.textContent = msg; p.title = msg; p.hidden = !msg; }
  }

  function startNew(): void {
    if (d.tackle().lures.length >= LURES_MAX) { showErr("The box is full. Discard a lure to make room."); return; }
    kind = null;
    build = defaultBuild("spinner");
    restock = null;
    hits = [];
    name = "";
    nameN = 0;
    typed = false;
    landed = null;
    go("kind");
  }

  function startRestock(id: string): void {
    const l = d.tackle().lures.find((x) => x.id === id);
    if (!l) return;
    restock = id;
    kind = l.build.kind;
    build = { ...l.build };
    hits = [];
    landed = null;
    renaming = null;
    discarding = null;
    go("heat");
  }

  function pickKind(arg: string, locked: boolean): void {
    const def = LURE_KINDS.find((k) => k.kind === arg);
    if (!def) return;
    const s = d.tackle();
    if (locked || (def.secret && !s.secret)) { showErr(`Find the five old notes first (${clueCount(s)} of ${CLUES.length}).`); return; }
    if (kind !== def.kind) hits = [];
    kind = def.kind;
    build = { ...build, kind: def.kind };
    go("heat");
  }

  function strike(): void {
    if (step !== "heat" || hits.length >= STRIKES) return;
    hits = [...hits, { pos, acc: strikeAccuracy(pos) }];
    if (hits.length >= STRIKES) stopHeat();
    err = "";
    paint(hits.length < STRIKES ? "strike" : "next");
  }

  function forgeNow(): void {
    if (step !== "name") return;
    const q = quality();
    if (q === null) return;
    const clean = cleanName(name);
    if (!clean) { showErr(NAME_RULE); return; }
    const prev = d.tackle();
    const r = forgeLure(prev, build, clean, q, d.now(), forgeOpts());
    if ("error" in r) { showErr(r.error); return; }
    land(prev, r.save, r.id, r.save.packs[r.id] ?? makes(q), false);
  }

  function restockNow(): void {
    const id = restock;
    const q = quality();
    if (!id || q === null) return;
    const prev = d.tackle();
    const r = restockLure(prev, id, q, forgeOpts());
    if ("error" in r) { showErr(r.error); return; }
    land(prev, r.save, id, r.added, true);
  }

  /** A forge or a restock landed: keep it, tell the view, and open the drawer clue when `forged` first reaches 3. */
  function land(prev: TackleSave, save: TackleSave, id: string, added: number, restocked: boolean): void {
    d.setTackle(save);
    d.onForged(id);
    let clue: ClueDef | null = null;
    if (prev.forged < 3 && save.forged >= 3) {
      const had = prev.clues.includes("bench-drawer");
      d.onClue("bench-drawer");
      if (!had && d.tackle().clues.includes("bench-drawer")) clue = CLUES.find((c) => c.id === "bench-drawer") ?? null;
    }
    const design = save.lures.find((l) => l.id === id);
    const item: KgwForged = { kind: "lure", id, name: design?.name ?? name, svg: lureSvg(design?.build ?? build) };
    if (d.offerGroom?.(item)) { close(); return; }
    landed = {
      id,
      name: item.name,
      added,
      restock: restocked,
      leviathan: (design?.build.kind ?? build.kind) === "leviathan",
      clue,
    };
    go("done");
  }

  function saveRename(): void {
    const r0 = renaming;
    if (!r0) return;
    const clean = cleanName(r0.value);
    if (!clean) { showErr(NAME_RULE); return; }
    const r = renameLure(d.tackle(), r0.id, clean);
    if ("error" in r) { showErr(r.error); return; }
    d.setTackle(r);
    renaming = null;
    err = "";
    paint(`rename:${r0.id}`);
  }

  function act(a: string, locked: boolean): void {
    const at = a.indexOf(":");
    const verb = at < 0 ? a : a.slice(0, at);
    const arg = at < 0 ? "" : a.slice(at + 1);
    switch (verb) {
      case "close": close(); return;
      case "back": back(); return;
      case "box": go("box"); return;
      case "new": startNew(); return;
      case "next": next(); return;
      case "equip": d.setTackle(equipLure(d.tackle(), arg)); err = ""; paint(`restock:${arg}`); return;
      case "restock": startRestock(arg); return;
      case "rename": {
        const l = d.tackle().lures.find((x) => x.id === arg);
        if (!l) return;
        renaming = { id: l.id, value: l.name };
        discarding = null;
        err = "";
        paint();
        return;
      }
      case "rename-save": saveRename(); return;
      case "rename-cancel": { const id = renaming?.id; renaming = null; err = ""; paint(id ? `rename:${id}` : null); return; }
      case "discard": discarding = arg; renaming = null; err = ""; paint(); return;
      case "discard-yes": {
        const id = discarding;
        discarding = null;
        if (id) d.setTackle(discardLure(d.tackle(), id));
        paint();
        return;
      }
      case "discard-no": { const id = discarding; discarding = null; paint(id ? `discard:${id}` : null); return; }
      case "kind": pickKind(arg, locked); return;
      case "strike": strike(); return;
      case "again": hits = []; err = ""; paint("strike"); startHeat(); return;
      case "body":
      case "accent": {
        const c = LURE_SWATCHES.find((x) => String(x.hex) === arg);
        if (!c) return;
        build = verb === "body" ? { ...build, body: c.hex } : { ...build, accent: c.hex };
        paint(a);
        return;
      }
      case "pattern": { const o = PATTERNS.find((x) => x.id === arg); if (o) { build = { ...build, pattern: o.id }; paint(a); } return; }
      case "finish": { const o = FINISHES.find((x) => x.id === arg); if (o) { build = { ...build, finish: o.id }; paint(a); } return; }
      case "size": { const o = SIZES.find((x) => x.id === arg); if (o) { build = { ...build, size: o.id }; paint(a); } return; }
      case "hooks": { const o = HOOKS.find((x) => x.id === arg); if (o) { build = { ...build, hooks: o.id }; paint(a); } return; }
      case "reroll": nameN++; name = autoLureName(build, nameN); typed = false; err = ""; paint(a); return;
      case "forge": forgeNow(); return;
      case "done-equip": if (landed) { d.setTackle(equipLure(d.tackle(), landed.id)); err = ""; paint(); } return;
    }
  }

  function onClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-lure-act]") : null;
    if (!t || !el || !el.contains(t)) return;
    if (t instanceof HTMLButtonElement && t.disabled) return;
    act(t.dataset.lureAct ?? "", t.getAttribute("aria-disabled") === "true");
  }

  function onInput(e: Event): void {
    const t = e.target;
    if (!(t instanceof HTMLInputElement)) return;
    if (t.hasAttribute("data-lure-name")) { name = t.value; typed = true; }
    else if (t.hasAttribute("data-lure-rename") && renaming) renaming = { id: renaming.id, value: t.value };
    else return;
    if (err) showErr("");
  }

  function onKey(e: KeyboardEvent): void {
    if (e.key === "Escape") return; // Esc goes on to the world's handler (which calls escape())
    e.stopPropagation(); // keys pressed in the dialog never walk the avatar
    const t = e.target;
    if (e.key === "Enter" && t instanceof HTMLInputElement) {
      e.preventDefault();
      if (t.hasAttribute("data-lure-name")) forgeNow();
      else if (t.hasAttribute("data-lure-rename")) saveRename();
      return;
    }
    if (e.key === " " && step === "heat" && hits.length < STRIKES) {
      e.preventDefault(); // Space strikes, it never presses the focused button
      if (!e.repeat) strike();
    }
  }

  // ---------------------------------------------------------------------------------------------- lifecycle

  function close(): void {
    stopHeat();
    const root = el;
    el = null;
    marker = null;
    step = null;
    restock = null;
    landed = null;
    renaming = null;
    discarding = null;
    err = "";
    root?.remove();
  }

  function isOpen(): boolean {
    if (el && !el.isConnected) close(); // the stage was cleared from outside
    return el !== null;
  }

  return {
    open() {
      if (isOpen()) { el?.focus({ preventScroll: true }); return; }
      const root = document.createElement("section");
      root.className = "kgw-frame kgw-lure";
      root.tabIndex = -1;
      root.dataset.lureBench = "";
      root.setAttribute("role", "dialog");
      root.setAttribute("aria-modal", "true");
      root.setAttribute("aria-label", TITLE);
      root.addEventListener("click", onClick);
      root.addEventListener("input", onInput);
      root.addEventListener("keydown", onKey);
      el = root;
      d.stage.appendChild(root);
      kind = null;
      hits = [];
      name = "";
      nameN = 0;
      typed = false;
      go("box");
    },
    close,
    isOpen,
    escape() {
      if (!isOpen()) return false;
      if (renaming || discarding) { renaming = null; discarding = null; err = ""; paint(); return true; }
      if (step !== "box") { go("box"); return true; }
      close();
      return true;
    },
    probe() {
      const q = quality();
      const open = isOpen();
      return {
        open,
        step: open ? step : null,
        kind,
        strikes: hits.map((h) => h.acc),
        quality: q,
        name,
        packs: step === "done" && landed ? landed.added : q === null ? 0 : makes(q),
      };
    },
  };
}
