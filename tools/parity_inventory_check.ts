// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/parity_inventory_check.ts: validates docs/parity/inventory/, the Electron to Rust parity inventory
// (one <AREA>.md per area, so two units porting different areas never edit the same file),
// against the row format docs/parity/README.md fixes. Every area section must keep the table shape, unique
// ascending ids, the four status words, the OS values, and file references that exist at this commit, and no
// totals line may be stored (every two changes would conflict on it). The gate itself (counts per status and OS) is `cargo xtask parity`.
// Usage: bun tools/parity_inventory_check.ts [folder or file] [repo root]
import { readFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

export const HEADER = "| ID | Function | Electron location | Rust equivalent | Status | Windows | macOS | Linux |";
const STATUS = /^(parity|missing|retired|partial|deferred)\b/;
const OS = new Set(["yes", "no", "n/a", "untested"]);
type Counts = { parity: number; partial: number; missing: number; retired: number; deferred: number };

function checkArea(text: string, root: string, counts: Counts): { errors: string[]; rows: number } {
  const errors: string[] = [];
  const lines = text.split("\n");
  const m = /^## ([A-Z]+) \((\d+) rows\)$/.exec(lines[0] ?? "");
  if (!m) return { errors: [`heading must be "## <AREA> (<N> rows)"`], rows: 0 };
  const hi = lines.indexOf(HEADER);
  const area = m[1] ?? "";
  if (hi < 0) return { errors: ["header row missing or altered"], rows: 0 };
  const lineCount = new Map<string, number>();
  const seen = new Set<string>();
  let last = 0, rows = 0;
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
    else { if (seen.has(id)) errors.push(`${at}: duplicate id`); if (+(im[1] ?? 0) <= last) errors.push(`${at}: ids must ascend`); last = +(im[1] ?? 0); seen.add(id); }
    if (fn.length < 8) errors.push(`${at}: function too short`);
    const s = STATUS.exec(status)?.[1] as keyof Counts | undefined;
    if (!s) errors.push(`${at}: status "${status}"`); else counts[s]++;
    if (s === "partial" && !/^partial: \S/.test(status)) errors.push(`${at}: partial must say what is missing`);
    if (s === "deferred" && !/^deferred \([^)]*ADR-R\d[^)]*\)$/i.test(status)) errors.push(`${at}: deferred needs a numbered ADR-R reference`);
    if (s === "missing" ? rust !== "" : s && s !== "retired" && s !== "deferred" && rust === "") errors.push(`${at}: Rust equivalent is empty for missing rows and filled for parity and partial rows`);
    for (const o of os) if (!OS.has(o)) errors.push(`${at}: OS value "${o}"`);
    if (s === "missing" && os.some((o) => o === "yes")) errors.push(`${at}: a missing row cannot be yes on an OS`);
    const refs = [...(loc + " " + rust).matchAll(/`((?:desktop|native|harness|tools)\/[^`:]+)(?::(\d+)(?:-(\d+))?)?`/g)];
    if (!refs.some((r) => (r[1] ?? "").startsWith("desktop/") && r[2])) errors.push(`${at}: location needs a \`desktop/<file>:<line>\` reference`);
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
  return `Rows: ${rows}. Parity: ${c.parity}. Partial: ${c.partial}. Missing: ${c.missing}. Retired: ${c.retired}.${c.deferred ? ` Deferred: ${c.deferred}.` : ""}`;
}

export function checkInventory(text: string, root: string): { errors: string[]; rows: number; perArea: [string, number][]; totals: string } {
  const errors: string[] = [];
  const perArea: [string, number][] = [];
  const counts: Counts = { parity: 0, partial: 0, missing: 0, retired: 0, deferred: 0 };
  if (/[\u2013\u2014]/.test(text)) errors.push("contains an em or en dash");
  const parts = text.split(/^(?=## )/m);
  // A folder's text starts at its first area heading: there is no intro to skip then.
  const intro = parts[0]?.startsWith("## ") ? "" : (parts.shift() ?? "");
  for (const part of parts) {
    const r = checkArea(part.trimEnd(), root, counts);
    const area = /^## ([A-Z]+)/.exec(part)?.[1] ?? "?";
    if (perArea.some(([a]) => a === area)) errors.push(`${area}: duplicate section`);
    perArea.push([area, r.rows]);
    errors.push(...r.errors.map((e) => `${area}: ${e}`));
  }
  const rows = perArea.reduce((n, [, c]) => n + c, 0);
  const totals = totalsLine(rows, counts);
  if (/^Rows: \d+\. Parity:/m.test(intro)) errors.push("remove the stored totals line: this check counts the rows");
  return { errors, rows, perArea, totals };
}

/** The inventory text: one file, or every `.md` of a folder in name order. */
export function readInventory(path: string): string {
  if (!statSync(path).isDirectory()) return readFileSync(path, "utf8");
  const files = readdirSync(path).filter((f) => f.endsWith(".md")).sort();
  return files.map((f) => readFileSync(join(path, f), "utf8")).join("\n");
}

if (import.meta.main) {
  const [file = "docs/parity/inventory", root = "."] = process.argv.slice(2);
  const { errors, rows, perArea, totals } = checkInventory(readInventory(file), root);
  for (const e of errors.slice(0, 80)) console.log("FAIL " + e);
  console.log(errors.length ? `${errors.length} errors` : `OK ${rows} rows: ${perArea.map(([a, n]) => `${a} ${n}`).join(", ")}`);
  console.log(totals);
  process.exit(errors.length ? 1 : 0);
}
