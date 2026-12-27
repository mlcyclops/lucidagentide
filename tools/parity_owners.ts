// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port ownership check for docs/parity (ADR-R001 amendment 3: the engine moves to Rust too). Every desktop/ source
// module and every harness/ source file has exactly one owner, so none can be left out of the move. A desktop module:
// a modules.md crate row, a plan.md unit, "Not ported", or the generated "Moves last" list. A harness file: a crate
// row or the "Moves last" list, and failing both the crate its folder is given under "Harness folders". Crate rows
// only import modules that are in a crate or move last; the UI list holds only modules that import electron or use
// the DOM in code (comments and strings do not count). The "Moves last" list is kept true by
// tools/parity_engine_boundary.ts --check; there is no rule of its own here.
// Run: bun tools/parity_owners.ts (exit 1 and one line per problem).

import { readFileSync, readdirSync } from "node:fs";
import { join, posix, relative } from "node:path";
import { harnessSources } from "./parity_engine_boundary.ts";

/** Files the plan deliberately splits across units by area of the file. */
const SPLIT = new Set(["main", "renderer/app"]);
/** Renderer files with UI markup and pure logic in one: a crate ports the logic it calls, a UI unit owns the file. */
const MIXED = new Set(["renderer/local_presets"]);
const SKIP_DIRS = new Set(["node_modules", "release", "dist", "scripts", "build", ".mascot-qa"]);

/** Blank out comments, string and template literals so prose never reads as code. */
export function stripCode(src: string): string {
  let out = "";
  for (let i = 0; i < src.length; ) {
    const c = src[i], n = src[i + 1];
    if (c === "/" && n === "/") { while (i < src.length && src[i] !== "\n") i++; continue; }
    if (c === "/" && n === "*") { const e = src.indexOf("*/", i + 2); i = e < 0 ? src.length : e + 2; out += " "; continue; }
    if (c === '"' || c === "'" || c === "`") {
      i++;
      while (i < src.length && src[i] !== c) { if (src[i] === "\\") i++; i++; }
      i++; out += '""'; continue;
    }
    // A slash where an operand is expected opens a regex literal (its quotes are not strings).
    if (c === "/" && /(?:^|[(,=:[!&|?{};+\-*%<>~^]|\breturn)\s*$/.test(out.slice(-12))) {
      let cls = false;
      for (i++; i < src.length && (src[i] !== "/" || cls) && src[i] !== "\n"; i++) {
        if (src[i] === "\\") i++;
        else if (src[i] === "[") cls = true;
        else if (src[i] === "]") cls = false;
      }
      i++; out += "/x/"; continue;
    }
    out += c; i++;
  }
  return out;
}

/** UI = imports electron, or touches the DOM/Electron window objects in code. */
export function isUi(src: string): boolean {
  if (/(?:from\s*|require\(\s*|import\(\s*)["']electron["']/.test(src)) return true;
  return /\b(?:document|window)\s*\.\s*\w|\b(?:BrowserWindow|ipcMain)\b/.test(stripCode(src));
}

/** Local imports of `file` inside desktop/ (paths relative to it, no .ts, always with "/"). */
export function imports(src: string, file: string): string[] {
  const local: string[] = [];
  for (const m of src.matchAll(/(?:from\s*|\bimport\s*\(?\s*|require\(\s*)["'](\.[^"']*)["']/g)) {
    const p = posix.join(posix.dirname(file), m[1]!).replace(/\.(?:ts|js)$/, "");
    if (!p.startsWith("..")) local.push(p);
  }
  return local;
}

export interface Docs { crate: Map<string, string>; ui: Set<string>; last: Set<string>; folders: Map<string, string>; units: Map<string, string[]>; notPorted: string[] }

function section(md: string, heading: RegExp): string {
  const m = heading.exec(md);
  if (!m) return "";
  const rest = md.slice(m.index + m[0].length);
  const end = rest.search(/\n## /);
  return end < 0 ? rest : rest.slice(0, end);
}
const ticks = (s: string) => [...s.matchAll(/`([^`]+)`/g)].map((m) => m[1]!);
const mod = (t: string) => t.replace(/\.ts$/, "");

export function parseDocs(modulesMd: string, planMd: string): Docs {
  const crate = new Map<string, string>();
  let cur = "";
  for (const line of section(modulesMd, /^## Module table$/m).split("\n")) {
    const h = /^### (lucid-[\w-]+)/.exec(line);
    if (h) cur = h[1]!;
    const r = /^\| `([^`]+\.ts)` \|/.exec(line);
    if (r && cur) crate.set(mod(r[1]!), cur);
  }
  // The first code span of each "- `x.ts`: reason" item names the module.
  const items = (h: RegExp) => new Set([...section(modulesMd, h).matchAll(/^- `([^`]+)\.ts`/gm)].map((m) => m[1]!));
  const ui = items(/^## UI modules.*$/m);
  // The generated table of parity_engine_boundary.ts: "| `x.ts` | reason |".
  const last = new Set([...section(modulesMd, /^## Moves last.*$/m).matchAll(/^\| `([^`]+)\.ts` \|/gm)].map((m) => m[1]!));
  // "| `harness/x/` | lucid-y |", or one file in the first cell.
  const folders = new Map([...section(modulesMd, /^## Harness folders$/m).matchAll(/^\| `(harness\/[^`]+)` \| `?(lucid-[\w-]+)`? \|/gm)].map((m) => [mod(m[1]!), m[2]!]));

  const units = new Map<string, string[]>();
  let inAreas = false;
  for (const line of planMd.split("\n")) {
    if (/^#/.test(line)) inAreas = /^### Wave U2/.test(line);
    const cells = line.split("|").slice(1, -1).map((c) => c.trim());
    if (cells.length < 3 || /^-+$/.test(cells[0]!) || /^(Unit|Area module)$/.test(cells[0]!)) continue;
    // Remove Electron deletes, a spike only measures: neither owns source.
    if (cells[0] === "Remove Electron" || cells[0]!.startsWith("Spike") || !/`/.test(cells[1]!)) continue;
    const all = ticks(cells[1]!);
    const renderer = inAreas || all.some((t) => t.startsWith("renderer/"));
    const toks = all.filter((t) => !t.includes(":") && !/\.(?:css|json|yml)$/.test(t) && !t.includes(" "));
    const pats = toks.map((t) => {
      t = t.replace(/^desktop\//, "");
      return renderer && !t.startsWith("renderer/") ? `renderer/${t}` : t;
    });
    // "(not `x`)" carves x out of the row's globs.
    const not = new Set([...cells[1]!.matchAll(/\(not `([^`]+)`\)/g)].map((m) => (renderer ? `renderer/${m[1]}` : m[1]!)));
    if (pats.length) units.set(`plan: ${cells[0]!.replace(/`/g, "")}`, pats.map((p) => (not.has(p) ? `!${p}` : p)));
  }
  const notPorted = ticks(section(planMd, /^## Not ported$/m)).map((t) => t.replace(/^desktop\//, ""));
  return { crate, ui, last, folders, units, notPorted };
}

/** Does plan token `pat` (prefix glob, `x_*`, `x*`, `x.ts`, `dir/`, bare `x`) cover module `m`? */
export function covers(pat: string, m: string): boolean {
  if (pat.startsWith("!")) return false;
  if (pat.endsWith("/")) return m.startsWith(pat);
  if (pat.endsWith(".ts")) pat = pat.slice(0, -3);
  if (pat.endsWith("*")) return m.startsWith(pat.slice(0, -1));
  return m === pat;
}

export function check(docs: Docs, sources: Map<string, string>): string[] {
  const out: string[] = [];
  const crates = new Set(docs.crate.values());
  const used = new Set<string>();
  for (const [m, src] of sources) {
    const owners: string[] = [];
    const c = docs.crate.get(m);
    if (c) owners.push(c);
    const harness = m.startsWith("harness/");
    if (docs.last.has(m)) owners.push("moves last");
    else if (docs.notPorted.some((p) => covers(p, m))) owners.push("not ported");
    // The longest folder that covers a harness file; a folder row is in use even when a file of it is owned above.
    const folder = harness ? [...docs.folders.keys()].filter((f) => covers(f, m)).sort((a, b) => b.length - a.length)[0] : undefined;
    if (folder !== undefined && owners.length === 0) { owners.push(docs.folders.get(folder)!); used.add(folder); }
    // plan.md: a renderer/ file with a crate row belongs to that crate; the area globs skip it.
    if (!harness && !(c && m.startsWith("renderer/")))
      for (const [u, pats] of docs.units)
        if (pats.some((p) => covers(p, m)) && !pats.some((p) => p.startsWith("!") && covers(p.slice(1), m))) owners.push(u);
    if (owners.length === 0) out.push(`${m}.ts: no owner`);
    else if (owners.length > 1 && !(SPLIT.has(m) && owners.every((o) => o.startsWith("plan: "))))
      out.push(`${m}.ts: ${owners.length} owners (${owners.join("; ")})`);
    if (harness || (m.startsWith("renderer/") && !c)) continue;
    const ui = isUi(src);
    if (docs.ui.has(m) && !ui) out.push(`${m}.ts: listed as UI but imports no electron and uses no DOM`);
    if (c && ui) out.push(`${m}.ts: crate row in ${c} but is UI`);
    if (!c) continue;
    for (const d of imports(src, m)) if (sources.has(d) && !docs.crate.has(d) && !docs.last.has(d) && !MIXED.has(d)) out.push(`${m}.ts: crate row in ${c} imports ${d}.ts, which is in no crate`);
  }
  for (const [folder, crate] of docs.folders) {
    const name = folder.endsWith("/") ? folder : `${folder}.ts`;
    if (!crates.has(crate)) out.push(`${name}: unknown crate ${crate}`);
    else if (!used.has(folder)) out.push(`${name}: covers no file`);
  }
  return out;
}

/** desktop/ modules keyed relative to desktop/, harness/ sources keyed `harness/...`, both without `.ts`. */
export function loadSources(root: string): Map<string, string> {
  const out = new Map<string, string>();
  const desktop = join(root, "desktop");
  const walk = (dir: string) => {
    for (const d of readdirSync(dir, { withFileTypes: true })) {
      const e = d.name;
      const p = join(dir, e);
      if (d.isDirectory()) { if (!SKIP_DIRS.has(e) && !e.startsWith(".")) walk(p); continue; }
      if (d.isFile() && e.endsWith(".ts") && !/\.(?:test|d)\.ts$/.test(e)) out.set(mod(relative(desktop, p).replaceAll("\\", "/")), readFileSync(p, "utf8"));
    }
  };
  walk(desktop);
  for (const f of harnessSources(root)) out.set(mod(f), readFileSync(join(root, f), "utf8"));
  return out;
}

if (import.meta.main) {
  const root = join(import.meta.dir, "..");
  const docs = parseDocs(readFileSync(join(root, "docs/parity/modules.md"), "utf8"), readFileSync(join(root, "docs/parity/plan.md"), "utf8"));
  const problems = check(docs, loadSources(root));
  for (const p of problems) console.log(p);
  console.log(problems.length ? `${problems.length} problems` : "parity owners ok");
  process.exit(problems.length ? 1 : 0);
}
