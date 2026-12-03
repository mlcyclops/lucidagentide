// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_rack.ts - P-WORLDS.KG10 (ADR-0715): the cabin's rod rack, a world dialog on the frame dialog's
// shell (.kgw-frame, `data-rack-*` hooks). One row per rod, the starter (Grandpa's cane pole) first: a drawing
// (rodSvg), the name, its power and reel, an Equipped badge or an Equip button, Rename (inline input, Save or Cancel,
// renameRod) and Retire (never the starter; an inline "Retire <name>? Yes / No" first, retireRod). The header counts
// "n of 12"; the footer's Craft a new rod closes the rack and hands over to the crafting table (deps.craft). Every
// change of the save goes through deps.setTackle. One dialog at a time; Esc (escape()) first cancels an open rename or
// retire question, then closes the dialog.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { rodSummary } from "./kgw_rod_craft.ts";
import {
  cleanName, equippedRod, equipRod, NAME_MAX, RACK_MAX, renameRod, retireRod, STARTER_ROD,
  type RodDesign, type TackleSave,
} from "./kgw_tackle.ts";
import { rodSvg } from "./kgw_tackle_meshes.ts";

export interface KgwRackDeps {
  stage: HTMLElement;
  tackle(): TackleSave;
  setTackle(s: TackleSave): void;
  /** Craft a new rod: the view opens the crafting table's rod dialog. */
  craft(): void;
}

export interface KgwRack {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: cancels an open rename or retire question, else closes the dialog (true); false when closed. */
  escape(): boolean;
  probe(): { open: boolean; rods: number; equipped: string };
}

/** The rods on the rack, the starter first. */
const rackRods = (s: TackleSave): RodDesign[] => [STARTER_ROD, ...s.rods.filter((r) => r.id !== STARTER_ROD.id)];

export function createRack(d: KgwRackDeps): KgwRack {
  let el: HTMLElement | null = null;
  /** The rod being renamed, and the text typed so far. */
  let editing: { id: string; value: string } | null = null;
  /** The rod waiting for "Retire <name>? Yes / No". */
  let asking: string | null = null;

  const q = <T extends HTMLElement>(sel: string): T | null => el?.querySelector<T>(sel) ?? null;

  function isOpen(): boolean {
    if (el && !el.isConnected) { el = null; editing = null; asking = null; }
    return !!el;
  }

  function err(text: string): void {
    const e = q("[data-rack-err]");
    if (e) { e.textContent = text; e.title = text; e.hidden = !text; }
  }

  function rowHtml(r: RodDesign, on: boolean): string {
    const starter = r.id === STARTER_ROD.id;
    const id = esc(r.id);
    const summary = rodSummary(r.build);
    const edit = editing?.id === r.id ? editing : null;
    const main = edit
      ? `<span class="kgw-rack-main"><input type="text" class="kgw-frame-in" data-rack-name maxlength="${NAME_MAX}" spellcheck="false" autocomplete="off" value="${esc(edit.value)}" aria-label="${esc(`New name for ${r.name}`)}"></span>`
      : `<span class="kgw-rack-main">
          <b class="kgw-rack-name" title="${esc(r.name)}">${esc(r.name)}</b>
          <span class="kgw-rack-sub" title="${esc(summary)}">${esc(summary)}</span>
        </span>`;
    let acts: string;
    if (edit) {
      acts = `<button type="button" class="btn-mini ok primary" data-rack-save="${id}">${icon("check", 12)}<span>Save</span></button>
        <button type="button" class="btn-mini" data-rack-cancel><span>Cancel</span></button>`;
    } else if (asking === r.id) {
      const ask = `Retire ${r.name}?`;
      acts = `<span class="kgw-rack-ask" title="${esc(ask)}">${esc(ask)}</span>
        <button type="button" class="btn-mini danger" data-rack-yes="${id}"><span>Yes</span></button>
        <button type="button" class="btn-mini" data-rack-cancel><span>No</span></button>`;
    } else {
      acts = `${on
        ? `<span class="kgw-rack-badge">${icon("check", 12)}<span>Equipped</span></span>`
        : `<button type="button" class="btn-mini ok" data-rack-equip="${id}"><span>Equip</span></button>`}
        ${starter ? "" : `<button type="button" class="btn-mini" data-rack-rename="${id}" title="${esc(`Rename ${r.name}`)}">${icon("pen", 12)}<span>Rename</span></button>
        <button type="button" class="btn-mini" data-rack-retire="${id}" title="${esc(`Retire ${r.name}`)}">${icon("trash", 12)}<span>Retire</span></button>`}`;
    }
    return `<li class="kgw-rack-row${on ? " on" : ""}">
        <span class="kgw-rack-pic" aria-hidden="true">${rodSvg(r.build)}</span>
        ${main}
        <span class="kgw-rack-acts">${acts}</span>
      </li>`;
  }

  function paint(): void {
    if (!el) return;
    const s = d.tackle();
    const rods = rackRods(s);
    const on = equippedRod(s).id;
    if (editing && !rods.some((r) => r.id === editing?.id)) editing = null;
    if (asking && !rods.some((r) => r.id === asking)) asking = null;
    const count = q("[data-rack-count]");
    if (count) count.textContent = `${rods.length} of ${RACK_MAX}`;
    const list = q("[data-rack-list]");
    if (list) list.innerHTML = rods.map((r) => rowHtml(r, r.id === on)).join("");
    const input = q<HTMLInputElement>("[data-rack-name]");
    if (input) { input.focus({ preventScroll: true }); input.select(); }
  }

  function save(id: string): void {
    const value = editing?.id === id ? editing.value : "";
    const n = cleanName(value);
    if (!n) { err(`Names are 1 to ${NAME_MAX} letters long.`); return; }
    const r = renameRod(d.tackle(), id, n);
    if ("error" in r) { err(r.error); return; }
    editing = null;
    d.setTackle(r);
    err("");
    paint();
    el?.focus({ preventScroll: true });
  }

  /** Back from a rename or a retire question to the plain rows. */
  function cancel(): void {
    editing = null;
    asking = null;
    err("");
    paint();
    el?.focus({ preventScroll: true });
  }

  function onClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || !el) return;
    if (t.closest("[data-rack-close]")) { close(); return; }
    if (t.closest("[data-rack-craft]")) { close(); d.craft(); return; }
    if (t.closest("[data-rack-cancel]")) { cancel(); return; }
    const save1 = t.closest<HTMLElement>("[data-rack-save]")?.dataset.rackSave;
    if (save1 !== undefined) { save(save1); return; }
    const equip = t.closest<HTMLElement>("[data-rack-equip]")?.dataset.rackEquip;
    if (equip !== undefined) { d.setTackle(equipRod(d.tackle(), equip)); err(""); paint(); return; }
    const rename = t.closest<HTMLElement>("[data-rack-rename]")?.dataset.rackRename;
    if (rename !== undefined) {
      const r = d.tackle().rods.find((x) => x.id === rename);
      if (r) { editing = { id: r.id, value: r.name }; asking = null; err(""); paint(); }
      return;
    }
    const retire = t.closest<HTMLElement>("[data-rack-retire]")?.dataset.rackRetire;
    if (retire !== undefined) { asking = retire; editing = null; err(""); paint(); return; }
    const yes = t.closest<HTMLElement>("[data-rack-yes]")?.dataset.rackYes;
    if (yes !== undefined && yes !== STARTER_ROD.id) {
      asking = null;
      d.setTackle(retireRod(d.tackle(), yes));
      err("");
      paint();
      el.focus({ preventScroll: true });
    }
  }

  function close(): void {
    const me = el;
    el = null;
    editing = null;
    asking = null;
    me?.remove();
  }

  function open(): void {
    if (isOpen()) { el?.focus({ preventScroll: true }); return; }
    const me = document.createElement("section");
    me.className = "kgw-frame kgw-rack";
    me.tabIndex = -1;
    me.setAttribute("role", "dialog");
    me.setAttribute("aria-modal", "true");
    me.setAttribute("aria-label", "Rod rack");
    me.innerHTML = `
      <header class="kgw-frame-h">
        <span class="kgw-rack-ic" aria-hidden="true">${icon("toolbox", 16)}</span>
        <b class="kgw-frame-title" title="Rod rack">Rod rack</b>
        <span class="kgw-frame-ratio" data-rack-count></span>
        <button type="button" class="viz-panel-btn" data-rack-close aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-frame-body kgw-rack-body">
        <p class="kgw-frame-hint">Pick the rod you fish with. A retired rod is gone for good.</p>
        <ul class="kgw-rack-list" data-rack-list></ul>
      </div>
      <footer class="kgw-frame-f">
        <p class="kgw-frame-err" data-rack-err role="alert" hidden></p>
        <span class="kgw-frame-acts">
          <button type="button" class="btn-mini" data-rack-close><span>Close</span></button>
          <button type="button" class="btn-mini ok primary" data-rack-craft>${icon("plus", 12)}<span>Craft a new rod</span></button>
        </span>
      </footer>`;
    me.addEventListener("click", onClick);
    me.addEventListener("input", (e) => {
      if (editing && e.target instanceof HTMLInputElement && e.target.matches("[data-rack-name]")) { editing.value = e.target.value; err(""); }
    });
    // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
    me.addEventListener("keydown", (e) => {
      if (e.key === "Escape") return;
      e.stopPropagation();
      if (e.key === "Enter" && editing && e.target instanceof HTMLInputElement && e.target.matches("[data-rack-name]")) { e.preventDefault(); save(editing.id); }
    });
    el = me;
    editing = null;
    asking = null;
    d.stage.appendChild(me);
    paint();
    me.focus({ preventScroll: true });
  }

  return {
    open,
    close,
    isOpen,
    escape: () => {
      if (!isOpen()) return false;
      if (editing || asking) cancel(); else close();
      return true;
    },
    probe: () => {
      const s = d.tackle();
      return { open: isOpen(), rods: rackRods(s).length, equipped: equippedRod(s).id };
    },
  };
}
