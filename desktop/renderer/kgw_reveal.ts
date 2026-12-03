// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_reveal.ts - P-WORLDS.KG11 (ADR-0716): the forged item's reveal. A centered card over the world
// (`data-reveal-*` hooks): slow turning rays and twinkling sparkles behind it (CSS only), the item's drawing large
// (lureSvg / rodSvg, generated markup), "Your <name> is ready!" and its kind, and playFanfare() as it appears. Then the
// owner's `after` button (for example "See what Lucid found (9)", primary) and Close. With `motion` off (reduced
// motion) the rays and sparkles hold still. One reveal at a time: a second call replaces the first. Esc inside the card
// closes it (the card owns its own Esc, so the world's handler does not also act on it).

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { KgwForged } from "./kgw_groom_offer.ts";
import { playFanfare } from "./kgw_sound.ts";

export interface KgwReveal {
  close(): void;
  isOpen(): boolean;
}

/** Fixed sparkle spots around the drawing: left %, top %, delay s, size px. Fixed, so the card is the same each time. */
const SPARKS: readonly (readonly [number, number, number, number])[] = [
  [12, 18, 0, 10], [84, 14, 0.35, 8], [22, 62, 0.7, 7], [78, 58, 0.15, 11], [50, 6, 0.9, 7],
  [6, 40, 1.1, 6], [94, 36, 0.55, 7], [34, 30, 1.3, 6], [66, 28, 0.45, 8], [44, 70, 1.0, 6],
];

let current: { el: HTMLElement } | null = null;

export function showReveal(d: { stage: HTMLElement; motion: boolean }, item: KgwForged, o: { after?: { label: string; onClick(): void } }): KgwReveal {
  current?.el.remove();
  const kind = item.kind === "lure" ? "New lure" : "New rod";
  const title = `Your ${item.name} is ready!`;
  const me = document.createElement("section");
  me.className = `kgw-reveal${d.motion ? "" : " still"}`;
  me.tabIndex = -1;
  me.dataset.reveal = item.id;
  me.setAttribute("role", "dialog");
  me.setAttribute("aria-modal", "true");
  me.setAttribute("aria-label", title);
  const sparks = SPARKS.map(([x, y, delay, size]) => `<i style="left:${x}%;top:${y}%;width:${size}px;height:${size}px;animation-delay:${delay}s"></i>`).join("");
  me.innerHTML = `
    <div class="kgw-reveal-glow" aria-hidden="true"><div class="kgw-reveal-rays"></div></div>
    <div class="kgw-reveal-sparks" aria-hidden="true">${sparks}</div>
    <div class="kgw-reveal-pic" data-reveal-pic aria-hidden="true">${item.svg}</div>
    <p class="kgw-reveal-kind" data-reveal-kind>${icon("sparkle", 12)}<span>${kind}</span></p>
    <h2 class="kgw-reveal-title" data-reveal-title title="${esc(title)}">${esc(title)}</h2>
    <div class="kgw-reveal-acts">
      ${o.after ? `<button type="button" class="btn-mini ok primary" data-reveal-after title="${esc(o.after.label)}"><span>${esc(o.after.label)}</span></button>` : ""}
      <button type="button" class="btn-mini${o.after ? "" : " ok primary"}" data-reveal-close><span>Close</span></button>
    </div>`;

  const handle: KgwReveal = {
    close() {
      if (current?.el === me) current = null;
      me.remove();
    },
    isOpen() {
      return me.isConnected;
    },
  };

  me.addEventListener("click", (e) => {
    const t = e.target instanceof Element ? e.target : null;
    if (!t) return;
    if (t.closest("[data-reveal-after]")) { handle.close(); o.after?.onClick(); return; }
    if (t.closest("[data-reveal-close]")) handle.close();
  });
  // keys pressed on the card stay with it (the world walks on letters); Esc closes it here
  me.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") { e.preventDefault(); handle.close(); }
  });

  d.stage.appendChild(me);
  current = { el: me };
  me.querySelector<HTMLElement>("[data-reveal-after], [data-reveal-close]")?.focus({ preventScroll: true });
  playFanfare();
  return handle;
}
