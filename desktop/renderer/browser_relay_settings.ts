// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/browser_relay_settings.ts - the Settings "Chrome browser relay" card (Connectors).
//
// omp 19 drives the user's own Chrome through an extension and a per-user native-messaging host (`sh.omp.browser`)
// that serves the relay on a loopback port the OS assigns. The engine (desktop/browser_relay_host.ts) installs and
// reports that host; this card shows what is registered, whose omp the host runs, the extension id an Intune admin
// allowlists, and one Install / Repair button. Policy `browserRelay: "off"` disables the buttons (the engine
// refuses too).
//
// app.ts paints the skeleton (setSkel(BRH_SEC, ...)) and calls hydrateBrowserRelaySettings() from
// hydrateSettings(); this module fetches the status, swaps the card in place keeping its open state, and handles
// its own buttons through one delegated listener. The builders are pure (no DOM, no fetch).

import { bridge, type BrowserRelayStatusView } from "./bridge.ts";
import { writeClipboard } from "./ctxmenu.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { showToast } from "./ui.ts";

export const BRH_SEC = "browserRelay";
export const BRH_TITLE = "Chrome browser relay";
export const BRH_SUB = "per-user host \u00b7 port assigned by the OS";

/** The one line of admin help: what an Intune admin allows, and that no firewall port is involved. */
export const BRH_ADMIN_HELP = "Intune: allow the extension id above and the native host sh.omp.browser in Chrome policy; no firewall port is needed, the relay port is assigned by the OS on loopback.";

export interface BrhLine { tone: "ok" | "warn" | "off"; text: string }

const POLICY_TEXT: Record<BrowserRelayStatusView["policy"]["mode"], string> = {
  off: "Your organization has switched the browser relay off.",
  user: "Your organization lets you install the browser relay.",
  auto: "Your organization installs the browser relay for you.",
};

/** The status lines, most important first. Pure. */
export function brhLines(s: BrowserRelayStatusView): BrhLine[] {
  const out: BrhLine[] = [];
  if (s.policy.managed) {
    out.push({ tone: s.policy.mode === "off" ? "warn" : "ok", text: POLICY_TEXT[s.policy.mode] });
    if (s.policy.extensionDir) out.push({ tone: "ok", text: "The extension folder is fixed by your organization, so its extension id is the same on every machine." });
  }
  if (s.state === "unsupported") return [...out, { tone: "off", text: `The browser relay is not available on ${s.platform}.` }];
  if (s.state === "unregistered") out.push({ tone: "off", text: "The Chrome native host is not registered for this user." });
  else if (s.state === "ready") out.push({ tone: "ok", text: `The Chrome native host ${s.hostName} is registered for this user.` });
  else out.push({ tone: "warn", text: `The Chrome native host ${s.hostName} is registered but needs repair.` });
  for (const p of s.problems) out.push({ tone: "warn", text: p });
  if (s.launcherTarget) out.push({ tone: s.launcherGated ? "ok" : "warn", text: `The host launcher runs ${s.launcherTarget.join(" ")}${s.launcherGated ? " (LUCID's gated launcher: side-panel sessions pass the security gate)" : ""}.` });
  if (s.registered) out.push({ tone: s.extensionIdAllowed ? "ok" : "warn", text: `Chrome admits ${s.allowedExtensionIds.length} extension id${s.allowedExtensionIds.length === 1 ? "" : "s"}${s.extensionIdAllowed ? ", including the one below" : " and not the one below"}.` });
  out.push({ tone: s.extensionInstalled ? "ok" : "off", text: `Extension folder: ${s.extensionDir} (${s.extensionInstalled ? "installed" : "not installed"})` });
  out.push(s.endpoints.length
    ? { tone: "ok", text: `Relay listening on ${s.endpoints.map((e) => e.replace(/^https?:\/\//, "")).join(", ")}.` }
    : { tone: "off", text: s.state === "ready" ? "No relay is running yet: Chrome starts the host once the extension connects. In Chrome, load the extension folder above (chrome://extensions, Load unpacked) one time." : "No relay is running." });
  return out;
}

/** The header sub-line: the answer in a few words. */
function sub(s: BrowserRelayStatusView | null): string {
  if (!s) return BRH_SUB;
  if (s.state === "ready") return s.endpoints.length ? "registered \u00b7 relay running" : "registered \u00b7 gated";
  return ({ unsupported: "not available here", unregistered: "not installed", "needs-repair": "needs repair" } as const)[s.state];
}

/** What the primary button says: Install the first time, Repair once something is registered. */
export const brhButtonLabel = (s: BrowserRelayStatusView): string => (s.state === "unregistered" ? "Install" : "Repair");

function body(s: BrowserRelayStatusView | null, installing: boolean, error?: string): string {
  if (!s) return `<div class="set-note danger">${icon("shield", 12)} ${esc(error || "The browser relay status could not be loaded.")}</div>`;
  const lines = brhLines(s).map((l) => `<div class="brh-line t-${l.tone}"><span class="brh-dot"></span><span>${esc(l.text)}</span></div>`).join("");
  const blocked = installing || !s.supported || s.policy.mode === "off";
  const dis = blocked ? " disabled" : "";
  const label = installing ? "Working\u2026" : brhButtonLabel(s);
  const idRow = s.supported
    ? `<div class="brh-idrow"><span class="brh-k">Extension id</span><code class="brh-id" data-tip="Extension id|Chrome derives this from the extension folder, so it stays the same until the folder changes. Allowlist it in Chrome policy.">${esc(s.extensionId)}</code>
        <button class="btn-mini" data-brh-copy="${esc(s.extensionId)}" data-tip="Copy|Copy the extension id for your Chrome policy.">${icon("copy", 12)} Copy</button></div>`
    : "";
  const buttons = s.supported
    ? `<div class="prov-row brh-actions">
        <button class="btn-mini ok" data-brh-install="host"${dis} data-tip="${esc(tipValue(label, "Writes the extension folder and registers the Chrome native host for this user. Chrome is not touched."))}">${icon("download", 12)} ${esc(label)}</button>
        <button class="btn-mini" data-brh-install="chrome"${dis} data-tip="Install and open in Chrome|Does the same, then loads the extension into Chrome. This can restart Chrome.">${icon("link", 12)} Install and open in Chrome</button>
      </div>`
    : "";
  return `<div class="brh-lines">${lines}</div>${idRow}${buttons}<div class="set-note">${icon("info", 12)} ${esc(BRH_ADMIN_HELP)}</div>`;
}

/** The whole card, in the markup of app.ts setCard(..., collapsible = true): collapsed unless `open` (the caller
 *  keeps the user's open state), toggled by app.ts's shared `[data-setcard]` handler. */
export function browserRelaySectionHtml(s: BrowserRelayStatusView | null, open: boolean, installing = false, error?: string): string {
  return `<div class="set-sec set-coll${open ? " open" : ""}" data-sec="${BRH_SEC}">
    <button class="set-coll-h" data-setcard="${BRH_SEC}"><span class="set-lbl">${BRH_TITLE} <span class="set-sub">${esc(sub(s))}</span></span><span class="set-coll-chev">${icon("chevron", 15)}</span></button>
    <div class="set-coll-body">${body(s, installing, error)}</div></div>`;
}

const section = (): HTMLElement | null => document.querySelector(`#setBody [data-sec="${BRH_SEC}"]`);

let last: BrowserRelayStatusView | null = null;
let installing = false;
let mounted = false;

/** Swap the card in place, keeping whatever open state it has now. */
function paint(error?: string): void {
  const cur = section();
  if (cur) cur.outerHTML = browserRelaySectionHtml(last, cur.classList.contains("open"), installing, error);
}

/** Fetch the status and swap the card in place. A background refresh (app.ts re-hydrates Settings on many
 *  events) never repaints under an install in progress; this module's own refreshes pass `force`. */
export async function hydrateBrowserRelaySettings(force = false): Promise<void> {
  mount();
  const view = await bridge.browserRelayStatus().catch(() => null);
  if (installing && !force) return;
  last = view;
  paint();
}

async function install(loadIntoChrome: boolean): Promise<void> {
  if (installing) return;
  installing = true;
  paint();
  const r = await bridge.browserRelayInstall({ loadIntoChrome }).catch(() => null);
  installing = false;
  if (!r) showToast({ tone: "danger", title: "Browser relay was not installed", desc: "The engine did not answer. Try again in a moment.", timeout: 6000 });
  else if (!r.ok) showToast({ tone: "danger", title: "Browser relay was not installed", desc: r.error, timeout: 8000 });
  else showToast({ tone: "ok", title: "Browser relay installed", desc: r.data.message, meta: `Extension id ${r.data.extensionId}`, timeout: 6000 });
  await hydrateBrowserRelaySettings(true);
}

function mount(): void {
  if (mounted) return;
  mounted = true;
  document.addEventListener("click", (ev) => {
    const t = ev.target instanceof Element ? ev.target : null;
    if (!t?.closest(`[data-sec="${BRH_SEC}"]`)) return;
    const copy = t.closest<HTMLElement>("[data-brh-copy]");
    if (copy) {
      void writeClipboard(copy.dataset.brhCopy ?? "").then(
        () => showToast({ title: "Copied", desc: "The extension id is on your clipboard.", timeout: 2200 }),
        () => showToast({ tone: "warn", title: "Couldn't copy", desc: "The clipboard refused. Select the id and press Ctrl+C.", timeout: 4000 }),
      );
      return;
    }
    const inst = t.closest<HTMLElement>("[data-brh-install]");
    if (inst) void install(inst.dataset.brhInstall === "chrome");
  });
}
