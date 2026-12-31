// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import type { ChatLink } from "../chat_link.ts";
import type { LucidBridge } from "./bridge.ts";
import type { showToast } from "./ui.ts";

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

type Viewer = Pick<LucidBridge, "chatFileLink" | "canRevealPath" | "revealPath">;
export function offerDocument(
  bridge: Viewer, toast: typeof showToast, link: Extract<ChatLink, { document: true }>,
  href: string, laneId: string | undefined, current: () => boolean, warn: (reason: string) => void,
): (() => void) | undefined {
  if (!bridge.canRevealPath()) { warn("Open this document from the desktop app."); return; }
  let settled = false;
  const open = async () => {
    if (settled || !current()) return;
    settled = true;
    const checked = await bridge.chatFileLink(href, laneId, link.path).catch(() => null);
    if (!current()) return;
    if (!checked || !("document" in checked) || !checked.confirmed || checked.path !== link.path) {
      warn(checked && "error" in checked ? checked.error : "The file or chat has changed.");
      return;
    }
    if (!await bridge.revealPath(checked.path).catch(() => false) && current()) warn("No application could open that document.");
  };
  return toast({
    tone: "info", title: link.outside ? "Open a document outside this workspace?" : "Open in the default app?",
    desc: link.path, meta: "Only open files you trust. This does not give the agent access.",
    actions: [{ label: "Open once", run: open }, { label: "Cancel", run: () => { settled = true; } }],
  });
}
