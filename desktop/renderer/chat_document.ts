// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import type { ChatLink } from "../chat_link.ts";
import type { LucidBridge } from "./bridge.ts";

// The pane's owner comes from the application, never a data attribute in model-authored HTML.
const owners = new WeakMap<Element, string | null>();
export function bindTranscript(pane: Element, lane: string | null): void {
  owners.set(pane, lane);
}

export function transcriptOwner(anchor: Element): string | null | undefined {
  for (let el: Element | null = anchor; el; el = el.parentElement) {
    if (owners.has(el)) return owners.get(el);
  }
  return undefined;
}

type DocumentChoice = { title: string; path: string; action: "Open once" | "Copy path"; accept: () => Promise<void>; cancel: () => void };

/** The browser can copy the path, but only the desktop shell can open a local viewer. */
export function documentPrompt(source: () => HTMLAnchorElement | undefined, choice: DocumentChoice): () => void {
  const dialog = document.createElement("dialog");
  dialog.className = "modal chat-document";
  dialog.setAttribute("aria-labelledby", "chatDocTitle");
  dialog.setAttribute("aria-describedby", "chatDocHint chatDocPath");
  dialog.innerHTML = '<h2 class="modal-title" id="chatDocTitle"></h2><p class="modal-desc" id="chatDocHint"></p>' +
    '<code id="chatDocPath" dir="ltr"></code><div class="modal-actions"><button type="button" class="btn-mini" autofocus>Cancel</button>' +
    '<button type="button" class="btn-mini ok"></button></div>';
  dialog.querySelector("h2")!.textContent = choice.title;
  dialog.querySelector("p")!.textContent = choice.action === "Open once"
    ? "Only open files you trust. Your default app will open this file without giving the agent access."
    : "This browser can’t open local files. Copy the path to use it on the computer running LUCID.";
  dialog.querySelector("code")!.textContent = choice.path;
  const cancel = dialog.querySelector("button")!;
  const accept = dialog.querySelector<HTMLButtonElement>("button.ok")!;
  accept.textContent = choice.action;
  const close = () => {
    if (!dialog.open) return;
    dialog.close();
    dialog.remove();
    source()?.focus({ preventScroll: true });
  };
  const dismiss = () => { choice.cancel(); close(); };
  cancel.onclick = dismiss;
  accept.onclick = () => { close(); void choice.accept(); };
  dialog.addEventListener("cancel", event => { event.preventDefault(); dismiss(); });
  dialog.addEventListener("keydown", event => {
    if (event.key === "Escape") { event.stopPropagation(); event.preventDefault(); dismiss(); }
  });
  document.body.append(dialog);
  dialog.showModal();
  return dismiss;
}

type Viewer = Pick<LucidBridge, "chatFileLink" | "canRevealPath" | "revealPath">;
export function offerDocument(
  bridge: Viewer, ask: (choice: DocumentChoice) => () => void, link: Extract<ChatLink, { document: true }>,
  href: string, laneId: string | undefined, current: () => boolean, warn: (reason: string) => void,
): () => void {
  const native = bridge.canRevealPath();
  let settled = false;
  const accept = async () => {
    if (settled || !current()) return;
    settled = true;
    if (!native) {
      try { await navigator.clipboard.writeText(link.path); }
      catch { warn("Couldn’t copy the path. Reopen the link and select the path to copy it manually."); }
      return;
    }
    const checked = await bridge.chatFileLink(href, laneId, link.path).catch(() => null);
    if (!current()) return;
    if (!checked || !("document" in checked) || !checked.confirmed || checked.path !== link.path) {
      warn(checked && "error" in checked ? checked.error : "The file or chat has changed.");
      return;
    }
    if (!await bridge.revealPath(checked.path).catch(() => false) && current()) warn("No application could open that document.");
  };
  return ask({
    title: !native ? "Copy the document path?" : link.outside ? "Open a document outside this workspace?" : "Open in the default app?",
    path: link.path, action: native ? "Open once" : "Copy path", accept, cancel: () => { settled = true; },
  });
}
