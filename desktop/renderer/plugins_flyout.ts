// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/plugins_flyout.ts - P-PLUGINS.1 (ADR-0461): the Plugins drawer.
//
// A drawer that slides out of the Preview panel's left edge over the chat (or, with the Preview panel closed, out of
// the main work area's right edge; P-WORLDS.STORE1), `min(1180px, 88vw)` wide, with a PREMIUM | FREE | INSTALLED
// toggle (every open lands on PREMIUM unless the caller names a tab, P-PLUGINS.PREMIUM2) and techlead187.com-style cards.
// It replaces the ADR-0158 `#scrim` marketplace modal. Every card's state comes from plugin_catalog.ts
// `decideCardAction`; this module only renders it and runs the side effects through injected dependencies (the market
// provider for sign-in, checkout, entitlement and government access; the engine bridge for install / start /
// license), so app.ts keeps the singletons and this file has no hidden globals.
//
// P-PLUGINS.7 (ADR-0505): a third tab, INSTALLED, lists what is on this machine and is the one place a private
// plugin (a .lplugin.zip the user picked) is installed, opened and removed. Installing is two explicit steps:
// the engine inspects the file and installs nothing, the user reviews it on a sheet (an unsigned package needs
// the unsigned box ticked), then the engine installs exactly the reviewed bytes. Opening uses the same
// runtime start and plugin Preview tab as a store plugin.
//
// ADR-0541: an optional add-on (Herd) is a FREE card with the "Optional add-on" chip. Its button is Install when
// this build ships the signed package, Not in this build when it does not, and Open plus Remove once installed.
// Install goes through the engine's install-offered route only; Open starts it through the runtime, shows its
// read-only page in its Preview tab when the catalog row has `page` (Herd's live mirror, ADR-0497), and keeps
// the drawer open on the terminal commands that use it. Nothing of an add-on installs or runs before the user
// presses Install.
//
// P-WORLDS.STORE1: PREMIUM opens on the Lucid Agent World Packs, then the worlds. A pack never installs: buying
// one unlocks worlds on the account, and each unlocked world installs from its own card. Sponsor's Buy first opens
// a picker of exactly SPONSOR_PICKS worlds (the picks travel to checkout); a world the Sponsor pack can still
// unlock offers Use a credit instead of Buy.
//
// P-WORLDS.HEAL1: restorePurchases (app start, every drawer open, and the Installed tab's Restore purchases) reads the
// engine's install-ledger health, lets the engine restore from its verified backups first, then reinstalls what is
// still missing through the store card's own install when the account is entitled (plugin_restore.ts decides), and
// says what happened once: Repaired N after an update, Restored N, or a persistent "needs restoring" with Sign in
// and Retry.
//
// Media is bundled under assets/plugins/ (offline). A loop only gets its `src` while its card is on screen
// (IntersectionObserver), and never under prefers-reduced-motion: then the poster is the picture.

import { esc } from "./format.ts";
import { icon, iconBody } from "./icons.ts";
import { tipEsc, tipValue } from "./tip_text.ts"; // P-TIP.1 (ADR-0599)
import {
  BLACK_ARROW, FREE_PLUGINS, GATE_TEXT, PLUGIN_LICENSE_NAME, PLUGIN_LICENSE_URL, PREMIUM_PLUGINS, SPONSOR_CREDITS, SPONSOR_PACK_ID, SPONSOR_PICKS, WORLDS_GROUP, WORLD_PACKS_GROUP,
  addonActionLabel, cardActionLabel, decideAddonAction, decideCardAction, fmtDownloads, isBundle, isWorldPlugin, matchesQuery, ownedPackMeta, parseCageOrUei, parseTierPref,
  priceLabel, provenanceChip, sortFree, storeInstalledVersion,
  type AddonAction, type CardAction, type DrawerTab, type FreePlugin, type PluginMedia, type PosterTone, type PremiumPlugin, type SoldPlugin, type StorePrice,
} from "./plugin_catalog.ts";
import { shouldResumeCheckout, type PendingCheckout } from "./pack_cta.ts";
import { isEntitled, type AuthState, type Entitlement, type GovAccessStatus } from "../../harness/market/entitlement.ts";
import type { EntitlementProvider, RedeemResult } from "./market_gate.ts";
import type {
  InstalledPluginView, PluginActionView, PluginFileInspectView, PluginHealthItem, PluginHealthView, PluginInstallView, PluginKind, PluginLicenseView,
  PluginRepairView, PluginStartView, PluginsListView,
} from "./bridge.ts";
import {
  REPAIRS_SEEN_KEY, RESTORE_GIVEN_UP_KEY, newestRepairAt, notEntitledCopy, notInStoreCopy, parseIdList, pendingCopy, planRestore, repairedCopy,
  restorableStoreItem, restoredCopy, unseenRepairs, type EntitlementAnswer,
} from "./plugin_restore.ts";
import type { ToastOpts } from "./ui.ts";
import type { InstalledWorld } from "./viz_world_api.ts";
import { installFromStore } from "./world_updates.ts";

const MEDIA_DIR = "assets/plugins";

// ── geometry ───────────────────────────────────────────────────────────────────────────────────────

/** Where the drawer sits: its right edge on the Preview panel's left edge, `min(1180, 88vw)` wide. When the
 *  chat column is narrower than that, the drawer keeps its width and overlaps into the Preview panel rather
 *  than crushing the cards, but never slides under the left rail (`minLeft`). Pure. */
export function drawerGeometry(viewportW: number, anchorLeft: number, minLeft: number): { left: number; width: number } {
  const width = Math.max(320, Math.min(1180, Math.round(viewportW * 0.88), viewportW - minLeft));
  return { left: Math.max(minLeft, Math.min(anchorLeft, viewportW) - width), width };
}

/** The parts of a DOMRect the drawer anchor reads. */
export interface AnchorRect { left: number; right: number; top: number; width: number; height: number }
/** Where the drawer's right edge sits, and its top and height. */
export interface DrawerAnchor { right: number; top: number; height: number }

/** P-WORLDS.STORE1: the drawer never opens the Preview panel just to have an edge. An open Preview panel (`preview`,
 *  null when closed) anchors it on its left edge, as before; otherwise it is the right edge of the main work area
 *  (`work`: below the title bar, above the status bar). Null when neither has a layout: the whole window. Pure. */
export function drawerAnchor(preview: AnchorRect | null, work: AnchorRect | null): DrawerAnchor | null {
  if (preview && preview.width > 0) return { right: preview.left, top: preview.top, height: preview.height };
  if (work && work.width > 0) return { right: work.right, top: work.top, height: work.height };
  return null;
}

// ── markup ─────────────────────────────────────────────────────────────────────────────────────────

/** A per-plugin poster drawn from the plugin's glyph, tinted by a palette token so it follows the theme. */
export function generatedPosterSvg(id: string, name: string, glyph: string, tone: PosterTone): string {
  const g = `plg-g-${esc(id)}`, p = `plg-p-${esc(id)}`;
  return `<svg class="plg-gen plg-tone-${tone}" viewBox="0 0 720 405" preserveAspectRatio="xMidYMid slice" role="img" aria-label="${esc(name)}">`
    + `<defs><radialGradient id="${g}" cx="72%" cy="30%" r="78%"><stop offset="0" class="plg-gen-s0"/><stop offset="1" class="plg-gen-s1"/></radialGradient>`
    + `<pattern id="${p}" width="36" height="36" patternUnits="userSpaceOnUse"><path d="M36 0H0V36" class="plg-gen-grid"/></pattern></defs>`
    + `<rect width="720" height="405" class="plg-gen-bg"/><rect width="720" height="405" fill="url(#${g})"/><rect width="720" height="405" fill="url(#${p})"/>`
    + `<circle cx="520" cy="190" r="150" class="plg-gen-ring"/><circle cx="520" cy="190" r="112" class="plg-gen-ring plg-gen-ring2"/>`
    + `<g class="plg-gen-glyph" transform="translate(424 94) scale(8)" fill="none" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round">${iconBody(glyph)}</g>`
    + `<text x="44" y="318" class="plg-gen-tag">LUCID PLUGIN</text><text x="44" y="356" class="plg-gen-name">${esc(name)}</text></svg>`;
}

function shotHtml(id: string, name: string, m: PluginMedia): string {
  if (m.poster === "generated") return `<div class="plg-shot">${generatedPosterSvg(id, name, m.glyph, m.tone)}</div>`;
  const poster = `${MEDIA_DIR}/${esc(id)}-poster.webp`;
  if (!m.loop) return `<div class="plg-shot"><img src="${poster}" width="720" height="405" alt="" loading="lazy" decoding="async"></div>`;
  return `<div class="plg-shot"><video class="plg-loop" data-src="${MEDIA_DIR}/${esc(id)}-loop.mp4" poster="${poster}" width="720" height="406" muted loop playsinline preload="none" aria-hidden="true"></video></div>`;
}

export interface CardNote { tone: "info" | "ok" | "danger"; text: string }

/** The footer of a premium card: meta line, the one state button, and the status note. Re-rendered alone on
 *  every state change so the card's loop keeps playing. An installed world also offers Export (ADR-0648) when
 *  `canExport`: its original signed package, to install offline on another machine. `price` is the store's live price
 *  (ADR-0811); null while unknown, and the meta line then names no number. */
export function premiumFootHtml(p: PremiumPlugin, a: CardAction, installed: boolean, note: CardNote | null, canExport = false, price: StorePrice | null = null): string {
  const meta = p.sale === "link"
    ? (p.partner ? `<span class="plg-meta">Partner: ${esc(p.partner)}</span>` : `<span class="plg-meta">Own subscription</span>`)
    : `<span class="plg-meta">${a.kind === "owned" ? esc(ownedPackMeta(a)) : esc(priceLabel(p, price))}</span><button type="button" class="plg-lic" data-plg-license="${esc(p.id)}">${installed ? "License" : "License terms"}</button>`
      // P-PLUGINS.PREMIUM2 (ADR-0699): several licenses go through a quote, in the browser
      + (p.quoteUrl ? `<button type="button" class="plg-lic" data-plg-ext="${esc(p.quoteUrl)}" data-tip="${esc(tipValue("Request a quote", `Pricing for more than one ${p.name} license.`))}">Request a quote</button>` : "");
  const exportBtn = installed && canExport && isWorldPlugin(p) ? `<button type="button" class="plg-lic" data-plg-wexport="${esc(p.id)}">Export</button>` : "";
  const disabled = a.kind === "installing" || a.kind === "access-pending" || a.kind === "coming-soon" || a.kind === "owned" ? " disabled" : "";
  const busy = a.kind === "installing" ? ` aria-busy="true"` : "";
  const ext = a.kind === "visit" ? icon("arrowRight", 13) : "";
  return `<div class="plg-foot">${meta}${exportBtn}<button type="button" class="plg-act" data-kind="${a.kind}" data-plg-act="${esc(p.id)}"${disabled}${busy}>${esc(cardActionLabel(a))}${ext}</button></div>`
    + (note ? `<p class="plg-note" data-tone="${note.tone}" role="status">${esc(note.text)}</p>` : "");
}

/** P-PLUGINS.PREMIUM2 (ADR-0699): the Lucid Agent Worlds grid. Folded (not `open`, the default) it shows two full rows
 *  at whatever column count the drawer's width gives (styles.css hides the cards past them), and a toggle under it
 *  unfolds the rest; the toggle hides itself when nothing is cut off. A search shows every match, with no toggle. */
export function worldsGridHtml(cards: readonly string[], searching: boolean, open: boolean): string {
  const capped = !searching && !open;
  return `<div class="plg-grid plg-worlds${capped ? " capped" : ""}" id="plgWorldsGrid">${cards.join("")}</div>`
    + (searching ? "" : `<button type="button" class="plg-more" data-plg-worlds-more aria-controls="plgWorldsGrid" aria-expanded="${!capped}">`
    + `<span>${capped ? `Show all ${cards.length} worlds` : "Show fewer worlds"}</span>${icon("chevronDown", 13)}</button>`);
}

export function premiumCardHtml(p: PremiumPlugin, a: CardAction, installed: boolean, note: CardNote | null, canExport = false, price: StorePrice | null = null): string {
  return `<article class="plg-card" data-plg-card="${esc(p.id)}">${shotHtml(p.id, p.name, p.media)}
    <div class="plg-cbody">
      <b class="plg-name">${esc(p.name)}</b>
      <span class="plg-kind">${esc(p.kicker)}</span>
      <p class="plg-pitch">${esc(p.pitch)}</p>
      <p class="plg-lucid"><span>With LUCID Agent</span>${esc(p.lucid)}</p>
      <div class="plg-foot-slot" data-plg-foot="${esc(p.id)}">${premiumFootHtml(p, a, installed, note, canExport, price)}</div>
    </div>
  </article>`;
}

const STATUS_CHIP: Record<FreePlugin["status"], string> = { featured: "Featured", "built-in": "Built in", planned: "Planned", "add-on": "Optional add-on" };

/** The footer of an optional add-on's card (ADR-0541): the one state button, Remove once installed, and the
 *  status note. Re-rendered alone on every state change. */
export function addonFootHtml(p: FreePlugin, a: AddonAction, note: CardNote | null, canPick = false): string {
  const meta = a.kind === "install" ? `Free, version ${esc(a.version)}` : a.kind === "update" ? `Free, version ${esc(a.from)}, ${esc(a.to)} available` : a.kind === "not-offered" ? "Free, not included in this copy" : "Free";
  const disabled = a.kind === "checking" || a.kind === "not-offered" || a.kind === "installing" ? " disabled" : "";
  const busy = a.kind === "installing" ? ` aria-busy="true"` : "";
  const remove = a.kind === "open" || a.kind === "update" ? `<button type="button" class="plg-lic" data-plg-iremove="${esc(p.id)}">Remove</button>` : "";
  // Not in this build: say why and offer the one other install path, the Installed tab's Install from file.
  const why = a.kind !== "not-offered" ? "" : `<div class="plg-foot plg-foot-why"><span class="plg-meta">This copy of LUCID does not include the signed ${esc(p.name)} package. ${canPick ? "If you have the package file, install it here." : "To install it from a package file, use the LUCID desktop app."}</span>${canPick ? `<button type="button" class="plg-act" data-kind="install" data-plg-file>${icon("folder", 13)}Install from file</button>` : ""}</div>`;
  return `<div class="plg-foot"><span class="plg-meta">${meta}</span>${remove}<button type="button" class="plg-act" data-kind="${a.kind}" data-plg-addon="${esc(p.id)}"${disabled}${busy}>${esc(addonActionLabel(a))}</button></div>`
    + why
    + (note ? `<p class="plg-note" data-tone="${note.tone}" role="status">${esc(note.text)}</p>` : "");
}

/** A free card. An add-on row takes its live state (`addon`); every other row is a link or a built-in. */
export function freeCardHtml(p: FreePlugin, addon?: { action: AddonAction; note: CardNote | null; canPick?: boolean }): string {
  let foot: string;
  if (addon) foot = `<div class="plg-foot-slot" data-plg-afoot="${esc(p.id)}">${addonFootHtml(p, addon.action, addon.note, addon.canPick)}</div>`;
  else {
    const dl = fmtDownloads(p.downloads);
    const action = p.repo
      ? `<button type="button" class="plg-act" data-kind="visit" data-plg-repo="${esc(p.repo)}" data-tip="${esc(tipEsc(p.repo))}">View project${icon("arrowRight", 13)}</button>`
      : `<span class="plg-act plg-act-static" data-kind="built-in">${icon("check", 13)}In LUCID now</span>`;
    foot = `<div class="plg-foot"><span class="plg-meta">${dl ? `${icon("download", 12)}${esc(dl)} Obsidian downloads` : "Free"}</span>${action}</div>`;
  }
  return `<article class="plg-card" data-plg-card="${esc(p.id)}">${shotHtml(p.id, p.name, { loop: false, poster: "generated", glyph: p.glyph, tone: p.tone })}
    <div class="plg-cbody">
      <b class="plg-name">${esc(p.name)}</b>
      <span class="plg-kind">${esc(p.category)}<span class="plg-chip" data-status="${p.status}">${STATUS_CHIP[p.status]}</span></span>
      <p class="plg-pitch">${esc(p.desc)}</p>
      <p class="plg-lucid"><span>With LUCID Agent</span>${esc(p.lucid)}</p>
      ${foot}
    </div>
  </article>`;
}

/** After Open starts an add-on: how to use it from a terminal (its catalog `howTo`). An add-on with a
 *  `page` also opened its read-only view in a Preview tab, and the sheet says where it is. */
export function addonOpenSheetHtml(p: FreePlugin): string {
  const steps = (p.howTo ?? []).map((s) => `<li><code class="plg-cmd">${esc(s.command)}</code> ${esc(s.what)}</li>`).join("");
  const page = p.page ? ` Its live view, read only, is open in the ${esc(p.name)} Preview tab.` : "";
  return `<div class="plg-sheet" role="dialog" aria-modal="true" aria-labelledby="plgSheetTitle">
    <div class="plg-sheet-h"><b id="plgSheetTitle">${esc(p.name)} is running</b><button type="button" class="set-close" data-plg-sheet-close aria-label="Close">${icon("close", 15)}</button></div>
    <p class="plg-sheet-price">It runs on this machine and keeps running after a terminal closes.${page} Use it from any terminal:</p>
    <ul class="plg-sheet-list">${steps}</ul>
    <div class="plg-form-row"><button type="button" class="btn-mini" data-plg-sheet-close>Close</button></div>
  </div>`;
}

/** The Government access panel at the top of the Government section (one record per account, ADR-0465). */
export function govPanelHtml(signedIn: boolean, status: GovAccessStatus, formOpen: boolean, error: string): string {
  const lead = `<div class="plg-gov-ic">${icon("shield", 18)}</div>`;
  if (!signedIn) {
    return `<div class="plg-gov">${lead}<p>Government plugins are sold only to verified government accounts. Sign in, then request access; a verified .gov or .mil email is approved right away.</p><button type="button" class="plg-act" data-kind="signin" data-plg-signin>Sign in</button></div>`;
  }
  if (status === "approved") return `<div class="plg-gov" data-status="approved">${lead}<p>Government access is approved for this account. Buy unlocks on every Government plugin.</p></div>`;
  if (status === "pending") return `<div class="plg-gov" data-status="pending">${lead}<p>Your access request is with the TECHLEAD 187 team. Buy unlocks as soon as it is approved.</p></div>`;
  const why = status === "declined"
    ? "Your last request was declined. You can send a new one with more detail about your organization."
    : "Government plugins are sold only to verified government accounts. A verified .gov or .mil email is approved right away; anyone else is reviewed by the TECHLEAD 187 team.";
  if (!formOpen) return `<div class="plg-gov" data-status="${status}">${lead}<p>${why}</p><button type="button" class="plg-act" data-kind="request-access" data-plg-govopen>${status === "declined" ? "Request again" : "Request access"}</button></div>`;
  return `<div class="plg-gov" data-status="${status}">${lead}<div class="plg-gov-main"><p>${why}</p>
    <form class="plg-govform" data-plg-govform novalidate>
      <label>Organization<input name="organization" autocomplete="organization" maxlength="120" required></label>
      <label>Role<input name="role" autocomplete="organization-title" maxlength="120" required></label>
      <label>CAGE or UEI<input name="cageuei" maxlength="12" spellcheck="false" placeholder="Optional with a .gov or .mil email"></label>
      <label class="plg-wide">Note<textarea name="note" rows="2" maxlength="500" placeholder="Program, contract, or unit (optional)"></textarea></label>
      <p class="plg-form-err" role="alert">${esc(error)}</p>
      <div class="plg-form-row"><button type="button" class="btn-mini" data-plg-govcancel>Cancel</button><button type="submit" class="plg-act" data-kind="buy">Send request</button></div>
    </form></div></div>`;
}

/** P-WORLDS.STORE1: the Sponsor picker's live count. */
export function pickCountLabel(n: number): string { return `${n} of ${SPONSOR_PICKS} picked`; }

/** P-WORLDS.STORE1: Sponsor's Buy opens this first. Every available world is a toggle tile (poster thumbnail and name); a world
 *  already owned is shown disabled as Owned. Continue enables at exactly SPONSOR_PICKS picks. The pick state lives
 *  in the tiles' aria-pressed, so the controller reads what the user sees. */
export function sponsorPickerSheetHtml(worlds: readonly PremiumPlugin[], owned: ReadonlySet<string>): string {
  const available = worlds.filter((w) => isWorldPlugin(w) && w.sale === "buy" && w.available);
  const open = available.filter((w) => !owned.has(w.id)).length;
  const tiles = available.map((w) => {
    const have = owned.has(w.id);
    return `<button type="button" class="plg-pick" data-plg-pick="${esc(w.id)}" aria-pressed="false"${have ? " disabled" : ""} data-tip="${esc(tipEsc(w.name))}">`
      + `<img class="plg-pick-img" src="${MEDIA_DIR}/${esc(w.id)}-poster.webp" width="720" height="405" alt="" loading="lazy" decoding="async">`
      + `<span class="plg-pick-name">${esc(w.name)}</span>${have ? `<span class="plg-pick-tag">Owned</span>` : ""}</button>`;
  }).join("");
  const short = open < SPONSOR_PICKS
    ? `<p class="plg-note" data-tone="danger" role="status">Sponsor needs ${SPONSOR_PICKS} worlds you do not own yet, and only ${open} are left. Patron Class covers every world.</p>`
    : "";
  return `<div class="plg-sheet plg-sheet-wide" role="dialog" aria-modal="true" aria-labelledby="plgSheetTitle">
    <div class="plg-sheet-h"><b id="plgSheetTitle">Pick your ${SPONSOR_PICKS} Sponsor worlds</b><button type="button" class="set-close" data-plg-sheet-close aria-label="Close">${icon("close", 15)}</button></div>
    <p class="plg-sheet-price">They unlock right after checkout. You also bank ${SPONSOR_CREDITS} world credits to spend on any world, current or future, over the next 3 years.</p>
    ${short}
    <div class="plg-pick-grid" data-plg-pickgrid>${tiles}</div>
    <div class="plg-form-row"><span class="plg-pick-count" data-plg-pickcount role="status" aria-live="polite">${pickCountLabel(0)}</span><button type="button" class="btn-mini" data-plg-sheet-close>Cancel</button><button type="button" class="plg-act" data-kind="buy" data-plg-picks-go disabled>Continue</button></div>
  </div>`;
}

/** What a purchase gives, the first line of its license sheet. ADR-0811: the price line comes from the store's live
 *  price (priceLabel); with it unknown, a pack says the same sentences without a number, and an app says its price
 *  is shown at checkout. */
function buySheetLead(p: SoldPlugin, picks: readonly string[], price: StorePrice | null): string {
  const lead = price ? `${priceLabel(p, price)}. ` : "";
  if (p.id === SPONSOR_PACK_ID) {
    const names = picks.map((id) => PREMIUM_PLUGINS.find((w) => w.id === id)?.name ?? id).join(", ");
    return `${lead}Your ${SPONSOR_PICKS} picks unlock right after checkout: ${names}. You also bank ${SPONSOR_CREDITS} world credits to spend on any world over the next 3 years.`;
  }
  if (isBundle(p)) return `${lead}Every Lucid Agent World unlocks right after checkout, plus every world released in the next 3 years, yours to keep.`;
  // P-PLUGINS.PREMIUM2 (ADR-0699): a subscription says so, and where a team goes for several licenses.
  const quote = p.quoteUrl ? " For more than one license, use Request a quote on its card." : "";
  if (!price) return `${priceLabel(p, null)}. It runs on this machine.${quote}`;
  if (price.interval) return `${priceLabel(p, price)}, billed ${price.interval === "year" ? "yearly" : "monthly"}. It runs on this machine.${quote}`;
  return `${lead}Yours for good, with free updates. It runs on this machine and never needs to call home.${quote}`;
}

/** The license, shown before checkout (ADR-0464). Continue stays disabled until the box is ticked. A Sponsor pack
 *  carries its `picks` to checkout on the Continue button (P-WORLDS.STORE1). `price`: the store's live price, null
 *  while unknown (ADR-0811). */
export function buySheetHtml(p: SoldPlugin, picks: readonly string[] = [], price: StorePrice | null = null): string {
  const carry = picks.length ? ` data-plg-picks="${esc(picks.join(","))}"` : "";
  return `<div class="plg-sheet" role="dialog" aria-modal="true" aria-labelledby="plgSheetTitle">
    <div class="plg-sheet-h"><b id="plgSheetTitle">Buy ${esc(p.name)}</b><button type="button" class="set-close" data-plg-sheet-close aria-label="Close">${icon("close", 15)}</button></div>
    <p class="plg-sheet-price">${esc(buySheetLead(p, picks, price))}</p>
    <p class="plg-sheet-sub">${esc(PLUGIN_LICENSE_NAME)}, in short:</p>
    <ul class="plg-sheet-list">
      <li>A perpetual license for one user, not transferable, to run ${isBundle(p) ? "each unlocked world" : "the plugin"} inside LUCID Agent.</li>
      <li>No redistribution, resale, reverse engineering, or getting around the license check.</li>
      <li>Provided as is, without warranty. Copyright TECHLEAD 187 LLC. Florida law applies.</li>
    </ul>
    <button type="button" class="plg-lic" data-plg-ext="${esc(PLUGIN_LICENSE_URL)}">Read the full license${icon("arrowRight", 12)}</button>
    <label class="plg-accept"><input type="checkbox" data-plg-accept> I accept the ${esc(PLUGIN_LICENSE_NAME)}.</label>
    <div class="plg-form-row"><button type="button" class="btn-mini" data-plg-sheet-close>Cancel</button><button type="button" class="plg-act" data-kind="buy" data-plg-checkout="${esc(p.id)}"${carry} disabled>Continue to checkout</button></div>
  </div>`;
}

/** The installed package's own LICENSE file. */
export function licenseTextSheetHtml(name: string, version: string, text: string): string {
  return `<div class="plg-sheet plg-sheet-wide" role="dialog" aria-modal="true" aria-labelledby="plgSheetTitle">
    <div class="plg-sheet-h"><b id="plgSheetTitle">${esc(name)} ${esc(version)} license</b><button type="button" class="set-close" data-plg-sheet-close aria-label="Close">${icon("close", 15)}</button></div>
    <pre class="plg-license">${esc(text)}</pre>
    <div class="plg-form-row"><button type="button" class="plg-lic" data-plg-ext="${esc(PLUGIN_LICENSE_URL)}">Published copy${icon("arrowRight", 12)}</button><button type="button" class="btn-mini" data-plg-sheet-close>Close</button></div>
  </div>`;
}

// ── the INSTALLED tab (ADR-0505) ───────────────────────────────────────────────────────────────────

const KIND_LABEL: Record<InstalledPluginView["kind"], string> = { web: "Web app", server: "Local server", daemon: "Local program", world: "Lucid Agent World" };

function installedDesc(p: InstalledPluginView): string {
  if (p.kind === "world") return "A Lucid Agent World for the Visualize view. Pick it in Visualize's style picker; it never runs as a program.";
  if (p.source === "catalog") return "From the LUCID store. Updates come from its card on the Premium tab.";
  return p.signed
    ? "Installed from a file you chose, signed by TECHLEAD 187 LLC. Never updated automatically: install a newer file to update it."
    : "Installed from a file you chose. LUCID cannot confirm who made it. It runs in the same sandbox as store plugins and is never updated automatically.";
}

/** The footer of an Installed row: Open for every plugin, Remove for a private one (a store plugin is managed
 *  from its card). Re-rendered alone on every state change. */
export function installedFootHtml(p: InstalledPluginView, note: CardNote | null, canExport = false): string {
  const noteHtml = note ? `<p class="plg-note" data-tone="${note.tone}" role="status">${esc(note.text)}</p>` : "";
  // ADR-0648: a world opens in Visualize and can be exported; it has no running state.
  if (p.kind === "world") {
    const exportBtn = canExport ? `<button type="button" class="plg-lic" data-plg-wexport="${esc(p.id)}">Export</button>` : "";
    return `<div class="plg-foot"><span class="plg-meta">Version ${esc(p.version)}</span>${exportBtn}<button type="button" class="plg-act" data-kind="open-world" data-plg-iopen="${esc(p.id)}">Open in Visualize</button></div>` + noteHtml;
  }
  const state = p.state === "running" ? "Running" : p.state === "starting" ? "Starting" : p.state === "error" ? "Stopped with an error" : "Not running";
  const remove = p.source === "private" ? `<button type="button" class="plg-lic" data-plg-iremove="${esc(p.id)}">Remove</button>` : "";
  return `<div class="plg-foot"><span class="plg-meta">${esc(state)}</span>${remove}<button type="button" class="plg-act" data-kind="open" data-plg-iopen="${esc(p.id)}">Open</button></div>` + noteHtml;
}

export function installedCardHtml(p: InstalledPluginView, note: CardNote | null, canExport = false): string {
  const chip = provenanceChip(p);
  const tone: PosterTone = p.source === "catalog" ? "green" : p.signed ? "cyan" : "amber";
  // A store install shows its store card's picture (a world's loop over its poster); a private package, the glyph.
  const store = p.source === "catalog" ? PREMIUM_PLUGINS.find((x) => x.id === p.id) : undefined;
  const media: PluginMedia = store?.media.poster === "webp" ? store.media : { loop: false, poster: "generated", glyph: "plugins", tone };
  return `<article class="plg-card" data-plg-card="${esc(p.id)}" data-plg-source="${p.source}">${shotHtml(p.id, p.name, media)}
    <div class="plg-cbody">
      <b class="plg-name">${esc(p.name)}</b>
      <span class="plg-kind">${esc(KIND_LABEL[p.kind])} ${esc(p.version)}<span class="plg-chip" data-status="${chip.tone === "warn" ? "unsigned" : "verified"}">${esc(chip.label)}</span></span>
      <p class="plg-pitch">${esc(installedDesc(p))}</p>
      <div class="plg-foot-slot" data-plg-ifoot="${esc(p.id)}">${installedFootHtml(p, note, canExport)}</div>
    </div>
  </article>`;
}

/** The whole INSTALLED tab: the explicit install-from-file entry (and, P-WORLDS.HEAL1, Restore purchases: put back
 *  every purchase recorded on this machine that is missing or damaged), then every installed plugin. */
export function installedBodyHtml(list: readonly InstalledPluginView[], query: string, notes: ReadonlyMap<string, CardNote>, canPick: boolean, canExport = false, canRestore = false): string {
  const pick = canPick
    ? `<button type="button" class="plg-act" data-kind="install" data-plg-file>${icon("folder", 13)}Install from file</button>`
    : `<span class="plg-meta">Installing from a file needs the LUCID desktop app.</span>`;
  const restore = canRestore ? `<button type="button" class="plg-act" data-kind="restore" data-plg-restore data-tip="${esc(tipEsc("Check every store plugin and world installed on this machine, and reinstall any that is missing or damaged."))}">${icon("refresh", 13)}Restore purchases</button>` : "";
  const lede = `<div class="plg-inst-head"><p class="plg-lede">Plugins on this machine. Store plugins install and update from their cards. A private plugin is a .lplugin.zip you install here yourself: it runs in the same sandbox as a store plugin, is marked when it is unsigned, and is never updated automatically.</p>${restore}${pick}</div>`;
  const shown = list.filter((p) => matchesQuery([p.name, p.id, KIND_LABEL[p.kind], provenanceChip(p).label], query));
  if (!list.length) return lede + `<p class="plg-empty">No plugins are installed yet.</p>`;
  if (!shown.length) return lede + `<p class="plg-empty">No plugins match "${esc(query.trim())}".</p>`;
  return lede + `<div class="plg-grid">${shown.map((p) => installedCardHtml(p, notes.get(p.id) ?? null, canExport)).join("")}</div>`;
}

type InspectedFile = Extract<PluginFileInspectView, { ok: true }>;

const PERMISSION_TEXT: Record<string, string> = {
  "network:loopback": "Talk to programs on this machine",
  "network:internet": "Reach the internet",
  "fs:plugin-data": "Keep its own data folder",
};

/** The review sheet before a private install. An unsigned package says so first, and Install stays disabled
 *  until the unsigned box is ticked; a signed one needs only the click. */
export function privateInstallSheetHtml(v: InspectedFile): string {
  const perms = v.permissions.length ? v.permissions.map((p) => `<li>${esc(PERMISSION_TEXT[p] ?? p)}</li>`).join("") : "<li>No extra permissions</li>";
  const warn = v.signed ? "" : `<div class="plg-warn" role="alert">${icon("shield", 16)}<p><b>This plugin is not signed.</b> LUCID cannot confirm who made it or that nobody changed it. The publisher name below is what the package claims. It still runs in the plugin sandbox: its own local web address, no access to your provider keys or other settings, and the same security scan as store plugins. Install it only if you got the file from someone you trust.</p></div>`;
  const accept = v.signed ? "" : `<label class="plg-accept"><input type="checkbox" data-plg-unsigned-ok> I understand this plugin is unsigned and want to install it.</label>`;
  return `<div class="plg-sheet" role="dialog" aria-modal="true" aria-labelledby="plgSheetTitle">
    <div class="plg-sheet-h"><b id="plgSheetTitle">Install ${esc(v.name)} ${esc(v.version)}</b><button type="button" class="set-close" data-plg-sheet-close aria-label="Close">${icon("close", 15)}</button></div>
    ${warn}
    <ul class="plg-sheet-list">
      <li>Plugin id: ${esc(v.id)}</li>
      <li>Publisher: ${esc(v.publisher)}${v.signed ? " (signature verified)" : " (not verified)"}</li>
      <li>${esc(KIND_LABEL[v.kind])}${v.hasMcp ? ", adds tools the agent can call while it runs" : ""}</li>
      ${v.replaces ? `<li>Replaces the installed version ${esc(v.replaces)}; its data folder is kept.</li>` : ""}
    </ul>
    <p class="plg-sheet-sub">It asks to:</p>
    <ul class="plg-sheet-list">${perms}</ul>
    ${accept}
    <div class="plg-form-row"><button type="button" class="btn-mini" data-plg-sheet-close>Cancel</button><button type="button" class="plg-act" data-kind="install" data-plg-fileinstall${v.signed ? "" : " disabled"}>Install</button></div>
  </div>`;
}

/** Confirm removing a private plugin. Its data folder stays unless the box is ticked. */
export function removeSheetHtml(p: InstalledPluginView): string {
  return `<div class="plg-sheet" role="dialog" aria-modal="true" aria-labelledby="plgSheetTitle">
    <div class="plg-sheet-h"><b id="plgSheetTitle">Remove ${esc(p.name)}?</b><button type="button" class="set-close" data-plg-sheet-close aria-label="Close">${icon("close", 15)}</button></div>
    <p class="plg-sheet-price">It stops if it is running, and its files are deleted from this machine.</p>
    <label class="plg-accept"><input type="checkbox" data-plg-remove-data> Also delete its data folder</label>
    <div class="plg-form-row"><button type="button" class="btn-mini" data-plg-sheet-close>Cancel</button><button type="button" class="plg-act" data-kind="remove" data-plg-remove-go="${esc(p.id)}">Remove</button></div>
  </div>`;
}

const TABS: readonly { tab: DrawerTab; label: string }[] = [
  { tab: "premium", label: "Premium" }, { tab: "free", label: "Free" }, { tab: "installed", label: "Installed" },
];

export function drawerShellHtml(tier: DrawerTab, query: string): string {
  const tab = (t: DrawerTab, label: string) =>
    `<button type="button" role="tab" id="plgTab-${t}" aria-controls="plgBody" aria-selected="${tier === t}" tabindex="${tier === t ? 0 : -1}" data-plg-tier="${t}">${label}</button>`;
  return `<div class="plg-drawer" id="plgDrawer" role="dialog" aria-modal="true" aria-labelledby="plgTitle">
    <div class="plg-head">
      <div class="plg-title" id="plgTitle">${icon("plugins", 17)}<span>Plugins</span></div>
      <div class="plg-seg" role="tablist" aria-label="Plugin tier">${TABS.map((t) => tab(t.tab, t.label)).join("")}</div>
      <input class="plg-search" id="plgSearch" type="search" value="${esc(query)}" placeholder="Search plugins" aria-label="Search plugins" autocomplete="off" spellcheck="false">
      <button type="button" class="set-close" data-plg-close aria-label="Close plugins">${icon("close", 16)}</button>
    </div>
    <div class="plg-body" id="plgBody" role="tabpanel" aria-labelledby="plgTab-${tier}" tabindex="-1"></div>
  </div>`;
}

// ── controller ─────────────────────────────────────────────────────────────────────────────────────

export interface PluginsFlyoutDeps {
  provider: () => EntitlementProvider;
  user: () => AuthState;
  beginSignIn: () => { opened: boolean; signedIn: boolean; reason?: string };
  pluginsList: () => Promise<PluginsListView | null>;
  installFromUrl: (url: string, expectId: string) => Promise<PluginInstallView | null>;
  /** The native file picker; absent outside the desktop app (the Installed tab then cannot pick a file). */
  pickFile?: (opts: { title: string; filters: { name: string; extensions: string[] }[] }) => Promise<string | null>;
  inspectFile: (path: string) => Promise<PluginFileInspectView | null>;
  installFile: (input: { path: string; sha256: string; acceptUnsigned: boolean }) => Promise<PluginInstallView | null>;
  /** ADR-0541: install an add-on this build offers (only from its card's Install button). */
  installOffered: (id: string) => Promise<PluginInstallView | null>;
  uninstall: (id: string, keepData: boolean) => Promise<PluginActionView | null>;
  start: (id: string) => Promise<PluginStartView | null>;
  license: (id: string) => Promise<PluginLicenseView | null>;
  openExternal: (url: string) => void;
  /** Show a running plugin in its own Preview tab. */
  openPluginTab: (id: string, name: string, url: string) => void;
  /** ADR-0648: open the Visualize view on this installed world (app.ts wires it; absent: the card says how). */
  openWorld?: (id: string) => void;
  /** ADR-0648: install a signed world package file (bridge.worldImport); absent hides Import world file. */
  worldImport?: (bytes: ArrayBuffer, filename: string) => Promise<{ ok: boolean; world?: InstalledWorld; error?: string }>;
  /** ADR-0648: the download link of an installed world's package (bridge.worldExportUrl); absent hides Export. */
  worldExportUrl?: (id: string) => string;
  /** P-WORLDS.HEAL1: the engine's install-ledger health report (bridge.pluginsHealth). */
  pluginsHealth: () => Promise<PluginHealthView | null>;
  /** P-WORLDS.HEAL1: the engine restores from its verified backups, then answers the health report. */
  pluginsRestore: () => Promise<PluginHealthView | null>;
  /** P-WORLDS.HEAL1: the world package ids still waiting for a restore (empty once none is); Visualize says so. */
  worldsPending?: (ids: readonly string[]) => void;
  /** Show a toast; showToast returns its dismiss, which a persistent "needs restoring" toast uses. */
  toast: (t: ToastOpts) => (() => void) | void;
  /** Where the drawer sits (drawerAnchor: the open Preview panel's left edge, else the work area's right edge). */
  anchor: () => DrawerAnchor | null;
  /** The left rail's right edge, which the drawer never slides under. */
  minLeft: () => number;
  storage: Pick<Storage, "getItem" | "setItem">;
  now: () => number;
}

export interface PluginsFlyout {
  /** Open (or switch tier when already open). Focus returns to `from` on close (default: the focused element). */
  open(tier?: DrawerTab, from?: HTMLElement | null): void;
  close(): void;
  /** The toolbar button: open when closed, close when open. Focus returns to `opener` on close. */
  toggle(opener?: HTMLElement | null): void;
  isOpen(): boolean;
  /** A `lucid://auth` sign-in landed. True when it resumed a plugin purchase the user started. */
  onSignedIn(): boolean;
  /** The window regained focus: finish a checkout the user completed in the browser. */
  onWindowFocus(): void;
  /** P-WORLDS.HEAL1: bring back purchases that went missing or got damaged. `auto` (app start, drawer open) reports
   *  quietly and never re-asks about an item already reported as not restorable; `manual` (Restore purchases) asks
   *  the engine and the store again about everything and always says the outcome. */
  restorePurchases(mode: "auto" | "manual"): Promise<void>;
}

/** The optional add-ons on the Free tab (ADR-0541): the rows whose card installs, opens and removes. */
const ADDON_PLUGINS = FREE_PLUGINS.filter((p) => p.status === "add-on");

/** P-WORLDS.STORE1: the worlds the Sponsor picker offers, in catalog order. */
const WORLD_PLUGINS = PREMIUM_PLUGINS.filter(isWorldPlugin);

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

export function createPluginsFlyout(deps: PluginsFlyoutDeps): PluginsFlyout {
  let root: HTMLElement | null = null;
  let opener: HTMLElement | null = null;
  let tier: DrawerTab = "premium";
  /** The file on the private-install review sheet: its path and exactly what the engine saw in it. */
  let reviewing: { path: string; view: InspectedFile } | null = null;
  let query = "";
  /** P-PLUGINS.PREMIUM2 (ADR-0699): the Lucid Agent Worlds unfolded past their two rows; folded again on every open. */
  let worldsOpen = false;
  let videos: IntersectionObserver | null = null;
  const ents = new Map<string, Entitlement | null>();
  const installed = new Map<string, InstalledPluginView>();
  const busy = new Set<string>();
  const notes = new Map<string, CardNote>();
  let gov: GovAccessStatus = "none";
  /** ADR-0811: the store's live prices by catalog id, from the last answer; an id not in it has an unknown price. */
  let prices: Record<string, StorePrice> = {};
  const priceOf = (id: string): StorePrice | null => prices[id] ?? null;
  let govFormOpen = false;
  let govError = "";
  /** A purchase the user started and that a browser detour interrupted (sign-in or Stripe Checkout). */
  let pending: (PendingCheckout & { stage: "signin" | "checkout" }) | null = null;

  /** ADR-0541: id -> version of each add-on this build offers; null until the engine's list first answers. */
  let offered: Map<string, string> | null = null;

  const premium = (id: string) => PREMIUM_PLUGINS.find((p) => p.id === id);
  const addon = (id: string) => ADDON_PLUGINS.find((p) => p.id === id);
  const reducedMotion = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

  function actionFor(p: PremiumPlugin): CardAction {
    return decideCardAction(p, {
      signedIn: deps.user().signedIn,
      entitlement: ents.get(p.id) ?? null,
      sponsor: ents.get(SPONSOR_PACK_ID) ?? null,
      gov,
      installedVersion: storeInstalledVersion(installed.get(p.id)),
      busy: busy.has(p.id),
      nowIso: new Date(deps.now()).toISOString(),
      price: priceOf(p.id),
    });
  }

  function setNote(id: string, note: CardNote | null): void {
    if (note) notes.set(id, note); else notes.delete(id);
    paintFoot(id);
  }

  function addonActionFor(id: string): AddonAction {
    return decideAddonAction({ listed: offered !== null, offeredVersion: offered?.get(id) ?? null, installed: installed.get(id) ?? null, busy: busy.has(id) });
  }

  /** Repaint one card's footer: a store card on PREMIUM, an add-on card on FREE, or an Installed row (each
   *  can carry a note). */
  function paintFoot(id: string): void {
    const p = premium(id);
    const slot = root?.querySelector(`[data-plg-foot="${CSS.escape(id)}"]`);
    if (p && slot) slot.innerHTML = premiumFootHtml(p, actionFor(p), storeInstalledVersion(installed.get(id)) !== null, notes.get(id) ?? null, !!deps.worldExportUrl, priceOf(id));
    const a = addon(id);
    const aslot = root?.querySelector(`[data-plg-afoot="${CSS.escape(id)}"]`);
    if (a && aslot) aslot.innerHTML = addonFootHtml(a, addonActionFor(id), notes.get(id) ?? null, !!deps.pickFile);
    const row = installed.get(id);
    const islot = root?.querySelector(`[data-plg-ifoot="${CSS.escape(id)}"]`);
    if (row && islot) islot.innerHTML = installedFootHtml(row, notes.get(id) ?? null, !!deps.worldExportUrl);
  }

  function paintGov(): void {
    const slot = root?.querySelector("[data-plg-gov]");
    if (slot) slot.innerHTML = govPanelHtml(deps.user().signedIn, gov, govFormOpen, govError);
  }

  function paintAllFeet(): void {
    for (const p of PREMIUM_PLUGINS) paintFoot(p.id);
    for (const p of ADDON_PLUGINS) paintFoot(p.id);
    paintGov();
  }

  function bodyHtml(): string {
    const empty = `<p class="plg-empty">No plugins match "${esc(query.trim())}".</p>`;
    if (tier === "free") {
      const cards = sortFree(FREE_PLUGINS)
        .filter((p) => matchesQuery([p.name, p.desc, p.category, p.lucid], query))
        .map((p) => freeCardHtml(p, p.status === "add-on" ? { action: addonActionFor(p.id), note: notes.get(p.id) ?? null, canPick: !!deps.pickFile } : undefined));
      return `<p class="plg-lede">Integrations that are free with LUCID Agent: the ones already built in, optional add-ons that install only when you press Install, and the ones on the way.</p>`
        + (cards.length ? `<div class="plg-grid">${cards.join("")}</div>` : empty);
    }
    if (tier === "installed") return installedBodyHtml([...installed.values()], query, notes, !!deps.pickFile, !!deps.worldExportUrl, true);
    // A card with a `group` (the world packs and the Lucid Agent Worlds) is listed under that heading, not its
    // section's. P-WORLDS.STORE1: packs first, then worlds, then Civilian and Government.
    const cards = (keep: (p: PremiumPlugin) => boolean) => PREMIUM_PLUGINS
      .filter((p) => keep(p) && matchesQuery([p.name, p.kicker, p.pitch, p.lucid, p.sale === "link" ? (p.partner ?? "") : "", p.group ?? ""], query))
      .map((p) => premiumCardHtml(p, actionFor(p), storeInstalledVersion(installed.get(p.id)) !== null, notes.get(p.id) ?? null, !!deps.worldExportUrl, priceOf(p.id)));
    const packCards = cards((p) => p.group === WORLD_PACKS_GROUP);
    const civ = cards((p) => p.section === "civilian" && !p.group);
    const worldCards = cards((p) => p.group === WORLDS_GROUP);
    const govCards = cards((p) => p.section === "government" && !p.group);
    if (!packCards.length && !civ.length && !worldCards.length && !govCards.length) return empty;
    const importBtn = deps.worldImport ? `<button type="button" class="plg-act" data-kind="install" data-plg-wimport>${icon("folder", 13)}Import world file</button>` : "";
    return `<p class="plg-lede">Lucid Agent World Packs and Lucid Agent Worlds for the Visualize view, then full LUCID apps that install in one click and open in a Preview tab. Each is priced on its card, one-time or monthly, under the <button type="button" class="plg-inline" data-plg-ext="${esc(PLUGIN_LICENSE_URL)}">${esc(PLUGIN_LICENSE_NAME)}</button>.</p>`
      + (packCards.length ? `<section class="plg-sec" aria-labelledby="plgSecPacks"><h3 class="plg-h" id="plgSecPacks">${esc(WORLD_PACKS_GROUP)}</h3><p class="plg-sec-sub">Many worlds in one purchase. The worlds a pack unlocks install from their own cards.</p><div class="plg-grid">${packCards.join("")}</div></section>` : "")
      + (worldCards.length ? `<section class="plg-sec" aria-labelledby="plgSecWorlds"><div class="plg-inst-head"><h3 class="plg-h" id="plgSecWorlds">${esc(WORLDS_GROUP)}</h3>${importBtn}</div><p class="plg-sec-sub">Themed casts, stages, skies, throwables and storms for the Visualize view. An installed world exports as its signed package file, which imports on another machine with no internet.</p>${worldsGridHtml(worldCards, !!query.trim(), worldsOpen)}</section>` : "")
      + (civ.length ? `<section class="plg-sec" aria-labelledby="plgSecCiv"><h3 class="plg-h" id="plgSecCiv">Civilian</h3><div class="plg-grid">${civ.join("")}</div></section>` : "")
      + (govCards.length ? `<section class="plg-sec" aria-labelledby="plgSecGov"><h3 class="plg-h" id="plgSecGov">Government</h3><p class="plg-sec-sub">Sold only after government access is verified. ${esc(BLACK_ARROW)} partner apps open on the partner's site.</p><div data-plg-gov>${govPanelHtml(deps.user().signedIn, gov, govFormOpen, govError)}</div><div class="plg-grid">${govCards.join("")}</div></section>` : "");
  }

  function render(): void {
    const body = root?.querySelector("#plgBody") as HTMLElement | null;
    if (!root || !body) return;
    for (const b of root.querySelectorAll<HTMLElement>("[data-plg-tier]")) {
      const on = b.dataset.plgTier === tier;
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on ? 0 : -1;
    }
    body.setAttribute("aria-labelledby", `plgTab-${tier}`);
    body.innerHTML = bodyHtml();
    body.scrollTop = 0;
    watchVideos(body);
  }

  /** Loops get their source only on screen and pause off screen; reduced motion keeps every poster still. */
  function watchVideos(body: HTMLElement): void {
    videos?.disconnect();
    videos = null;
    if (reducedMotion() || typeof IntersectionObserver === "undefined") return;
    videos = new IntersectionObserver((entries) => {
      for (const e of entries) {
        const v = e.target as HTMLVideoElement;
        if (e.isIntersecting) {
          if (!v.getAttribute("src") && v.dataset.src) v.src = v.dataset.src;
          void v.play().catch(() => { /* a decode failure leaves the poster */ });
        } else if (!v.paused) v.pause();
      }
    }, { root: body, threshold: 0.35 });
    for (const v of body.querySelectorAll("video.plg-loop")) videos.observe(v);
  }

  async function refresh(): Promise<void> {
    const prov = deps.provider();
    const signedIn = deps.user().signedIn;
    const sold = PREMIUM_PLUGINS.filter((p) => p.sale === "buy");
    // ADR-0811: the live prices load beside the entitlements but never hold them up. Cards first show no number, and
    // their feet repaint when the store answers; a failed answer leaves every price unknown.
    void prov.prices().catch((): Record<string, StorePrice> => ({})).then((p) => {
      prices = p;
      if (root) paintAllFeet();
    });
    const [list, entList, govStatus] = await Promise.all([
      deps.pluginsList().catch(() => null),
      signedIn ? Promise.all(sold.map((p) => prov.entitlement(p.id).catch(() => null))) : Promise.resolve(sold.map(() => null)),
      signedIn ? prov.govAccess().catch((): GovAccessStatus => "none") : Promise.resolve<GovAccessStatus>("none"),
    ]);
    installed.clear();
    for (const p of list?.plugins ?? []) installed.set(p.id, p);
    if (list) offered = new Map(list.offered.map((o): [string, string] => [o.id, o.version]));
    sold.forEach((p, i) => ents.set(p.id, entList[i] ?? null));
    gov = govStatus;
    if (tier === "installed") render(); else paintAllFeet();
  }

  /** P-PLUGINS.PREMIUM2 (ADR-0699): unfold or fold the Lucid Agent Worlds in place (no re-render, so the loops that
   *  are playing keep playing). Folding brings the section's heading back into view when the toggle has scrolled away. */
  function toggleWorlds(btn: HTMLElement): void {
    const grid = root?.querySelector<HTMLElement>("#plgWorldsGrid");
    if (!grid) return;
    worldsOpen = !worldsOpen;
    grid.classList.toggle("capped", !worldsOpen);
    btn.setAttribute("aria-expanded", String(worldsOpen));
    const label = btn.querySelector("span");
    if (label) label.textContent = worldsOpen ? "Show fewer worlds" : `Show all ${grid.children.length} worlds`;
    if (!worldsOpen) root?.querySelector("#plgSecWorlds")?.scrollIntoView({ block: "nearest" });
  }

  function setTier(t: DrawerTab): void {
    if (t === tier) return;
    tier = t;
    render();
  }

  function place(): void {
    const drawer = root?.querySelector(".plg-drawer") as HTMLElement | null;
    if (!drawer) return;
    const a = deps.anchor();
    const g = drawerGeometry(window.innerWidth, a ? a.right : window.innerWidth, deps.minLeft());
    drawer.style.left = `${g.left}px`;
    drawer.style.width = `${g.width}px`;
    drawer.style.top = `${a ? a.top : 0}px`;
    drawer.style.height = `${a ? a.height : window.innerHeight}px`;
  }

  function focusables(scope: HTMLElement): HTMLElement[] {
    return [...scope.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null || el === document.activeElement);
  }

  function onKey(e: KeyboardEvent): void {
    if (!root) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (root.querySelector(".plg-sheet")) closeSheet(); else close();
      return;
    }
    if (e.key === "Tab") {
      const scope = (root.querySelector(".plg-sheet") as HTMLElement | null) ?? (root.querySelector(".plg-drawer") as HTMLElement);
      const list = focusables(scope);
      if (!list.length) { e.preventDefault(); return; }
      const first = list[0]!, last = list[list.length - 1]!;
      const inside = scope.contains(document.activeElement);
      if (e.shiftKey && (document.activeElement === first || !inside)) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && (document.activeElement === last || !inside)) { e.preventDefault(); first.focus(); }
      return;
    }
    // Arrow keys move between the tabs, wrapping at either end (the WAI-ARIA tabs pattern).
    const tab = (e.target as HTMLElement).closest?.("[data-plg-tier]");
    if (tab && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
      e.preventDefault();
      const at = TABS.findIndex((x) => x.tab === tier);
      setTier(TABS[(at + (e.key === "ArrowRight" ? 1 : TABS.length - 1)) % TABS.length]!.tab);
      (root.querySelector(`[data-plg-tier="${tier}"]`) as HTMLElement | null)?.focus();
    }
  }

  function onPointerDown(e: PointerEvent): void {
    const t = e.target as Node;
    if (!root || root.contains(t)) return;
    // The buttons that open the drawer run their own toggle; a toast action about a plugin is not a click away.
    if ((t as HTMLElement).closest?.("[data-plg-toggle], #toasts")) return;
    close();
  }

  const onResize = () => place();

  function closeSheet(): void {
    root?.querySelector(".plg-sheet-scrim")?.remove();
    (root?.querySelector("#plgSearch") as HTMLElement | null)?.focus();
  }

  function showSheet(html: string): void {
    if (!root) return;
    root.querySelector(".plg-sheet-scrim")?.remove();
    const scrim = document.createElement("div");
    scrim.className = "plg-sheet-scrim";
    scrim.innerHTML = html;
    root.querySelector(".plg-drawer")?.append(scrim);
    (focusables(scrim.querySelector(".plg-sheet") as HTMLElement)[0] ?? scrim).focus();
  }

  function open(t?: DrawerTab, from?: HTMLElement | null): void {
    if (root) { if (t) setTier(t); return; }
    // P-PLUGINS.PREMIUM2 (ADR-0699): every open lands on Premium unless the caller names a tab (an add-on's toast opens
    // Free, a restore opens Installed), and the Lucid Agent Worlds start folded to their two rows.
    tier = t ?? "premium";
    worldsOpen = false;
    opener = from ?? opener ?? (document.activeElement as HTMLElement | null);
    root = document.createElement("div");
    root.className = "plg-layer";
    root.innerHTML = drawerShellHtml(tier, query);
    document.body.append(root);
    place();
    render();
    requestAnimationFrame(() => root?.classList.add("plg-in"));
    (root.querySelector(`[data-plg-tier="${tier}"]`) as HTMLElement | null)?.focus();
    root.addEventListener("click", onClick);
    root.addEventListener("input", onInput);
    root.addEventListener("submit", onSubmit);
    root.addEventListener("change", onChange);
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("resize", onResize);
    for (const b of document.querySelectorAll("[data-plg-toggle]")) b.setAttribute("aria-expanded", "true");
    void refresh();
    void restorePurchases("auto"); // P-WORLDS.HEAL1: a purchase that went missing since the last look comes back
  }

  function close(): void {
    if (!root) return;
    const el = root;
    root = null;
    videos?.disconnect();
    videos = null;
    for (const v of el.querySelectorAll("video")) v.pause();
    document.removeEventListener("keydown", onKey, true);
    document.removeEventListener("pointerdown", onPointerDown, true);
    window.removeEventListener("resize", onResize);
    for (const b of document.querySelectorAll("[data-plg-toggle]")) b.setAttribute("aria-expanded", "false");
    el.classList.remove("plg-in");
    el.classList.add("plg-out");
    window.setTimeout(() => el.remove(), reducedMotion() ? 0 : 200);
    const back = opener;
    opener = null;
    if (back?.isConnected) back.focus();
  }

  function onInput(e: Event): void {
    const t = e.target as HTMLInputElement;
    if (t.id !== "plgSearch") return;
    query = t.value;
    render();
  }

  function onChange(e: Event): void {
    const t = e.target as HTMLInputElement;
    if (t.matches("[data-plg-accept]")) {
      const go = root?.querySelector("[data-plg-checkout]") as HTMLButtonElement | null;
      if (go) go.disabled = !t.checked;
    }
    if (t.matches("[data-plg-unsigned-ok]")) {
      const go = root?.querySelector("[data-plg-fileinstall]") as HTMLButtonElement | null;
      if (go) go.disabled = !t.checked;
    }
  }

  function onClick(e: MouseEvent): void {
    const t = e.target as HTMLElement;
    const hit = (sel: string) => t.closest(sel) as HTMLElement | null;
    let el: HTMLElement | null;
    if ((el = hit("[data-plg-close]"))) { close(); return; }
    if ((el = hit("[data-plg-sheet-close]"))) { closeSheet(); return; }
    if (t.classList.contains("plg-sheet-scrim")) { closeSheet(); return; }
    if ((el = hit("[data-plg-tier]"))) { setTier(parseTierPref(el.dataset.plgTier)); return; }
    if ((el = hit("[data-plg-repo]"))) { deps.openExternal(el.dataset.plgRepo!); return; }
    if ((el = hit("[data-plg-ext]"))) { deps.openExternal(el.dataset.plgExt!); return; }
    if ((el = hit("[data-plg-worlds-more]"))) { toggleWorlds(el); return; } // P-PLUGINS.PREMIUM2 (ADR-0699)
    if ((el = hit("[data-plg-pick]"))) { togglePick(el as HTMLButtonElement); return; }
    if (hit("[data-plg-picks-go]")) { continuePicks(); return; }
    if ((el = hit("[data-plg-checkout]"))) { void checkout(el.dataset.plgCheckout!, el.dataset.plgPicks?.split(",").filter(Boolean)); return; }
    if ((el = hit("[data-plg-license]"))) { void showLicense(el.dataset.plgLicense!); return; }
    if (hit("[data-plg-signin]")) { signIn(null); return; }
    if (hit("[data-plg-govopen]")) { openGovForm(); return; }
    if (hit("[data-plg-govcancel]")) { govFormOpen = false; govError = ""; paintGov(); return; }
    if (hit("[data-plg-file]")) { void reviewFile(); return; }
    if (hit("[data-plg-restore]")) { void restorePurchases("manual"); return; }
    if (hit("[data-plg-fileinstall]")) { void installReviewed(); return; }
    if (hit("[data-plg-wimport]")) { pickWorldFile(); return; }
    if ((el = hit("[data-plg-wexport]"))) { exportWorld(el.dataset.plgWexport!); return; }
    if ((el = hit("[data-plg-iopen]"))) {
      // An add-on (ADR-0541) opens through openAddon: its page when it serves one, and its terminal commands.
      // A world (ADR-0648) opens in Visualize; it has no process to start.
      const id = el.dataset.plgIopen!, a = addon(id), p = installed.get(id);
      if (p?.kind === "world") openWorld(p); else if (a && p) void openAddon(a); else if (p) void openPlugin(p);
      return;
    }
    if ((el = hit("[data-plg-iremove]"))) { const p = installed.get(el.dataset.plgIremove!); if (p?.source === "private") showSheet(removeSheetHtml(p)); return; }
    if ((el = hit("[data-plg-remove-go]"))) { void removePrivate(el.dataset.plgRemoveGo!); return; }
    if ((el = hit("[data-plg-addon]"))) { void actAddon(el.dataset.plgAddon!); return; }
    if ((el = hit("[data-plg-act]"))) void act(el.dataset.plgAct!);
  }

  /** ADR-0541: an add-on card's button. Install is the only way an offered add-on reaches this machine. */
  async function actAddon(id: string): Promise<void> {
    const p = addon(id);
    if (!p) return;
    const a = addonActionFor(id);
    switch (a.kind) {
      case "install": case "update": await installAddon(p); return;
      case "open": await openAddon(p); return;
      case "checking": case "not-offered": case "installing": return;
    }
  }

  async function installAddon(p: FreePlugin): Promise<void> {
    busy.add(p.id);
    setNote(p.id, { tone: "info", text: "Checking the signature, checksums, and security scan." });
    try {
      const r = await deps.installOffered(p.id).catch(() => null);
      if (!r) { setNote(p.id, { tone: "danger", text: "The install service did not answer. Is the LUCID engine running?" }); return; }
      if (!r.ok) {
        const why = `${GATE_TEXT[r.gate]}: ${r.reason}`;
        setNote(p.id, { tone: "danger", text: `Not installed. ${why}` });
        deps.toast({ tone: "danger", title: `${p.name} was not installed`, desc: why, timeout: 0, actions: [{ label: "OK" }] });
        return;
      }
      await refresh();
      setNote(p.id, { tone: "ok", text: `Installed version ${r.version}. Nothing runs until you open it.` });
      deps.toast({ tone: "ok", title: `${p.name} is installed`, desc: "Open it to start it and see how to use it.", timeout: 6000, actions: [{ label: "Open", kind: "ok", run: () => void openAddon(p) }] });
    } finally {
      busy.delete(p.id);
      paintFoot(p.id);
    }
  }

  /** Start the add-on through the plugin runtime, show its page (when it serves one) in its Preview tab,
   *  and keep the drawer open on how to use it from a terminal. */
  async function openAddon(p: FreePlugin): Promise<void> {
    if (!root) open("free"); // the toast's Open can run after the drawer closed; the sheet lives in the drawer
    setNote(p.id, { tone: "info", text: `Starting ${p.name}.` });
    const r = await deps.start(p.id).catch(() => null);
    if (r?.ok) {
      setNote(p.id, null);
      if (p.page) deps.openPluginTab(p.id, p.name, r.url);
      showSheet(addonOpenSheetHtml(p));
      return;
    }
    setNote(p.id, { tone: "danger", text: `${p.name} did not start${r && !r.ok && r.error ? `: ${r.error}` : "."}` });
  }

  /** Step one of a private install: pick a file, let the engine say what it is, show the review sheet. */
  async function reviewFile(): Promise<void> {
    const path = await deps.pickFile?.({ title: "Choose a LUCID plugin package (.lplugin.zip)", filters: [{ name: "LUCID plugin", extensions: ["zip"] }] }).catch(() => null);
    if (!path) return;
    const v = await deps.inspectFile(path).catch(() => null);
    if (!v) { deps.toast({ tone: "danger", title: "The plugin was not checked", desc: "The install service did not answer. Is the LUCID engine running?", timeout: 6000 }); return; }
    if (!v.ok) {
      deps.toast({ tone: "danger", title: "This plugin cannot be installed", desc: `${GATE_TEXT[v.gate]}: ${v.reason}`, timeout: 0, actions: [{ label: "OK" }] });
      return;
    }
    reviewing = { path, view: v };
    showSheet(privateInstallSheetHtml(v));
  }

  /** Step two: install exactly the reviewed bytes. The unsigned box is read from the sheet itself. */
  async function installReviewed(): Promise<void> {
    const r0 = reviewing;
    if (!r0) return;
    const ok = root?.querySelector("[data-plg-unsigned-ok]") as HTMLInputElement | null;
    const acceptUnsigned = r0.view.signed ? false : ok?.checked === true;
    if (!r0.view.signed && !acceptUnsigned) return;
    reviewing = null;
    closeSheet();
    const { id, name } = r0.view;
    const r = await deps.installFile({ path: r0.path, sha256: r0.view.sha256, acceptUnsigned }).catch(() => null);
    if (!r) { deps.toast({ tone: "danger", title: `${name} was not installed`, desc: "The install service did not answer. Is the LUCID engine running?", timeout: 6000 }); return; }
    if (!r.ok) {
      deps.toast({ tone: "danger", title: `${name} was not installed`, desc: `${GATE_TEXT[r.gate]}: ${r.reason}`, timeout: 0, actions: [{ label: "OK" }] });
      return;
    }
    await refresh();
    setNote(id, { tone: r.signed ? "ok" : "info", text: `Installed version ${r.version}${r.signed ? "" : ", unsigned"}.` });
    const row = installed.get(id);
    deps.toast({ tone: "ok", title: `${name} is installed`, desc: "It runs on this machine. Open it in a Preview tab.", timeout: 6000, ...(row ? { actions: [{ label: "Open", kind: "ok", run: () => void openPlugin(row) }] } : {}) });
  }

  async function removePrivate(id: string): Promise<void> {
    const p = installed.get(id);
    if (p?.source !== "private") return;
    const keepData = !(root?.querySelector("[data-plg-remove-data]") as HTMLInputElement | null)?.checked;
    closeSheet();
    const r = await deps.uninstall(id, keepData).catch(() => null);
    if (!r?.ok) { setNote(id, { tone: "danger", text: `${p.name} was not removed${r && !r.ok ? `: ${r.error}` : "."}` }); return; }
    notes.delete(id);
    await refresh();
    deps.toast({ tone: "ok", title: `${p.name} was removed`, desc: keepData ? "Its data folder was kept." : "Its data folder was deleted too.", timeout: 5000 });
  }

  function openGovForm(): void {
    govFormOpen = true;
    govError = "";
    paintGov();
    const panel = root?.querySelector("[data-plg-gov]");
    panel?.scrollIntoView({ block: "nearest", behavior: reducedMotion() ? "auto" : "smooth" });
    (panel?.querySelector("input") as HTMLInputElement | null)?.focus();
  }

  async function act(id: string): Promise<void> {
    const p = premium(id);
    if (!p) return;
    const a = actionFor(p);
    switch (a.kind) {
      case "visit": deps.openExternal(a.url); return;
      case "signin": signIn(p); return;
      case "request-access": openGovForm(); return;
      // P-WORLDS.STORE1: Sponsor picks its worlds before the license sheet; every other sale goes straight to it.
      case "buy":
        if (p.sale !== "buy") return;
        showSheet(p.id === SPONSOR_PACK_ID ? sponsorPickerSheetHtml(WORLD_PLUGINS, ownedWorlds()) : buySheetHtml(p, [], priceOf(p.id)));
        return;
      case "redeem": await redeem(p); return;
      case "install": case "update": await install(p); return;
      case "open": await openPlugin(p); return;
      case "open-world": openWorld(p); return;
      case "access-pending": case "installing": case "coming-soon": case "owned": return;
    }
  }

  /** P-WORLDS.STORE1: the worlds this account already owns (the picker shows them as Owned, not pickable). */
  function ownedWorlds(): Set<string> {
    const now = new Date(deps.now()).toISOString();
    return new Set(WORLD_PLUGINS.filter((w) => isEntitled(ents.get(w.id), now)).map((w) => w.id));
  }

  /** P-WORLDS.STORE1: the picks are whatever tiles show pressed, so the count can never disagree with the sheet. */
  function pickedWorlds(): string[] {
    return [...(root?.querySelectorAll<HTMLElement>('[data-plg-pick][aria-pressed="true"]') ?? [])].map((b) => b.dataset.plgPick!);
  }

  function togglePick(tile: HTMLButtonElement): void {
    if (tile.disabled) return;
    const on = tile.getAttribute("aria-pressed") === "true";
    if (!on && pickedWorlds().length >= SPONSOR_PICKS) return; // full: unpick one first
    tile.setAttribute("aria-pressed", String(!on));
    const n = pickedWorlds().length;
    const count = root?.querySelector("[data-plg-pickcount]");
    if (count) count.textContent = pickCountLabel(n);
    root?.querySelector("[data-plg-pickgrid]")?.toggleAttribute("data-full", n >= SPONSOR_PICKS);
    const go = root?.querySelector("[data-plg-picks-go]") as HTMLButtonElement | null;
    if (go) go.disabled = n !== SPONSOR_PICKS;
  }

  function continuePicks(): void {
    const p = premium(SPONSOR_PACK_ID);
    const picks = pickedWorlds();
    if (!p || p.sale !== "buy" || picks.length !== SPONSOR_PICKS) return;
    showSheet(buySheetHtml(p, picks, priceOf(p.id)));
  }

  /** P-WORLDS.STORE1: spend a Sponsor world credit on this world, then install it like a purchase. */
  async function redeem(p: PremiumPlugin): Promise<void> {
    busy.add(p.id);
    setNote(p.id, { tone: "info", text: "Using a world credit." });
    const r = await deps.provider().redeemWorldCredit(p.id).catch((): RedeemResult => ({ ok: false, error: "The LUCID store could not be reached." }));
    if (r.ok) await refresh(); // still busy meanwhile, so a second press cannot spend a second credit
    busy.delete(p.id);
    if (!r.ok) { setNote(p.id, { tone: "danger", text: `No credit was used: ${r.error}` }); return; }
    if (actionFor(p).kind === "install") { await install(p); return; }
    setNote(p.id, { tone: "info", text: `Credit used, ${r.remaining} left. This world unlocks as soon as the LUCID store confirms it.` });
  }

  /** P-WORLDS.STORE1: a pack is bought. It has nothing to install: its worlds are unlocked on their own cards. */
  async function packUnlocked(p: PremiumPlugin): Promise<void> {
    await refresh();
    setNote(p.id, { tone: "ok", text: "Unlocked. Install your worlds from their cards." });
    deps.toast({
      tone: "ok", title: `${p.name} is yours`, timeout: 8000,
      desc: p.id === SPONSOR_PACK_ID
        ? `Your ${SPONSOR_PICKS} picked worlds are unlocked: install them from their cards. Use a credit on any other world's card.`
        : "Every Lucid Agent World is unlocked: install them from their cards.",
    });
  }

  /** After sign-in, carry on with the card the user pressed. A world credit is never spent without its own press
   *  (P-WORLDS.STORE1): such a card just shows Use a credit. */
  function resumeCard(id: string): void {
    const p = premium(id);
    if (p && actionFor(p).kind !== "redeem") void act(id);
  }

  function signIn(p: PremiumPlugin | null): void {
    const r = deps.beginSignIn();
    if (r.signedIn) { void refresh().then(() => { if (p) resumeCard(p.id); }); return; }
    if (r.opened) {
      if (p) pending = { packId: p.id, packName: p.name, startedAt: deps.now(), stage: "signin" };
      deps.toast({
        title: p ? `Finish signing in for ${p.name}` : "Finish signing in",
        desc: "Your account holds your plugin licenses, so they install on every machine you sign in to. Come back when you are done and this picks up on its own.",
        timeout: 6000,
      });
      return;
    }
    deps.toast({ tone: "warn", title: "Sign-in is not available", desc: r.reason ? `Sign-in is unavailable in this build: ${r.reason}.` : "Sign-in is unavailable in this build.", timeout: 6000 });
  }

  /** `picks`: the Sponsor pack's chosen worlds (P-WORLDS.STORE1); no other sale carries any. */
  async function checkout(id: string, picks?: string[]): Promise<void> {
    const p = premium(id);
    if (!p || p.sale !== "buy") return;
    if (id === SPONSOR_PACK_ID && picks?.length !== SPONSOR_PICKS) return;
    closeSheet();
    setNote(id, { tone: "info", text: "Opening checkout in your browser." });
    const prov = deps.provider();
    // P-PLUGINS.PREMIUM2 (ADR-0699): a recurring app checks out as a subscription. ADR-0811: the interval is the
    // store's live price; the add-on backend sets the Stripe mode from its own catalog either way.
    const url = await prov.checkoutUrl(id, priceOf(id)?.interval ? "subscription" : "one-time", picks?.length ? { picks } : undefined).catch(() => null);
    if (url) {
      pending = { packId: id, packName: p.name, startedAt: deps.now(), stage: "checkout" };
      deps.openExternal(url);
      setNote(id, { tone: "info", text: isBundle(p)
        ? "Finish checkout in your browser. Your worlds unlock when you come back to LUCID."
        : "Finish checkout in your browser. The install starts when you come back to LUCID." });
      return;
    }
    // No checkout page: either a dev build that grants instantly (stub) or a refusal. The entitlement decides.
    ents.set(id, await prov.entitlement(id).catch(() => null));
    const next = actionFor(p).kind;
    if (next === "owned") { await packUnlocked(p); return; }
    if (next === "install") { await install(p); return; }
    if (p.section === "government") gov = await prov.govAccess().catch((): GovAccessStatus => "none");
    setNote(id, { tone: "danger", text: p.section === "government" && gov !== "approved"
      ? "Checkout needs approved government access for this account."
      : "The LUCID store could not be reached, so check your connection and try again." });
    paintGov();
  }

  /** Download and install a store card's package. `quiet` (a restore, P-WORLDS.HEAL1) skips the success toast: the
   *  restore says it once for all of them. True when it installed. */
  async function install(p: PremiumPlugin, quiet = false): Promise<boolean> {
    busy.add(p.id);
    setNote(p.id, { tone: "info", text: "Downloading the signed package." });
    try {
      // P-WORLDS.UPDATE1 (ADR-0685): the one store install path, shared with the Worlds menu's Update.
      const r = await installFromStore(p.id, { provider: deps.provider(), installFromUrl: deps.installFromUrl },
        () => setNote(p.id, { tone: "info", text: "Checking the signature, checksums, and security scan." }));
      if (!r.ok) {
        setNote(p.id, { tone: "danger", text: r.refused ? `Not installed. ${r.reason}` : r.reason });
        if (r.refused) deps.toast({ tone: "danger", title: `${p.name} was not installed`, desc: r.reason, timeout: 0, actions: [{ label: "OK" }] });
        return false;
      }
      const list = await deps.pluginsList().catch(() => null);
      for (const x of list?.plugins ?? []) installed.set(x.id, x);
      setNote(p.id, { tone: "ok", text: `Installed version ${r.version}.` });
      if (quiet) return true;
      if (isWorldPlugin(p)) deps.toast({ tone: "ok", title: `${p.name} is installed`, desc: "Pick it in the Visualize view's style picker.", timeout: 6000, actions: [{ label: "Open in Visualize", kind: "ok", run: () => openWorld(p) }] });
      else deps.toast({ tone: "ok", title: `${p.name} is installed`, desc: "It runs on this machine. Open it in a Preview tab.", timeout: 6000, actions: [{ label: "Open", kind: "ok", run: () => void openPlugin(p) }] });
      return true;
    } finally {
      busy.delete(p.id);
      paintFoot(p.id);
    }
  }

  /** Start any installed plugin (store or private) through the runtime and show it in its plugin Preview tab:
   *  the one sanctioned way a plugin's loopback URL reaches the Preview panel. */
  async function openPlugin(p: { id: string; name: string }): Promise<void> {
    setNote(p.id, { tone: "info", text: `Starting ${p.name}.` });
    const r = await deps.start(p.id).catch(() => null);
    if (r?.ok) {
      setNote(p.id, null);
      deps.openPluginTab(p.id, p.name, r.url);
      close();
      return;
    }
    setNote(p.id, { tone: "danger", text: `${p.name} did not start${r && !r.ok && r.error ? `: ${r.error}` : "."}` });
  }

  /** ADR-0648: a world opens in the Visualize view (app.ts owns that view); the drawer gets out of the way. */
  function openWorld(p: { id: string; name: string }): void {
    if (!deps.openWorld) {
      deps.toast({ title: `${p.name} is installed`, desc: "Open the Visualize view and pick it in the style picker.", timeout: 6000 });
      return;
    }
    deps.openWorld(p.id);
    close();
  }

  // ── P-WORLDS.HEAL1: restoring purchases ─────────────────────────────────────────────────────────────
  // The engine already put back what it could from its verified backups; what is still missing comes back from the
  // store through `install` (the card's own path) when the account is entitled. plugin_restore.ts decides and words it.

  let restoring: Promise<void> | null = null;
  /** The persistent "needs restoring" toast on screen and what it names (an automatic re-check does not stack it). */
  let pendingToast: { dismiss: () => void; key: string } | null = null;
  /** The last check stopped on sign-in: the next sign-in checks again. */
  let restoreOnSignIn = false;

  function restorePurchases(mode: "auto" | "manual"): Promise<void> {
    restoring ??= runRestore(mode === "manual").catch(() => { /* a restore check never breaks the drawer */ }).finally(() => { restoring = null; });
    return restoring;
  }

  function closePendingToast(): void {
    pendingToast?.dismiss();
    pendingToast = null;
  }

  /** The engine's reinstalls from backup, each announced once (REPAIRS_SEEN_KEY holds the newest one shown). */
  function announceRepairs(repairs: readonly PluginRepairView[]): void {
    let seen: string | null = null;
    try { seen = deps.storage.getItem(REPAIRS_SEEN_KEY); } catch { /* none seen */ }
    const fresh = unseenRepairs(repairs, seen);
    if (!fresh.length) return;
    const mark = newestRepairAt(fresh, seen);
    if (mark) try { deps.storage.setItem(REPAIRS_SEEN_KEY, mark); } catch { /* at worst shown again next launch */ }
    deps.toast({ tone: "ok", ...repairedCopy(fresh.map((r) => ({ name: restorableStoreItem(r.id)?.name ?? r.name, kind: r.kind }))), timeout: 10_000 });
  }

  function showPending(names: readonly string[], signedOut: boolean, manual: boolean, key: string): void {
    if (!names.length) { closePendingToast(); return; }
    if (!manual && pendingToast?.key === key) return;
    closePendingToast();
    const dismiss = deps.toast({
      tone: "warn", ...pendingCopy(names, signedOut), timeout: 0,
      actions: [
        ...(signedOut ? [{ label: "Sign in", kind: "ok" as const, run: () => { pendingToast = null; signIn(null); } }] : []),
        { label: "Retry", run: () => { pendingToast = null; void restorePurchases("manual"); } },
      ],
    });
    pendingToast = typeof dismiss === "function" ? { dismiss, key } : null;
  }

  async function runRestore(manual: boolean): Promise<void> {
    const first = await deps.pluginsHealth().catch(() => null);
    if (!first) {
      if (manual) deps.toast({ tone: "danger", title: "Purchases were not checked", desc: "The install service did not answer. Is the LUCID engine running?", timeout: 6000 });
      return;
    }
    // The engine first, from its own verified backups (a pass a dead scanner interrupted runs again here).
    const health = manual || first.items.some((i) => i.status !== "ok" && i.backup) ? (await deps.pluginsRestore().catch(() => null)) ?? first : first;
    announceRepairs(health.repairs);
    const broken = health.items.filter((i) => i.status !== "ok");
    const byId = new Map(broken.map((i): [string, PluginHealthItem] => [i.id, i]));
    const label = (id: string): string => restorableStoreItem(id)?.name ?? byId.get(id)?.name ?? id;
    const worldIds = (ids: readonly string[]): string[] => ids.filter((id) => byId.get(id)?.kind === "world");
    if (!broken.length) {
      closePendingToast();
      restoreOnSignIn = false;
      deps.worldsPending?.([]);
      if (root) void refresh();
      if (manual) {
        const n = health.items.length;
        deps.toast({ tone: "ok", title: "Your purchases are in place", timeout: 5000, desc: n ? `All ${n} store ${n === 1 ? "item" : "items"} on this machine ${n === 1 ? "is" : "are"} installed and intact.` : "Nothing from the LUCID store is recorded on this machine yet." });
      }
      return;
    }
    deps.worldsPending?.(worldIds(broken.map((i) => i.id)));
    const prov = deps.provider();
    const signedIn = deps.user().signedIn;
    const storeReachable = prov.configured() && (typeof navigator === "undefined" || navigator.onLine !== false);
    let givenUp = new Set<string>();
    try { givenUp = parseIdList(deps.storage.getItem(RESTORE_GIVEN_UP_KEY)); } catch { /* none */ }
    const entitlements = new Map<string, EntitlementAnswer>();
    if (storeReachable && signedIn) {
      await Promise.all(broken.filter((i) => restorableStoreItem(i.id) && (manual || !givenUp.has(i.id))).map(async (i) => {
        entitlements.set(i.id, await prov.entitlement(i.id).catch((): EntitlementAnswer => "unreachable"));
      }));
    }
    const plan = planRestore(broken, { signedIn, storeReachable, entitlements, nowIso: new Date(deps.now()).toISOString(), givenUp, manual });
    const restored: { name: string; kind: PluginKind }[] = [];
    const failed: string[] = [];
    for (const id of plan.install) {
      const p = premium(id);
      if (p && await install(p, true)) { restored.push({ name: p.name, kind: byId.get(id)?.kind ?? "world" }); givenUp.delete(id); }
      else failed.push(id);
    }
    if (restored.length) deps.toast({ tone: "ok", ...restoredCopy(restored), timeout: 8000 });
    // Told once, then left alone: only Restore purchases asks the store again about these.
    for (const id of [...plan.notEntitled, ...plan.notInStore]) givenUp.add(id);
    try { deps.storage.setItem(RESTORE_GIVEN_UP_KEY, JSON.stringify([...givenUp].sort())); } catch { /* this session only */ }
    if (plan.notEntitled.length) deps.toast({ tone: "warn", ...notEntitledCopy(plan.notEntitled.map(label)), timeout: 0, actions: [{ label: "OK" }] });
    if (plan.notInStore.length) deps.toast({ tone: "warn", ...notInStoreCopy(plan.notInStore.map(label)), timeout: 0, actions: [{ label: "OK" }] });
    const pending = [...plan.signin, ...plan.offline, ...failed];
    const signedOut = plan.signin.length > 0;
    restoreOnSignIn = signedOut;
    deps.worldsPending?.(worldIds(pending));
    showPending(pending.map(label), signedOut, manual, `${signedOut}:${pending.join(",")}`);
    if (root) void refresh();
  }

  /** ADR-0648: install a world package file (an export from another machine). The engine requires a world signed
   *  by TECHLEAD 187 LLC and runs every store gate; using it is still checked against the account in Visualize. */
  function pickWorldFile(): void {
    const importWorld = deps.worldImport;
    if (!importWorld) return;
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ".zip,application/zip";
    input.addEventListener("change", () => {
      const f = input.files?.[0];
      if (f) void importWorldFile(f, importWorld);
    }, { once: true });
    input.click();
  }

  async function importWorldFile(f: File, importWorld: NonNullable<PluginsFlyoutDeps["worldImport"]>): Promise<void> {
    deps.toast({ title: `Checking ${f.name}`, desc: "Checking the signature, checksums, and security scan.", timeout: 4000 });
    const r = await f.arrayBuffer().then((bytes) => importWorld(bytes, f.name)).catch(() => null);
    const w = r?.ok ? r.world : undefined;
    if (!w) {
      deps.toast({ tone: "danger", title: "The world was not installed", desc: r?.error ?? "The install service did not answer. Is the LUCID engine running?", timeout: 0, actions: [{ label: "OK" }] });
      return;
    }
    await refresh();
    deps.toast({ tone: "ok", title: `${w.name} is installed`, desc: "Pick it in the Visualize view's style picker.", timeout: 6000, actions: [{ label: "Open in Visualize", kind: "ok", run: () => openWorld(w) }] });
  }

  /** ADR-0648: download an installed world's original signed package, to import it on another machine. */
  function exportWorld(id: string): void {
    const url = deps.worldExportUrl?.(id);
    if (!url) return;
    const a = document.createElement("a");
    a.href = url;
    a.download = "";
    a.rel = "noopener";
    document.body.append(a);
    a.click();
    a.remove();
  }

  async function showLicense(id: string): Promise<void> {
    const p = premium(id);
    if (!p) return;
    if (storeInstalledVersion(installed.get(id)) === null) { deps.openExternal(PLUGIN_LICENSE_URL); return; }
    const v = await deps.license(id).catch(() => null);
    if (!v?.ok || !v.text) { deps.openExternal(PLUGIN_LICENSE_URL); return; }
    showSheet(licenseTextSheetHtml(p.name, v.version ?? installed.get(id)?.version ?? "", v.text));
  }

  async function onSubmit(e: SubmitEvent): Promise<void> {
    const form = (e.target as HTMLElement).closest("[data-plg-govform]") as HTMLFormElement | null;
    if (!form) return;
    e.preventDefault();
    const field = (n: string) => String(new FormData(form).get(n) ?? "").trim();
    const organization = field("organization"), role = field("role"), note = field("note");
    const ids = parseCageOrUei(field("cageuei"));
    govError = !organization || !role ? "Organization and role are required." : "error" in ids ? ids.error : "";
    if (govError) { const err = form.querySelector(".plg-form-err"); if (err) err.textContent = govError; return; }
    const sent = await deps.provider().requestGovAccess({ organization, role, ...ids, ...(note ? { note } : {}) }).catch(() => null);
    if (!sent) { govError = "The request did not go through. Check your connection and try again."; paintGov(); return; }
    gov = sent;
    govFormOpen = false;
    paintAllFeet();
    deps.toast(sent === "approved"
      ? { tone: "ok", title: "Government access approved", desc: "Buy is now available on the Government plugins.", timeout: 6000 }
      : { title: "Request sent", desc: "The TECHLEAD 187 team reviews requests and approves or declines them. Buy unlocks when access is approved.", timeout: 7000 });
  }

  return {
    open,
    close,
    restorePurchases,
    toggle(btn) { if (root) close(); else { opener = btn ?? null; open(); } },
    isOpen: () => root !== null,
    onSignedIn() {
      // P-WORLDS.HEAL1: purchases waiting on sign-in come back from the store now.
      if (restoreOnSignIn) { restoreOnSignIn = false; void restorePurchases("auto"); }
      const pend = pending;
      if (pend?.stage === "signin" && shouldResumeCheckout(pend, deps.now())) {
        pending = null;
        open("premium");
        deps.toast({ title: `Signed in, picking up ${pend.packName}`, desc: "Resuming right where you left off.", timeout: 4000 });
        void refresh().then(() => resumeCard(pend.packId));
        return true;
      }
      if (pend?.stage === "signin") pending = null; // stale: a later, unrelated sign-in must never start a purchase
      if (root) void refresh();
      return false;
    },
    onWindowFocus() {
      const pend = pending;
      if (pend?.stage !== "checkout") return;
      if (!shouldResumeCheckout(pend, deps.now())) { pending = null; return; }
      const p = premium(pend.packId);
      if (!p) { pending = null; return; }
      void deps.provider().entitlement(p.id).catch(() => null).then((ent) => {
        ents.set(p.id, ent);
        // P-WORLDS.STORE1: a pack has nothing to install; its return refreshes the worlds it unlocked.
        const done = actionFor(p).kind === (isBundle(p) ? "owned" : "install");
        if (!done || pending !== pend) { paintFoot(p.id); return; }
        pending = null;
        void (isBundle(p) ? packUnlocked(p) : install(p));
      });
    },
  };
}
