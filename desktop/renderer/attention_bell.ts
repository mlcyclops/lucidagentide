// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/attention_bell.ts - P-ATTN.1 (ADR-0781): the "Needs you" bell in the title bar and its Settings card.
//
// The bell shows how many open items the engine's inbox holds (/api/attention, attention_center.ts) and drops down the
// list: the agent's name, what it needs, how long ago. Choosing an item opens that agent (the composer attaches to it,
// like a click on its card) and ends the item. A clicked OS notification (main, attention_notifier.ts) lands here too,
// through the preload's onAttentionOpen. Looking at an agent in a focused window ends its item: it is not news there.
//
// The Settings card keeps the notification switches in the engine-kept preference ATTENTION_PREFS_KEY (ui_prefs.ts),
// which the desktop notifier reads back from /api/attention. The bell lists items whatever the switches say.

import { ATTENTION_KIND_LABEL, ATTENTION_PREFS_KEY, attentionAge, NOTIFY_KINDS, parseAttentionPrefs, serializeAttentionPrefs, type AttentionKind, type AttentionPrefs, type NotifyKind } from "../attention.ts";
import { authHeaders } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { popover } from "./ui.ts";
import { uiPrefs } from "./ui_prefs.ts";

/** How often the bell asks the engine (and on every window focus). */
const POLL_MS = 3000;

interface BellItem { seq: number; lane_id: string; lane_name: string; kind: AttentionKind; at: number }

const KIND_ICON: Readonly<Record<AttentionKind, string>> = { "needs-approval": "shield", "needs-input": "chat", stuck: "clock", done: "check", failed: "close" };

export interface AttentionBellDeps {
  /** Attach the composer to this lane (app.ts promoteLane). */
  openLane(laneId: string): void;
  /** The lane the composer is attached to, or null for Main. */
  viewingLane(): string | null;
}

/** The open items in a /api/attention reply, newest first; malformed rows are dropped. */
function itemsOf(data: unknown): BellItem[] | null {
  if (!data || typeof data !== "object" || !("items" in data) || !Array.isArray(data.items)) return null;
  const out: BellItem[] = [];
  for (const it of data.items as unknown[]) {
    if (!it || typeof it !== "object") continue;
    const i = it as Record<string, unknown>;
    if (typeof i.seq === "number" && typeof i.lane_id === "string" && typeof i.lane_name === "string" && typeof i.kind === "string" && Object.hasOwn(KIND_ICON, i.kind) && typeof i.at === "number") {
      out.push({ seq: i.seq, lane_id: i.lane_id, lane_name: i.lane_name, kind: i.kind as AttentionKind, at: i.at });
    }
  }
  return out;
}

async function ack(body: { laneId: string } | { all: true }): Promise<void> {
  try { await fetch("/api/attention/ack", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) }); }
  catch { /* the next poll shows what the engine still holds */ }
}

export function initAttentionBell(btn: HTMLElement, deps: AttentionBellDeps): { refresh(): Promise<void> } {
  const count = btn.querySelector<HTMLElement>(".attn-count");
  let items: BellItem[] = [];
  let menu: { node: HTMLElement; close: () => void; reposition: () => void } | null = null;
  let loading = false;

  const menuBody = (): string => {
    const now = Date.now();
    const head = `<div class="cfg-lbl"><span>Needs you</span><span class="cur">${items.length ? `${items.length} open` : "all clear"}</span></div>`;
    if (!items.length) return `${head}<div class="attn-empty">Nothing needs you right now.</div>`;
    const rows = items.map((i) =>
      `<div class="cfg-opt attn-row" role="menuitem" tabindex="0" data-attn-lane="${esc(i.lane_id)}" data-kind="${i.kind}" data-tip="${esc(i.lane_name)}|${ATTENTION_KIND_LABEL[i.kind]}. Open the agent." data-tip-side="left">`
      + `<span class="tick">${icon(KIND_ICON[i.kind], 13)}</span><span class="nm">${esc(i.lane_name)}</span>`
      + `<span class="id">${ATTENTION_KIND_LABEL[i.kind]} \u00b7 ${attentionAge(i.at, now)}</span></div>`).join("");
    return `${head}<div class="cfg-list">${rows}</div><div class="attn-foot"><button class="attn-clear" type="button">Clear all</button></div>`;
  };

  const paint = (): void => {
    const n = items.length;
    if (count) { count.textContent = n > 99 ? "99+" : String(n); count.hidden = n === 0; }
    btn.classList.toggle("has-attn", n > 0);
    // Shown only while something needs you (like the Skills chip); kept in the DOM so the count updates in place.
    // An open dropdown keeps the bell until it closes, so "all clear" can still be read there.
    btn.hidden = n === 0 && !menu;
    btn.setAttribute("aria-label", n ? `Needs you: ${n} open` : "Needs you: nothing open");
    const host = menu?.node.querySelector<HTMLElement>(".attn-menu");
    if (host && menu) {
      const focusedLane = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("[data-attn-lane]")?.dataset.attnLane;
      host.innerHTML = menuBody();
      if (focusedLane) [...host.querySelectorAll<HTMLElement>("[data-attn-lane]")].find((r) => r.dataset.attnLane === focusedLane)?.focus();
      menu.reposition();
    }
  };

  const refresh = async (): Promise<void> => {
    if (loading) return;
    loading = true;
    try {
      const r: unknown = await fetch("/api/attention", { cache: "no-store", headers: authHeaders() }).then((x): Promise<unknown> => x.json()).catch(() => null);
      const next = itemsOf(r && typeof r === "object" && "data" in r ? r.data : null);
      if (!next) return;
      items = next;
      // The agent the user is looking at, in a focused window, is not news: end its item.
      const viewing = deps.viewingLane();
      if (viewing && document.hasFocus() && items.some((i) => i.lane_id === viewing)) {
        items = items.filter((i) => i.lane_id !== viewing);
        void ack({ laneId: viewing });
      }
      paint();
    } finally { loading = false; }
  };

  const openItem = (laneId: string): void => {
    menu?.close();
    items = items.filter((i) => i.lane_id !== laneId);
    paint();
    deps.openLane(laneId);
    void ack({ laneId }).then(refresh);
  };

  const openMenu = (): void => {
    const p = popover(btn, `<div class="attn-menu cfg-sec" role="menu" aria-label="Needs you">${menuBody()}</div>`, () => { menu = null; btn.setAttribute("aria-expanded", "false"); paint(); });
    menu = p;
    p.node.classList.add("attn-pop");
    btn.setAttribute("aria-expanded", "true");
    p.node.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest(".attn-clear")) { items = []; paint(); void ack({ all: true }).then(refresh); return; }
      const row = t.closest<HTMLElement>("[data-attn-lane]");
      if (row?.dataset.attnLane) openItem(row.dataset.attnLane);
    });
    p.node.addEventListener("keydown", (e) => {
      const rows = [...p.node.querySelectorAll<HTMLElement>("[data-attn-lane]")];
      const at = rows.indexOf(document.activeElement as HTMLElement);
      if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); rows[(at + (e.key === "ArrowDown" ? 1 : rows.length - 1)) % rows.length]?.focus(); }
      else if ((e.key === "Enter" || e.key === " ") && at >= 0) { e.preventDefault(); const id = rows[at]!.dataset.attnLane; if (id) openItem(id); }
    });
    p.node.querySelector<HTMLElement>("[data-attn-lane]")?.focus();
  };

  btn.addEventListener("click", () => { if (menu) menu.close(); else { openMenu(); void refresh(); } });
  window.lucid?.onAttentionOpen?.((laneId) => openItem(laneId));
  window.addEventListener("focus", () => void refresh());
  window.setInterval(() => void refresh(), POLL_MS);
  void refresh();
  return { refresh };
}

// ── Settings -> Notifications ───────────────────────────────────────────────────────────────────────────────

const KIND_NOTE: Readonly<Record<NotifyKind, string>> = {
  "needs-approval": "an agent asks to run something only you can allow.",
  "needs-input": "an agent came up and is ready for its next prompt.",
  stuck: "a running tool call shows no activity.",
  done: "an agent finished its turn.",
};

const readPrefs = (): AttentionPrefs => parseAttentionPrefs(uiPrefs.getItem(ATTENTION_PREFS_KEY));

/** The card body. `desktop` false: a browser view, where only the bell can show items. */
export function attentionSettingsHtml(desktop: boolean): string {
  const p = readPrefs();
  const off = p.enabled ? "" : " disabled";
  const kinds = NOTIFY_KINDS.map((k) => `
    <label class="set-toggle"><input type="checkbox" data-attn-kind="${k}" ${p.kinds[k] ? "checked" : ""}${off}/>
      <span><b>${ATTENTION_KIND_LABEL[k]}</b> - ${KIND_NOTE[k]}</span></label>`).join("");
  return `
    <label class="set-toggle"><input type="checkbox" id="attnOn" ${p.enabled ? "checked" : ""}/>
      <span><b>Show system notifications</b> - LUCID tells you when an agent needs you, even while its window is in the background. Nothing is shown for the agent you are looking at.</span></label>
    <label class="set-toggle"><input type="checkbox" id="attnSound" ${p.sound ? "checked" : ""}${off}/>
      <span><b>Play a sound</b> - the system's notification sound.</span></label>${kinds}
    <label class="set-toggle"><input type="checkbox" id="attnPhone" ${p.phone && !phoneBlocked ? "checked" : ""}${phoneBlocked ? " disabled" : off}/>
      <span><b>Phone push</b> - ${phoneBlocked ? `off: ${esc(phoneBlocked)}` : "phones paired through LUCID Remote get the same notices, even with the app closed. Turn it on there with Notify me (it needs the full link). Only the kind and the agent's name are sent, encrypted for the phone; never what the agent said."}</span></label>
    ${phonesHtml()}
    <div class="set-note">${icon("info", 12)} Phone push needs this desktop running and online. On iPhone, add LUCID Remote to the Home Screen first (iOS 16.4 or later).</div>
    <div class="set-note">${icon("bell", 12)} The Needs you bell in the title bar lists every open item, whatever these switches say. A failed or canceled turn only marks the bell.</div>${desktop ? "" : `
    <div class="set-note">${icon("info", 12)} System notifications come from the LUCID desktop app. In this browser view the bell shows them.</div>`}`;
}

/** Apply a changed Settings control; false when it is not one of this card's. */
export function attentionSettingChange(t: HTMLElement): boolean {
  if (!(t instanceof HTMLInputElement)) return false;
  const kind = t.dataset.attnKind as NotifyKind | undefined;
  if (t.id !== "attnOn" && t.id !== "attnSound" && t.id !== "attnPhone" && !(kind && NOTIFY_KINDS.includes(kind))) return false;
  const p = readPrefs();
  if (t.id === "attnOn") p.enabled = t.checked;
  else if (t.id === "attnSound") p.sound = t.checked;
  else if (t.id === "attnPhone") p.phone = t.checked;
  else if (kind) p.kinds[kind] = t.checked;
  uiPrefs.setItem(ATTENTION_PREFS_KEY, serializeAttentionPrefs(p));
  return true;
}

// ── P-PWAPUSH.1 (ADR-0793): the paired phones ───────────────────────────────────────────────────────────────

interface PhoneRow { guest: string; devices: { device: string; addedAt: number }[] }
/** The last /api/phone-push answer (null until one lands: the card then lists nothing). */
let phones: PhoneRow[] | null = null;
/** ADR-0804: why policy keeps phone push off (the engine's reason), or null. */
let phoneBlocked: string | null = null;

function phonesOf(data: unknown): PhoneRow[] | null {
  if (!data || typeof data !== "object" || !("phones" in data) || !Array.isArray(data.phones)) return null;
  const out: PhoneRow[] = [];
  for (const p of data.phones as unknown[]) {
    if (!p || typeof p !== "object" || !("guest" in p) || typeof p.guest !== "string" || !("devices" in p) || !Array.isArray(p.devices)) continue;
    const devices = (p.devices as unknown[]).flatMap((d) => (d && typeof d === "object" && "device" in d && typeof d.device === "string" ? [{ device: d.device, addedAt: "addedAt" in d && typeof d.addedAt === "number" ? d.addedAt : 0 }] : []));
    out.push({ guest: p.guest, devices });
  }
  return out;
}

/** One row per paired guest: who, and its devices, with Remove. Nothing when no phone is paired. */
function phonesHtml(): string {
  if (!phones?.length) return "";
  const rows = phones.map((p) => {
    const what = `${p.guest} \u00b7 ${p.devices.map((d) => d.device).join(", ") || "no device"}`;
    return `<div class="attn-phone"><span class="attn-phone-nm" title="${esc(what)}">${esc(what)}</span><button type="button" class="attn-phone-rm" data-phone-revoke="${esc(p.guest)}">Remove</button></div>`;
  }).join("");
  return `<div class="attn-phones" aria-label="Paired phones">${rows}</div>`;
}

/** Fetch the paired phones for the card. Resolves after the cache is refreshed (or left as it was on a failure). */
export async function loadPairedPhones(): Promise<void> {
  const r: unknown = await fetch("/api/phone-push", { cache: "no-store", headers: authHeaders() }).then((x): Promise<unknown> => x.json()).catch(() => null);
  const raw = r && typeof r === "object" && "data" in r ? r.data : null;
  const data = phonesOf(raw);
  if (data) phones = data;
  if (raw && typeof raw === "object") phoneBlocked = "blocked" in raw && typeof raw.blocked === "string" && raw.blocked ? raw.blocked : null;
}

/** The guest a click asks to remove, or null when the click is not on a Remove button of this card. */
export function phoneRevokeTarget(t: HTMLElement): string | null {
  return t.closest<HTMLElement>("[data-phone-revoke]")?.dataset.phoneRevoke ?? null;
}

/** Remove a paired guest (and every phone it paired); the engine answers with the new list. */
export async function revokePairedPhone(guest: string): Promise<void> {
  const r: unknown = await fetch("/api/phone-push/revoke", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ guest }) })
    .then((x): Promise<unknown> => x.json()).catch(() => null);
  const data = r && typeof r === "object" && "data" in r ? phonesOf(r.data) : null;
  if (data) phones = data;
}
