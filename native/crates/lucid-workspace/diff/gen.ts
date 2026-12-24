// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator: runs the ORIGINAL desktop/*.ts modules over fixed inputs and writes
// ../tests/fixtures/differential.json, which tests/differential.rs replays through the Rust port.
// Deterministic: Date is frozen, temp roots are written as "<ROOT>", directory listings are sorted.
// Paths resolve from this file, so the crate can move (repo root = nearest ancestor holding desktop/git_broker.ts).
//
//   bun native/crates/lucid-workspace/diff/gen.ts

import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

// ── frozen clock ──
const FIXED_MS = 1_700_000_000_000;
const RealDate = Date;
globalThis.Date = class extends RealDate {
  constructor(...a: unknown[]) { if (a.length) super(...(a as [number])); else super(FIXED_MS); }
  static now() { return FIXED_MS; }
} as DateConstructor;
const TODAY = new RealDate(FIXED_MS).toISOString().slice(0, 10);

// ── locate the repo root and load the originals ──
let repo = import.meta.dir;
while (!existsSync(join(repo, "desktop", "git_broker.ts"))) {
  const up = dirname(repo);
  if (up === repo) throw new Error("repo root (desktop/git_broker.ts) not found above " + import.meta.dir);
  repo = up;
}
const D = (n: string) => join(repo, "desktop", n + ".ts");
const cg = await import(D("code_graph"));
const dd = await import(D("design_doc"));
const gb = await import(D("git_broker"));
const up = await import(D("update_progress"));
const us = await import(D("update_schedule"));
const ws = await import(D("workspace_setup"));
const sg = await import(D("symbol_graph"));

const j = <T>(x: T): T => JSON.parse(JSON.stringify(x === undefined ? null : x));
const cmp = (a: string, b: string) => Buffer.compare(Buffer.from(a), Buffer.from(b));
type Rec = { in: unknown; out: unknown };
const rec = (i: unknown, o: unknown): Rec => ({ in: j(i), out: j(o) });

// ── temp trees ──
type Tree = { name: string; files?: Record<string, string>; dirs?: string[]; missing?: boolean };
function build(t: Tree): string {
  const root = mkdtempSync(join(tmpdir(), "lwdiff-"));
  if (t.missing) return join(root, "missing");
  for (const [rel, body] of Object.entries(t.files ?? {})) { mkdirSync(dirname(join(root, rel)), { recursive: true }); writeFileSync(join(root, rel), body); }
  for (const d of t.dirs ?? []) mkdirSync(join(root, d), { recursive: true });
  return root;
}
const cleanup = (root: string) => rmSync(t_parent(root), { recursive: true, force: true });
const t_parent = (root: string) => (root.endsWith("missing") ? dirname(root) : root);
/** Replace the temp root with <ROOT> in any JSON-able value. */
const scrub = (x: unknown, root: string) => JSON.parse(JSON.stringify(x === undefined ? null : x).split(root).join("<ROOT>"));
const canonGraph = (g: any) => {
  const o = { ...g, nodes: [...g.nodes].sort((a: any, b: any) => cmp(a.id, b.id)), edges: [...g.edges].sort((a: any, b: any) => cmp(a.from, b.from) || cmp(a.to, b.to)) };
  return o;
};
const readIf = (p: string) => { try { return readFileSync(p, "utf8"); } catch { return null; } };

// ══ design_doc ══
const big = (n: number, c = "x") => c.repeat(n);
const dd_out = {
  design_doc_path: ["/work/proj", "/work/proj/", "", ".", "rel", "/a//b/../c", "/", "..", "./x", "/a/./b", "C:\\work", "ünï/çode", "/a/b/../../..", "a b/c d", "\u{1F600}/dir"].map((i) => rec(i, dd.designDocPath(i))),
  is_design_doc_path: ["DESIGN.md", "/work/proj/DESIGN.md", "C:\\work\\proj\\DESIGN.md", "/work/proj/design.md", "/work/DESIGN.md.bak", "/work/MY_DESIGN.md", "/work/design/notes.md", "", "design.MD", "a\\Design.Md", "DESIGN.md\n", "\u00e9/DESIGN.md", "x/DESIGN.md/", "/DESIGN.md", "\\DESIGN.md", "DESIGN.mdx", "DESIGN_md"].map((i) => rec(i, dd.isDesignDocPath(i))),
  design_invariants_block: [null, "", "   \n  ", "# Design\n- 8px grid", "\n  body  \n", big(12000), big(12001), big(20000, "\u00e9"), "\u{1F600}".repeat(6000), "\u{1F600}".repeat(6001), "\u{1F600}".repeat(5999) + "ab" + "\u{1F600}", "\uFEFF", "\u0085", "\u2028 x \u2029", "a\r\nb\r\n", "\t x \t", big(11990) + " ".repeat(30), "\u{1F600} ".repeat(7000)].map((i) => rec(i, dd.designInvariantsBlock(i))),
};

// ══ code_graph ══
const imp = (...specs: string[]) => specs.map((s) => `import x from "${s}";`).join("\n");
const cgTrees: Tree[] = [
  { name: "empty" },
  { name: "missing", missing: true },
  { name: "single", files: { "a.ts": "export const a = 1;" } },
  { name: "mixed", files: { "desktop/app.ts": imp("../harness/util.ts", "./bridge.ts", "node:fs"), "desktop/bridge.ts": imp("../harness/util.ts"), "harness/util.ts": "export const h = 1;", "node_modules/pkg/index.ts": 'import "./skip.ts";' } },
  { name: "forms", files: { "src/a.ts": "import x from './b.ts';\nconst y = require('./b.ts');\nconst z = await import ( \"./c\" );\nimport './d.ts'\nexport * from './sub';\nimport './a.ts';", "src/b.ts": "", "src/c.tsx": "", "src/d.ts": "", "src/sub/index.ts": "" } },
  { name: "ext_order", files: { "lib/a.ts": imp("./x", "./y", "./y.ts", "../up", "./z"), "lib/x.js": "", "lib/x/index.ts": "", "lib/y.ts": "", "lib/y.tsx": "", "up.ts": "", "lib/z/index.js": "", "lib/z/index.tsx": "" } },
  { name: "skip_dirs", files: { "dist/a.ts": "", "x/build/b.ts": "", "x/vendor/c.ts": "", ".omp/d.ts": "", "out/e.ts": "", "builder/f.ts": imp("../distance.ts"), "distance.ts": "", "src/.cache/g.ts": "", "worktrees/h.ts": "", "coverage/i.js": "", ".next/j.js": "", "__pycache__/k.js": "", "release/l.ts": "" } },
  { name: "extensions", files: { "a.ts": imp("./d.mjs", "./e.cjs", "./f.jsx", "./b.md", "./c.json", "./g"), "b.md": "", "c.json": "", "d.mjs": "", "e.cjs": "", "f.jsx": "", "g.TS": "" } },
  { name: "cycle_and_dedup", files: { "a.ts": imp("./b") + "\n" + imp("./b.ts") + '\nconst q = require("./b");', "b.ts": imp("./a"), "c.ts": imp("./c") } },
  { name: "unicode_names", files: { "src/ünï.ts": imp("./çode.ts"), "src/çode.ts": "", "日本/語.ts": imp("../src/ünï.ts"), "a b/c d.ts": imp("../src/çode") } },
  { name: "deep_relative", files: { "a/b/c/d.ts": imp("../../../x.ts", "../../e/f", "../../../../out.ts"), "x.ts": "", "a/e/f.js": "" } },
  { name: "crlf_and_quotes", files: { "a.ts": "import {\r\n  x\r\n} from \"./b.ts\"\r\nfrom './c.ts'\r\nconst s = `from './d.ts'`;", "b.ts": "", "c.ts": "", "d.ts": "" } },
  { name: "non_relative_and_odd", files: { "a.ts": imp("/abs/b.ts", "b.ts", "~/b", "@scope/pkg", ".hidden", "./.hidden.ts"), "b.ts": "", ".hidden.ts": "" } },
  { name: "root_kind_and_degree", files: { "r.ts": imp("./s.ts"), "s.ts": imp("./t"), "t.js": "", "u/v.ts": imp("../r") } },
  { name: "preexisting_bad_store", files: { "a.ts": "", ".omp/codegraph.json": "garbage" } },
];
const cg_out = { resolve_import: [] as Rec[], per_tree: [] as any[] };
{
  const sets: string[][] = [["lib/x.js", "lib/x/index.ts", "lib/y.ts", "lib/y.tsx", "up.ts", "lib/m/index.js", "lib/n/index.tsx", "lib/p.cjs"], [], ["a.ts"]];
  const specs: [string, string, number][] = [["./x", "lib/a.ts", 0], ["./y", "lib/a.ts", 0], ["../up", "lib/a.ts", 0], ["./y.ts", "lib/a.ts", 0], ["pkg", "lib/a.ts", 0], [".", "lib/a.ts", 0], ["./missing", "lib/a.ts", 0],
    ["./m", "lib/a.ts", 0], ["./n", "lib/a.ts", 0], ["./p", "lib/a.ts", 0], ["./p.cjs", "lib/a.ts", 0], ["../lib/./x", "lib/a.ts", 0], ["./x", "lib/sub/../a.ts", 0], ["../x", "lib/a/b.ts", 0], ["./a", "a.ts", 2], ["./a.ts", "b.ts", 2], ["./a", "b.ts", 1], ["..", "lib/a.ts", 0], ["./../lib/y", "lib/a.ts", 0], ["./x/", "lib/a.ts", 0], ["", "lib/a.ts", 0], ["@s/p", "lib/a.ts", 0], [".\\x", "lib\\a.ts", 0], ["./\u00e9", "lib/a.ts", 0]];
  for (const [spec, from, si] of specs) cg_out.resolve_import.push(rec({ spec, from, files: sets[si] }, cg.resolveImport(spec, from, new Set(sets[si]))));
}
for (const t of cgTrees) {
  const root = build(t);
  const list = [...cg.listSourceFiles(root)].sort(cmp);
  const status0 = cg.codeGraphStatus(root);
  const load0 = cg.loadCodeGraph(root);
  const built = canonGraph(cg.buildCodeGraph(root));
  const ingested = canonGraph(cg.ingestCodeGraph(root));
  const persisted = readIf(join(root, ".omp", "codegraph.json"));
  const status1 = cg.codeGraphStatus(root);
  const load1 = cg.loadCodeGraph(root);
  const entry = scrub({ name: t.name, tree: t, list, status0, load0, built, ingested, persisted: persisted === null ? null : canonGraph(JSON.parse(persisted)), persistedText: persisted, status1, load1: load1 && canonGraph(load1) }, root);
  cg_out.per_tree.push(entry);
  cleanup(root);
}

// ══ symbol_graph ══
const ts = sg.loadTs();
if (!ts) throw new Error("typescript compiler not loadable: run bun install");
const scriptKind = (rel: string) => rel.endsWith(".tsx") ? ts.ScriptKind.TSX : rel.endsWith(".jsx") ? ts.ScriptKind.JSX : /\.(js|mjs|cjs)$/.test(rel) ? ts.ScriptKind.JS : ts.ScriptKind.TS;
// A COPY of symbol_graph.ts parseFile/refsOf (not exported there): it yields the parsed-file table the Rust port is given.
// If the copy drifted from the original, the Rust graph would differ from the original's output and the test would fail.
function refsOf(node: any, ownName: string): string[] {
  const out = new Set<string>();
  const visit = (n: any) => {
    if (ts.isPropertyAccessExpression(n)) { visit(n.expression); return; }
    if (ts.isIdentifier(n) && n.text !== ownName && n.text.split(".")[0] !== ownName) out.add(n.text);
    n.forEachChild(visit);
  };
  node.forEachChild(visit);
  return [...out];
}
function parseTable(rel: string, content: string) {
  const sf = ts.createSourceFile(rel, content, ts.ScriptTarget.Latest, true, scriptKind(rel));
  const imports = new Map<string, { module: string; imported: string }>();
  const decls: { name: string; kind: string; refs: string[] }[] = [];
  for (const st of sf.statements) {
    if (ts.isImportDeclaration(st) && ts.isStringLiteral(st.moduleSpecifier)) {
      const mod = st.moduleSpecifier.text; const b = st.importClause;
      if (b?.name) imports.set(b.name.text, { module: mod, imported: "default" });
      const nb = b?.namedBindings;
      if (nb && ts.isNamespaceImport(nb)) imports.set(nb.name.text, { module: mod, imported: "*" });
      if (nb && ts.isNamedImports(nb)) for (const e of nb.elements) imports.set(e.name.text, { module: mod, imported: (e.propertyName ?? e.name).text });
      continue;
    }
    const add = (name: string, kind: string, node: any) => decls.push({ name, kind, refs: refsOf(node, name) });
    if (ts.isFunctionDeclaration(st) && st.name) add(st.name.text, "function", st);
    else if (ts.isClassDeclaration(st) && st.name) {
      add(st.name.text, "class", st);
      for (const m of st.members) if ((ts.isMethodDeclaration(m) || ts.isGetAccessor(m) || ts.isSetAccessor(m)) && m.name && ts.isIdentifier(m.name)) add(`${st.name.text}.${m.name.text}`, "method", m);
    } else if (ts.isInterfaceDeclaration(st)) add(st.name.text, "type", st);
    else if (ts.isTypeAliasDeclaration(st)) add(st.name.text, "type", st);
    else if (ts.isEnumDeclaration(st)) add(st.name.text, "enum", st);
    else if (ts.isVariableStatement(st)) for (const d of st.declarationList.declarations) {
      if (!ts.isIdentifier(d.name)) continue;
      const isFn = d.initializer && (ts.isArrowFunction(d.initializer) || ts.isFunctionExpression(d.initializer));
      add(d.name.text, isFn ? "function" : "const", st);
    }
  }
  return { decls, imports: [...imports] };
}
const symTrees: (Tree & { unavailable?: boolean })[] = [
  { name: "ts_fixture", files: { "src/util.ts": "export function helper() { return 1; }\nexport const PI = 3.14;\nexport class Box { open() { return helper(); } }", "src/app.ts": 'import { helper, PI } from "./util.ts";\nexport function run() { return helper() + PI; }\nfunction local() { return run(); }\nexport interface Opts { x: number }' } },
  { name: "unavailable_compiler", unavailable: true, files: { "a.ts": "export const a = 1;" } },
  { name: "empty" },
  { name: "kinds", files: { "k.ts": "export enum E { A, B }\nexport type T = E | string;\nexport interface I { e: E }\nexport const arrow = () => helper();\nexport const fe = function () { return arrow(); };\nconst plain = 5;\nfunction helper() { return plain; }\nclass C { get g() { return plain; } set g(v) { helper(); } static s() { return new C(); } constructor() { helper(); } }\nconst { destructured } = { destructured: 1 };\nlet a = 1, b = a;" } },
  { name: "proto_import_binding", files: { "lib.ts": "export function g() { return 1; }", "use.ts": 'import { g as __proto__ } from "./lib.ts";\nexport function f() { return __proto__(); }' } },
  { name: "import_forms", files: { "lib.ts": "export default function dflt() { return 1; }\nexport const named = 2;\nexport function other() { return named; }", "use.ts": 'import dflt, * as ns from "./lib.ts";\nimport { named as renamed, other } from "./lib";\nimport ext from "pkg";\nexport function f() { return dflt() + renamed + other() + ns.named + ext; }\nexport function g() { return ns; }' } },
  { name: "cycle_cross_file", files: { "a.ts": 'import { b } from "./b";\nexport function a() { return b(); }', "b.ts": 'import { a } from "./a";\nexport function b() { return a(); }' } },
  { name: "overloads_and_dups", files: { "o.ts": "export function o(a: string): string;\nexport function o(a: number): number;\nexport function o(a: any) { return a; }\nvar dup = 1;\nfunction dup2() {}\nconst dup3 = 1; function useAll() { return [o, dup, dup2, dup3]; }" } },
  { name: "property_name_shadow_quirk", files: { "q.ts": "export function open() { return 1; }\nexport class Box { open() { return 2; } use() { return this.open(); } }\nexport function viaProp(b: Box) { return b.open(); }" } },
  { name: "tsx_jsx_js", files: { "v.tsx": 'import { w } from "./w.jsx";\nexport const V = () => <div>{w()}</div>;', "w.jsx": "export function w() { return <b/>; }", "m.mjs": 'import { c } from "./c.cjs";\nexport const m = () => c();', "c.cjs": "function c() { return 1; }\nmodule.exports = { c };" } },
  { name: "index_resolution_and_nesting", files: { "pkg/index.ts": "export const idx = 1;", "pkg/deep/x.ts": 'import { idx } from "..";\nimport { idx as i2 } from "../index";\nexport const x = () => idx + i2;', "top.ts": 'import { idx } from "./pkg";\nexport const t = idx;' } },
  { name: "skip_dirs_and_externals", files: { "src/a.ts": 'import { n } from "../node_modules/x/index.ts";\nimport z from "zod";\nexport const a = () => n + z;', "node_modules/x/index.ts": "export const n = 1;", "dist/b.ts": "export const b = 1;" } },
  { name: "self_and_method_refs", files: { "s.ts": "export class A { m() { return A; } n() { return this.m(); } static make() { return new A(); } }\nexport function A2() { return A; }\nexport const rec = () => rec();" } },
  { name: "unicode_identifiers", files: { "u.ts": "export function é() { return ü; }\nexport const ü = 1;\nexport class Ñ { ñ() { return é(); } }" } },
  { name: "type_positions", files: { "t.ts": 'import type { Opts } from "./o.ts";\nexport type Alias = Opts & { k: Opts };\nexport function take(o: Opts): Alias { return o as Alias; }', "o.ts": "export interface Opts { a: number }" } },
];
const sg_out: any[] = [];
for (const t of symTrees) {
  const root = build(t);
  const loader = t.unavailable ? () => null : sg.loadTs;
  const table: Record<string, unknown> = {};
  for (const rel of cg.listSourceFiles(root)) table[rel] = parseTable(rel, readFileSync(join(root, rel), "utf8"));
  const built = canonGraph(sg.buildSymbolGraph(root, loader));
  const ingested = canonGraph(sg.ingestSymbolGraph(root, loader));
  const persisted = readIf(join(root, ".omp", "codegraph-symbol.json"));
  const loaded = sg.loadSymbolGraph(root);
  sg_out.push(scrub({ name: t.name, tree: t, unavailable: !!t.unavailable, table, built, ingested, persistedText: persisted, loaded: loaded && canonGraph(loaded) }, root));
  cleanup(root);
}

// ══ workspace_setup ══
const pkg = (o: unknown) => JSON.stringify(o);
const wsTrees: Tree[] = [
  { name: "empty" },
  { name: "missing", missing: true },
  { name: "junk_only", files: { "Thumbs.db": "j", ".DS_Store": "j", "desktop.ini": "j" } },
  { name: "node_react", files: { "package.json": pkg({ dependencies: { react: "^18" }, scripts: { dev: "vite", build: "vite build" } }) } },
  { name: "node_all_frameworks", files: { "package.json": pkg({ dependencies: { fastify: "1", react: "1" }, devDependencies: { electron: "1", svelte: "1", vue: "1", next: "1", express: "1" } }) } },
  { name: "node_malformed", files: { "package.json": "{nope" } },
  { name: "node_odd_shapes", files: { "package.json": pkg({ dependencies: ["react"], scripts: "x" }) } },
  { name: "node_null_json", files: { "package.json": "null" } },
  { name: "python_rust_go", files: { "requirements.txt": "", "Cargo.toml": "", "go.mod": "" } },
  { name: "jvm_dotnet", files: { "build.gradle.kts": "", "App.csproj": "", "x.sln": "" } },
  { name: "ruby_php_pom", files: { Gemfile: "", "composer.json": "", "pom.xml": "" } },
  { name: "src_code_no_manifest", files: { "src/main.py": "print()" } },
  { name: "src_upper_ext", files: { "lib/A.TS": "" } },
  { name: "src_no_code", files: { "src/readme.txt": "", "src/deep/a.ts": "", "other/a.ts": "" } },
  { name: "git_and_agents_dirs", dirs: [".git", ".agents"], files: { "a.txt": "" } },
  { name: "agents_md_file", files: { "AGENTS.md": "# a\n" } },
  { name: "agents_md_is_dir", dirs: ["AGENTS.md"], files: { ".agents": "file" } },
  { name: "unicode_names", files: { "ünï.txt": "", "日本/x.ts": "" } },
  { name: "many_entries_src", files: Object.fromEntries(Array.from({ length: 205 }, (_, i) => [`src/f${String(i).padStart(3, "0")}.txt`, ""])) },
  { name: "scripts_order", files: { "package.json": pkg({ scripts: { zeta: "1", alpha: "2", "b:c": "3" } }) } },
  { name: "preexisting_agents_files", files: { "AGENTS.md": "mine", ".agents/CONTEXT.md": "mine too" } },
  { name: "agents_path_is_file", files: { ".agents": "not a dir" } },
];
const ws_out: any = { profile: [] as any[], scaffold: [] as any[] };
const filesToRead = ["AGENTS.md", ".agents/README.md", ".agents/CONTEXT.md", ".agents/PROGRESS.md", ".agents/DECISIONS.md", ".agents/skills/SOURCES.md"];
for (const t of wsTrees) {
  const root = build(t);
  ws_out.profile.push(scrub({ name: t.name, tree: t, out: ws.profileWorkspace(root) }, root));
  cleanup(root);
  for (const purpose of ["app", "docs", "analysis", "other"] as const) for (const scan of [false, true]) {
    const r2 = build(t);
    const first = ws.scaffoldAgentsFramework(r2, { purpose, scan });
    const second = ws.scaffoldAgentsFramework(r2, { purpose, scan });
    const files: Record<string, string | null> = {};
    for (const f of filesToRead) files[f] = readIf(join(r2, ...f.split("/")));
    ws_out.scaffold.push(scrub({ name: t.name, tree: t, purpose, scan, first, second, files }, r2));
    cleanup(r2);
  }
}

// ══ update_progress ══
const W = { download: 900, verify: 100, ready: 0 };
type Call = [string, number, number, number, number];
const seq = (weights: typeof W, startMs: number, calls: Call[]) => {
  const p = new up.UpdateProgress(weights, startMs);
  return rec({ weights, startMs, calls }, calls.map(([ph, d, t, n, b]) => p.report(ph, d, t, n, b)));
};
const steady = (n: number, rate: number, total: number, step = 1000, busy = 0, from = 0): Call[] => Array.from({ length: n }, (_, i) => ["download", (from + i) * rate, total, (from + i) * step, busy] as Call);
const up_out = {
  report: [
    seq(W, 0, [["download", 450, 900, 100, 0], ["download", 900, 900, 200, 0], ["verify", 50, 100, 300, 0]]),
    seq({ download: 1, verify: 100, ready: 0 }, 0, [["download", 150, 300, 100, 0]]),
    seq(W, 0, [["download", 10, 900, 100, 0], ["ready", 0, 0, 200, 0]]),
    seq(W, 0, [["download", 0, 900, 0, 0], ["download", 5000, 900, 10, 0], ["download", -5, 900, 20, 0]]),
    seq(W, 0, [["download", 900, 900, 1000, 0], ["verify", 80, 100, 2000, 0], ["verify", 0, 100, 3000, 0], ["verify", 40, 100, 4000, 0], ["verify", 100, 100, 5000, 0]]),
    seq(W, 0, [["download", 600, 900, 1000, 0], ["download", 0, 900, 2000, 0], ["download", 450, 900, 3000, 0], ["download", 460, 9000, 4000, 0]]),
    seq(W, 0, [["verify", 50, 100, 1000, 0], ["download", 100, 900, 2000, 0]]),
    seq(W, 0, steady(8, 10, 900)),
    seq(W, 0, [["download", 0, 900, 0, 0], ["download", 60, 900, 6000, 0], ["download", 65, 900, 6500, 0], ["download", 70, 900, 7000, 0], ["download", 80, 900, 8000, 0], ["download", 90, 900, 9000, 0]]),
    seq({ download: 10000, verify: 0, ready: 0 }, 0, steady(12, 100, 10000)),
    seq({ download: 100000, verify: 0, ready: 0 }, 0, [...steady(11, 1000, 100000, 1000, 0.95), ...Array.from({ length: 4 }, (_, i) => ["download", 11000 + (i + 1) * 100, 100000, (11 + i) * 1000, 0.95] as Call)]),
    seq({ download: 100000, verify: 0, ready: 0 }, 0, [...steady(11, 1000, 100000, 1000, 0.75), ...Array.from({ length: 4 }, (_, i) => ["download", 11000 + (i + 1) * 100, 100000, (11 + i) * 1000, 0.75] as Call)]),
    seq({ download: 100000, verify: 0, ready: 0 }, 0, [...steady(11, 1000, 100000, 1000, 0), ...Array.from({ length: 4 }, (_, i) => ["download", 11000 + (i + 1) * 100, 100000, (11 + i) * 1000, 0.5] as Call)]),
    seq({ download: 0, verify: 0, ready: 0 }, 0, [["download", 0, 0, 0, 0], ["verify", 5, 0, 1, 0]]),
    seq({ download: 1000, verify: 0, ready: 0 }, 100000, [["download", 0, 1000, 100000, 0], ["download", 10, 1000, 101000, 0], ["download", 20, 1000, 102000, 0], ["download", 30, 1000, 103000, 0], ["download", 40, 1000, 104000, 0], ["download", 50, 1000, 105000, 0], ["download", 1000, 1000, 106000, 0]]),
    seq(W, 0, Array.from({ length: 10 }, (_, i) => ["download", 100, 900, i * 1000, 0] as Call)),
    seq(W, 5000, [["download", 1, 900, 5000, 0], ["download", 2, 900, 5500, 0], ["download", 3, 900, 6500, 0], ["download", 4, 900, 7500, 0], ["download", 5, 900, 8500, 0], ["download", 6, 900, 10000, 1]]),
    seq({ download: 1e9, verify: 5e8, ready: 0 }, 0, [["download", 3e8, 1e9, 1000, 0], ["verify", 1e8, 5e8, 2000, 0], ["verify", 2.5e8, 5e8, 3000.5, 0]]),
  ],
  eta_text: [0, 1, 999.5, 30000, 59000, 59999, 59999.999, 60000, 60001, 89999, 90000, 150000, 170000, 180000, 190000, 600000, 3600000, 5400000, 1e9, -1, -60000, 0.5, 1e27, 1e30, 1e300].map((ms) => rec(ms, up.etaText(ms))),
  cpu_busy: ((): Rec[] => {
    const c = (user: number, sys: number, idle: number, nice = 0, irq = 0) => ({ times: { user, nice, sys, idle, irq } });
    const cases: [any[], any[]][] = [
      [[c(0, 0, 0)], [c(0, 0, 1000)]], [[c(0, 0, 0)], [c(800, 200, 0)]], [[c(0, 0, 0), c(0, 0, 0)], [c(1000, 0, 0), c(0, 0, 1000)]], [[c(10000, 0, 0)], [c(10000, 0, 1000)]],
      [[c(5, 5, 5)], [c(5, 5, 5)]], [[], []], [[c(0, 0, 0)], []], [[], [c(100, 0, 0)]], [[c(0, 0, 0)], [c(1000, 0, 0), c(1000, 0, 0)]], [[c(500, 0, 0)], [c(100, 0, 0)]],
      [[c(0, 0, 0)], [c(0, 0, 500, 250, 250)]], [[c(1, 2, 3, 4, 5)], [c(11, 12, 13, 14, 15)]], [[c(0, 0, 0), c(0, 0, 0), c(0, 0, 0)], [c(30, 30, 40), c(0, 0, 100), c(100, 0, 0)]],
      [[c(0, 0, 0)], [c(333, 0, 667)]], [[c(1e12, 0, 1e12)], [c(1e12 + 3, 0, 1e12 + 1)]],
    ];
    return cases.map(([a, b]) => rec({ prev: a.map((x) => x.times), next: b.map((x) => x.times) }, up.cpuBusy(a, b)));
  })(),
};

// ══ update_schedule ══
const H = 3_600_000;
type Op = [string, ...unknown[]];
const script = (ops: Op[], start = 1_000_000) => {
  let t = start;
  const s = us.createUpdateSchedule(() => t);
  const outs = ops.map(([op, ...a]) => {
    if (op === "advance") { t += a[0] as number; return null; }
    const r = (s as any)[op](...a);
    return r === undefined ? null : r;
  });
  return rec({ start, ops }, outs);
};
const us_out = {
  compare_versions: ((): Rec[] => {
    const pairs: [string, string][] = [["1.0.0-alpha", "1.0.0-alpha.1"], ["1.0.0-alpha.1", "1.0.0-alpha.beta"], ["1.0.0-alpha.beta", "1.0.0-beta"], ["1.0.0-beta", "1.0.0-beta.2"], ["1.0.0-beta.2", "1.0.0-beta.11"], ["1.0.0-beta.11", "1.0.0-rc.1"], ["1.0.0-rc.1", "1.0.0"], ["2.9.0", "2.10.0"], ["1", "1.0.1"], ["1", "1.0.0"],
      ["v1.2.3", "1.2.3"], ["1.2.3+build5", "1.2.3+other"], ["1.2.3-beta+x", "1.2.3-beta"], ["1.a.3", "1.0.3"], ["", "0"], ["1.2.3-", "1.2.3"], ["1.2.3-a-b", "1.2.3-a-c"], ["1.5e1.0", "1.50.0"], ["1.0x10.0", "1.16.0"], ["2.8.1-beta.3", "2.8.1"], ["2.7.2-beta.7", "2.8.1"],
      ["10.0.0", "9.99.99"], ["1.2", "1.2.0.0"], ["1.2.0.1", "1.2"], ["01.02.03", "1.2.3"], ["1.2.3", "1.2.3-0"], ["1.2.3-0", "1.2.3-a"], ["1.2.3-1.2", "1.2.3-1.10"], ["1.2.3-a.b", "1.2.3-a"], ["1.2.3-A", "1.2.3-a"], ["vv1.0.0", "1.0.0"], ["1.0.0 ", "1.0.0"], [" 1.0.0", "1.0.0"], ["1.-1.0", "1.0.0"], ["1..2", "1.0.2"], ["1.2.3-\u00e9", "1.2.3-z"], ["1.1e400.0", "1.0.0"], ["+", ""], ["-", ""], ["1.2.3-+x", "1.2.3"], ["1e1", "10"], ["0b11", "3"], ["0o7", "7"], [".5", "0.5"], ["1.2.3-x\n.y", "1.2.3-x\n.z"], ["1.--2.0", "1.0.0"], ["1.0.0", "1.--2.0"], ["-+1", "0"], ["-+1", "-1"], ["+-1", "1"], ["--2", "2"], ["1.+-2.0", "1.0.0"], ["0x200000000000011", "0x200000000000010"], ["0x200000000000011", "0x200000000000012"], ["0x20000000000001", "0x20000000000002"], ["1.0.0-111111111111111111111111", "1.0.0-a"]];
    return pairs.map(([a, b]) => rec({ a, b }, us.compareVersions(a, b)));
  })(),
  scripts: [
    script([["noteChecked"], ["advance", 4 * H - 1], ["shouldCheck", "timer"], ["advance", 1], ["shouldCheck", "timer"], ["promptOpened"], ["promptClosed", "later"], ["advance", 24 * H - 1], ["canPrompt"], ["advance", 1], ["canPrompt"]]),
    script([["shouldCheck", "launch"], ["noteChecked"], ["advance", 60000], ["shouldCheck", "resume"], ["shouldCheck", "manual"], ["shouldCheck", "timer"]]),
    script([["noteChecked"], ["advance", 3 * H], ["noteChecked"], ["advance", 2 * H], ["shouldCheck", "timer"], ["nextCheckInMs"]]),
    script([["shouldCheck", "timer"], ["nextCheckInMs"], ["advance", 100 * H], ["shouldCheck", "timer"], ["nextCheckInMs"]]),
    script([["noteChecked"], ["nextCheckInMs"], ["advance", H], ["nextCheckInMs"], ["advance", 10 * H], ["nextCheckInMs"], ["shouldCheck", "timer"]]),
    script([["pending"], ["offerPending", "2.7.2-beta.7"], ["pending"], ["offerPending", "2.8.1"], ["offerPending", "2.8.1"], ["offerPending", "2.7.2-beta.7"], ["offerPending", "2.8.1-beta.3"], ["pending"], ["offerPending", "2.9.0"], ["offerPending", "2.10.0"], ["offerPending", "2.9.9"], ["pending"]]),
    script([["offerPending", "1.0.0-1" + "0".repeat(400)], ["offerPending", "1.0.0-2" + "0".repeat(400)], ["pending"], ["offerPending", "1.0.0-3" + "0".repeat(400)], ["pending"]]),
    script([["offerPending", "v2.0.0"], ["offerPending", "2.0.0"], ["pending"], ["offerPending", "2.0.1-rc.1"], ["pending"]]),
    script([["canPrompt"], ["promptOpened"], ["canPrompt"], ["canPrompt", true], ["promptClosed", "dismiss"], ["canPrompt"]]),
    script([["downloadStarted"], ["canPrompt"], ["canPrompt", true], ["downloadEnded"], ["canPrompt"]]),
    script([["downloadStarted"], ["downloadStarted"], ["downloadEnded"], ["canPrompt", true]]),
    script([["promptOpened"], ["promptClosed", "later"], ["canPrompt"], ["canPrompt", true], ["advance", 10 * H], ["promptOpened"], ["promptClosed", "later"], ["advance", 23 * H], ["canPrompt"], ["advance", H], ["canPrompt"]]),
    script([["noteChecked"], ["promptOpened"], ["promptClosed", "later"], ["advance", 4 * H], ["shouldCheck", "timer"], ["canPrompt"]]),
    script([["promptOpened"], ["promptClosed", "install"], ["canPrompt"], ["promptClosed", "later"], ["canPrompt"], ["advance", 24 * H], ["canPrompt"]]),
    script([["promptOpened"], ["promptClosed", "later"], ["downloadStarted"], ["advance", 25 * H], ["canPrompt"], ["downloadEnded"], ["canPrompt"], ["promptOpened"], ["canPrompt", true]]),
    script([["noteChecked"], ["advance", 4 * H + 5], ["nextCheckInMs"], ["shouldCheck", "launch"], ["noteChecked"], ["nextCheckInMs"]], 0),
    script([["advance", 5], ["noteChecked"], ["advance", -10], ["nextCheckInMs"], ["shouldCheck", "timer"]], 5),
  ],
};

// ══ git_broker ══
const WS = "C:\\Users\\U\\ws";
const REPO = "C:\\Users\\U\\repo";
const TOP = "C:\\Users\\U\\repo.lucid-worktrees\\fix-a1b2c3";
const LANE = "D:\\lanes\\lane-1";
const argvs: [string[], string?, string?][] = [
  [["status"]], [["st"]], [["lfs", "install"]], [["submodule", "update"]], [["-c", "core.fsmonitor=calc", "status"]], [["-C", "C:\\other", "status"]], [["--version"]], [["--version", "x"]], [[]], [["version"]],
  [["rebase", "-x", "calc", "main"]], [["rebase", "-ix", "calc", "main"]], [["rebase", "--exec=calc", "main"]], [["rebase", "-i", "main"]], [["grep", "-Ocalc", "x"]], [["grep", "--open-files-in-pager=calc", "x"]], [["grep", "-n", "x"]],
  [["clone", "-c", "core.fsmonitor=calc", "https://h/r"]], [["clone", "--config=core.fsmonitor=calc", "https://h/r"]], [["clone", "-u", "calc", "https://h/r"]], [["clone", "--template=t", "https://h/r"]], [["clone", "https://github.com/o/r.git", "vendor\\r"]], [["clone", "https://h/r", "C:\\elsewhere"]], [["clone", "https://h/r"]],
  [["fetch", "--upload-pack=calc", "origin"]], [["push", "--receive-pack=calc", "origin"]], [["pull", "--recurse-submodules"]], [["fetch", "--recursive"]], [["fetch", "--unsafe-paths"]], [["fetch", "--exec", "x"]], [["fetch", "origin"]], [["fetch", "--set-upstream"]], [["pull", "--set-upstream", "origin"]],
  [["commit", "-am", "x"]], [["log", "-x"]], [["push", "-u", "origin", "main"]], [["commit", "-qam", "C:\\x\\y"]], [["commit", "-m", "..\\..\\x"]], [["commit", "-F", "..\\..\\secret.txt"]], [["commit", "--message=D:\\x", "-a"]], [["commit", "-amend"]],
  [["diff", "--no-index", "C:\\Users\\U\\.ssh\\id_rsa", "a.txt"]], [["log", "--output=C:\\Users\\U\\AppData\\x.bat"]], [["format-patch", "-o", "..\\out", "HEAD~1"]], [["apply", "\\\\server\\share\\p.patch"]], [["diff", "--no-index", "D:secret", "a"]],
  [["add", "src\\a.ts", "docs/b.md"]], [["diff", "origin/main..HEAD", "--", "src"]], [["show", "HEAD:../x"], `${WS}\\src`], [["commit", "-m", "move C:\\temp handling"]], [["add", ".."], `${WS}\\sub`], [["add", ".."]], [["add", "a/b", "c\\d"]], [["add", "D:x"]], [["add", "c:x"]], [["add", "\\\\srv\\share\\f"]], [["add", "//srv/share/f"]], [["add", ":/src"]], [["add", ":(glob)x/y"]], [["add", ":!foo"]], [["add", "/abs"]], [["add", "\u00e9\\\u00fc.txt"]], [["log", "--", "..\\x"]], [["log", "--grep", "C:\\outside", "--author=D:\\x"]], [["log", "--format=%H", "-S", "D:\\z"]], [["log", "-G", "..\\x"]], [["add", "-A", "."]], [["add", "x", "--", "../../y"], `${WS}\\a\\b`],
  [["config", "user.email", "a@b"]], [["config", "--global", "user.name", "x"]], [["config", "--file=C:\\x", "a.b", "c"]], [["config", "--system", "a"]], [["config", "-e"]], [["config", "--blob=x", "a"]], [["config", "-f", "x", "a"]], [["branch", "-d", "old"]],
  [["remote"]], [["remote", "add", "origin", "https://h/r"]], [["remote", "add", "-f", "o", "https://h/r"]], [["remote", "add", "--fetch", "o", "u"]], [["remote", "show", "origin"]], [["remote", "prune", "origin"]], [["remote", "get-url", "origin"]], [["remote", "frobnicate"]], [["remote", "rm", "o"]], [["remote", "-v"]], [["remote", "update"]], [["remote", "set-head", "origin", "-a"]],
  [["push", "-u", "origin", "feature"]], [["push", "-u"]], [["push", "-fu", "origin"]], [["push", "--set-upstream"]], [["push", "--set-upstream", "-o", "ci.skip", "origin", "feat:dev"]], [["push", "--set-upstream", "origin", "a:b"]], [["push", "-ou", "origin"]], [["push", "origin"]], [["push", "-u", "--repo", "x", "origin", "main"]], [["push", "-u", "origin", "HEAD", "+x:y"]],
  [["checkout", "-b", "x", "origin/x"]], [["checkout", "--track", "origin/foo"]], [["checkout", "-t", "refs/remotes/up/dev"]], [["checkout", "--track"]], [["checkout", "--", "file"]], [["checkout", "a", "b"]], [["checkout", "--no-track", "-b", "q"]], [["checkout", "-B", "r", "origin/r"]], [["checkout", "main"]], [["checkout", "--track=direct", "origin/z"]],
  [["switch", "feature"]], [["switch", "-c", "y", "--no-track", "origin/y"]], [["switch", "-c", "n"]], [["switch", "--track", "origin/foo"]], [["switch", "--create", "k", "origin/k"]], [["switch", "-"]], [["switch", "--force-create", "f"]], [["switch", "-C"]], [["checkout", "-b"]],
  [["diff"]], [["rev-parse", "HEAD"]], [["ls-remote", "origin"]], [["init"]], [["status"], `${WS}\\sub\\deep`], [["status"], "C:\\Users\\U\\other"], [["status"], "relative"], [["add", "x"], `${WS}\\..\\ws\\a`], [["add", "\\\\?\\C:\\ws\\..\\..\\x"], "C:\\ws", "C:\\ws"], [["add", "\\\\.\\C:\\ws\\..\\..\\x"], "C:\\ws", "C:\\ws"],
];
const gb_out: any = {};
gb_out.plan_git_call = argvs.map(([argv, cwd, ws2]) => { const c = cwd ?? WS, w = ws2 ?? WS; const r = gb.planGitCall(argv, c, w); return rec({ argv, cwd: c, workspace: w }, r.ok ? { ok: true, plan: r.plan } : r); });
gb_out.arg_path = [
  "", "https://h/r", "HEAD", "main", "a/b", "..", "..x", "\\\\srv\\share\\f", "//srv/share", "D:\\x\\..\\y", "D:x", "c:x", "C:x\\y", "d:", ":/src", ":(glob)x/y", ":!foo", ":^bar/baz", "/abs", "\\abs", "C:/x/y", "c:\\x\\..\\..\\..", "a\\b", "a b", ".", "./x", ".hidden", "...", "..\\x", "HEAD:../x", "origin/main..HEAD", "git@host:path", "file:///x", "ssh://h/r", "mailto:x", "1:x", "\u00e9/\u00fc", ":(top)", ":(exclude)a/b", ":/", "\\\\?\\C:\\x", "\\\\.\\pipe\\x", "x:y", "http:/x", "C:\\x\\", "C:\\", "Z:\\a\\.\\b",
].map((v) => rec({ value: v, cwd: WS }, gb.argPath(v, WS)));
gb_out.arg_path.push(rec({ value: "d:x", cwd: "D:\\work" }, gb.argPath("d:x", "D:\\work")), rec({ value: "D:..\\x", cwd: "d:\\work\\sub" }, gb.argPath("D:..\\x", "d:\\work\\sub")), rec({ value: "x\\y", cwd: "\\\\srv\\share\\dir" }, gb.argPath("x\\y", "\\\\srv\\share\\dir")), rec({ value: "..", cwd: "C:\\" }, gb.argPath("..", "C:\\")));
gb_out.refused_config_key = ((): Rec[] => {
  const lists: string[][] = [
    ["core.repositoryformatversion", "core.filemode", "core.bare", "core.logallrefupdates", "core.symlinks", "core.ignorecase", "remote.origin.url", "remote.origin.fetch", "branch.master.remote", "branch.master.merge", "remote.my.fork.url"],
    [], ["core.fsmonitor"], ["core.bare", "core.hooksPath"], ["CORE.FileMode", "USER.Name"], ["core.bare", "b.bad", "a.bad"], ["core.bareX"], ["color.ui", "color.diff.new", "color.a.b.c"], ["remote.a.b.url", "branch.x/y.merge", "lfs.a.b.access"],
    ["credential.helper"], ["credential.https://h.helper"], ["filter.lfs.clean"], ["diff.x.textconv"], ["diff.external"], ["merge.x.driver"], ["include.path"], ["includeIf.gitdir:x.path"], ["alias.st"], ["remote.origin.uploadpack"], ["core.worktree"], ["extensions.worktreeconfig"], ["lfs.customtransfer.x.path"], ["submodule.x.update"], ["http.proxy"], ["core.sshCommand"], ["core.pager"], ["core.editor"],
    ["user.name", "user.email", "user.signingkey", "user.useConfigOnly", "init.defaultBranch", "pull.rebase", "push.default", "fetch.prune", "merge.ff", "rebase.autostash", "commit.gpgsign", "tag.gpgsign", "gc.auto", "maintenance.auto", "extensions.objectformat", "lfs.url", "advice.detachedHead", "status.short", "log.date", "diff.renames", "gui.x", "i18n.commitEncoding", "index.version", "feature.manyFiles", "checkout.workers", "rerere.enabled"],
    ["core.abbrev", "core.\u00e9"], ["remote..url"], ["remote.x.y.z.url"], ["branch.a.description", "branch.a.b.c.pushremote"], ["core.whitespace\n"], ["status.showUntrackedFiles", "core.sparseCheckoutCone", "color.diff", "color.", ""],
  ];
  return lists.map((l) => rec(l, gb.refusedConfigKey(l)));
})();
gb_out.forced_config = [["C:\\t\\nohooks", null], ["h", "http://127.0.0.1:9"], ["", null], ["", ""], ["a b", "http://p:1"], ["\u00e9", null], ["C:\\x", "https://u:p@h"], ["/unix/hooks", "http://[::1]:80"], ["h", "x=y"], ["h;", " "], ["h", "\u00fc"]].map(([h, p]) => rec({ hooksDir: h, proxyUrl: p }, gb.forcedConfig({ hooksDir: h, proxyUrl: p })));
gb_out.broker_env = ((): Rec[] => {
  const bases: Record<string, string>[] = [{}, { Path: "C:\\x", GIT_DIR: "C:\\evil", git_config_parameters: "'core.fsmonitor=calc'", HTTPS_PROXY: "http://evil", NO_PROXY: "*" }, { A: "1", http_proxy: "x", ALL_PROXY: "x", gitx: "keep", GITHUB_TOKEN: "k", Git_Dir: "x", GIT: "y", no_proxy: "n", ALL_proxy: "q", HTTP_PROXY: "p", https_proxy: "s" }, { GIT_TERMINAL_PROMPT: "1", PAGER: "less", GIT_PAGER: "more", GIT_EDITOR: "vim", GIT_SEQUENCE_EDITOR: "vim", EDITOR: "vim", HTTPS_PROXY: "x" }, { "\u00e9": "\u00fc", " ": "sp" }];
  const opts: any[] = [{ gitDir: null, workTree: null, proxyUrl: null }, { gitDir: "G", workTree: "W", proxyUrl: null }, { gitDir: "G", commonDir: "C", workTree: "W", proxyUrl: "http://p" }, { gitDir: "G", workTree: null, proxyUrl: "http://p" }, { gitDir: null, commonDir: "C", workTree: "W", proxyUrl: null }, { gitDir: "G", commonDir: null, workTree: "W", proxyUrl: null }, { gitDir: "", workTree: "W", proxyUrl: null }, { gitDir: "G", workTree: "", proxyUrl: "" }];
  const out: Rec[] = [];
  for (const b of bases) for (const o of opts.slice(0, 4)) out.push(rec({ base: b, opts: o }, gb.brokerEnv(b, o)));
  for (const o of opts.slice(4)) out.push(rec({ base: bases[1], opts: o }, gb.brokerEnv(bases[1], o)));
  return out;
})();
gb_out.push_upstream_calls = ((): Rec[] => {
  const c: [string, string[], string | null][] = [["origin", [], "feat"], ["origin", ["HEAD", "+a:b", "refs/heads/c", ":gone"], "feat"], ["o", [], null], ["o", ["HEAD"], null], ["o", ["x:"], "c"], ["o", ["a:b:c"], "c"], ["o", ["refs/heads/a:refs/heads/b"], null], ["o", ["HEAD:HEAD"], "cur"], ["o", ["HEAD:refs/heads/x"], "cur"], ["o", ["x:HEAD"], "cur"], ["o", ["x:HEAD"], null], ["o", ["+HEAD"], "cur"], ["o", ["a", "b", "c"], "z"], ["o\u00e9", ["\u00fc"], null], ["o", ["refs/tags/t"], "c"], ["o", ["refs/heads/refs/heads/x"], null], ["o", [""], "c"], ["o", [":"], "c"], ["o", ["+"], "c"], ["", ["a"], null]];
  return c.map(([remote, refs, cur]) => rec({ up: { remote, refs }, current: cur }, gb.pushUpstreamCalls({ remote, refs }, cur)));
})();
gb_out.worktree_record = [[REPO, TOP], ["C:\\r\\", "C:\\r.lucid-worktrees\\a\\..\\s1\\"], ["C:\\r", "C:\\t\\s"], ["C:\\r", "C:\\t\\s\\"], ["C:/r", "C:/t/s"], ["C:\\r", "C:\\"], ["", ""], ["C:\\r", "relative\\s"], ["\\\\srv\\share\\r", "\\\\srv\\share\\t\\s"], ["C:\\r\\.", "C:\\t\\.\\s"], ["C:\\\u00e9", "C:\\\u00fc\\s"], ["C:\\r", "C:\\t\\s s"], ["C:\\a\\..\\r", "C:\\t\\..\\u\\s"]].map(([r, t]) => rec({ root: r, top: t }, gb.worktreeRecord(r, t)));
gb_out.is_engine_worktree = ((): Rec[] => {
  const w = gb.worktreeRecord(REPO, TOP);
  const vs: unknown[] = [w, { ...w, gitDir: "C:\\Users\\U\\secret\\.git" }, { ...w, commonDir: "C:\\Users\\U\\secret" }, null, "str", 5, [], {}, { top: "rel", gitDir: "x", commonDir: "y\\.git" }, { top: "C:\\t", gitDir: 1, commonDir: "C:\\r\\.git" }, { top: "C:\\t\\s", gitDir: "C:\\r\\.git\\worktrees\\s", commonDir: "C:\\r\\notgit" }, { top: "C:\\t\\s", gitDir: "C:\\R\\.GIT\\worktrees\\s", commonDir: "C:\\r\\.GIT" }, { top: "C:\\t\\s", gitDir: "C:\\r\\.git\\worktrees\\s", commonDir: "C:\\r\\.git" }, { top: "C:\\t\\s", gitDir: "C:\\r\\.git\\worktrees\\other", commonDir: "C:\\r\\.git" }, { top: "C:\\t\\s", gitDir: "C:\\r\\.git\\worktrees\\s" }, { top: "C:\\t\\s", gitDir: "C:\\r\\.git\\worktrees\\s", commonDir: "C:\\r\\.git", extra: 1 }, { top: "C:\\t\\s\\", gitDir: "C:\\r\\.git\\worktrees\\s", commonDir: "C:\\r\\.git" }, { top: "C:/t/s", gitDir: "C:\\r\\.git\\worktrees\\s", commonDir: "C:\\r\\.git" }, { top: "C:\\t\\s", gitDir: "C:/r/.git/worktrees/s", commonDir: "C:/r/.git" }, { top: "\\\\srv\\sh\\s", gitDir: "\\\\srv\\sh\\r\\.git\\worktrees\\s", commonDir: "\\\\srv\\sh\\r\\.git" }, { top: "C:\\t\\s", gitDir: "C:\\r\\.git\\worktrees\\s", commonDir: ".git" }];
  return vs.map((v) => rec(v, gb.isEngineWorktree(v)));
})();
gb_out.find_repo = ((): Rec[] => {
  const w = gb.worktreeRecord(REPO, TOP);
  const real: Record<string, string> = { [`${TOP}\\.git`]: "file", [`${REPO}\\.git`]: "dir", [`${REPO}\\.git\\worktrees`]: "dir", [`${REPO}\\.git\\worktrees\\fix-a1b2c3`]: "dir" };
  const MADE = "gitdir: C:/Users/U/repo/.git/worktrees/fix-a1b2c3\n";
  type C = { cwd: string; workspace: string; kinds: Record<string, string>; reads?: Record<string, string>; worktree?: unknown };
  const cases: C[] = [
    { cwd: `${WS}\\src\\a`, workspace: WS, kinds: { [`${WS}\\.git`]: "dir" } },
    { cwd: `${WS}\\src`, workspace: WS, kinds: { "C:\\Users\\U\\.git": "dir" } },
    { cwd: WS, workspace: WS, kinds: { [`${WS}\\.git`]: "file" } },
    { cwd: WS, workspace: WS, kinds: { [`${WS}\\.git`]: "reparse" } },
    { cwd: WS, workspace: WS, kinds: { [`${WS}\\.git`]: "dir", [`${WS}\\.git\\commondir`]: "file" } },
    { cwd: `${TOP}\\src`, workspace: TOP, kinds: real, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    { cwd: `${TOP}\\pkg\\a`, workspace: `${TOP}\\pkg`, kinds: real, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    ...["gitdir: C:/Users/U/secret/.git\n", "gitdir: C:/Users/U/repo/.git\n", "gitdir: ../../repo/.git/worktrees/other\n", "ref: nothing", "", "gitdir:\n", "gitdir:   C:/Users/U/repo/.git/worktrees/fix-a1b2c3   \n", "GITDIR: C:/Users/U/repo/.git/worktrees/fix-a1b2c3\n", "x\ngitdir: C:\\Users\\U\\repo\\.git\\worktrees\\FIX-A1B2C3\n", "gitdir: ..\\..\\repo\\.git\\worktrees\\fix-a1b2c3\n"].map((g): C => ({ cwd: TOP, workspace: TOP, kinds: real, reads: { [`${TOP}\\.git`]: g }, worktree: w })),
    { cwd: "C:\\Users\\U\\repo.lucid-worktrees\\other-d4e5f6", workspace: "C:\\Users\\U\\repo.lucid-worktrees\\other-d4e5f6", kinds: { "C:\\Users\\U\\repo.lucid-worktrees\\other-d4e5f6\\.git": "file" }, reads: { "C:\\Users\\U\\repo.lucid-worktrees\\other-d4e5f6\\.git": MADE }, worktree: w },
    { cwd: TOP, workspace: TOP, kinds: real, reads: { [`${TOP}\\.git`]: MADE }, worktree: null },
    { cwd: TOP, workspace: TOP, kinds: { ...real, [`${REPO}\\.git\\worktrees`]: "reparse" }, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    { cwd: TOP, workspace: TOP, kinds: { ...real, [`${REPO}\\.git\\worktrees\\fix-a1b2c3`]: undefined as any }, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    { cwd: TOP, workspace: TOP, kinds: { ...real, [`${REPO}\\.git`]: "reparse" }, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    { cwd: TOP, workspace: TOP, kinds: { ...real, [`${REPO}\\.git`]: "file" }, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    { cwd: TOP, workspace: TOP, kinds: { ...real, [`${REPO}\\.git\\worktrees\\fix-a1b2c3`]: "reparse" }, reads: { [`${TOP}\\.git`]: MADE }, worktree: w },
    { cwd: `${TOP}\\pkg`, workspace: `${TOP}\\pkg`, kinds: { [`${TOP}\\.git`]: "dir" }, worktree: w },
    { cwd: TOP, workspace: TOP, kinds: {}, worktree: w },
    { cwd: `${WS}\\a`, workspace: WS, kinds: {} },
    { cwd: `${WS}\\a\\b\\c`, workspace: WS, kinds: { [`${WS}\\a\\.git`]: "dir" } },
    { cwd: `${WS}\\a`, workspace: WS, kinds: { [`${WS}\\a\\.git`]: "dir", [`${WS}\\a\\.git\\commondir`]: "dir", [`${WS}\\.git`]: "dir" } },
    { cwd: `${WS}\\a`, workspace: WS, kinds: { [`${WS}\\.git`]: "reparse", [`${WS}\\a\\.git`]: "dir" } },
    { cwd: "C:\\Users\\U\\elsewhere", workspace: WS, kinds: { "C:\\Users\\U\\elsewhere\\.git": "dir" } },
    { cwd: "C:\\", workspace: "C:\\", kinds: { "C:\\.git": "dir" } },
    { cwd: `${WS}\\x`, workspace: `${WS}\\X`, kinds: { [`${WS}\\.git`]: "dir" } },
  ];
  return cases.map((c) => {
    const kinds: Record<string, string> = Object.fromEntries(Object.entries(c.kinds).filter(([, v]) => v !== undefined));
    const io = { kind: (p: string) => (kinds[p] as any) ?? null, ...(c.reads ? { read: (p: string) => c.reads![p] ?? null } : {}) };
    const r = gb.findRepo(c.cwd, c.workspace, io, c.worktree ?? null);
    return rec({ cwd: c.cwd, workspace: c.workspace, kinds, reads: c.reads ?? null, hasRead: !!c.reads, worktree: c.worktree ?? null }, r);
  });
})();
gb_out.broker_scope = ((): Rec[] => {
  const folders: Record<string, { folder: string; worktree: unknown }> = { "lane-1": { folder: LANE, worktree: null }, "lane-2": { folder: `${WS}\\sub`, worktree: null }, "lane-3": { folder: "C:\\Users\\U\\repo.lucid-worktrees\\fix-a1b2c3", worktree: gb.worktreeRecord(REPO, TOP) } };
  const calls: [string | null, string, string][] = [["lane-1", "lane-1", `${LANE}\\pkg`], ["lane-1", "lane-1", LANE], ["lane-1", "lane-1", `${WS}\\repo`], ["lane-1", "x", WS], ["lane-1", "x", `${LANE}\\..\\..\\Users\\U\\ws`], ["lane-2", "lane-2", WS], ["lane-2", "lane-2", `${WS}\\sub\\a`], ["lane-9", "lane-9", LANE], [null, "master", `${WS}\\repo`], [null, "lane-2", `${WS}\\repo`], [null, "lane-1", LANE], [null, "unknown", WS], [null, "", WS], ["lane-1", "x", "pkg\\a"], ["lane-1", "x", "..\\x"], ["lane-3", "lane-3", `${TOP}\\src`], ["lane-3", "lane-3", TOP], ["lane-3", "lane-3", "C:\\Users\\U\\repo"], ["lane-1", "x", `${LANE.toLowerCase()}\\a`], ["lane-1", "x", ""], ["lane-1", "x", "."], ["lane-1", "x", "\\\\srv\\share"]];
  return calls.map(([laneId, target, cwd]) => rec({ laneId, target, cwd, folders, mainWorkspace: WS }, gb.brokerScope({ laneId, target, cwd }, (id: string) => folders[id] ?? null, WS)));
})();
gb_out.refused_git_call = ([[["push"], "why"], [[], "w"], [["a", "b"], "w"], [["status"], ""], [["\u00e9"], "\u00fc"], [["--version"], "multi\nline"], [["x"], "a b c"], [[""], "e"], [["config", "--global"], "no way"], [["clone", "u"], "reason: x"], [["log"], "\u{1F600}"]] as [string[], string][]).map(([a, w]) => {
  const r = gb.refusedGitCall(a, w);
  return rec({ args: a, why: w }, { ...r, stdout: Array.from(r.stdout) });
});

// ── write ──
const countOf = (o: any): Record<string, number> => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, Array.isArray(v) ? v.length : Object.values(v as object).reduce((n: number, x: any) => n + (Array.isArray(x) ? x.length : 0), 0)]));
const out = {
  today: TODAY, frozen_ms: FIXED_MS,
  design_doc: dd_out,
  code_graph: cg_out,
  symbol_graph: sg_out,
  workspace_setup: ws_out,
  update_progress: up_out,
  update_schedule: us_out,
  git_broker: gb_out,
};
const dest = resolve(import.meta.dir, "..", "tests", "fixtures", "differential.json");
mkdirSync(dirname(dest), { recursive: true });
// em/en dashes are written as JSON escapes so no dash character appears in the repo
writeFileSync(dest, (JSON.stringify(out, null, 1) + "\n").replace(/\u2014/g, "\\u2014").replace(/\u2013/g, "\\u2013"));
console.log("wrote", dest, JSON.stringify({ design_doc: countOf(dd_out), update_progress: countOf(up_out), update_schedule: countOf(us_out), git_broker: countOf(gb_out), cg_trees: cg_out.per_tree.length, sym_trees: sg_out.length, ws_profile: ws_out.profile.length, ws_scaffold: ws_out.scaffold.length }));
