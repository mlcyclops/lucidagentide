// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Read-only helpers behind `cli.mjs inspect`: reduce a page's accessible tree to what a small model needs to fix a
// failing entry, and rank the names nearest to a target that could not be found. Pure (no page, no process): the backend
// hands them a flat list of { role, name, visible, inViewport } nodes, these shape and rank it.

// The roles worth showing: interactive controls plus the landmarks and headings that orient them. A node of any other
// role (generic, text, image without a label) is noise for this purpose and is dropped.
export const INSPECT_ROLES = new Set([
  "button", "link", "textbox", "searchbox", "checkbox", "switch", "radio", "combobox", "listbox", "option",
  "tab", "tablist", "menu", "menuitem", "menuitemcheckbox", "menuitemradio", "slider", "spinbutton", "treeitem",
  "dialog", "alertdialog", "heading", "navigation", "main", "banner", "complementary", "contentinfo", "region", "search", "form",
]);

/** Levenshtein edit distance between two strings (insert, delete, substitute all cost 1). */
export function editDistance(a, b) {
  const m = a.length, n = b.length;
  if (m === 0) return n;
  if (n === 0) return m;
  let prev = Array.from({ length: n + 1 }, (_, j) => j);
  let cur = new Array(n + 1);
  for (let i = 1; i <= m; i++) {
    cur[0] = i;
    for (let j = 1; j <= n; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost);
    }
    [prev, cur] = [cur, prev];
  }
  return prev[n];
}

/** The tree reduced to inspectable roles with a named node, capped at `cap` nodes (about 400). Shape is fixed:
 *  { role, name, visible, inViewport }. */
export function reduceTree(nodes, { cap = 400 } = {}) {
  const out = [];
  for (const n of nodes) {
    if (!INSPECT_ROLES.has(n.role) || typeof n.name !== "string" || n.name === "") continue;
    out.push({ role: n.role, name: n.name, visible: !!n.visible, inViewport: !!n.inViewport });
    if (out.length >= cap) break;
  }
  return out;
}

/** The `k` names nearest to target.name among nodes of the same role, by edit distance (case-insensitive), nearest
 *  first and ties by name. Duplicated names collapse to their best distance, so the list is k distinct suggestions. */
export function nearestNames(nodes, target, { k = 10 } = {}) {
  const want = String(target.name ?? "").toLowerCase();
  const best = new Map(); // name -> smallest distance
  for (const n of nodes) {
    if (n.role !== target.role || typeof n.name !== "string" || n.name === "") continue;
    const d = editDistance(n.name.toLowerCase(), want);
    if (!best.has(n.name) || d < best.get(n.name)) best.set(n.name, d);
  }
  return [...best.entries()]
    .map(([name, distance]) => ({ name, distance }))
    .sort((a, b) => a.distance - b.distance || (a.name < b.name ? -1 : 1))
    .slice(0, k);
}
