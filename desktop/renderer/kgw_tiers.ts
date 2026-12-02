// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_tiers.ts - P-WORLDS.KG11 (ADR-0716): the player's points and tiers in the Knowledge World.
// A header chip (inserted before the Chest button: a star, the points, the tier label and a thin bar to the next
// tier) opens the Tiers dialog on the frame dialog's shell (.kgw-frame, `data-tiers-*` hooks): every tier with its
// points, its perks in plain words and its reward (lureSvg / rodSvg), Claim for a reached tier whose reward is not
// yet claimed (deps.claim), and the 10 newest awards. toast(pts, label) floats "+25 Rare catch" near the chip
// (stacking, 1.6 s; reduced motion: a fade only). tierUp(t) shows a centered card with playTierUp(): the new tier,
// its perks and its reward with Claim. The points save itself lives in the view (kgw_points.ts is the pure model).
// Esc (escape()) first closes the tier-up card, then the dialog.

import { cssZoom } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { nextTier, PERK_TEXT, tierOf, TIERS, unclaimed, type PointsSave, type TierDef, type TierId } from "./kgw_points.ts";
import { playTierUp } from "./kgw_sound.ts";
import { lureSvg, rodSvg } from "./kgw_tackle_meshes.ts";
import { tipValue } from "./tip_text.ts";

export interface KgwTiersDeps {
  stage: HTMLElement;
  /** The world header; the chip goes in before the button with `data-kgw-chest`. */
  header: HTMLElement;
  points(): PointsSave;
  /** Claim a reached tier's reward into the tackle; the view updates the save, then calls paint(). */
  claim(id: TierId): void;
  /** false: reduced motion (toasts and the card fade only). */
  motion: boolean;
}

export interface KgwTiers {
  /** Repaints the chip, and the dialog and the tier-up card when open. */
  paint(): void;
  open(): void;
  close(): void;
  /** The dialog or the tier-up card is open. */
  isOpen(): boolean;
  /** Esc: closes the tier-up card, else the dialog (true); false when nothing is open. */
  escape(): boolean;
  tierUp(t: TierDef): void;
  toast(pts: number, label: string): void;
  probe(): { open: boolean; points: number; tier: TierId };
}

const TOAST_MS = 1600;
const TOAST_MAX = 5;
const LOG_SHOWN = 10;

const fmtPts = (n: number): string => Math.max(0, Math.round(n)).toLocaleString("en-US");

function perkHtml(t: TierDef): string {
  if (!t.perks.length) return `<p class="kgw-tiers-perk none">No perk yet. Every point counts toward the next tier.</p>`;
  return t.perks.map((p) => `<p class="kgw-tiers-perk">${icon("sparkle", 11)}<span>${esc(PERK_TEXT[p])}</span></p>`).join("");
}

function when(at: number): string {
  const dt = new Date(at);
  if (!Number.isFinite(dt.getTime())) return "";
  return dt.toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

export function createTiers(d: KgwTiersDeps): KgwTiers {
  let el: HTMLElement | null = null;
  let card: HTMLElement | null = null;
  /** The tier the card shows. */
  let cardTier: TierDef | null = null;
  let toasts: HTMLElement | null = null;

  // the header chip (a re-created world replaces an old chip instead of doubling it)
  d.header.querySelector("[data-kgw-points]")?.remove();
  const chip = document.createElement("button");
  chip.type = "button";
  chip.className = "btn-mini orbit-btn kgw-points-chip";
  chip.dataset.kgwPoints = "";
  chip.setAttribute("aria-haspopup", "dialog");
  chip.innerHTML = `${icon("star", 13)}<b class="kgw-points-n" data-kgw-points-n>0</b><span class="kgw-points-tier" data-kgw-points-tier></span>`
    + `<i class="kgw-points-bar" aria-hidden="true"><i data-kgw-points-fill></i></i><i class="kgw-points-dot" data-kgw-points-dot hidden aria-hidden="true"></i>`;
  const chest = d.header.querySelector("[data-kgw-chest]");
  if (chest && chest.parentElement) chest.parentElement.insertBefore(chip, chest); else d.header.appendChild(chip);
  chip.addEventListener("click", () => { if (el && el.isConnected) close(); else open(); });

  const q = <T extends HTMLElement>(root: HTMLElement | null, sel: string): T | null => root?.querySelector<T>(sel) ?? null;

  function dialogOpen(): boolean {
    if (el && !el.isConnected) el = null;
    return !!el;
  }

  function cardOpen(): boolean {
    if (card && !card.isConnected) { card = null; cardTier = null; }
    return !!card;
  }

  const isClaimed = (s: PointsSave, id: TierId): boolean => s.claimed.includes(id);

  function paintChip(s: PointsSave): void {
    const cur = tierOf(s.points);
    const next = nextTier(s.points);
    const frac = next ? Math.min(1, Math.max(0, (s.points - cur.min) / Math.max(1, next.min - cur.min))) : 1;
    const n = q(chip, "[data-kgw-points-n]");
    if (n) n.textContent = fmtPts(s.points);
    const tier = q(chip, "[data-kgw-points-tier]");
    if (tier) tier.textContent = cur.label;
    const fill = q(chip, "[data-kgw-points-fill]");
    if (fill) fill.style.width = `${Math.round(frac * 100)}%`;
    const open = unclaimed(s).length;
    const dot = q(chip, "[data-kgw-points-dot]");
    if (dot) dot.hidden = open === 0;
    chip.classList.toggle("claim", open > 0);
    const desc = (next ? `${fmtPts(next.min - s.points)} more points to ${next.label}.` : "You reached the top tier.")
      + (open ? ` ${open === 1 ? "A reward is" : `${open} rewards are`} waiting for you.` : "");
    chip.setAttribute("data-tip", tipValue(`${cur.label}, ${fmtPts(s.points)} points`, desc));
    chip.setAttribute("aria-label", `${fmtPts(s.points)} points, tier ${cur.label}. Open the tiers.`);
  }

  function rewardHtml(t: TierDef): string {
    const r = t.reward;
    if (!r) return `<span class="kgw-tiers-reward none"><span class="kgw-tiers-rsub">No reward</span></span>`;
    const sub = r.kind === "lure" ? `A pack of ${r.count} lures` : "A rod for your rack";
    const svg = r.kind === "lure" ? lureSvg(r.design.build) : rodSvg(r.design.build);
    return `<span class="kgw-tiers-reward">
        <span class="kgw-tiers-pic ${r.kind}" aria-hidden="true">${svg}</span>
        <span class="kgw-tiers-rtext">
          <b class="kgw-tiers-rname" title="${esc(r.design.name)}">${esc(r.design.name)}</b>
          <span class="kgw-tiers-rsub" title="${esc(sub)}">${esc(sub)}</span>
        </span>
      </span>`;
  }

  function actHtml(t: TierDef, s: PointsSave, cur: TierDef): string {
    const reached = s.points >= t.min;
    const id = esc(t.id);
    if (!reached) return `<span class="kgw-tiers-badge lock">${esc(`${fmtPts(t.min - s.points)} to go`)}</span>`;
    if (t.reward && !isClaimed(s, t.id)) {
      return `<button type="button" class="btn-mini ok primary" data-tiers-claim="${id}">${icon("check", 12)}<span>Claim</span></button>`;
    }
    if (t.reward) return `<span class="kgw-tiers-badge done">${icon("check", 12)}<span>Claimed</span></span>`;
    return `<span class="kgw-tiers-badge done">${icon("check", 12)}<span>${t.id === cur.id ? "You are here" : "Reached"}</span></span>`;
  }

  function rowHtml(t: TierDef, s: PointsSave, cur: TierDef): string {
    const reached = s.points >= t.min;
    const here = t.id === cur.id;
    return `<li class="kgw-tiers-row${reached ? " reached" : ""}${here ? " on" : ""}" data-tiers-row="${esc(t.id)}">
        <span class="kgw-tiers-main">
          <span class="kgw-tiers-head">
            <span class="kgw-tiers-star" aria-hidden="true">${icon("star", 13)}</span>
            <b class="kgw-tiers-name" title="${esc(t.label)}">${esc(t.label)}</b>
            <span class="kgw-tiers-min">${esc(`${fmtPts(t.min)} points`)}</span>
            ${here ? `<span class="kgw-tiers-badge here">You are here</span>` : ""}
          </span>
          <p class="kgw-tiers-blurb">${esc(t.blurb)}</p>
          ${perkHtml(t)}
        </span>
        ${rewardHtml(t)}
        <span class="kgw-tiers-acts">${actHtml(t, s, cur)}</span>
      </li>`;
  }

  function logHtml(s: PointsSave): string {
    // the save's log is newest last
    const rows = s.log.slice(-LOG_SHOWN).reverse();
    if (!rows.length) return `<p class="kgw-frame-hint">No points yet. Catch a fish, forge a lure or climb a tree.</p>`;
    return `<ol class="kgw-tiers-log">${rows.map((e) => {
      const t = when(e.at);
      return `<li class="kgw-tiers-logrow">
          <b class="kgw-tiers-logpts">${esc(`+${fmtPts(e.pts)}`)}</b>
          <span class="kgw-tiers-loglabel" title="${esc(e.label)}">${esc(e.label)}</span>
          <span class="kgw-tiers-logat">${esc(t)}</span>
        </li>`;
    }).join("")}</ol>`;
  }

  function paintDialog(s: PointsSave): void {
    if (!el) return;
    const cur = tierOf(s.points);
    const next = nextTier(s.points);
    const ratio = q(el, "[data-tiers-ratio]");
    if (ratio) { ratio.textContent = `${fmtPts(s.points)} points, ${cur.label}`; ratio.title = ratio.textContent; }
    const hint = q(el, "[data-tiers-hint]");
    if (hint) hint.textContent = next
      ? `${fmtPts(next.min - s.points)} more points to ${next.label}. Every tier brings a perk and a special lure or rod.`
      : "You reached the top tier. Every perk is yours.";
    const list = q(el, "[data-tiers-list]");
    if (list) list.innerHTML = TIERS.map((t) => rowHtml(t, s, cur)).join("");
    const log = q(el, "[data-tiers-log]");
    if (log) log.innerHTML = logHtml(s);
  }

  function paintCard(s: PointsSave): void {
    if (!card || !cardTier) return;
    const acts = q(card, "[data-tiers-up-claimrow]");
    if (!acts) return;
    const t = cardTier;
    acts.innerHTML = t.reward
      ? (isClaimed(s, t.id)
        ? `<span class="kgw-tiers-badge done">${icon("check", 12)}<span>Claimed</span></span>`
        : `<button type="button" class="btn-mini ok primary" data-tiers-claim="${esc(t.id)}">${icon("check", 12)}<span>Claim</span></button>`)
      : "";
  }

  function paint(): void {
    const s = d.points();
    paintChip(s);
    if (dialogOpen()) paintDialog(s);
    if (cardOpen()) paintCard(s);
  }

  function doClaim(raw: string): void {
    const t = TIERS.find((x) => x.id === raw);
    if (!t) return;
    const s = d.points();
    if (s.points < t.min || !t.reward || isClaimed(s, t.id)) return;
    d.claim(t.id);
    paint();
  }

  function onDialogClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || !el) return;
    if (t.closest("[data-tiers-close]")) { close(); return; }
    const c = t.closest<HTMLElement>("[data-tiers-claim]")?.dataset.tiersClaim;
    if (c !== undefined) doClaim(c);
  }

  function closeDialog(): void {
    const me = el;
    el = null;
    me?.remove();
  }

  function closeCard(): void {
    const me = card;
    card = null;
    cardTier = null;
    me?.remove();
  }

  function close(): void {
    closeCard();
    closeDialog();
    chip.setAttribute("aria-expanded", "false");
  }

  const stopKeys = (me: HTMLElement): void => {
    // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
    me.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
  };

  function open(): void {
    if (dialogOpen()) { el?.focus({ preventScroll: true }); return; }
    const me = document.createElement("section");
    me.className = "kgw-frame kgw-tiers";
    me.tabIndex = -1;
    me.setAttribute("role", "dialog");
    me.setAttribute("aria-modal", "true");
    me.setAttribute("aria-label", "Tiers");
    me.innerHTML = `
      <header class="kgw-frame-h">
        <span class="kgw-tiers-ic" aria-hidden="true">${icon("star", 16)}</span>
        <b class="kgw-frame-title" title="Tiers">Tiers</b>
        <span class="kgw-frame-ratio" data-tiers-ratio></span>
        <button type="button" class="viz-panel-btn" data-tiers-close aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-frame-body kgw-tiers-body">
        <p class="kgw-frame-hint" data-tiers-hint></p>
        <ul class="kgw-tiers-list" data-tiers-list></ul>
        <b class="kgw-frame-sub kgw-tiers-logh">Recent points</b>
        <div data-tiers-log></div>
      </div>
      <footer class="kgw-frame-f">
        <span class="kgw-frame-acts">
          <button type="button" class="btn-mini" data-tiers-close><span>Close</span></button>
        </span>
      </footer>`;
    me.addEventListener("click", onDialogClick);
    stopKeys(me);
    el = me;
    d.stage.appendChild(me);
    chip.setAttribute("aria-expanded", "true");
    paintDialog(d.points());
    me.focus({ preventScroll: true });
  }

  function tierUp(t: TierDef): void {
    closeCard();
    const me = document.createElement("section");
    me.className = `kgw-tiers-up${d.motion ? "" : " still"}`;
    me.tabIndex = -1;
    me.setAttribute("role", "dialog");
    me.setAttribute("aria-modal", "false");
    me.setAttribute("aria-label", `New tier: ${t.label}`);
    const r = t.reward;
    me.innerHTML = `
      <span class="kgw-tiers-up-glow" aria-hidden="true"></span>
      <span class="kgw-tiers-up-star" aria-hidden="true">${icon("star", 34)}</span>
      <span class="kgw-tiers-up-k">New tier</span>
      <b class="kgw-tiers-up-name" title="${esc(t.label)}">${esc(t.label)}</b>
      <p class="kgw-tiers-up-blurb">${esc(t.blurb)}</p>
      <div class="kgw-tiers-up-perks">${perkHtml(t)}</div>
      ${r ? `<div class="kgw-tiers-up-reward">${rewardHtml(t)}</div>` : ""}
      <div class="kgw-tiers-up-acts">
        <span class="kgw-tiers-up-claim" data-tiers-up-claimrow></span>
        <button type="button" class="btn-mini" data-tiers-up-all><span>All tiers</span></button>
        <button type="button" class="btn-mini" data-tiers-up-close><span>${r ? "Later" : "Nice!"}</span></button>
      </div>`;
    me.addEventListener("click", (e) => {
      const x = e.target instanceof Element ? e.target : null;
      if (!x) return;
      if (x.closest("[data-tiers-up-close]")) { closeCard(); return; }
      if (x.closest("[data-tiers-up-all]")) { closeCard(); open(); return; }
      const c = x.closest<HTMLElement>("[data-tiers-claim]")?.dataset.tiersClaim;
      if (c !== undefined) doClaim(c);
    });
    stopKeys(me);
    card = me;
    cardTier = t;
    d.stage.appendChild(me);
    paintCard(d.points());
    paintChip(d.points());
    playTierUp();
    me.focus({ preventScroll: true });
  }

  /** The toast stack sits in the stage right under the chip (the chip lives in the header above the stage). */
  function toastHost(): HTMLElement {
    let host = toasts;
    if (!host || !host.isConnected) {
      host = document.createElement("div");
      host.className = "kgw-points-toasts";
      host.setAttribute("role", "status");
      host.setAttribute("aria-live", "polite");
      d.stage.appendChild(host);
      toasts = host;
    }
    const sr = d.stage.getBoundingClientRect();
    const cr = chip.getBoundingClientRect();
    const under = cr.width > 0 && sr.width > 0;
    const z = cssZoom(d.stage); // rects in zoomed pixels, the style in the stage's own
    // under the chip, kept 90 px clear of the stage's sides; a hidden chip: the stage's top right corner
    host.style.left = under ? `${Math.round(Math.min(sr.width / z - 90, Math.max(90, (cr.left + cr.width / 2 - sr.left) / z)))}px` : "";
    host.classList.toggle("edge", !under);
    return host;
  }

  function toast(pts: number, label: string): void {
    if (pts <= 0) return;
    paintChip(d.points());
    const host = toastHost();
    while (host.childElementCount >= TOAST_MAX) host.firstElementChild?.remove();
    const t = document.createElement("p");
    t.className = `kgw-points-toast${d.motion ? "" : " still"}`;
    t.innerHTML = `<b class="kgw-points-toast-n">${esc(`+${fmtPts(pts)}`)}</b><span class="kgw-points-toast-l" title="${esc(label)}">${esc(label)}</span>`;
    host.appendChild(t);
    chip.classList.remove("bump");
    void chip.offsetWidth;
    chip.classList.add("bump");
    setTimeout(() => { t.remove(); if (toasts && !toasts.childElementCount) { toasts.remove(); toasts = null; } }, TOAST_MS);
  }

  paintChip(d.points());

  return {
    paint,
    open,
    close,
    isOpen: () => dialogOpen() || cardOpen(),
    escape: () => {
      if (cardOpen()) { closeCard(); return true; }
      if (dialogOpen()) { close(); return true; }
      return false;
    },
    tierUp,
    toast,
    probe: () => {
      const s = d.points();
      return { open: dialogOpen() || cardOpen(), points: s.points, tier: tierOf(s.points).id };
    },
  };
}
