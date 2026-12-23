// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/parity_engine_boundary.ts: applies the engine boundary of ADR-R001 amendment 1 to desktop/ and keeps
// docs/parity/modules.md in step with it. A desktop module stays TypeScript in the Bun engine when its OWN value
// imports include (a) `@oh-my-pi/*` or (b) a harness module that registers or implements a hook, a custom tool, the
// quarantine gate, the scanner client, prompt assembly or the DuckDB event log; when it is (c) `dev.ts`, or a
// `*_routes.ts` file that value-imports a module that stays; or when (d) it acts on a gate or scanner verdict or a
// trust label (GATE_DECIDERS, kept by review). Desktop modules are judged by their own imports, not the closure.
// `import type` edges never count. Everything else is portable.
// Usage: bun tools/parity_engine_boundary.ts [--check | --write | --json] [repo root]
//   (no flag) prints the counts; --check exits 1 when modules.md disagrees with the code; --write rewrites it.
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";

/** Harness files that are the boundary itself (amendment 1, rule b). Anything that value-imports one is boundary too. */
export const BOUNDARY_SEEDS: RegExp[] = [
  /^harness\/omp\//, // omp extensions: hooks and custom tools, the engine channel
  /^harness\/hooks\//, // the quarantine hook
  /^harness\/tools\//, // custom tool plumbing and the result adapter
  /^harness\/security\/gate\.ts$/,
  /^harness\/security\/scanner_client\.ts$/,
  /^harness\/prompt\//, // prompt assembly and the untrusted delimiters
  /^harness\/telemetry\//, // the DuckDB event log
  /^harness\/memory\/db\.ts$/,
];

/**
 * The gate sentence of amendment 1: modules that act on a gate or scanner verdict, or on a trust label, to allow,
 * block or record. They get the verdict injected (a `scan` dependency, a `GateDecision` argument, an
 * `import type`), so no import shows it; this list is kept by review. A name here that no longer exists fails --check.
 */
export const GATE_DECIDERS: Record<string, string> = {
  "ask_lucid_service.ts": "withholds a block the injected scan blocked",
  "ask_lucid_shot.ts": "sends a picture only when its text passed the scan",
  "automations.ts": "suspends a scheduled agent whose trust label is not trusted",
  "plugins/restore.ts": "quarantines bytes the install gate refused",
  "session_transfer.ts": "imports or refuses a session on a GateDecision",
  "skills_gov.ts": "a trust label decides whether a skill can be enabled",
  "skills_scan_log.ts": "stores scan verdicts as trust labels",
  "viz_artifact_gate.ts": "serves or blocks an artifact on the scan verdict",
};

const SKIP_DIRS = new Set(["node_modules", "renderer", "build", "release", "dist", ".mascot-qa"]);

export type Edge = { to: string; typeOnly: boolean };

/** Every import of a TS source with whether it is type-only. Dynamic `import()` and re-exports count as value. */
export function parseImports(src: string): { spec: string; typeOnly: boolean }[] {
  const out: { spec: string; typeOnly: boolean }[] = [];
  const stat = /(?:^|[\n;])\s*(import|export)\s+(type\s+)?([\s\S]*?)\s*from\s*["']([^"']+)["']/g;
  for (let m = stat.exec(src); m; m = stat.exec(src)) {
    const clause = m[3]!;
    if (m[1] === "export" && !/^[{*]/.test(clause)) continue; // `export const x = ...` text that happens to say from
    let typeOnly = !!m[2];
    const braces = /^\{([\s\S]*)\}$/.exec(clause.trim());
    if (!typeOnly && braces) {
      const names = braces[1]!.split(",").map((s) => s.trim()).filter(Boolean);
      typeOnly = names.length > 0 && names.every((n) => n.startsWith("type "));
    }
    out.push({ spec: m[4]!, typeOnly });
  }
  const bare = /(?:^|[\n;])\s*import\s*["']([^"']+)["']/g;
  for (let m = bare.exec(src); m; m = bare.exec(src)) out.push({ spec: m[1]!, typeOnly: false });
  const dyn = /\bimport\(\s*["']([^"']+)["']\s*\)/g;
  for (let m = dyn.exec(src); m; m = dyn.exec(src)) out.push({ spec: m[1]!, typeOnly: false });
  return out;
}

function isFile(p: string): boolean {
  try {
    return statSync(p).isFile();
  } catch {
    return false;
  }
}

function resolve(root: string, fromRel: string, spec: string): string | null {
  if (spec.startsWith("@oh-my-pi/")) return "@oh-my-pi";
  if (!spec.startsWith(".")) return null;
  const base = join(dirname(join(root, fromRel)), spec);
  const stem = base.replace(/\.(js|mjs)$/, "");
  for (const c of [base, `${stem}.ts`, `${stem}.tsx`, join(base, "index.ts")]) {
    if (/\.tsx?$/.test(c) && isFile(c)) return relative(root, c).split("\\").join("/");
  }
  return null;
}

/** desktop/ source modules in scope: no tests, no renderer/, no build/, no scripts/ (QA drivers). */
export function desktopModules(root: string): string[] {
  const out: string[] = [];
  const walk = (rel: string) => {
    for (const name of readdirSync(join(root, rel))) {
      const r = `${rel}/${name}`;
      if (statSync(join(root, r)).isDirectory()) {
        if (!SKIP_DIRS.has(name) && !(rel === "desktop" && name === "scripts")) walk(r);
      } else if (name.endsWith(".ts") && !name.endsWith(".d.ts") && !/\.test\.ts$/.test(name)) out.push(r);
    }
  };
  walk("desktop");
  return out.sort();
}

export type Analysis = {
  modules: string[];
  stays: Map<string, string>; // module (relative to desktop/) -> reason
  portable: string[];
  allowlist: string[]; // harness files portable modules value-import
  directOmp: number;
  directHarness: number; // value import of any harness file
  directHarnessAny: number; // any import (type or value) of a harness file
  transitive: number; // value-import closure reaches omp or a boundary file (the rejected reading)
  callsStay: string[]; // portable modules that value-import a module that stays
};

export function analyze(root: string): Analysis {
  const edges = new Map<string, Edge[]>();
  const load = (rel: string): Edge[] => {
    let e = edges.get(rel);
    if (e) return e;
    e = [];
    edges.set(rel, e);
    for (const { spec, typeOnly } of parseImports(readFileSync(join(root, rel), "utf8"))) {
      const to = resolve(root, rel, spec);
      if (to) e.push({ to, typeOnly });
    }
    for (const x of e) if (x.to !== "@oh-my-pi" && !x.typeOnly) load(x.to);
    return e;
  };
  const modules = desktopModules(root);
  for (const m of modules) load(m);

  // Files whose value-import closure reaches omp or a seed: reverse BFS over value edges. The reason carried is the
  // omp import or seed file the file reaches. Harness files are classified by this closure; desktop modules only by
  // their own imports (rules a and b), since the full closure would keep the Electron main process in the engine.
  const back = new Map<string, string[]>();
  for (const [from, es] of edges)
    for (const e of es) if (!e.typeOnly) (back.get(e.to) ?? back.set(e.to, []).get(e.to)!).push(from);
  const why = new Map<string, string>([["@oh-my-pi", "@oh-my-pi"]]);
  for (const f of edges.keys()) if (f.startsWith("harness/") && BOUNDARY_SEEDS.some((r) => r.test(f))) why.set(f, f);
  const queue = [...why.keys()];
  while (queue.length) {
    const f = queue.shift()!;
    for (const p of back.get(f) ?? []) if (!why.has(p)) { why.set(p, why.get(f)!); queue.push(p); }
  }
  const stays = new Map<string, string>();
  const portable: string[] = [];
  const allow = new Set<string>();
  let directOmp = 0, directHarness = 0, directHarnessAny = 0, transitive = 0;
  const isRouter = (n: string) => n === "dev.ts" || /(^|\/|_)routes\.ts$/.test(n);
  for (const m of modules) {
    const name = m.slice("desktop/".length);
    const es = edges.get(m) ?? [];
    if (es.some((e) => !e.typeOnly && e.to === "@oh-my-pi")) directOmp++;
    if (es.some((e) => e.to.startsWith("harness/"))) directHarnessAny++;
    if (es.some((e) => !e.typeOnly && e.to.startsWith("harness/"))) directHarness++;
    if (why.has(m)) transitive++;
    const hit = es.find((e) => !e.typeOnly && (e.to === "@oh-my-pi" || e.to.startsWith("harness/")) && why.has(e.to));
    if (name === "dev.ts") stays.set(name, "HTTP router");
    else if (hit) stays.set(name, hit.to === "@oh-my-pi" ? hit.to : why.get(hit.to)!);
    else if (GATE_DECIDERS[name]) stays.set(name, `gate decision: ${GATE_DECIDERS[name]}`);
  }
  // Rule c: a router that value-imports a module that stays, stays with it.
  for (const m of modules) {
    const name = m.slice("desktop/".length);
    if (stays.has(name)) continue;
    const wired = isRouter(name) && (edges.get(m) ?? []).find((e) => !e.typeOnly && stays.has(e.to.slice("desktop/".length)));
    if (wired) stays.set(name, `route wiring (${wired.to.slice("desktop/".length)})`);
    else portable.push(name);
  }
  const callsStay = portable.filter((p) =>
    (edges.get(`desktop/${p}`) ?? []).some((e) => !e.typeOnly && stays.has(e.to.slice("desktop/".length))),
  );
  // The allowlist: harness files a portable module value-imports, directly or through other harness files.
  const walkAllow = (f: string) => {
    for (const e of edges.get(f) ?? []) {
      if (e.typeOnly || !e.to.startsWith("harness/") || allow.has(e.to)) continue;
      allow.add(e.to);
      walkAllow(e.to);
    }
  };
  for (const p of portable) walkAllow(`desktop/${p}`);
  return { modules, stays, portable, allowlist: [...allow].sort(), directOmp, directHarness, directHarnessAny, transitive, callsStay };
}

const START = "<!-- engine-boundary:start (generated by bun tools/parity_engine_boundary.ts --write) -->";
const END = "<!-- engine-boundary:end -->";

export function staysSection(a: Analysis): string {
  const rows = [...a.stays].sort(([x], [y]) => x.localeCompare(y)).map(([m, why]) => `| \`${m}\` | ${why} |`);
  return [
    START,
    "## Stays in TypeScript",
    "",
    `ADR-R001 amendment 1. ${a.stays.size} of ${a.modules.length} modules stay in the Bun engine; ${a.portable.length} are portable. ` +
      "\"Reaches\" names the first omp import or boundary harness file found on the module's value-import path, or the rule (c) or gate-decision reason (the gate decision rows are kept by review in `GATE_DECIDERS`).",
    "",
    "Harness files that portable modules import (the allowlist; none reaches omp, a hook, a tool, the gate, the scanner client, prompt assembly or the event log): " +
      a.allowlist.map((f) => `\`${f}\``).join(", ") + ".",
    "",
    "| Module | Reaches |",
    "|---|---|",
    ...rows,
    END,
  ].join("\n");
}

/** Rows of a crate table name a module in their first cell. */
const ROW = /^\| `([^`]+\.ts)` \|/;

export function rewrite(md: string, a: Analysis): string {
  const lines = md.split("\n");
  const kept: string[] = [];
  for (const l of lines) {
    const m = ROW.exec(l);
    if (m && a.stays.has(m[1]!) && !l.includes("native/")) continue; // drop rows of modules that stay
    kept.push(l);
  }
  // Recount the crate summary table from the rows left under each "### <crate>" heading.
  const per = new Map<string, { n: number; lines: number }>();
  let crate = "";
  for (const l of kept) {
    const h = /^### (lucid-[a-z-]+)$/.exec(l);
    if (h) { crate = h[1]!; per.set(crate, { n: 0, lines: 0 }); continue; }
    if (/^## /.test(l)) crate = "";
    const m = ROW.exec(l);
    if (crate && m) {
      const c = per.get(crate)!;
      c.n++;
      c.lines += Number(l.split("|")[2]?.trim()) || 0;
    }
  }
  let body = kept
    .map((l) => {
      const s = /^\| `(lucid-[a-z-]+)` \| \d+ \| \d+ \|/.exec(l);
      const c = s && per.get(s[1]!);
      return c ? l.replace(/^(\| `lucid-[a-z-]+` \| )\d+ \| \d+ \|/, `$1${c.n} | ${c.lines} |`) : l;
    })
    .join("\n");
  const i = body.indexOf(START), j = body.indexOf(END);
  if (i >= 0 && j > i) body = body.slice(0, i) + staysSection(a) + body.slice(j + END.length);
  else body = body.replace(/\n## UI modules/, `\n${staysSection(a)}\n\n## UI modules`);
  return body;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const root = args.find((x) => !x.startsWith("--")) ?? join(import.meta.dir, "..");
  const a = analyze(root);
  const missing = Object.keys(GATE_DECIDERS).filter((n) => !a.modules.includes(`desktop/${n}`));
  if (missing.length) throw new Error(`GATE_DECIDERS names modules that do not exist: ${missing.join(", ")}`);
  const file = join(root, "docs/parity/modules.md");
  if (args.includes("--json")) {
    console.log(JSON.stringify({ ...a, stays: Object.fromEntries(a.stays) }, null, 2));
  } else if (args.includes("--write")) {
    writeFileSync(file, rewrite(readFileSync(file, "utf8"), a));
  } else if (args.includes("--check")) {
    const md = readFileSync(file, "utf8");
    if (rewrite(md, a) !== md) {
      console.error("docs/parity/modules.md disagrees with desktop/: run bun tools/parity_engine_boundary.ts --write");
      process.exit(1);
    }
  }
  console.log(
    `modules ${a.modules.length}, stays ${a.stays.size}, portable ${a.portable.length}, allowlist ${a.allowlist.length}; ` +
      `direct: omp ${a.directOmp}, harness value ${a.directHarness}, harness any ${a.directHarnessAny}; ` +
      `closure reaches boundary ${a.transitive}; portable calling a staying module ${a.callsStay.length}`,
  );
}
