// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/parity_inventory_check.ts: validates docs/parity/inventory.md, the Electron to Rust parity inventory,
// against the row format docs/parity/README.md fixes. Every area section must keep the table shape, unique
// ascending ids, the four status words, the OS values, and file references that exist at this commit, and no
// totals line may be stored (every two changes would conflict on it). The gate itself (counts per status and OS) is `cargo xtask parity`.
// Usage: bun tools/parity_inventory_check.ts [file] [repo root]
import { readFileSync, existsSync } from "node:fs";
import { join } from "node:path";

export const HEADER = "| ID | Function | Electron location | Rust equivalent | Status | Windows | macOS | Linux |";
const STATUS = /^(parity|missing|retired|partial|deferred|kept)\b/;
const OS = new Set(["yes", "no", "n/a", "untested"]);
type Counts = { parity: number; partial: number; missing: number; retired: number; deferred: number; kept: number };

// A HARNESS section is one folder of harness/ ("## HARNESS security (N rows)"): its rows cite harness/, and its ids
// number on from the previous folder, so `ids` is shared by every section of one area.
type Ids = { seen: Set<string>; last: number };
const SECTION = /^## ([A-Z]+)(?: ([a-z]+))?/;

function checkArea(text: string, root: string, counts: Counts, ids: Ids): { errors: string[]; rows: number } {
  const errors: string[] = [];
  const lines = text.split("\n");
  const m = /^## ([A-Z]+)(?: [a-z]+)? \((\d+) rows\)$/.exec(lines[0] ?? "");
  if (!m) return { errors: [`heading must be "## <AREA> (<N> rows)"`], rows: 0 };
  const hi = lines.indexOf(HEADER);
  const area = m[1] ?? "";
  const tree = area === "HARNESS" ? "harness" : "desktop";
  if (hi < 0) return { errors: ["header row missing or altered"], rows: 0 };
  const lineCount = new Map<string, number>();
  let rows = 0;
  for (let i = hi + 2; i < lines.length; i++) {
    const l = lines[i] ?? "";
    if (!l.startsWith("|")) { if (l.trim()) errors.push(`text after the table: ${l.slice(0, 40)}`); continue; }
    rows++;
    const cells = l.replace(/\\\|/g, "\u0000").split("|").slice(1, -1).map((c) => c.trim());
    const at = cells[0] ?? "";
    if (cells.length !== 8) { errors.push(`${at}: ${cells.length} cells, want 8 (escape a literal pipe as \\|)`); continue; }
    const [id, fn, loc, rust, status, ...os] = cells as [string, string, string, string, string, ...string[]];
    const im = new RegExp(`^${area}-(\\d{3,4})$`).exec(id);
    if (!im) errors.push(`${at}: bad id`);
    else { if (ids.seen.has(id)) errors.push(`${at}: duplicate id`); if (+(im[1] ?? 0) <= ids.last) errors.push(`${at}: ids must ascend`); ids.last = +(im[1] ?? 0); ids.seen.add(id); }
    if (fn.length < 8) errors.push(`${at}: function too short`);
    const s = STATUS.exec(status)?.[1] as keyof Counts | undefined;
    if (!s) errors.push(`${at}: status "${status}"`); else counts[s]++;
    if (s === "partial" && !/^partial: \S/.test(status)) errors.push(`${at}: partial must say what is missing`);
    if ((s === "deferred" || s === "kept") && !new RegExp(`^${s} \\([^)]*ADR-R\\d[^)]*\\)$`, "i").test(status)) errors.push(`${at}: ${s} needs a numbered ADR-R reference`);
    if (s === "missing" ? rust !== "" : s && s !== "retired" && s !== "deferred" && s !== "kept" && rust === "") errors.push(`${at}: Rust equivalent is empty for missing rows and filled for parity and partial rows`);
    for (const o of os) if (!OS.has(o)) errors.push(`${at}: OS value "${o}"`);
    if ((s === "missing" || s === "kept") && os.some((o) => o === "yes")) errors.push(`${at}: a ${s} row cannot be yes on an OS`);
    const refs = [...(loc + " " + rust).matchAll(/`((?:desktop|native|harness|tools)\/[^`:]+)(?::(\d+)(?:-(\d+))?)?`/g)];
    if (!refs.some((r) => (r[1] ?? "").startsWith(`${tree}/`) && r[2])) errors.push(`${at}: location needs a \`${tree}/<file>:<line>\` reference`);
    for (const r of refs) {
      const p = join(root, r[1] ?? "");
      if (!lineCount.has(p)) lineCount.set(p, existsSync(p) ? readFileSync(p, "utf8").split("\n").length : -1);
      const n = lineCount.get(p)!;
      if (n < 0) errors.push(`${at}: no such file ${r[1]}`);
      else if (+(r[3] ?? r[2] ?? 0) > n) errors.push(`${at}: ${r[1]} has only ${n} lines`);
    }
  }
  if (rows !== +(m[2] ?? 0)) errors.push(`heading says ${m[2]} rows, table has ${rows}`);
  return { errors, rows };
}

export function totalsLine(rows: number, c: Counts): string {
  return `Rows: ${rows}. Parity: ${c.parity}. Partial: ${c.partial}. Missing: ${c.missing}. Retired: ${c.retired}.${c.deferred ? ` Deferred: ${c.deferred}.` : ""}${c.kept ? ` Kept: ${c.kept}.` : ""}`;
}

export function checkInventory(text: string, root: string): { errors: string[]; rows: number; perArea: [string, number][]; totals: string } {
  const errors: string[] = [];
  const perArea: [string, number][] = [];
  const counts: Counts = { parity: 0, partial: 0, missing: 0, retired: 0, deferred: 0, kept: 0 };
  if (/[\u2013\u2014]/.test(text)) errors.push("contains an em or en dash");
  const ids = new Map<string, Ids>();
  const parts = text.split(/^(?=## )/m);
  for (const part of parts.slice(1)) {
    const [, name = "?", folder] = SECTION.exec(part) ?? [];
    const area = folder ? `${name} ${folder}` : name;
    const shared = ids.get(name) ?? { seen: new Set<string>(), last: 0 };
    ids.set(name, shared);
    const r = checkArea(part.trimEnd(), root, counts, shared);
    if (perArea.some(([a]) => a === area)) errors.push(`${area}: duplicate section`);
    perArea.push([area, r.rows]);
    errors.push(...r.errors.map((e) => `${area}: ${e}`));
  }
  const rows = perArea.reduce((n, [, c]) => n + c, 0);
  const totals = totalsLine(rows, counts);
  if (/^Rows: \d+\. Parity:/m.test(parts[0] ?? "")) errors.push("remove the stored totals line: this check counts the rows");
  return { errors, rows, perArea, totals };
}

if (import.meta.main) {
  const [file = "docs/parity/inventory.md", root = "."] = process.argv.slice(2);
  const { errors, rows, perArea, totals } = checkInventory(readFileSync(file, "utf8"), root);
  for (const e of errors.slice(0, 80)) console.log("FAIL " + e);
  console.log(errors.length ? `${errors.length} errors` : `OK ${rows} rows: ${perArea.map(([a, n]) => `${a} ${n}`).join(", ")}`);
  console.log(totals);
  process.exit(errors.length ? 1 : 0);
}
