// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { check, closure, compareFiles, compareGuards, compareNeeds, compareRoutes, compareTogether, dataNames, firstWrite, ownerOf, parseTable, readRoutes, TABLE, tokens, type Table } from "./engine_owners.ts";

const repo = join(import.meta.dir, "..");
const made: string[] = [];
afterAll(() => { for (const d of made) rmSync(d, { recursive: true, force: true }); });

/** A throwaway repository holding `files`. */
function engine(files: Record<string, string>): string {
  const root = mkdtempSync(join(tmpdir(), "engine-owners-"));
  made.push(root);
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, name)), { recursive: true });
    writeFileSync(join(root, name), text);
  }
  return root;
}
const serve = (body: string, head = "") => `${head}
Bun.serve({ async fetch(req) {
  const url = new URL(req.url);
  const p = url.pathname;
${body}
  return new Response("not found", { status: 404 });
} });`;
const read = (files: Record<string, string>) => { const root = engine(files); return readRoutes(root, closure(root)); };

const table = (groups: Table["groups"]): Table => ({ version: 1, groups });
const group = (name: string, routes: string[] = [], files: Table["groups"][number]["files"] = []): Table["groups"][number] => ({ name, step: 1, owner: "typescript", routes, files });

describe("the repository", () => {
  const { table: real, problems } = parseTable(readFileSync(join(repo, TABLE), "utf8"));
  const found = readRoutes(repo, closure(repo)).routes;

  test("every route and state file has one group", () => {
    expect(problems).toEqual([]);
    expect(check(repo)).toEqual([]);
  }, 60_000);

  test("a route taken out of the table is reported", () => {
    const short = structuredClone(real!);
    const g = short.groups.find((x) => x.routes.includes("POST /api/security/approve"))!;
    g.routes = g.routes.filter((r) => r !== "POST /api/security/approve");
    expect(compareRoutes(short, found)).toEqual([expect.stringContaining("POST /api/security/approve (desktop/dev.ts:")]);
  });

  test("every route resolves to the group that lists it", () => {
    for (const g of real!.groups) {
      for (const r of g.routes) {
        const [method, path] = r.split(" ") as [string, string];
        expect(`${r} ${ownerOf(real!, method === "ANY" ? "PUT" : method, path.replaceAll("*", "x"))?.name}`).toBe(`${r} ${g.name}`);
      }
    }
  });
});

describe("reading routes", () => {
  test("a switch over constants in a handler", () => {
    const { routes, problems } = read({
      "desktop/dev.ts": serve("  const r = await handle(req, p); if (r) return r;", 'import { handle } from "./h.ts";'),
      "desktop/h.ts": 'export const A = "/internal/a";\nexport async function handle(req: Request, path: string): Promise<Response | null> {\n  switch (path) { case A: return x; case "/internal/b": return y; default: return null; }\n}',
    });
    expect(problems).toEqual([]);
    expect([...routes.keys()]).toEqual(expect.arrayContaining(["ANY /internal/a", "ANY /internal/b"]));
  });

  test("every form dev.ts and its handlers use", () => {
    const { routes, problems } = read({
      "desktop/dev.ts": serve(
        `
  if (p.startsWith("/api/") && p !== "/api/health") { if (!ok(req)) return new Response("no"); }
  // if (p === "/api/commented") return;
  if (p === "/api/health") return Response.json({ note: \`see /api/x \${p}\` });
  const more = await handleMore(req, p, {}); if (more) return more;
  if (p === "/api/one" && req.method === "POST") return new Response("1");
  if ((p === "/api/two" || p === "/api/three") && req.method === "POST") { const second = p === "/api/two"; return new Response(String(second)); }
  if (p === "/api/list" || p === "/api/list/search") { if (p === "/api/list/search") return new Response("s"); return new Response("l"); }
  if (p === ELSEWHERE) return new Response("c");
  if (p.startsWith("/files/") && (req.method === "GET" || req.method === "HEAD")) return new Response("f");
  if (/^\\/chunk-[\\w-]+\\.js$/.test(p)) { return new Response(chunks.get(p)); }
  const wake = /^\\/api\\/jobs\\/([A-Za-z0-9_-]{1,64})\\/wake$/.exec(p);
  if (wake && req.method === "POST") return new Response("w");
  const rel = p === "/" ? "index.html" : p.replace(/^\\/+/, "");`,
        `import { handleMore } from "./more.ts"; import { ELSEWHERE } from "./names.ts";`,
      ),
      "desktop/names.ts": `export const ELSEWHERE = "/api/elsewhere";`,
      "desktop/more.ts": `
export const LIST: readonly string[] = ["/api/more/a", "/api/more/b"];
const MAPPED = new Set(["x", "y"].map((r) => \`/api/more/\${r}\`));
const KEYS: Record<string, { n: string[] }> = { "/api/more/a": { n: [] } };
export async function handleMore(req: Request, path: string, ctx: { a: number }): Promise<Response | null> {
  if (!path.startsWith("/api/more")) return null;
  if (!LIST.includes(path) && !MAPPED.has(path)) return null;
  switch (path) { case "/api/more/c": return null; }
  const keys = KEYS[path];
  return inner(req, path);
}
function inner(req: Request, q: string): Response | null {
  if (q !== "/api/more/only") return null;
  return new Response(q.slice(1));
}`,
    });
    expect(problems).toEqual([]);
    expect([...routes.keys()].sort()).toEqual([
      "ANY /", "ANY /**", "ANY /api/elsewhere", "ANY /api/health", "ANY /api/list", "ANY /api/list/search",
      "ANY /api/more/a", "ANY /api/more/b", "ANY /api/more/c", "ANY /api/more/only", "ANY /api/more/x", "ANY /api/more/y",
      "ANY /chunk-*.js", "GET /files/**", "HEAD /files/**", "POST /api/jobs/*/wake", "POST /api/one", "POST /api/three", "POST /api/two",
    ]);
  });

  test.each([
    ["a suffix test", `if (p.endsWith("/x")) return new Response("x");`],
    ["a lookup table", `const h = handlers[p]; if (h) return h(req);`],
    ["a map of handlers", `const h = handlers.get(p); if (h) return h(req);`],
    ["a computed comparison", `if (p === prefix + "/x") return new Response("x");`],
    ["a computed prefix", `if (p.startsWith(prefix)) return new Response("x");`],
    ["a regex held in a variable", `if (pattern.test(p)) return new Response("x");`],
    ["a handler with no source", `const r = await handleGone(req, p); if (r) return r;`],
    ["a router given the whole URL", `const r = await router(req, url); if (r) return r;`],
    ["a second look at url.pathname", `if (url.pathname === "/hidden") return new Response("x");`],
    ["a route table beside the handler", `return Bun.serve({ routes: { "/api/table": () => new Response("x") } });`],
  ])("%s is an error, not silence", (_, body) => {
    expect(read({ "desktop/dev.ts": serve(body) }).problems).not.toEqual([]);
  });

  test("a module that tests /api/ paths without being handed the path is an error", () => {
    const { problems } = read({
      "desktop/dev.ts": serve(`const r = await take(req); if (r) return r;`, `import { take } from "./aside.ts";`),
      "desktop/aside.ts": `export async function take(req: Request) { return new URL(req.url).pathname === "/api/aside" ? new Response("x") : null; }`,
    });
    expect(problems).toEqual([expect.stringContaining(`desktop/aside.ts:1: tests "/api/aside"`)]);
  });

  test("the closure follows imports and re-exports, not type imports", () => {
    const root = engine({
      "desktop/dev.ts": `import "./a.ts"; export * from "./b.ts"; const c = await import("./c"); import type { T } from "./types.ts";`,
      "desktop/a.ts": `export type { U } from "./types.ts"; const s = "from ./never.ts";`,
      "desktop/b.ts": "", "desktop/c.ts": "", "desktop/types.ts": "", "desktop/never.ts": "",
    });
    expect([...closure(root).keys()].sort()).toEqual(["desktop/a.ts", "desktop/b.ts", "desktop/c.ts", "desktop/dev.ts"]);
  });
});

describe("state files", () => {
  test.each([
    `import { writeFileSync } from "node:fs"; writeFileSync(f, d);`,
    `import { rm as remove } from "node:fs/promises"; await remove(f);`,
    `import * as fs from "node:fs"; fs.unlinkSync(f);`,
    `import { openSync } from "node:fs"; openSync(f, "wx", 0o600);`,
    `await Bun.write(f, d);`,
    `const db = await Db.open(path);`,
    `io.writeText(path, text);`,
  ])("%s writes", (source) => expect(firstWrite(tokens(source))).not.toBeNull());

  test.each([
    `import { openSync } from "node:fs"; openSync(f, "r");`,
    `import { readFileSync } from "node:fs"; readFileSync(f); registry.rename(a, b); set.rm(x);`,
    `const db = await Db.openReadOnly(path); // writeFileSync(f, d)`,
  ])("%s only reads", (source) => expect(firstWrite(tokens(source))).toBeNull());

  test("data file names come from literals, with * for computed parts", () => {
    const names = dataNames(tokens("join(dir, `nonce-${port}.json`); join(d, \"a/b.jsonl\"); if (n.endsWith(\".json\")) x(\"not a name.json\");"));
    expect(names.map(([n]) => n)).toEqual(["nonce-*.json", "b.jsonl"]);
  });

  const files = {
    "desktop/dev.ts": `import "./store.ts";`,
    "desktop/store.ts": `import { writeFileSync } from "node:fs"; writeFileSync(join(dir, "store.json"), x);`,
  };
  const problems = (groups: Table["groups"], extra: Record<string, string> = {}) => {
    const root = engine({ ...files, ...extra });
    return compareFiles(table(groups), closure(root), {}, {});
  };
  const owned = { file: "omp:store.json", by: ["desktop/store.ts"] };

  test("claimed once is clean", () => expect(problems([group("a", [], [owned])])).toEqual([]));

  test("a module that starts writing needs a group", () => {
    expect(problems([group("a", [], [owned])], { "desktop/dev.ts": `import "./store.ts"; import "./fresh.ts";`, "desktop/fresh.ts": `import { rmSync } from "node:fs"; rmSync(x);` }))
      .toEqual([expect.stringContaining("desktop/fresh.ts writes or deletes files")]);
  });

  test("a new data file in a module that already writes needs a group, whatever pattern or folder entries exist", () => {
    const broad = [owned, { file: "omp:dir/*.json", by: ["desktop/store.ts"] }, { file: "omp:dir/**", by: ["desktop/store.ts"] }];
    expect(problems([group("a", [], broad)], { "desktop/store.ts": `${files["desktop/store.ts"]} writeFileSync(join("dir", "second.json"), x);` }))
      .toEqual([`desktop/store.ts:1: the data file "second.json" has no group`]);
  });

  test("two groups cannot own one file, or a file inside another's folder", () => {
    expect(problems([group("a", [], [owned]), group("b", [], [owned])])).toEqual([expect.stringContaining("claimed twice, by a and b")]);
    expect(problems([group("a", [], [{ file: "omp:box/**", by: ["desktop/store.ts"] }, owned]), group("b", [], [{ file: "omp:box/store.json", by: ["desktop/store.ts"] }])], { "desktop/dev.ts": `import "./store.ts"; const d = "box";` }))
      .toEqual([expect.stringContaining("claimed twice, by a and b")]);
  });

  test("a file or writer that is gone is reported", () => {
    expect(problems([group("a", [], [owned, { file: "omp:old.json", by: ["desktop/old.ts"] }])])).toEqual([
      expect.stringContaining("desktop/old.ts: named in"),
      expect.stringContaining(`no engine module spells "old.json"`),
    ]);
  });
});

describe("modules that write ask first", () => {
  const files = [{ file: "omp:a.json", by: ["desktop/a.ts"] }];
  const problems = (a: string, groups = [group("one", [], files), group("center", [], [{ file: "omp:c.json", by: ["desktop/c.ts"] }])], notAsking = {}): string[] => {
    const root = engine({ "desktop/dev.ts": `import "./a.ts"; import "./c.ts";\n${serve("")}`, "desktop/a.ts": a, "desktop/c.ts": 'writeFileSync("c.json", d);' });
    return compareGuards(table(groups), closure(root), notAsking);
  };

  test("a call for the module's own group will do, and the center need not ask", () => {
    expect(problems('mustOwn("one"); writeFileSync("a.json", d);')).toEqual([]);
    expect(problems('if (owns("one")) writeFileSync("a.json", d);')).toEqual([]);
  });
  test("none, one for another group, or a listed reason", () => {
    expect(problems('writeFileSync("a.json", d);')).toEqual([expect.stringContaining('desktop/a.ts writes files of the group one and never calls mustOwn("one")')]);
    expect(problems('mustOwn("center"); writeFileSync("a.json", d);')).toHaveLength(1);
    expect(problems('writeFileSync("a.json", d);', undefined, { "desktop/a.ts": "why" })).toEqual([]);
  });
  test("a name the table does not have, or one that is computed", () => {
    expect(problems('mustOwn("one"); mustOwn("two");')).toEqual([expect.stringContaining('"two") names no group')]);
    expect(problems('mustOwn("one"); mustOwn(name);')).toEqual([expect.stringContaining("spelled out")]);
  });
});

describe("table", () => {
  const ok = { version: 1, groups: [{ name: "a", step: 0, owner: "rust", routes: ["GET /api/x/*", "ANY /**"], files: [{ file: "data:x/**", by: ["desktop/x.ts"] }] }] };

  test("a well formed table parses", () => expect(parseTable(JSON.stringify(ok)).problems).toEqual([]));

  test.each([
    ["an unknown key", (t: typeof ok) => Object.assign(t.groups[0]!, { note: "x" })],
    ["a missing key", (t: typeof ok) => delete (t.groups[0] as Partial<(typeof ok)["groups"][number]>).files],
    ["an unknown owner", (t: typeof ok) => (t.groups[0]!.owner = "both")],
    ["a step out of range", (t: typeof ok) => (t.groups[0]!.step = 6)],
    ["a name used twice", (t: typeof ok) => t.groups.push(structuredClone(t.groups[0]!))],
    ["a route without a method", (t: typeof ok) => t.groups[0]!.routes.push("/api/x")],
    ["a ** in the middle", (t: typeof ok) => t.groups[0]!.routes.push("GET /api/**/x")],
    ["an unknown file root", (t: typeof ok) => (t.groups[0]!.files[0]!.file = "disk:x")],
    ["an absolute file path", (t: typeof ok) => (t.groups[0]!.files[0]!.file = "data:/x")],
    ["a file nobody writes", (t: typeof ok) => (t.groups[0]!.files[0]!.by = [])],
  ])("%s is refused", (_, spoil) => {
    const t = structuredClone(ok);
    spoil(t);
    expect(parseTable(JSON.stringify(t))).toEqual({ table: null, problems: expect.arrayContaining([expect.any(String)]) });
  });

  test("groups that change owner together and do not agree are reported", () => {
    const pair = [["a", "b"]];
    expect(compareTogether(table([group("a"), group("b")]), pair)).toEqual([]);
    const rust = { ...group("b"), owner: "rust" as const };
    expect(compareTogether(table([group("a"), rust]), pair)).toHaveLength(1);
    expect(compareTogether(table([group("a")]), pair)).toHaveLength(1);
  });

  test("a group the Rust engine may own only with another is reported without it", () => {
    const rust = (name: string) => ({ ...group(name), owner: "rust" as const });
    const needs = [["a", "b"]] as const;
    for (const fine of [[group("a"), group("b")], [rust("a"), rust("b")], [group("a"), rust("b")]]) expect(compareNeeds(table(fine), needs)).toEqual([]);
    expect(compareNeeds(table([rust("a"), group("b")]), needs)).toHaveLength(1);
  });

  test("a route in two groups, or one the engine does not have, is reported", () => {
    const found = new Map([["GET /api/x", "desktop/dev.ts:1"]]);
    expect(compareRoutes(table([group("a", ["GET /api/x"]), group("b", ["GET /api/x", "GET /api/gone"])]), found)).toEqual([
      "GET /api/x: in two groups, a and b",
      "GET /api/gone: group b names it but the engine has no such route",
    ]);
  });

  test("the most exact entry for the method owns a request", () => {
    const t = table([
      group("page", ["ANY /**"]),
      group("prefix", ["ANY /api/v/**", "POST /api/v/save"]),
      group("exact", ["ANY /api/v/job", "ANY /api/v/save", "GET /api/only"]),
    ]);
    const owner = (m: string, path: string) => ownerOf(t, m, path)?.name;
    expect([owner("GET", "/api/v/other"), owner("GET", "/api/v/job"), owner("POST", "/api/v/save"), owner("GET", "/api/v/save"), owner("GET", "/api/only"), owner("POST", "/api/only"), owner("GET", "/x/y")])
      .toEqual(["prefix", "exact", "prefix", "exact", "exact", "page", "page"]);
  });
});
