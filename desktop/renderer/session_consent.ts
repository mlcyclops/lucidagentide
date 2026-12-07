// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/session_consent.ts - P-SESSXFER.1 (ADR-0682), shared by the sidebar and global search
// (P-SEARCH.1, ADR-0746): an imported session came from a file, and opening it hands its turns to the model as
// context, so the user says yes first (the import already scanned it, fail-closed). Every way into a session
// goes through here.

import type { ToastOpts } from "./ui.ts";

export function openSessionWithConsent(s: { id: string; imported?: true }, open: (id: string) => void, toast: (o: ToastOpts) => unknown): void {
  if (!s.imported) { open(s.id); return; }
  toast({
    tone: "warn",
    title: "Open an imported session?",
    desc: "It came from a history file, so its content is untrusted. It passed the scanner, but opening it gives its turns to the model as context.",
    actions: [{ label: "Cancel" }, { label: "Open", run: () => open(s.id) }],
    timeout: 0,
  });
}
