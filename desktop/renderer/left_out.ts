// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/left_out.ts - program code for omp that LUCID does not use (P-GATE.2, ADR-0853): one note per set of
// files, and a section in the Skills view that lists them.

import type { LeftOut } from "../../harness/launcher/left_out.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { showToast } from "./ui.ts";

export interface LeftOutView { items: LeftOut[]; /** Set when the user was not told about these files yet. */ note: string | null }

const KIND: Record<LeftOut["kind"], string> = { extension: "Extension", hook: "Hook", tool: "Custom tool", command: "Program command", plugin: "omp plugin" };

/** The Skills view's section, "" when there is nothing to list. Each keeps one line, the name first; the tooltip has the whole path. */
export function leftOutSection(items: readonly LeftOut[]): string {
  if (items.length === 0) return "";
  const rows = items.map((x) => {
    const cut = x.path.search(/[\\/][^\\/]*$/) + 1;
    return `<div class="skdir-row leftout-row" data-tip="${esc(x.path)}"><span class="leftout-kind">${KIND[x.kind]}</span><b class="leftout-name">${esc(x.path.slice(cut))}</b><span class="leftout-path">${esc(x.path.slice(0, cut))}</span></div>`;
  }).join("");
  return `<section class="skdir-group" id="leftOut" tabindex="-1" aria-label="Not used in LUCID"><h3 class="skdir-group-hd">Not used in LUCID <span class="skdir-count">${items.length}</span></h3>
    <div class="skdir-note">LUCID runs only its own program code in the agent. These files work in omp itself. An omp plugin from npm stays out whole, with its skills, text commands and agents; so do skills in a folder that <code>extensions:</code> names. Your other skills and text commands work here too.</div>${rows}</section>`;
}

let shown = "";

/** Show the note for a set of files the user was not told about, once. It stays until the user answers it. */
export async function noteLeftOut(load: () => Promise<LeftOutView | null>, told: () => Promise<unknown>, openList: () => void): Promise<void> {
  const view = await load().catch(() => null);
  if (!view?.note || view.note === shown) return;
  shown = view.note;
  showToast({ tone: "warn", title: "Not used in LUCID", desc: view.note, actions: [{ label: "Show the list", kind: "ok", run: openList }, { label: "OK" }] });
  await told().catch(() => {});
}

/** Is a stream's error a session that did not start (harness/omp/protection_refusal.ts)? Any other one is not the end of the turn. */
export const isStartRefusal = (message: string): boolean => message.startsWith("LUCID did not start ");

/** The card in place of an answer when the session did not start. */
export function startRefusedCard(message: string): string {
  return `<div class="noresp-card" role="alert" data-start-refused><div class="noresp-h">${icon("shield", 14)}<span>The agent did not start</span></div><div class="noresp-b">${esc(message)}</div></div>`;
}
