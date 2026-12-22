// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// native/fixtures/lucid-ui/jobs/about/export_about.ts - the bundled release notes manifest and the golden
// cases for the Rust port of about.ts, whats_new.ts, release_notes.ts and update_card.ts. Run from the repo root:
//   bun native/fixtures/lucid-ui/jobs/about/export_about.ts (or: node --experimental-strip-types <same path>)
// Output: release_notes.json (RELEASE_NOTES as is, read by the Rust side at startup) and about.json, shaped
// {fn: [{args, output}]}. Markup builders are recorded as the text they carry, read back from their HTML.

import { writeFileSync } from "node:fs";
import { isNewerVersion } from "../../../../../desktop/renderer/plugin_catalog.ts";
import { latestNotes, notesSince, RELEASE_NOTES, type ReleaseNotes } from "../../../../../desktop/renderer/release_notes.ts";
import { shouldShowWhatsNew, whatsNewHtml, WHATS_NEW_HINT } from "../../../../../desktop/renderer/whats_new.ts";
import { updateCardHtml, type UpdateCardState } from "../../../../../desktop/renderer/update_card.ts";

const dir = new URL("./", import.meta.url).pathname;
type Case = { args: unknown[]; output: unknown };
const t: Record<string, Case[]> = {};
const add = (fn: string, args: unknown[], output: unknown) => (t[fn] ??= []).push(JSON.parse(JSON.stringify({ args, output })));

const VERS = ["1.2.0", "1.2.0-beta", "1.2.0-beta.2", "1.2.0-beta.10", "v1.2.0", "1.10.0", "1.9.9", "2.8.2-beta.4", "2.8.2-Beta.4", "2.8.2-rc.1", "junk", "", " 1.2.0 "];
for (const a of VERS) for (const b of VERS) add("is_newer_version", [a, b], isNewerVersion(a, b));

const versions = (ns: readonly ReleaseNotes[]) => ns.map((n) => n.version);
const shown = RELEASE_NOTES.filter((n) => !n.quiet).map((n) => n.version);
const all = RELEASE_NOTES.map((n) => n.version);
const currents = [...new Set([all[0]!, shown[0]!, shown[1]!, all[all.length - 1]!, "0.0.1", "99.0.0"])];
for (const c of currents) add("latest_notes", [c], versions(latestNotes(c)));
for (const c of currents) for (const s of [null, ...currents, shown[2] ?? null]) add("notes_since", [s, c], versions(notesSince(s, c)));

for (const seen of [null, shown[1]!, shown[0]!, all[0]!, "99.0.0"])
  for (const current of [shown[0]!, all[0]!])
    for (const firstRun of [false, true])
      for (const onboardingActive of [false, true])
        for (const noticeShownThisLaunch of [false, true]) {
          const i = { seen, current, firstRun, onboardingActive, noticeShownThisLaunch };
          add("should_show_whats_new", [i], shouldShowWhatsNew(i));
        }

// What's new: header line, group labels and cards (title, tag, link) in order.
const text = (html: string, re: RegExp) => [...html.matchAll(re)].map((m) => m[1]!);
for (const c of currents) for (const s of [null, shown[3] ?? null, "0.0.1"]) {
  const html = whatsNewHtml(notesSince(s, c));
  add("whats_new", [s, c], {
    sub: text(html, /<div class="about-ver wn-sub">([^<]*)<\/div>/g)[0] ?? "",
    groups: text(html, /<h2 class="wn-gh">([^<]*)<\/h2>/g),
    tags: text(html, /<span class="wn-tag">([^<]*)<\/span>/g),
    ids: text(html, /data-wn-id="([^"]*)"/g),
    links: text(html, /<a class="wn-more" href="([^"]*)"/g),
  });
}
add("whats_new_hint", [], WHATS_NEW_HINT);

const st = (over: Partial<UpdateCardState>): UpdateCardState => ({ phase: "download", version: "2.9.0", fraction: 0.42, eta: "about 2 min left", choices: [], ...over });
for (const s of [
  st({}), st({ fraction: -1, eta: null }), st({ fraction: 1.7 }), st({ fraction: 0.005 }), st({ fraction: 0.995 }),
  st({ phase: "verify", fraction: 0.5, eta: null, detail: "Checking the signature" }),
  st({ phase: "ready", fraction: 1, eta: null, detail: "Two lanes are running.", choices: [{ label: "Restart now" }, { label: "Install when lanes finish" }, { label: "Later" }], manual: true }),
  st({ version: "<b>&\"x\"", detail: "a < b & c" }),
]) {
  const html = updateCardHtml(s);
  add("update_card", [s], {
    title: text(html, /id="updTitle">([^<]*)</g)[0],
    on: text(html, /<li class="upd-phase on" data-phase="([^"]*)"/g),
    pct: Number(text(html, /aria-valuenow="(\d+)"/g)[0]),
    meta: text(html, /<div class="upd-meta">(.*?)<\/div>/g)[0],
    detail: text(html, /<p class="upd-detail" id="updDetail">([^<]*)<\/p>/g)[0] ?? null,
    choices: text(html, /data-choice="\d+" title="[^"]*">([^<]*)<\/button>/g),
    primary: text(html, /upd-choice ok" data-choice="(\d+)"/g),
  });
}

writeFileSync(`${dir}release_notes.json`, JSON.stringify(RELEASE_NOTES, null, 1) + "\n");
writeFileSync(`${dir}about.json`, JSON.stringify(t, null, 1) + "\n");
console.log("wrote", Object.entries(t).map(([k, v]) => `${k}:${v.length}`).join(" "));
