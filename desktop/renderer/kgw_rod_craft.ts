// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_rod_craft.ts - P-WORLDS.KG10 (ADR-0715): the crafting table's rod workshop, a world dialog on
// the frame dialog's shell (.kgw-frame, `data-rod-*` hooks). The left column holds the choices (blank, length,
// power, action, handle, reel, blank and wrap colors); the right column shows a live drawing of the rod (rodSvg), its
// stats from rodMods as bars with a word each (Cast, Gentle on the line, Reel speed, Biggest fish), one plain line
// per choice on what it changes, and the name (autoRodName pre-filled, Reroll, or anything the user types). Craft
// adds the rod to the rack (craftRod), or says in one line why not (the rack is full, a bad name). The done card
// offers Equip it, Craft another and Close. Every change of the save goes through deps.setTackle; one dialog at a
// time; Esc (escape()) closes it.
//
// P-WORLDS.KG11 (ADR-0716): after a craft, deps.offerGroom (when given) may take over: when it returns true the dialog
// closes at once and the view runs the groom offer and the reveal; otherwise the done card shows as before.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { KgwForged } from "./kgw_groom_offer.ts";
import {
  autoRodName, cleanName, craftRod, equipRod, NAME_MAX, RACK_MAX, ROD_LENGTH_MAX, ROD_LENGTH_MIN, rodMods,
  type RodAction, type RodBlank, type RodBuild, type RodHandle, type RodPower, type RodReel, type TackleSave,
} from "./kgw_tackle.ts";
import { rodSvg } from "./kgw_tackle_meshes.ts";

export interface KgwRodCraftDeps {
  stage: HTMLElement;
  tackle(): TackleSave;
  setTackle(s: TackleSave): void;
  /** A rod was crafted (already saved through setTackle). */
  onCrafted(id: string): void;
  now(): number;
  /** P-WORLDS.KG11: offer to groom the new rod; true means the view runs the offer and the reveal, so the dialog closes. */
  offerGroom?(item: KgwForged): boolean;
}

export interface KgwRodCraft {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the dialog (true), else false. */
  escape(): boolean;
  probe(): { open: boolean; step: string | null; build: RodBuild | null; name: string };
}

interface RodOpt<T extends string> { id: T; label: string; line: string }

export const ROD_BLANKS: readonly RodOpt<RodBlank>[] = [
  { id: "bamboo", label: "Bamboo", line: "Bendy and old-school. Casts a little shorter." },
  { id: "fiberglass", label: "Fiberglass", line: "Tough and forgiving. A good all-rounder." },
  { id: "graphite", label: "Graphite", line: "Light and stiff. You feel every nibble." },
  { id: "carbon", label: "Carbon", line: "Very light. Reels in a little faster." },
  { id: "driftwood", label: "Driftwood", line: "Wild and handmade. Holds a bit less weight." },
];
export const ROD_POWERS: readonly RodOpt<RodPower>[] = [
  { id: "light", label: "Light", line: "Easy on the line, but only for small fish." },
  { id: "medium", label: "Medium", line: "Good for most fish." },
  { id: "heavy", label: "Heavy", line: "Holds big fish. The line gets tight faster." },
  { id: "x-heavy", label: "Extra heavy", line: "Holds monsters with a baitcast or big game reel." },
];
export const ROD_ACTIONS: readonly RodOpt<RodAction>[] = [
  { id: "slow", label: "Slow", line: "Bends deep. Casts a little shorter." },
  { id: "moderate", label: "Moderate", line: "Bends in the middle. Casts as usual." },
  { id: "fast", label: "Fast", line: "Snaps back quick. Casts a little farther." },
];
export const ROD_HANDLES: readonly RodOpt<RodHandle>[] = [
  { id: "cork", label: "Cork", line: "Warm and light in your hand." },
  { id: "foam", label: "Foam", line: "Soft and grippy, even when wet." },
  { id: "wood", label: "Wood", line: "Smooth and classic." },
  { id: "wrap", label: "Cord wrap", line: "Never slips. Looks cool too." },
];
export const ROD_REELS: readonly RodOpt<RodReel>[] = [
  { id: "spincast", label: "Spincast", line: "Push the button and cast. Reels in a little slow." },
  { id: "spinning", label: "Spinning", line: "A steady reel for most fishing." },
  { id: "baitcast", label: "Baitcast", line: "Reels in faster. Can hold the biggest fish." },
  { id: "fly", label: "Fly", line: "Light and slow. Made for fly fishing." },
  { id: "big-game", label: "Big game", line: "The fastest reel. Made for monsters." },
];

/** The rod's colors (blank and thread wraps). */
const ROD_COLORS: readonly { id: string; label: string; hex: number }[] = [
  { id: "red", label: "Red", hex: 0xc8402f },
  { id: "orange", label: "Orange", hex: 0xe07b26 },
  { id: "gold", label: "Gold", hex: 0xd9a521 },
  { id: "green", label: "Green", hex: 0x3f8f4a },
  { id: "teal", label: "Teal", hex: 0x2a8f8a },
  { id: "blue", label: "Blue", hex: 0x2f5fb3 },
  { id: "purple", label: "Purple", hex: 0x6d4bb0 },
  { id: "black", label: "Black", hex: 0x1e1e22 },
  { id: "white", label: "White", hex: 0xe8e4da },
  { id: "brown", label: "Brown", hex: 0x8a5a2b },
];

const label = <T extends string>(opts: readonly RodOpt<T>[], id: T): string => opts.find((o) => o.id === id)?.label ?? id;
const lineOf = <T extends string>(opts: readonly RodOpt<T>[], id: T): string => opts.find((o) => o.id === id)?.line ?? "";
const find = <T extends string>(opts: readonly RodOpt<T>[], id: string): T | undefined => opts.find((o) => o.id === id)?.id;

/** One line about a rod for lists: "Medium power, spinning reel, 2.4 m". */
export function rodSummary(b: RodBuild): string {
  return `${label(ROD_POWERS, b.power)} power, ${label(ROD_REELS, b.reel).toLowerCase()} reel, ${b.lengthM.toFixed(1)} m`;
}

const fill = (v: number, lo: number, hi: number): number => (Number.isFinite(v) ? Math.max(0, Math.min(1, (v - lo) / (hi - lo))) : 1);
const word = (f: number, low: string, mid: string, high: string): string => (f < 0.34 ? low : f < 0.67 ? mid : high);
const snapLength = (m: number): number => Math.round(Math.max(ROD_LENGTH_MIN, Math.min(ROD_LENGTH_MAX, Number.isFinite(m) ? m : 2.4)) * 10) / 10;
const MONSTER_LB = 1000;

type Pick = "blank" | "power" | "action" | "handle" | "reel";
const GROUPS: readonly { key: Pick; label: string; opts: readonly RodOpt<string>[] }[] = [
  { key: "blank", label: "Blank", opts: ROD_BLANKS },
  { key: "power", label: "Power", opts: ROD_POWERS },
  { key: "action", label: "Action", opts: ROD_ACTIONS },
  { key: "handle", label: "Handle", opts: ROD_HANDLES },
  { key: "reel", label: "Reel", opts: ROD_REELS },
];

function withPick(b: RodBuild, key: Pick, id: string): RodBuild {
  switch (key) {
    case "blank": { const v = find(ROD_BLANKS, id); return v ? { ...b, blank: v } : b; }
    case "power": { const v = find(ROD_POWERS, id); return v ? { ...b, power: v } : b; }
    case "action": { const v = find(ROD_ACTIONS, id); return v ? { ...b, action: v } : b; }
    case "handle": { const v = find(ROD_HANDLES, id); return v ? { ...b, handle: v } : b; }
    case "reel": { const v = find(ROD_REELS, id); return v ? { ...b, reel: v } : b; }
  }
}

function statsHtml(b: RodBuild): string {
  const m = rodMods(b);
  const lb = Math.round(m.maxLb);
  const monster = m.maxLb >= MONSTER_LB;
  const cast = fill(m.castK, 0.8, 1.4);
  const gentle = fill(1.2 - m.tensionK, 0, 0.5); // tensionK 1.2..0.7: lower is gentler
  const reel = fill(m.reelK, 0.8, 1.35);
  const rows: { name: string; f: number; value: string; big?: boolean }[] = [
    { name: "Cast", f: cast, value: word(cast, "Short", "Fair", "Far") },
    { name: "Gentle on the line", f: gentle, value: word(gentle, "Tight", "Steady", "Gentle") },
    { name: "Reel speed", f: reel, value: word(reel, "Slow", "Steady", "Fast") },
    // a log scale: 20 lb is an empty bar, 5000 lb a full one
    { name: "Biggest fish", f: fill(Math.log10(Math.max(1, m.maxLb)), Math.log10(20), Math.log10(5000)), value: monster ? "Strong enough for a monster" : `Up to ${lb} lb`, big: monster },
  ];
  return rows.map((r) => `<div class="kgw-rodcraft-stat${r.big ? " monster" : ""}" title="${esc(`${r.name}: ${r.value}`)}">
      <span class="kgw-rodcraft-stat-l">${esc(r.name)}</span>
      <span class="kgw-rodcraft-bar" aria-hidden="true"><i style="width:${Math.round(r.f * 100)}%"></i></span>
      <span class="kgw-rodcraft-stat-v">${esc(r.value)}</span>
    </div>`).join("");
}

function notesHtml(b: RodBuild): string {
  const lines: [string, string][] = [
    [`Blank: ${label(ROD_BLANKS, b.blank)}.`, lineOf(ROD_BLANKS, b.blank)],
    [`Length: ${b.lengthM.toFixed(1)} m.`, "Longer rods cast farther."],
    [`Power: ${label(ROD_POWERS, b.power)}.`, lineOf(ROD_POWERS, b.power)],
    [`Action: ${label(ROD_ACTIONS, b.action)}.`, lineOf(ROD_ACTIONS, b.action)],
    [`Handle: ${label(ROD_HANDLES, b.handle)}.`, lineOf(ROD_HANDLES, b.handle)],
    [`Reel: ${label(ROD_REELS, b.reel)}.`, lineOf(ROD_REELS, b.reel)],
    ["Colors:", "Just for looks. Pick what you like!"],
  ];
  return lines.map(([k, v]) => `<li><b>${esc(k)}</b> ${esc(v)}</li>`).join("");
}

const swatches = (kind: "color" | "wrap", name: string): string => `
  <div class="kgw-rodcraft-group">
    <span class="kgw-frame-sub">${esc(name)}</span>
    <div class="kgw-rodcraft-sws" role="radiogroup" aria-label="${esc(name)}">${ROD_COLORS.map((c) =>
      `<button type="button" class="kgw-rodcraft-sw" role="radio" aria-checked="false" data-rod-${kind}="${c.hex}" style="--sw:#${c.hex.toString(16).padStart(6, "0")}" aria-label="${esc(c.label)}" title="${esc(c.label)}"></button>`).join("")}</div>
  </div>`;

export function createRodCraft(d: KgwRodCraftDeps): KgwRodCraft {
  let el: HTMLElement | null = null;
  let step: "build" | "done" | null = null;
  let build: RodBuild = { blank: "graphite", lengthM: 2.4, power: "medium", action: "moderate", handle: "cork", reel: "spinning", color: 0x2f5fb3, wrap: 0xd9a521 };
  let reroll = 0;
  /** The user typed the name: build changes no longer replace it with the auto name. */
  let typed = false;
  let name = autoRodName(build, reroll);
  let made: { id: string; name: string; build: RodBuild; equipped: boolean } | null = null;

  const q = <T extends HTMLElement>(sel: string): T | null => el?.querySelector<T>(sel) ?? null;
  const onRack = (s: TackleSave): number => 1 + s.rods.length;

  function isOpen(): boolean {
    if (el && !el.isConnected) { el = null; step = null; }
    return !!el;
  }

  function paintCount(): void {
    const c = q("[data-rod-count]");
    if (c) c.textContent = `${onRack(d.tackle())} of ${RACK_MAX} on the rack`;
  }

  function err(text: string): void {
    const e = q("[data-rod-err]");
    if (e) { e.textContent = text; e.title = text; e.hidden = !text; }
  }

  function renderBuild(): void {
    const body = q("[data-rod-body]"), foot = q("[data-rod-foot]");
    if (!body || !foot) return;
    step = "build";
    body.innerHTML = `
      <div class="kgw-rodcraft-cols">
        <div class="kgw-rodcraft-picks">
          ${GROUPS.map((g) => `<div class="kgw-rodcraft-group">
            <span class="kgw-frame-sub">${esc(g.label)}</span>
            <div class="kgw-rodcraft-seg" role="radiogroup" aria-label="${esc(g.label)}">${g.opts.map((o) =>
              `<button type="button" class="btn-mini" role="radio" aria-checked="false" data-rod-pick="${g.key}:${esc(o.id)}" title="${esc(o.line)}"><span>${esc(o.label)}</span></button>`).join("")}</div>
          </div>`).join("")}
          <div class="kgw-rodcraft-group">
            <span class="kgw-rodcraft-len"><span class="kgw-frame-sub">Length</span><span class="kgw-rodcraft-len-v" data-rod-len-v></span></span>
            <input type="range" class="kgw-rodcraft-range" data-rod-len min="${ROD_LENGTH_MIN}" max="${ROD_LENGTH_MAX}" step="0.1" aria-label="Length in meters">
          </div>
          ${swatches("color", "Blank color")}
          ${swatches("wrap", "Wrap color")}
        </div>
        <div class="kgw-rodcraft-side">
          <div class="kgw-rodcraft-preview" data-rod-preview aria-hidden="true"></div>
          <div class="kgw-rodcraft-stats" data-rod-stats></div>
          <ul class="kgw-rodcraft-notes" data-rod-notes></ul>
          <div class="kgw-frame-field kgw-rodcraft-name">
            <span>Name</span>
            <div class="kgw-rodcraft-namerow">
              <input type="text" class="kgw-frame-in" data-rod-name maxlength="${NAME_MAX}" spellcheck="false" autocomplete="off" aria-label="Rod name">
              <button type="button" class="btn-mini" data-rod-reroll title="Another name">${icon("refresh", 12)}<span>Reroll</span></button>
            </div>
          </div>
        </div>
      </div>`;
    foot.innerHTML = `
      <p class="kgw-frame-err" data-rod-err role="alert" hidden></p>
      <span class="kgw-frame-acts">
        <button type="button" class="btn-mini" data-rod-cancel><span>Cancel</span></button>
        <button type="button" class="btn-mini ok primary" data-rod-craft>${icon("toolbox", 12)}<span>Craft</span></button>
      </span>`;
    const input = q<HTMLInputElement>("[data-rod-name]");
    if (input) input.value = name;
    paintBuild();
    paintCount();
  }

  function paintBuild(): void {
    if (step !== "build") return;
    if (!typed) name = autoRodName(build, reroll);
    el?.querySelectorAll<HTMLElement>("[data-rod-pick]").forEach((b) => {
      const [key, id] = (b.dataset.rodPick ?? "").split(":");
      const g = GROUPS.find((x) => x.key === key);
      const on = !!g && build[g.key] === id;
      b.setAttribute("aria-checked", String(on));
    });
    el?.querySelectorAll<HTMLElement>("[data-rod-color]").forEach((b) => b.setAttribute("aria-checked", String(Number(b.dataset.rodColor) === build.color)));
    el?.querySelectorAll<HTMLElement>("[data-rod-wrap]").forEach((b) => b.setAttribute("aria-checked", String(Number(b.dataset.rodWrap) === build.wrap)));
    const len = q<HTMLInputElement>("[data-rod-len]");
    if (len && Number(len.value) !== build.lengthM) len.value = build.lengthM.toFixed(1);
    const lenV = q("[data-rod-len-v]");
    const lenText = `${build.lengthM.toFixed(1)} m (${(build.lengthM * 3.28084).toFixed(1)} ft)`;
    if (lenV) { lenV.textContent = lenText; lenV.title = lenText; }
    const prev = q("[data-rod-preview]");
    if (prev) prev.innerHTML = rodSvg(build);
    const stats = q("[data-rod-stats]");
    if (stats) stats.innerHTML = statsHtml(build);
    const notes = q("[data-rod-notes]");
    if (notes) notes.innerHTML = notesHtml(build);
    const input = q<HTMLInputElement>("[data-rod-name]");
    if (input && input.value !== name) input.value = name;
  }

  function renderDone(): void {
    const body = q("[data-rod-body]"), foot = q("[data-rod-foot]");
    const m = made;
    if (!body || !foot || !m) return;
    step = "done";
    body.innerHTML = `
      <div class="kgw-rodcraft-done">
        <div class="kgw-rodcraft-preview big" aria-hidden="true">${rodSvg(m.build)}</div>
        <p class="kgw-rodcraft-done-t">Done! <b>${esc(m.name)}</b> is standing in your rod rack.</p>
        <p class="kgw-frame-hint">${m.equipped ? "It is in your hands now. Go catch something!" : "Equip it to fish with it, or swap rods at the rack any time."}</p>
      </div>`;
    foot.innerHTML = `
      <p class="kgw-frame-err" data-rod-err role="alert" hidden></p>
      <span class="kgw-frame-acts">
        <button type="button" class="btn-mini" data-rod-close-done><span>Close</span></button>
        <button type="button" class="btn-mini" data-rod-again>${icon("plus", 12)}<span>Craft another</span></button>
        ${m.equipped
          ? `<button type="button" class="btn-mini ok primary" disabled>${icon("check", 12)}<span>Equipped</span></button>`
          : `<button type="button" class="btn-mini ok primary" data-rod-equip>${icon("check", 12)}<span>Equip it</span></button>`}
      </span>`;
    paintCount();
    q<HTMLButtonElement>("[data-rod-equip]")?.focus({ preventScroll: true });
  }

  function craft(): void {
    const s = d.tackle();
    if (onRack(s) >= RACK_MAX) { err(`The rack is full (${RACK_MAX} rods). Retire one at the rack first.`); return; }
    const n = cleanName(name);
    if (!n) { err(`Give your pole a name, up to ${NAME_MAX} letters.`); return; }
    const r = craftRod(s, build, n, d.now());
    if ("error" in r) { err(r.error); return; }
    d.setTackle(r.save);
    d.onCrafted(r.id);
    if (d.offerGroom?.({ kind: "rod", id: r.id, name: n, svg: rodSvg(build) })) { close(); return; }
    made = { id: r.id, name: n, build: { ...build }, equipped: false };
    renderDone();
  }

  function onClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || !el) return;
    if (t.closest("[data-rod-close]") || t.closest("[data-rod-cancel]") || t.closest("[data-rod-close-done]")) { close(); return; }
    const pick = t.closest<HTMLElement>("[data-rod-pick]")?.dataset.rodPick;
    if (pick !== undefined) {
      const at = pick.indexOf(":");
      const key = GROUPS.find((g) => g.key === pick.slice(0, at))?.key;
      if (key) { build = withPick(build, key, pick.slice(at + 1)); err(""); paintBuild(); }
      return;
    }
    const color = t.closest<HTMLElement>("[data-rod-color]")?.dataset.rodColor;
    if (color !== undefined) { build = { ...build, color: Number(color) }; paintBuild(); return; }
    const wrap = t.closest<HTMLElement>("[data-rod-wrap]")?.dataset.rodWrap;
    if (wrap !== undefined) { build = { ...build, wrap: Number(wrap) }; paintBuild(); return; }
    if (t.closest("[data-rod-reroll]")) { reroll++; typed = false; err(""); paintBuild(); return; }
    if (t.closest("[data-rod-craft]")) { craft(); return; }
    if (t.closest("[data-rod-equip]")) {
      const m = made;
      if (!m) return;
      d.setTackle(equipRod(d.tackle(), m.id));
      m.equipped = true;
      renderDone();
      q<HTMLButtonElement>("[data-rod-again]")?.focus({ preventScroll: true });
      return;
    }
    if (t.closest("[data-rod-again]")) {
      made = null;
      reroll++;
      typed = false;
      renderBuild();
      q<HTMLButtonElement>("[data-rod-craft]")?.focus({ preventScroll: true });
    }
  }

  function onInput(e: Event): void {
    const t = e.target;
    if (!(t instanceof HTMLInputElement)) return;
    if (t.matches("[data-rod-len]")) { build = { ...build, lengthM: snapLength(Number(t.value)) }; paintBuild(); return; }
    if (t.matches("[data-rod-name]")) { name = t.value; typed = true; err(""); }
  }

  function close(): void {
    const me = el;
    el = null;
    step = null;
    made = null;
    me?.remove();
  }

  function open(): void {
    if (isOpen()) { el?.focus({ preventScroll: true }); return; }
    const me = document.createElement("section");
    me.className = "kgw-frame kgw-rodcraft";
    me.tabIndex = -1;
    me.setAttribute("role", "dialog");
    me.setAttribute("aria-modal", "true");
    me.setAttribute("aria-label", "Craft a fishing pole");
    me.innerHTML = `
      <header class="kgw-frame-h">
        <span class="kgw-rodcraft-ic" aria-hidden="true">${icon("toolbox", 16)}</span>
        <b class="kgw-frame-title" title="Craft a fishing pole">Craft a fishing pole</b>
        <span class="kgw-frame-ratio" data-rod-count></span>
        <button type="button" class="viz-panel-btn" data-rod-close aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-frame-body kgw-rodcraft-body" data-rod-body></div>
      <footer class="kgw-frame-f" data-rod-foot></footer>`;
    me.addEventListener("click", onClick);
    me.addEventListener("input", onInput);
    // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
    me.addEventListener("keydown", (e) => {
      if (e.key === "Escape") return;
      e.stopPropagation();
      if (e.key === "Enter" && e.target instanceof HTMLInputElement && e.target.matches("[data-rod-name]")) { e.preventDefault(); craft(); }
    });
    el = me;
    made = null;
    typed = false;
    d.stage.appendChild(me);
    renderBuild();
    me.focus({ preventScroll: true });
  }

  return {
    open,
    close,
    isOpen,
    escape: () => {
      if (!isOpen()) return false;
      close();
      return true;
    },
    probe: () => {
      const on = isOpen();
      return { open: on, step: on ? step : null, build: on ? { ...build } : null, name };
    },
  };
}
