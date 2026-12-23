// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/parity_engine_boundary.ts: names the engine sources that move to Rust last and keeps
// docs/parity/modules.md in step with them (ADR-R001 amendment 3: the engine moves to Rust too). A source moves last
// when it depends on omp, the gate or prompt assembly. A desktop module does when its OWN value imports include
// (a) `@oh-my-pi/*` or (b) a harness module that registers or implements a hook, a custom tool, the quarantine
// gate, the scanner client, prompt assembly or the DuckDB event log; when it is (c) `dev.ts`, or a `*_routes.ts`
// file that value-imports such a module; or when (d) it acts on a gate or scanner verdict or a trust label
// (GATE_DECIDERS, kept by review). A harness file does when its value-import closure reaches omp or one of those
// harness modules, or by (d). `import type` edges never count. Everything else has a crate (tools/parity_owners.ts).
// Usage: bun tools/parity_engine_boundary.ts [--check | --write | --json] [repo root]
//   (no flag) prints the counts; --check exits 1 when modules.md disagrees with the code; --write rewrites it.
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";

/** Harness files that are the boundary itself (rule b). Anything that value-imports one is boundary too. */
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
 * Rule (d): sources that act on a gate or scanner verdict, or on a trust label, to allow, block or record. A
 * `harness/` name is repo-relative, any other name is under `desktop/`. They get the verdict injected (a `scan` dependency, a `GateDecision` argument, an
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
  "harness/runs/profiles.ts": "suspicious or quarantined content forces a safer sandbox profile",
  "harness/security/spill_provenance.ts": "the trust label of a spilled tool result follows it when read back",
  "harness/security/trust_propagation.ts": "a derived fact takes the most severe trust label of its sources",
  "harness/verification/engine.ts": "a run with unreviewed suspicious content cannot complete",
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

/** harness/ sources in scope: no tests, no scripts/ (QA drivers). */
export function harnessSources(root: string): string[] {
  const out: string[] = [];
  const walk = (rel: string) => {
    for (const d of readdirSync(join(root, rel), { withFileTypes: true })) {
      const r = `${rel}/${d.name}`;
      if (d.isDirectory()) {
        if (d.name !== "node_modules" && r !== "harness/scripts") walk(r);
      } else if (/\.tsx?$/.test(d.name) && !/\.(test|d)\.tsx?$/.test(d.name)) out.push(r);
    }
  };
  walk("harness");
  return out.sort();
}

export type Analysis = {
  modules: string[];
  harness: string[];
  last: Map<string, string>; // desktop module (relative to desktop/) or harness/ file -> why it moves last
  portable: string[]; // desktop modules that do not move last
  allowlist: string[]; // harness files portable modules value-import
  directOmp: number;
  directHarness: number; // value import of any harness file
  directHarnessAny: number; // any import (type or value) of a harness file
  transitive: number; // value-import closure reaches omp or a boundary file (the rejected reading)
  callsLast: string[]; // portable modules that value-import a module that moves last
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
  const harness = harnessSources(root);
  for (const m of [...modules, ...harness]) load(m);

  // Files whose value-import closure reaches omp or a seed: reverse BFS over value edges. The reason carried is the
  // omp import or seed file the file reaches. Harness files are classified by this closure; desktop modules only by
  // their own imports (rules a and b), since the full closure would hold the Electron main process back.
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
  const last = new Map<string, string>();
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
    if (name === "dev.ts") last.set(name, "HTTP router");
    else if (hit) last.set(name, hit.to === "@oh-my-pi" ? hit.to : why.get(hit.to)!);
    else if (GATE_DECIDERS[name]) last.set(name, `gate decision: ${GATE_DECIDERS[name]}`);
  }
  // Rule c: a router that value-imports a module that moves last, moves with it.
  for (const m of modules) {
    const name = m.slice("desktop/".length);
    if (last.has(name)) continue;
    const wired = isRouter(name) && (edges.get(m) ?? []).find((e) => !e.typeOnly && last.has(e.to.slice("desktop/".length)));
    if (wired) last.set(name, `route wiring (${wired.to.slice("desktop/".length)})`);
    else portable.push(name);
  }
  const callsLast = portable.filter((p) =>
    (edges.get(`desktop/${p}`) ?? []).some((e) => !e.typeOnly && last.has(e.to.slice("desktop/".length))),
  );
  for (const f of harness) {
    const r = why.get(f);
    if (r) last.set(f, r);
    else if (GATE_DECIDERS[f]) last.set(f, `gate decision: ${GATE_DECIDERS[f]}`);
  }
  // The allowlist: harness files a portable module value-imports, directly or through other harness files.
  const walkAllow = (f: string) => {
    for (const e of edges.get(f) ?? []) {
      if (e.typeOnly || !e.to.startsWith("harness/") || allow.has(e.to)) continue;
      allow.add(e.to);
      walkAllow(e.to);
    }
  };
  for (const p of portable) walkAllow(`desktop/${p}`);
  return { modules, harness, last, portable, allowlist: [...allow].sort(), directOmp, directHarness, directHarnessAny, transitive, callsLast };
}

const START = "<!-- engine-boundary:start (generated by bun tools/parity_engine_boundary.ts --write) -->";
const END = "<!-- engine-boundary:end -->";

export function lastSection(a: Analysis): string {
  const rows = [...a.last].sort(([x], [y]) => x.localeCompare(y)).map(([m, why]) => `| \`${m}\` | ${why} |`);
  const harnessLast = a.harness.filter((f) => a.last.has(f)).length;
  return [
    START,
    "## Moves last: depends on omp, the gate or prompt assembly",
    "",
    `ADR-R001 amendment 3. ${a.last.size - harnessLast} of ${a.modules.length} \`desktop/\` modules and ${harnessLast} of ${a.harness.length} \`harness/\` source files depend on omp, the gate or prompt assembly and move to Rust last, unless ADR-R010 keeps them in TypeScript ([Kept in TypeScript](#kept-in-typescript-adr-r010)); every other one has a crate. ` +
      "\"Moves last, reason\" names the first omp import or boundary harness file found on the source's value-import path, or the router or gate-decision reason (the gate decision rows are kept by review in `GATE_DECIDERS`).",
    "",
    "Harness files that the other desktop modules import (the allowlist; none reaches omp, a hook, a tool, the gate, the scanner client, prompt assembly or the event log): " +
      a.allowlist.map((f) => `\`${f}\``).join(", ") + ".",
    "",
    "| Module | Moves last, reason |",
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
    if (m && a.last.has(m[1]!) && !l.includes("native/")) continue; // a source that moves last has no crate row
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
  if (i >= 0 && j > i) body = body.slice(0, i) + lastSection(a) + body.slice(j + END.length);
  else body = body.replace(/\n## UI modules/, `\n${lastSection(a)}\n\n## UI modules`);
  return body;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const root = args.find((x) => !x.startsWith("--")) ?? join(import.meta.dir, "..");
  const a = analyze(root);
  const missing = Object.keys(GATE_DECIDERS).filter((n) => !(n.startsWith("harness/") ? a.harness.includes(n) : a.modules.includes(`desktop/${n}`)));
  if (missing.length) throw new Error(`GATE_DECIDERS names sources that do not exist: ${missing.join(", ")}`);
  const file = join(root, "docs/parity/modules.md");
  if (args.includes("--json")) {
    console.log(JSON.stringify({ ...a, last: Object.fromEntries(a.last) }, null, 2));
  } else if (args.includes("--write")) {
    writeFileSync(file, rewrite(readFileSync(file, "utf8"), a));
  } else if (args.includes("--check")) {
    const md = readFileSync(file, "utf8");
    if (rewrite(md, a) !== md) {
      console.error("docs/parity/modules.md disagrees with desktop/ or harness/: run bun tools/parity_engine_boundary.ts --write");
      process.exit(1);
    }
  }
  const harnessLast = a.harness.filter((f) => a.last.has(f)).length;
  console.log(
    `modules ${a.modules.length}, moves last ${a.last.size - harnessLast}, portable ${a.portable.length}, allowlist ${a.allowlist.length}; ` +
      `direct: omp ${a.directOmp}, harness value ${a.directHarness}, harness any ${a.directHarnessAny}; ` +
      `closure reaches boundary ${a.transitive}; portable calling a module that moves last ${a.callsLast.length}; ` +
      `harness ${a.harness.length}, moves last ${harnessLast}`,
  );
}
