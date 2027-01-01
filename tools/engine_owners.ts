// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Check for docs/parity/engine-owners.json (rules: docs/parity/README.md, "Engine owners"): every engine route and
// every engine state file has exactly one owner group, and the table names nothing that is gone.
// Routes are read from desktop/dev.ts and every handler it hands a request path to. State files are tied to the
// modules that write or delete: all of them in the import closure of desktop/dev.ts, plus every data file name
// those modules spell out. A way of testing a path that this file cannot read is an error, never skipped.
// No dependencies: the CI job that runs it installs none.
// Run: bun tools/engine_owners.ts [--list] (exit 1 and one line per problem).

import { existsSync, readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { covers, parseTable, type Table, TABLE } from "../desktop/engine_owners.ts";

export { covers, type Group, ownerOf, parseTable, type Table, TABLE } from "../desktop/engine_owners.ts";
const ENTRY = "desktop/dev.ts";

/** Modules that match the write patterns but own no state file. */
export const NOT_OWNING: Record<string, string> = {
  "desktop/atomic_file.ts": "write helper; the caller's file",
  "desktop/git_broker.ts": "removes only the helper file the same call created inside .git",
  "harness/memory/db.ts": "DuckDB opener; the caller's database",
  "tools/web/data.ts": "opens the database read-only",
  "harness/telemetry/events.ts": "NDJSON sink; the caller's file",
  "desktop/editor.ts": "saves the user's own project files",
  "desktop/workspace_setup.ts": "scaffolds the user's own project files",
  "desktop/common_lock.ts": "lock files, which stay empty and mean nothing by themselves",
  "desktop/crash_dumps.ts": "only Electron main calls the pruning",
  "desktop/cred_vault.ts": "written by Electron main; the engine imports its helpers",
  "desktop/cred_engine_client.ts": "runs in Electron main",
  "harness/security/trust_propagation.ts": "written by the gate in the omp child; the engine imports its labels",
};

/** Data file names engine modules spell out that are no state of the engine. */
export const NOT_STATE: Record<string, string> = {
  "settings.json": "omp's settings in a project, read for its shell rules",
  "changes.jsonl": "omp's own record of changed files in a session folder; the engine only skips it",
  ":(exclude)*.lock": "a git pathspec",
  "Thumbs.db": "a file the project scan skips",
  "package.json": "read to tell what a project or plugin is",
  "composer.json": "read to tell what a project is",
  "conversations.json": "a chat export the user imports",
  "MyActivity.json": "a chat export the user imports",
  "prod-grok-backend.json": "a chat export the user imports",
  "managed-config.json": "the administrator writes it",
  "lucid-plugin.json": "inside a plugin package",
  "index.json": "inside a plugin package",
  "engine-owners.json": "this table; the engine reads it",
  "spec.json": "inside an exported agent bundle",
  "manifest.json": "inside a package or a browser extension",
  "hub-endpoint.json": "the meetings hub writes it",
  "installs.json": "omp writes it",
  "omp-plugins.lock.json": "omp writes it",
  "installed_plugins.json": "omp writes it",
  "acp-session-handles.json": "omp writes it",
  "mcp-session.json": "Drift writes it",
  "lucid-app.lock": "the lock of the app, not of an engine",
  "settings-file.lock": "the lock for one change of the settings file, taken by whoever writes it",
  "design.json": "a file name ending in a type table",
  "lucid-pack-keys.json": "the user places it",
  "lucid-registry-keys.json": "the user places it",
  "lucid-taint.jsonl": "the gate in the omp child writes it",
  ".meta.json": "Electron main writes it",
  "*.meta.json": "Electron main writes it",
  "migrated-*.json": "Electron main writes it",
  ".lucidhistory.json": "the name of a file the user downloads",
  "lucid-audit-test-*.jsonl": "test sink",
  "lucid-blocks-test-*.jsonl": "test sink",
};

/** Modules that write files of a group without asking engine_owners.ts whether this engine owns it, and why they need not. */
export const NOT_ASKING: Record<string, string> = {
  "desktop/creator_editor.ts": "writes through the object dev.ts gives it, and that asks",
  "desktop/creator_image.ts": "writes through the object dev.ts gives it, and that asks",
  "desktop/creator_jobs.ts": "writes through the object dev.ts gives it, and that asks",
  "desktop/creator_library.ts": "writes through the object dev.ts gives it, and that asks",
  "desktop/creator_mixer.ts": "writes through the object dev.ts gives it, and that asks",
  "desktop/creator_openfilm.ts": "writes through the object dev.ts gives it, and that asks",
  "desktop/eval_metrics_log.ts": "only POST /api/eval/report calls it, a route of the same group, which an engine without the group refuses",
  "desktop/settings_store.ts": "has parts of its own (docs/parity/settings-path.md); the engine refuses to start when they do not fit the table",
  "desktop/vault_destinations.ts": "a private folder for each call; every engine pushes the secrets that it stored itself",
  "desktop/engine_vault.ts": "every engine writes it, under a lock of its own",
  "desktop/network_whitelist.ts": "every engine writes the whitelist, under the lock of the file",
};

// ---------------------------------------------------------------- tokens

export interface Token { k: "id" | "str" | "tpl" | "re" | "punct" | "num"; v: string; line: number }

/** Tokens of a TypeScript source: comments dropped; a template literal is one token with `*` for each `${...}`. */
export function tokens(src: string): Token[] {
  const out: Token[] = [];
  let i = 0, line = 1;
  const skip = (n: number) => { for (let e = i + n; i < e && i < src.length; i++) if (src[i] === "\n") line++; };
  const quoted = (q: string): string => {
    let v = "";
    for (skip(1); i < src.length && src[i] !== q; ) {
      if (src[i] === "\\") { v += src[i + 1] ?? ""; skip(2); } else { v += src[i]; skip(1); }
    }
    skip(1);
    return v;
  };
  const template = (): string => {
    let v = "";
    for (skip(1); i < src.length && src[i] !== "`"; ) {
      if (src[i] === "\\") { v += src[i + 1] ?? ""; skip(2); }
      else if (src.startsWith("${", i)) { skip(2); run(true); v += "*"; }
      else { v += src[i]; skip(1); }
    }
    skip(1);
    return v;
  };
  const regexAllowed = () => {
    const t = out[out.length - 1];
    if (!t) return true;
    if (t.k === "punct") return t.v !== ")" && t.v !== "]" && t.v !== "}";
    return t.k === "id" && /^(return|typeof|case|of|in|throw|else|do|yield|await)$/.test(t.v);
  };
  /** Tokenize to the end, or (inside `${`) to the brace that closes it, keeping nothing from inside. */
  const run = (nested: boolean) => {
    const keep = out.length;
    let depth = 0;
    while (i < src.length) {
      const c = src[i]!;
      const push = (k: Token["k"], v: string, at = line) => out.push({ k, v, line: at });
      if (c === "\n" || c === " " || c === "\t" || c === "\r") { skip(1); continue; }
      if (src.startsWith("//", i)) { while (i < src.length && src[i] !== "\n") i++; continue; }
      if (src.startsWith("/*", i)) { const e = src.indexOf("*/", i + 2); skip((e < 0 ? src.length : e + 2) - i); continue; }
      if (c === '"' || c === "'") { const at = line; push("str", quoted(c), at); continue; }
      if (c === "`") { const at = line; push("tpl", template(), at); continue; }
      if (c === "/" && regexAllowed()) {
        let j = i + 1;
        for (let cls = false; j < src.length && (src[j] !== "/" || cls) && src[j] !== "\n"; j++) {
          if (src[j] === "\\") j++;
          else if (src[j] === "[") cls = true;
          else if (src[j] === "]") cls = false;
        }
        push("re", src.slice(i + 1, j));
        for (i = j + 1; /[a-z]/.test(src[i] ?? ""); i++);
        continue;
      }
      const word = /^[A-Za-z_$#\u0080-\uffff][\w$\u0080-\uffff]*/.exec(src.slice(i, i + 200));
      if (word) { push("id", word[0]); i += word[0].length; continue; }
      const num = /^\d[\w.]*/.exec(src.slice(i, i + 60));
      if (num) { push("num", num[0]); i += num[0].length; continue; }
      const p = /^(===|!==|\.\.\.|=>|==|!=|&&|\|\||\?\?|\?\.|.)/.exec(src.slice(i, i + 3))![0];
      if (nested && p === "{") depth++;
      if (nested && p === "}" && depth-- === 0) { i++; break; }
      push("punct", p);
      i += p.length;
    }
    if (nested) out.length = keep;
  };
  run(false);
  return out;
}

const is = (t: Token | undefined, v: string) => t !== undefined && t.v === v && (t.k === "punct" || t.k === "id");
const lit = (t: Token | undefined) => t !== undefined && (t.k === "str" || t.k === "tpl");

/** For every bracket token the index of its partner, else -1. */
function pairs(ts: Token[]): number[] {
  const partner = new Array<number>(ts.length).fill(-1);
  const open: number[] = [];
  ts.forEach((t, i) => {
    if (t.k !== "punct") return;
    if (t.v === "(" || t.v === "{" || t.v === "[") open.push(i);
    else if (t.v === ")" || t.v === "}" || t.v === "]") {
      const o = open.pop();
      if (o !== undefined) { partner[o] = i; partner[i] = o; }
    }
  });
  return partner;
}

// ---------------------------------------------------------------- sources

export type Sources = Map<string, Token[]>;

function localImport(root: string, from: string, spec: string): string | null {
  if (!spec.startsWith(".")) return null;
  const p = posix.join(posix.dirname(from), spec);
  for (const f of [p, `${p}.ts`]) if (f.endsWith(".ts") && existsSync(join(root, f))) return f;
  return null;
}

/** The engine: desktop/dev.ts and every local module it imports at run time, directly or not. */
export function closure(root: string, entry = ENTRY): Sources {
  const seen: Sources = new Map();
  const todo = [entry];
  while (todo.length) {
    const file = todo.pop()!;
    if (seen.has(file)) continue;
    const ts = tokens(readFileSync(join(root, file), "utf8"));
    seen.set(file, ts);
    ts.forEach((t, i) => {
      if (t.k !== "str") return;
      const prev = ts[i - 1];
      const dynamic = is(prev, "(") && is(ts[i - 2], "import");
      if (!dynamic && !is(prev, "from") && !is(prev, "import")) return;
      if (is(prev, "from")) { // `import type` and `export type` load nothing
        let j = i - 2;
        while (j >= 0 && !is(ts[j], "import") && !is(ts[j], "export")) j--;
        if (is(ts[j + 1], "type")) return;
      }
      const dep = localImport(root, file, t.v);
      if (dep) todo.push(dep);
    });
  }
  return seen;
}

/** The local name -> [module, exported name] of every named import of `file`. */
function namedImports(root: string, file: string, ts: Token[]): Map<string, [string, string]> {
  const out = new Map<string, [string, string]>();
  const partner = pairs(ts);
  ts.forEach((t, i) => {
    if (!is(t, "import") || !is(ts[i + 1], "{")) return;
    const end = partner[i + 1]!;
    const from = ts[end + 2];
    if (!from || from.k !== "str") return;
    const mod = localImport(root, file, from.v) ?? from.v;
    for (let j = i + 2; j < end; j++) {
      if (ts[j]!.k !== "id" || is(ts[j], "type")) continue;
      if (is(ts[j + 1], "as")) { out.set(ts[j + 2]!.v, [mod, ts[j]!.v]); j += 2; }
      else out.set(ts[j]!.v, [mod, ts[j]!.v]);
    }
  });
  return out;
}

// ---------------------------------------------------------------- routes

export interface Routes { routes: Map<string, string>; dispatch: Set<string>; problems: string[] }

/** `^\/api\/jobs\/([a-z]+)\/wake$` -> `/api/jobs/*\/wake`; null for a regex this cannot say as a path pattern. */
export function regexPattern(re: string): string | null {
  if (!re.startsWith("^") || !re.endsWith("$")) return null;
  const s = re.slice(1, -1)
    .replace(/\((\[(?:\\.|[^\]])*\](?:\+|\*|\{\d+(?:,\d*)?\})?)\)/g, "$1")
    .replace(/\[(?:\\.|[^\]])*\](?:\+|\*|\{\d+(?:,\d*)?\})/g, "*")
    .replace(/\\([/.\-])/g, "$1");
  return /^\/[\w\-./*]*$/.test(s) ? s : null;
}

/** The members of `const NAME = [..]` or `new Set([..])`, optionally `.map((x) => \`prefix${x}\`)`; follows imports. */
function stringList(root: string, sources: Sources, file: string, name: string): string[] | null {
  const ts = sources.get(file);
  if (!ts) return null;
  const partner = pairs(ts);
  for (let i = 0; i < ts.length; i++) {
    if (!is(ts[i], "const") || ts[i + 1]?.v !== name) continue;
    let j = i + 2;
    while (j < ts.length && !is(ts[j], "=")) j++;
    while (j < ts.length && !is(ts[j], "[")) { if (is(ts[j], ";")) return null; j++; }
    const end = partner[j]!;
    const items = ts.slice(j + 1, end).filter((t) => !is(t, ","));
    if (!items.every((t) => t.k === "str")) return null;
    let template = "*";
    if (is(ts[end + 1], ".") && is(ts[end + 2], "map")) {
      const found = ts.slice(end + 3, partner[end + 3]!).find((t) => t.k === "tpl");
      if (!found) return null;
      template = found.v;
    }
    return items.map((t) => template.replace("*", t.v));
  }
  const imported = namedImports(root, file, ts).get(name);
  return imported ? stringList(root, sources, imported[0], imported[1]) : null;
}

/** The keys of `const NAME = { "a": .., "b": .. }`; null when there is none or a key is no string literal. */
function objectKeys(ts: Token[], name: string): string[] | null {
  const partner = pairs(ts);
  for (let i = 0; i < ts.length; i++) {
    if (!is(ts[i], "const") || ts[i + 1]?.v !== name) continue;
    let j = i + 2;
    while (j < ts.length && !is(ts[j], "=")) j = partner[j]! > j ? partner[j]! + 1 : j + 1; // past the type
    if (!is(ts[j + 1], "{")) return null;
    const keys: string[] = [];
    for (let k = j + 2; k < partner[j + 1]!; k++) {
      if (ts[k]!.k !== "str" || !is(ts[k + 1], ":")) return null;
      keys.push(ts[k]!.v);
      for (k += 2; k < partner[j + 1]! && !is(ts[k], ","); k++) if (partner[k]! > k) k = partner[k]!;
    }
    return keys;
  }
  return null;
}

function stringConst(root: string, sources: Sources, file: string, name: string): string | null {
  const ts = sources.get(file);
  if (!ts) return null;
  for (let i = 0; i < ts.length; i++) {
    if (!is(ts[i], "const") || ts[i + 1]?.v !== name) continue;
    let j = i + 2;
    while (j < ts.length && !is(ts[j], "=") && !is(ts[j], ";")) j++;
    return ts[j + 1]?.k === "str" ? ts[j + 1]!.v : null;
  }
  const imported = namedImports(root, file, ts).get(name);
  return imported ? stringConst(root, sources, imported[0], imported[1]) : null;
}

const SELECTING = new Set(["endsWith", "match", "matchAll", "includes", "indexOf", "split", "search", "localeCompare", "at", "charAt", "substring", "toLowerCase"]);

/** Every `METHOD /path` the engine dispatches on, with the `file:line` that first names it. */
export function readRoutes(root: string, sources: Sources): Routes {
  const routes = new Map<string, string>();
  const problems: string[] = [];
  const dispatch = new Set<string>();
  const done = new Set<string>();

  /** Read tokens `from..to` of `file`, where `v` holds the request path. */
  const scan = (file: string, ts: Token[], from: number, to: number, v: string) => {
    dispatch.add(file);
    const partner = pairs(ts);
    const imports = namedImports(root, file, ts);
    /** Blocks already owned by one exact route: a test inside them only tells its cases apart. */
    const owned: [number, number][] = [];
    const where = (i: number) => `${file}:${ts[i]!.line}`;
    const unread = (i: number, what: string) => problems.push(`${where(i)}: ${what} on the request path is a test this check cannot read; use ===, startsWith, a list's includes or a handler(req, ${v}), or teach tools/engine_owners.ts`);

    /** The `(` of the `if` condition around token i, if any. */
    const condition = (i: number): number => {
      for (let j = i - 1, depth = 0; j >= from; j--) {
        if (is(ts[j], ")")) depth++;
        else if (is(ts[j], "(")) { if (depth > 0) depth--; else if (is(ts[j - 1], "if")) return j; }
        else if (depth === 0 && (is(ts[j], "{") || is(ts[j], "}") || is(ts[j], ";"))) return -1;
      }
      return -1;
    };
    const methodsOf = (open: number): string[] => {
      const found: string[] = [];
      for (let j = open; j < partner[open]!; j++) {
        if (is(ts[j], "method") && is(ts[j + 1], "===") && ts[j + 2]?.k === "str") found.push(ts[j + 2]!.v);
      }
      return found;
    };
    const add = (i: number, path: string, exact: boolean, assigned?: string) => {
      let open = condition(i);
      // `const m = re.exec(p); if (m && req.method === "POST")`: the method is in the next condition on m.
      if (open < 0 && assigned) {
        for (let j = i; j < to; j++) if (is(ts[j], "if") && is(ts[j + 1], "(") && ts[j + 2]?.v === assigned) { open = j + 1; break; }
      }
      const methods = open < 0 ? [] : methodsOf(open);
      for (const m of methods.length ? methods : ["ANY"]) if (!routes.has(`${m} ${path}`)) routes.set(`${m} ${path}`, where(i));
      // a condition that also takes a prefix owns more than one route, so its block is read like any other
      if (exact && open >= 0 && !ts.slice(open, partner[open]!).some((t) => t.v === "startsWith")) {
        const body = partner[open]! + 1;
        if (is(ts[body], "{")) owned.push([body, partner[body]!]);
      }
    };
    const handler = (i: number, name: string) => {
      const imported = imports.get(name);
      const target = imported ? imported[0] : file;
      const real = imported ? imported[1] : name;
      const tts = sources.get(target);
      const at = tts ? tts.findIndex((t, j) => t.v === real && is(tts[j - 1], "function") && is(tts[j + 1], "(")) : -1;
      if (!tts || at < 0) return void problems.push(`${where(i)}: handler ${name} gets the request path but its source was not found`);
      const tp = pairs(tts);
      // the second parameter's name
      let j = at + 2, depth = 0;
      for (; j < tp[at + 1]!; j++) {
        if (is(tts[j], "(") || is(tts[j], "{") || is(tts[j], "<") || is(tts[j], "[")) depth++;
        else if (is(tts[j], ")") || is(tts[j], "}") || is(tts[j], ">") || is(tts[j], "]")) depth--;
        else if (depth === 0 && is(tts[j], ",")) break;
      }
      const param = tts[j + 1]?.v;
      let body = tp[at + 1]! + 1;
      while (body < tts.length && !(is(tts[body], "{") && tts[tp[body]! + 1]?.v !== "{" && tts[tp[body]! + 1]?.v !== ">")) {
        body = tp[body]! > body ? tp[body]! + 1 : body + 1; // skip the return type
      }
      const key = `${target}#${real}`;
      if (!param || body >= tts.length) return void problems.push(`${where(i)}: cannot read handler ${name} in ${target}`);
      if (done.has(key)) return;
      done.add(key);
      scan(target, tts, body, tp[body]!, param);
    };

    for (let i = from; i < to; i++) {
      const t = ts[i]!;
      // a request or URL handed on for someone else to route
      if (t.k === "id" && is(ts[i + 1], "(") && ((ts[i + 2]?.v === "req" && is(ts[i + 3], ",") && ts[i + 4]?.v === "url" && !is(ts[i + 5], ".")) || (ts[i + 2]?.v === v && ts[i + 3]?.v === "," && ts[i + 4]?.v === "req"))) unread(i, `${t.v}(...)`);
      if (t.v === "pathname" && is(ts[i - 1], ".") && (is(ts[i + 1], "===") || is(ts[i + 1], "!==") || is(ts[i + 1], "."))) unread(i, "url.pathname");
      if (t.k !== "id" || t.v !== v || is(ts[i - 1], ".")) continue;
      const prev = ts[i - 1], next = ts[i + 1];
      if (is(prev, ",") && ts[i - 2]?.v === "req" && is(ts[i - 3], "(") && ts[i - 4]?.k === "id") { handler(i, ts[i - 4]!.v); continue; }
      const owns = owned.some(([a, b]) => i > a && i < b);
      if (is(prev, "(") && is(ts[i - 2], "switch")) {
        const body = partner[i - 1]! + 1;
        for (let j = body; j < partner[body]!; j++) if (is(ts[j], "case")) {
          const path = lit(ts[j + 1]) ? ts[j + 1]!.v : stringConst(root, sources, file, ts[j + 1]?.v ?? "");
          if (path === null) unread(j, `case ${ts[j + 1]?.v}`);
          else add(j + 1, path, false);
        }
        continue;
      }
      if (is(next, "===") || is(next, "!==") || is(prev, "===") || is(prev, "!==")) {
        const other = is(next, "===") || is(next, "!==") ? ts[i + 2] : ts[i - 2];
        const path = lit(other) ? other!.v : other?.k === "id" ? stringConst(root, sources, file, other.v) : null;
        if (owns) continue;
        if (path === null) unread(i, `a comparison with ${other?.v}`);
        else add(i, path, is(next, "===") || is(prev, "==="));
        continue;
      }
      if (owns) continue;
      if (is(next, "==") || is(next, "!=") || is(prev, "==") || is(prev, "!=")) { unread(i, "=="); continue; }
      if (is(next, ".")) {
        const method = ts[i + 2]?.v ?? "";
        if (method === "startsWith") {
          const arg = ts[i + 4];
          if (!lit(arg)) unread(i, "startsWith with a computed prefix");
          // a negated test is a guard, and "/api/" is the token gate: neither is a route
          else if (!is(prev, "!") && arg!.v !== "/api/") add(i, `${arg!.v}**`, false);
        } else if (method === "replace") add(i, "/**", false); // the static file fallback turns the path into a file name
        else if (SELECTING.has(method)) unread(i, `.${method}`);
        continue;
      }
      if (is(prev, "(")) {
        const callee = ts[i - 2];
        if (callee && (callee.v === "test" || callee.v === "exec") && is(ts[i - 3], ".")) {
          const re = ts[i - 4];
          const pattern = re?.k === "re" ? regexPattern(re.v) : null;
          if (pattern === null) unread(i, `.${callee.v}`);
          else add(i, pattern, true, is(ts[i - 5], "=") && is(ts[i - 7], "const") ? ts[i - 6]!.v : undefined);
          continue;
        }
        if (callee && (callee.v === "includes" || callee.v === "has" || callee.v === "get") && is(ts[i - 3], ".")) {
          const list = stringList(root, sources, file, ts[i - 4]!.v);
          if (!list) unread(i, `${ts[i - 4]!.v}.${callee.v}`);
          else for (const path of list) add(i, path, false);
          continue;
        }
      }
      if (is(prev, "[") && is(next, "]") && ts[i - 2]?.k === "id") {
        // `KEYS[p]` over an object whose keys are all routes declares those routes
        const keys = objectKeys(ts, ts[i - 2]!.v);
        if (!keys?.every((k) => k.startsWith("/api/"))) unread(i, `the lookup ${ts[i - 2]!.v}[...]`);
        else for (const path of keys) add(i, path, false);
      }
    }
  };

  const entry = sources.get(ENTRY);
  const decl = entry ? entry.findIndex((t, i) => is(t, "url") && is(entry[i + 1], ".") && is(entry[i + 2], "pathname") && is(entry[i - 1], "=")) : -1;
  if (!entry || decl < 0) return { routes, dispatch, problems: [`${ENTRY}: no \`const p = url.pathname\` to read routes from`] };
  const partner = pairs(entry);
  let open = decl;
  for (let depth = 0; open >= 0; open--) {
    if (is(entry[open], "}")) depth++;
    else if (is(entry[open], "{") && depth-- === 0) break;
  }
  scan(ENTRY, entry, decl + 3, partner[open]!, entry[decl - 2]!.v);

  // every /api/ string in a route file names a route the reader found (catches e.g. `Bun.serve({ routes })`)
  const paths = [...routes.keys()].map((k) => k.slice(k.indexOf(" ") + 1));
  for (const file of dispatch) {
    for (const t of sources.get(file)!) {
      if (!lit(t) || !t.v.startsWith("/api/") || t.v === "/api/") continue;
      const known = paths.some((p) => covers(p, t.v) || covers(t.v, p) || (t.v.endsWith("/") && p.startsWith(t.v)));
      if (!known) problems.push(`${file}:${t.line}: "${t.v}" is no route this check found`);
    }
  }
  // a module that compares /api/ paths but that no request path is handed to
  for (const [file, ts] of sources) {
    if (dispatch.has(file)) continue;
    const at = ts.findIndex((t, i) => lit(t) && t.v.startsWith("/api/") && t.v !== "/api/" && (is(ts[i - 1], "===") || is(ts[i - 1], "!==") || is(ts[i - 1], "case") || (is(ts[i - 2], "startsWith") && is(ts[i - 1], "("))));
    if (at >= 0) problems.push(`${file}:${ts[at]!.line}: tests "${ts[at]!.v}" but dev.ts hands it no request path as handler(req, path)`);
  }
  return { routes, dispatch, problems };
}

// ---------------------------------------------------------------- state files

const FS_WRITES = new Set(["writeFileSync", "writeFile", "appendFileSync", "appendFile", "writeSync", "renameSync", "rename", "copyFileSync", "copyFile", "cpSync", "cp", "rmSync", "rm", "unlinkSync", "unlink", "rmdirSync", "rmdir", "truncateSync", "truncate", "ftruncateSync", "createWriteStream", "symlinkSync", "symlink", "linkSync", "link"]);

/** Method names that write or delete on any receiver: the engine hands file access to modules as an object. */
const INJECTED_WRITES = new Set(["writeFile", "writeFileSync", "writeText", "writeBytes", "appendFile", "appendFileSync", "appendLine", "renameSync", "copyFileSync", "rmSync", "unlinkSync", "rmdirSync", "removeFile"]);

/** The first call in `ts` that writes, renames or deletes a file, as `name:line`; null when there is none. */
export function firstWrite(ts: Token[]): string | null {
  const fsNames = new Map<string, string>();
  const fsObjects = new Set<string>();
  const partner = pairs(ts);
  ts.forEach((t, i) => {
    if (t.k !== "str" || !/^(node:)?fs(\/promises)?$/.test(t.v)) return;
    let j = i - 1;
    while (j >= 0 && !is(ts[j], "import")) j--;
    if (is(ts[j + 1], "{")) {
      for (let k = j + 2; k < partner[j + 1]!; k++) {
        if (ts[k]!.k !== "id") continue;
        const local = is(ts[k + 1], "as") ? ts[k + 2]!.v : ts[k]!.v;
        fsNames.set(local, ts[k]!.v);
        if (is(ts[k + 1], "as")) k += 2;
      }
    } else if (is(ts[j + 1], "*")) fsObjects.add(ts[j + 3]!.v);
    else if (ts[j + 1]?.k === "id") fsObjects.add(ts[j + 1]!.v);
  });
  for (let i = 0; i < ts.length; i++) {
    const t = ts[i]!;
    if (t.k !== "id" || !is(ts[i + 1], "(")) continue;
    const dotted = is(ts[i - 1], ".");
    const object = dotted ? ts[i - 2]!.v : "";
    const fsName = dotted ? (fsObjects.has(object) ? t.v : "") : (fsNames.get(t.v) ?? "");
    const hit = `${t.v}:${t.line}`;
    if (FS_WRITES.has(fsName)) return hit;
    if (fsName === "openSync" || fsName === "open") {
      const args = ts.slice(i + 2, partner[i + 1]!);
      const flag = args.find((a, k) => is(args[k - 1], ","));
      // no flag and "r" only read; a computed flag counts as writing
      if (flag && !(flag.k === "str" && flag.v === "r") && !args.some((a) => a.v === "O_RDONLY")) return hit;
      continue;
    }
    if (dotted && INJECTED_WRITES.has(t.v)) return hit;
    if (!dotted && (t.v === "writeAtomic" || t.v === "writeFileAtomic" || t.v === "replaceFile")) return hit;
    if (dotted && ((object === "Bun" && t.v === "write") || t.v === "writer" || (object === "Db" && t.v === "open") || (object === "DuckDBInstance" && t.v === "create"))) return hit;
    if (!dotted && is(ts[i - 1], "new") && (t.v === "Database" || t.v === "Telemetry")) return hit;
  }
  return null;
}

const DATA_NAME = /\.(json|jsonl|ndjson|duckdb|db|lock|enc)$/;

/** Data file names spelled out in `ts`: a literal's last path segment, `*` for computed parts. */
export function dataNames(ts: Token[]): [string, number][] {
  const out: [string, number][] = [];
  ts.forEach((t, i) => {
    if (!lit(t) || /\s/.test(t.v) || is(ts[i - 1], "from") || is(ts[i - 1], "import")) return;
    const name = t.v.slice(Math.max(t.v.lastIndexOf("/"), t.v.lastIndexOf("\\")) + 1);
    // a bare extension (".json") is a suffix test, not a file
    if (DATA_NAME.test(name) && !/^[.*_-]*\.[a-z]+$/.test(name)) out.push([name, t.line]);
  });
  return out;
}

// ---------------------------------------------------------------- check

export function compareRoutes(table: Table, found: Map<string, string>): string[] {
  const problems: string[] = [];
  const owner = new Map<string, string>();
  for (const g of table.groups) {
    for (const r of g.routes) {
      const other = owner.get(r);
      if (other) problems.push(`${r}: in two groups, ${other} and ${g.name}`);
      owner.set(r, g.name);
    }
  }
  for (const [r, at] of found) if (!owner.has(r)) problems.push(`${r} (${at}): no group; add it to one in ${TABLE}`);
  for (const [r, g] of owner) if (!found.has(r)) problems.push(`${r}: group ${g} names it but the engine has no such route`);
  return problems;
}

export function compareFiles(table: Table, sources: Sources, notOwning = NOT_OWNING, notState = NOT_STATE): string[] {
  const problems: string[] = [];
  const entries = table.groups.flatMap((g) => g.files.map((f) => ({ ...f, group: g.name })));
  const tail = (file: string) => file.replace(/\/\*\*$/, "").split(/[:/]/).pop()!;
  entries.forEach((a, i) => {
    for (const b of entries.slice(i + 1)) {
      if (a.file === b.file || (a.group !== b.group && (covers(a.file, b.file) || covers(b.file, a.file)))) problems.push(`${b.file}: claimed twice, by ${a.group} and ${b.group}`);
    }
  });
  const writers = new Map<string, string>();
  for (const [file, ts] of sources) {
    const hit = firstWrite(ts);
    if (hit && !(file in notOwning)) writers.set(file, hit);
  }
  const claimed = new Set(entries.flatMap((e) => e.by));
  for (const [file, hit] of writers) if (!claimed.has(file)) problems.push(`${file} writes or deletes files (${hit}) and no group's file names it in "by"`);
  for (const module of claimed) if (!writers.has(module)) problems.push(`${module}: named in "by" but it is not an engine module that writes`);
  const literals = [...sources.values()].flatMap((ts) => ts.filter((t) => lit(t)).map((t) => t.v));
  for (const e of entries) {
    const fixed = tail(e.file).split("*").filter(Boolean);
    if (!fixed.every((part) => literals.some((l) => l.includes(part)))) problems.push(`${e.file}: no engine module spells "${tail(e.file)}" any more`);
  }
  const used = new Set<string>();
  for (const [file, ts] of sources) {
    for (const [name, line] of dataNames(ts)) {
      if (name in notState) { used.add(name); continue; }
      // an entry for a whole folder or for every `*.ext` in one claims no name: a new file must be listed
      if (!entries.some((e) => !e.file.endsWith("/**") && !/^\*\.\w+$/.test(tail(e.file)) && (covers(tail(e.file), name) || covers(name, tail(e.file))))) problems.push(`${file}:${line}: the data file "${name}" has no group`);
    }
  }
  for (const name of Object.keys(notState)) if (!used.has(name)) problems.push(`tools/engine_owners.ts: NOT_STATE lists "${name}" which no engine module spells`);
  for (const file of Object.keys(notOwning)) if (!sources.has(file) || !firstWrite(sources.get(file)!)) problems.push(`tools/engine_owners.ts: NOT_OWNING lists ${file} which is not an engine module that writes`);
  return problems;
}

/** Every module that writes a file of a group asks `mustOwn("<group>")` or `owns("<group>")`, and nobody asks for a group
 *  the table does not have. The center is not given up (engine_owners.ts), so its writers need not ask. */
export function compareGuards(table: Table, sources: Sources, notAsking = NOT_ASKING): string[] {
  const problems: string[] = [];
  const names = new Set(table.groups.map((g) => g.name));
  const asked = new Map<string, Set<string>>();
  for (const [file, ts] of sources) {
    const groups = new Set<string>();
    ts.forEach((t, i) => {
      if (t.k !== "id" || (t.v !== "mustOwn" && t.v !== "owns") || !is(ts[i + 1], "(") || is(ts[i - 1], "function") || is(ts[i - 1], ".")) return;
      const arg = ts[i + 2];
      if (arg?.k !== "str") { if (file !== "desktop/engine_owners.ts") problems.push(`${file}:${t.line}: ${t.v}() needs the group's name spelled out`); }
      else if (!names.has(arg.v)) problems.push(`${file}:${t.line}: ${t.v}("${arg.v}") names no group of the table`);
      else groups.add(arg.v);
    });
    asked.set(file, groups);
  }
  for (const g of table.groups) {
    if (g.name === "center") continue;
    for (const module of new Set(g.files.flatMap((f) => f.by))) {
      if (!(module in notAsking) && !asked.get(module)?.has(g.name)) problems.push(`${module} writes files of the group ${g.name} and never calls mustOwn("${g.name}") or owns("${g.name}")`);
    }
  }
  return problems;
}

/** Groups that share a process's memory, so one program must own them all: the fleet goal's agents are the lanes, and
 *  scheduled jobs run on them. */
export const TOGETHER: readonly (readonly string[])[] = [["fleet", "fleet-goal", "jobs"]];
/** Groups the Rust engine may own only when it also owns another: [the one, what it needs]. A share hosted by the
 *  TypeScript engine cannot act on lanes the Rust engine has. */
export const NEEDS: readonly (readonly [string, string])[] = [["fleet", "share-host"]];

export function compareNeeds(table: Table, needs = NEEDS): string[] {
  const owner = new Map(table.groups.map((g) => [g.name, g.owner]));
  return needs.flatMap(([one, other]) => owner.get(one) !== "rust" || owner.get(other) === "rust" ? []
    : [`group "${one}" cannot be rust while "${other}" is not; change ${TABLE}`]);
}

export function compareTogether(table: Table, together = TOGETHER): string[] {
  const owner = new Map(table.groups.map((g) => [g.name, g.owner]));
  return together.flatMap((names) => {
    const owners = names.map((name) => `${name}: ${owner.get(name) ?? "no such group"}`);
    const one = new Set(names.map((name) => owner.get(name))).size === 1 && owner.has(names[0]!);
    return one ? [] : [`groups that change owner together differ (${owners.join(", ")}); change them in one step in ${TABLE}`];
  });
}

export function check(root: string): string[] {
  const path = join(root, TABLE);
  if (!existsSync(path)) return [`${TABLE}: missing`];
  const { table, problems } = parseTable(readFileSync(path, "utf8"));
  if (!table) return problems;
  const sources = closure(root);
  const read = readRoutes(root, sources);
  return [...read.problems, ...compareTogether(table), ...compareNeeds(table), ...compareRoutes(table, read.routes), ...compareFiles(table, sources), ...compareGuards(table, sources)];
}

if (import.meta.main) {
  const root = join(import.meta.dir, "..");
  if (process.argv.includes("--list")) {
    const sources = closure(root);
    const read = readRoutes(root, sources);
    for (const [r, at] of read.routes) console.log(`${r}\t${at}`);
    console.log(`# ${read.routes.size} routes, ${new Set([...read.routes.keys()].map((k) => k.split(" ")[1])).size} paths, ${read.dispatch.size} route files, ${sources.size} engine modules`);
    for (const [file, ts] of sources) { const hit = firstWrite(ts); if (hit) console.log(`writes\t${file}\t${hit}`); }
    for (const [file, ts] of sources) for (const [name] of dataNames(ts)) console.log(`name\t${name}\t${file}`);
    for (const p of read.problems) console.log(p);
  } else {
    const problems = check(root);
    for (const p of problems) console.error(p);
    if (problems.length) { console.error(`engine owners: ${problems.length} problem(s)`); process.exit(1); }
    console.log("engine owners: every route and state file has one group");
  }
}
