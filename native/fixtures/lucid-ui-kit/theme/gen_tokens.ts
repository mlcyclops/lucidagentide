// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generates native/crates/lucid-ui-kit/src/theme/tokens.rs from desktop/renderer/styles.css
// (every `@palette` block plus the shared `@derived` and `@shape` :root blocks) and the
// THEMES registry in desktop/renderer/theme.ts. Also writes theme_ts.json, the golden
// outputs of theme.ts's pure functions.
//
// Run from anywhere: bun native/fixtures/lucid-ui-kit/theme/gen_tokens.ts

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import {
  THEMES,
  DEFAULT_THEME_ID,
  SYSTEM_THEME_ID,
  resolveTheme,
  themeAttr,
  monacoThemeFor,
  themeGroups,
} from "../../../../desktop/renderer/theme.ts";

const root = join(import.meta.dir, "../../../..");
const css = readFileSync(join(root, "desktop/renderer/styles.css"), "utf8");
const out = join(root, "native/crates/lucid-ui-kit/src/theme/tokens.rs");

type Decl = [string, string];

// Mirrors the Rust parser in src/theme/css.rs: strip comments, split on `;`, keep `--name:value`.
function decls(body: string): { tokens: Decl[]; scheme: string | null } {
  const tokens: Decl[] = [];
  let scheme: string | null = null;
  for (const raw of body.replace(/\/\*[\s\S]*?\*\//g, "").split(";")) {
    const d = raw.trim();
    const i = d.indexOf(":");
    if (i < 0) continue;
    const name = d.slice(0, i).trim();
    const value = d.slice(i + 1).trim();
    if (name.startsWith("--")) tokens.push([name.slice(2), value]);
    else if (name === "color-scheme") scheme = value;
  }
  return { tokens, scheme };
}

const palettes: { id: string; dark: boolean; tokens: Decl[] }[] = [];
for (const m of css.matchAll(/\/\* @palette (\S+) \*\/\s*([^{]+)\{([^}]*)\}/g)) {
  const [, id, selector, body] = m;
  if (!selector.includes(`[data-theme="${id}"]`)) throw new Error(`@palette ${id}: selector ${selector}`);
  const { tokens, scheme } = decls(body);
  if (scheme !== "dark" && scheme !== "light") throw new Error(`@palette ${id}: color-scheme ${scheme}`);
  palettes.push({ id, dark: scheme === "dark", tokens });
}

const shared: Record<string, Decl[]> = {};
for (const m of css.matchAll(/\/\* @(derived|shape)\b[\s\S]*?\*\/\s*:root\s*\{([^}]*)\}/g)) {
  shared[m[1]] = decls(m[2]).tokens;
}
if (!shared.derived || !shared.shape) throw new Error("missing @derived or @shape block");

// The component rules the kit draws from (src/look.rs, src/type_scale.rs). A selector must appear in styles.css
// exactly as written here; its declarations are copied verbatim, in file order.
const RULE_SELECTORS = `
body | .btn-mini | .btn-mini:hover | .btn-mini.ok:hover | .btn-mini.danger | .btn-mini.danger:hover
.btn-mini.warn | .btn-mini.warn:hover | .btn-mini.armed | .btn-mini.btn-icon
.perm-btn | .perm-btn:hover | .perm-btn.ok | .perm-btn.ok:hover | .perm-btn.no:hover
.coach-btn | .coach-btn:hover | .btn-link
.share-hosted-cta | .share-hosted-cta:hover | .share-hosted-cta:active | .share-hosted-cta:focus-visible
.send-btn | .send-btn:hover | .send-btn:active | .send-btn:disabled | .send-btn.stop | .send-btn.stop:hover
.fb-x | .fb-x:hover | .side-new | .side-new:hover | .side-new:active | .side-new:focus-visible
.win-ctrls button | .win-ctrls button:hover | .win-ctrls button:active | .win-ctrls button.close:hover
.rail-btn | .rail-btn:hover | .rail-btn:active | .rail-btn:focus-visible | .rail-btn.active | .rail-btn.active:hover
.rail-btn.active::before | .rail-btn .badge | .rail-btn .badge.med
.titlebar .tb-chip | .titlebar .tb-chip:hover | .model-badge | .titlebar .model-badge | .titlebar .model-badge:hover
.titlebar .model-badge:active | .model-badge .dot | .titlebar .model-badge .dot
.chip | .chip::before | .chip .n | .chip .l | .chip.q .n | .chip.a .n | .chip.f .n | .chip.g .n | .chip.alert | .kv
.pill | .pill.quarantined | .pill.suspicious | .pill.trusted | .pill.untrusted | .pill.low
.abadge | .abadge.ok | .abadge.set | .abadge.none | .abadge.warn | .abadge.danger | .abadge.acct | .acc-head .count
.seg | .seg button | .seg button:hover | .seg button.on | .seg button.on.acc
.insp-tabs | .insp-tab | .insp-tab:hover | .insp-tab:active | .insp-tab.active | .insp-tab.active.sec
.insp-tab.active.mem | .insp-tab.active::after
.prov-key | .prov-key:hover | .prov-key:focus | .prov-key::placeholder
.cfg-search | .cfg-search input | .cfg-search .ic
.ctool | .ctool:hover | .ctool:active | .ctool.on | .ctool-icon
.tb-search | .tb-search:hover | .tb-search kbd | .composer | .composer:focus-within | .composer textarea
.sess | .sess:hover | .sess.active | .sess.active::before | .sess .t | .sess .m
.cfg-opt | .cfg-opt:hover | .cfg-opt.on | .cfg-opt .id | .fb-item | .fb-item:hover
.pal-item | .pal-item .t | .pal-item .hint | .pal-item.sel | .pal-item.sel::before | .pal-input | .pal-input input | .pal-foot
.prov | .prov:hover | .prov:focus-within | .prov-name | .acc | .acc.open | .acc-head | .acc-head:hover | .acc-head .ttl
.set-coll | .set-coll.open | .set-lbl | .set-sub | .set-note | .set-note.ok | .set-note.warn | .empty | .jobs-card
.toast-card | .toast-art | .toast-prog | .toast .h | .toast .h button | .toast .h button:hover | .toast .d | .toast .meta
#tip | #tip.show | #tip .tt | #tip .d | .ctx-menu | .ctx-it | .ctx-it:hover | .ctx-it:disabled | .ctx-it .kbd
.popover | .popover.show | .cfg-lbl | .share-dock | .share-dock.dragging | .share-dock-head | .set-scrim | #scrim | #scrim.show | .palette | .palette.show
.modal-ov | .modal | .modal-icon | .modal-title | .modal-desc | .modal-err | .modal-actions | .modal-actions .btn-mini
#settings | #settings[data-layout="window"] | #settings[data-layout="panel"] | .set-head | .set-title
.titlebar | .rail | .sidebar | .side-head | .statusbar | .brand
.tchip | .tchip:hover | .tchip.fail | .subagent | .subagent-head | .subagent-head:hover | .sa-run | .sa-run-head | .sa-run-head:hover
.perm | .perm-egress | .perm-egress-target | .perm-copy | .perm-copy:hover | .perm-egress .perm-btn
.perm-egress .eg-allow:hover | .perm-egress .eg-danger | .perm-egress .eg-danger:hover | .perm-egress .eg-block | .perm-egress .eg-block:hover
.perm-radar | .perm-radar:hover | .evt | .evt.block | .evt.block:hover | .toolfail .tf-head | .toolfail .tf-head:hover
.report-cta | .report-cta:hover | .report-cta:active | .q-pill | .q-pill .q-push | .q-pill .q-push:hover
.checkin-card | .hud-dead | .noresp-card
.msg .text pre | .msg .text code | .code-copy-btn | .code-copy-btn:hover | .code-ide-btn | .code-ide-btn:hover
.set-coll-h | #settings .set-coll-h | .set-coll-h:hover | .set-coll-h:active
.set-coll[data-sec="personal"] | .set-coll[data-sec="personal"].open
.set-search | .set-search:focus-within | .set-nav-it | .set-nav-it:hover | .set-nav-it:focus-visible | .set-nav-it.on
.set-tile | .set-tile:hover | .set-tile:focus-visible | .set-tile-b | .set-tile-b.t-ok | .set-tile-b.t-warn | .set-tile-b.t-info | .set-tile-b.t-wait
.set-toggle | .set-toggle:hover | .set-skel | .prov-acc | .prov-acc:hover | .role-seg | .role-seg:hover | .role-seg.on
.role-seg-hero | .role-seg-hero:hover | .role-seg-hero.on | .psc-kg-hero | .psc-kg-hero:hover | .ws-current | .ws-recent-item | .ws-recent-item:hover
.mcpq-chip | .mcpq-chip:hover | .mcpq-chip.on | .mcpq-tile | .lp-preset-chip | .lp-preset-chip:hover
.lp-row-wrap | .lp-add | .lp-pill | .lp-pill.ok | .lp-pill.warn | .ds-chip | .ds-chip:hover | .ds-chip:focus-visible | .ds-chip.on
.ds-pbtn | .ds-pbtn:hover | .ds-pbtn.on | .aq | .wl-auth | .bg-thumb | .bg-thumb.empty
.theme-opt | .theme-opt:hover | .theme-opt:focus-visible | .theme-opt.on
.season-dd | .season-dd.open | .season-trigger | .season-trigger:hover | .season-opt | .season-opt:hover | .season-opt.on | .season-kind
.seg.pscope-seg | .seg-btn.pscope | .seg-btn.pscope:hover | .seg-btn.pscope.on | .pscope-note | .pscope-note.ok | .pscope-note.warn | .pscope-note.danger
.psc
.share-dock-btn | .share-dock-btn:hover | .share-dock-title | .fleet-headroom | .fleet-hr-lanes | .fleet-hr-hot | .fleet-hr-hot.over
.fleet-card | .fleet-card.promoted | .fleet-card.lane-working | .fleet-card.lane-awaiting-input | .fleet-card.lane-needs-approval | .fleet-card.lane-done
.fleet-card.lane-error | .fleet-card.lane-stopped | .fleet-card.lane-likely-stuck | .fleet-card-head | .fleet-card.lane-needs-approval .fleet-card-head
.fleet-lane-name | .fleet-card-head .fleet-lane-name | .fleet-model | .fleet-card-head .fleet-model | .fleet-model:focus
.fleet-card-btn | .fleet-card-btn:hover | .fleet-card-head .fleet-card-btn | .fleet-card-head .fleet-card-btn:hover | .fleet-send
.fleet-grp-chip | .fleet-grp-chip:hover | .fleet-card-head .fleet-grp-chip | .fleet-grp-chip.named | .fleet-grp-btn | .fleet-grp-btn:hover | .fleet-group-head
.fleet-usage | .fleet-usage[data-tone="warn"] | .fleet-usage[data-tone="danger"] | .fleet-quiet | .fleet-health
.fleet-health[data-health-action="quiet"] | .fleet-health[data-health-action="probe"] | .fleet-health[data-health-action="recover"]
.fleet-approve | .fleet-recover | .fleet-card.lane-error .fleet-recover | .fleet-tchip | .fleet-tchip:hover | .fleet-tchip.fail | .fleet-tinline
.fleet-jump | .fleet-jump:hover | .fleet-turn-copy | .fleet-turn-copy:hover | .fleet-think | .fleet-attach | .fleet-queue | .fleet-q-btn | .fleet-q-btn:hover
.fleet-compose | .fleet-input | .fleet-input:focus | .fleet-checkin | .lane-progress | .lane-alive | .lane-alive[data-state="working"] | .lane-alive[data-state="waiting"]
.lane-alive[data-state="flat"] | .lane-alive[data-state="stuck"] | .fleet-spawn-in | .fleet-spawn-in:focus | .fleet-spawn-err | .fleet-spawn-more | .fleet-next
.goal-modal | .goal-auto | .goal-auto.on | .ga-run | .ga-run:hover | .ga-del:hover
.ab-add | .ab-add:hover | .ab-btn | .ab-btn:hover | .ab-btn.active | .ab-btn.ok | .ab-btn.ok:hover | .ab-del | .ab-del:hover
.ab-in | .ab-in:focus | .ab-runrow | .ab-runrow:hover | .ab-cred-row | .ab-run-approval | .ab-run-out | .agr-field input
.jobs-card | .set-close | .set-close:hover | .job-row | .job-form
.dnr-panel | .dnr-icon-btn | .dnr-icon-btn:hover | .dnr-file | .dnr-st | .dnr-hunk | .dnr-box | .dnr-input | .dnr-input:focus | .dnr-note | .dnr-commit | .dnr-send | .gitai-msg | .gitai-msg:focus | .gitai-out
.fleet-boards | .fleet-boards-handle | .fleet-boards-handle:hover | .fleet-board-tab | .fleet-board-tab:hover | .fleet-board-tab.on
.fleet-board-more | .fleet-board-more:hover | .fleet-board-add | .fleet-board-add:hover:not(:disabled) | .fleet-board-rename
#fleetDockPill | .share-dock-pill | .share-dock-pill:hover | .share-dock-pill.live | #fleetDockPill.attn
`.split(/[|\n]/).map((x) => x.trim()).filter(Boolean);

// Mirrors `rules` in src/theme/css.rs: top-level rules only (at-rules are skipped whole).
function topRules(src: string): { selectors: string[]; decls: Decl[] }[] {
  const t = src.replace(/\/\*[\s\S]*?\*\//g, "");
  const out: { selectors: string[]; decls: Decl[] }[] = [];
  let i = 0;
  for (let open = t.indexOf("{", i); open >= 0; open = t.indexOf("{", i)) {
    const head = t.slice(i, open).trim();
    let end = open + 1;
    for (let depth = 1; end < t.length && depth > 0; end++) depth += t[end] === "{" ? 1 : t[end] === "}" ? -1 : 0;
    if (!head.startsWith("@")) {
      const decls = t.slice(open + 1, end - 1).split(";").flatMap((d): Decl[] => {
        const at = d.indexOf(":");
        return at < 0 ? [] : [[d.slice(0, at).trim(), d.slice(at + 1).trim().replace(/\s+/g, " ")]];
      });
      out.push({ selectors: head.split(",").map((x) => x.trim()), decls });
    }
    i = end;
  }
  return out;
}
const top = topRules(css);
const rules = RULE_SELECTORS.map((sel): [string, Decl[]] => {
  const ds = top.filter((r) => r.selectors.includes(sel)).flatMap((r) => r.decls);
  if (ds.length === 0) throw new Error(`no rule for ${sel}`);
  return [sel, ds];
});

const s = (v: string) => JSON.stringify(v);
const pairs = (ts: Decl[], indent: string) => ts.map(([k, v]) => `${indent}(${s(k)}, ${s(v)}),\n`).join("");

let rs = `// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// @generated by native/fixtures/lucid-ui-kit/theme/gen_tokens.ts from desktop/renderer/styles.css
// and desktop/renderer/theme.ts. Do not edit by hand; rerun the script.

//! Generated palette, shared-token and theme-registry tables.

use super::{Palette, Scheme, ThemeDef};

/// Every \`@palette\` block in styles.css, in file order (${palettes.length} palettes).
pub(crate) static PALETTES: &[Palette] = &[
`;
for (const p of palettes) {
  rs += `    Palette {\n        id: ${s(p.id)},\n        dark: ${p.dark},\n        tokens: &[\n${pairs(p.tokens, "            ")}        ],\n    },\n`;
}
rs += `];

/// The \`@derived\` :root block: recipes built from each palette's triplets.
pub(crate) static DERIVED: &[(&str, &str)] = &[
${pairs(shared.derived, "    ")}];

/// The \`@shape\` :root block: theme-invariant geometry, motion and type.
pub(crate) static SHAPE: &[(&str, &str)] = &[
${pairs(shared.shape, "    ")}];

/// The component rules the kit draws from: selector and its declarations, verbatim, in file order.
pub(crate) static RULES: &[(&str, &[(&str, &str)])] = &[
${rules.map(([sel, ds]) => `    (${s(sel)}, &[\n${pairs(ds, "        ")}    ]),\n`).join("")}];

/// The theme.ts \`THEMES\` registry, in its curated order.
pub static THEMES: &[ThemeDef] = &[
`;
for (const t of THEMES) {
  rs += `    ThemeDef {\n        id: ${s(t.id)},\n        label: ${s(t.label)},\n        scheme: Scheme::${t.scheme === "dark" ? "Dark" : "Light"},\n        blurb: ${s(t.blurb)},\n        swatch: [${t.swatch.map(s).join(", ")}],\n        special: ${t.special === true},\n    },\n`;
}
rs += "];\n";
writeFileSync(out, rs);
const fmt = spawnSync("rustfmt", ["--edition", "2024", out], {
  stdio: "inherit",
  env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
});
if (fmt.status !== 0) throw new Error("rustfmt failed");

// Golden outputs of theme.ts's pure functions.
const probes = [...THEMES.map((t) => t.id), SYSTEM_THEME_ID, "", "retired-theme", "LUCID-DARK", null];
const golden = {
  default_theme_id: DEFAULT_THEME_ID,
  system_theme_id: SYSTEM_THEME_ID,
  themes: THEMES.map((t) => ({ id: t.id, scheme: t.scheme, special: t.special === true, swatch: t.swatch })),
  resolve: probes.flatMap((id) =>
    [false, true].map((prefersLight) => ({ id, prefers_light: prefersLight, out: resolveTheme(id, prefersLight).id })),
  ),
  theme_attr: probes.filter((p) => p !== null).map((id) => ({ id, out: themeAttr(id as string) })),
  monaco: probes.filter((p) => p !== null).map((id) => ({ id, out: monacoThemeFor(id as string) })),
  groups: themeGroups().map((g) => ({ scheme: g.scheme, ids: g.themes.map((t) => t.id) })),
};
writeFileSync(join(import.meta.dir, "theme_ts.json"), JSON.stringify(golden, null, 2) + "\n");
console.log(`wrote ${palettes.length} palettes, ${THEMES.length} themes`);
