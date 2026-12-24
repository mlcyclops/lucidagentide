// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/left_out.ts - what the chat shows when a session did not start (P-GATE.2, ADR-0853).

import { esc } from "./format.ts";
import { icon } from "./icons.ts";

/** The card in place of an answer when the session did not start. */
export function startRefusedCard(message: string): string {
  return `<div class="noresp-card" role="alert" data-start-refused><div class="noresp-h">${icon("shield", 14)}<span>The agent did not start</span></div><div class="noresp-b">${esc(message)}</div></div>`;
}
