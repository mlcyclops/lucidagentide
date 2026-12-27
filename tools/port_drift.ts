// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/port_drift.ts: names every Rust port whose TypeScript source moved on. Reads the source lines of the
// PORTING.md files (form: docs/parity/README.md, "Which TypeScript a port copied"), compares each blob with the
// same path at a git ref, and lists the ported modules that have no line. Report only: it exits 0 whatever it
// finds, and non-zero only when it cannot look. No network.
// Usage: bun tools/port_drift.ts [ref, default origin/master] [--since <base>: only crates changed since it]
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { parseArgs } from "node:util";
import { gitExe } from "../harness/runs/sandbox_exec.ts";

const NAMED = /(?<![\w/.-])[\w./-]+?\.(?:tsx|ts|mjs|js|css)\b/g;
const SOURCE = /(?<![\w/.-])(?:desktop|harness)\/[\w./-]+?\.(?:tsx|ts|mjs|js|css)\b/g;
const BLOB = /\b[0-9a-f]{40}\b/g;
const NOT_PORTED = /\|\s*not ported\b/i;
const MAX_COMMITS = 20;
const STATES = ["current", "changed", "moved", "deleted", "unrecorded"] as const;

interface Entry {
  state: (typeof STATES)[number];
  scope: string; // folder of the PORTING.md, or the crate for an unrecorded module
  path: string;
  copied?: string;
  note?: string;
  commits?: string[];
}

const { values, positionals } = parseArgs({ options: { since: { type: "string" } }, allowPositionals: true });
const ref = positionals[0] ?? "origin/master";

let root = process.cwd();
function git(...args: string[]): string {
  // A fixed length: git picks one by the number of objects it holds, which a clone without blobs has fewer of.
  return execFileSync(gitExe(), ["-C", root, "-c", "core.abbrev=9", ...args], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }).trim();
}
root = git("rev-parse", "--show-toplevel");
const at = git("rev-parse", "--verify", "--short", `${ref}^{commit}`);

const tree = new Map<string, string>();
for (const line of git("ls-tree", "-r", ref, "--", "desktop", "harness").split("\n")) {
  const [meta, path] = line.split("\t");
  if (meta && path) tree.set(path, meta.split(" ")[2] ?? "");
}
// Where a bare file name (`bridge.ts`) or a Rust file's stem points, when exactly one module answers to it.
const byName = new Map<string, string[]>();
for (const path of tree.keys()) {
  if (!path.startsWith("desktop/") || /\.(test|d)\.tsx?$/.test(path)) continue;
  const name = basename(path);
  const keys = /\.tsx?$/.test(name) ? [name, name.replace(/\.tsx?$/, "")] : [name];
  for (const key of keys) byName.set(key, [...(byName.get(key) ?? []), path]);
}
const only = (name: string) => (byName.get(name)?.length === 1 ? byName.get(name) : undefined) ?? [];

const crateOf = (file: string) => /^native\/(?:crates\/)?[^/]+/.exec(file)?.[0];
const sourcesIn = (text: string) => [...new Set(text.match(SOURCE) ?? [])].filter((p) => !p.includes(".test."));

const files = git("ls-files", "--", "native").split("\n");
const lines = new Map<string, Entry>(); // key: scope, path, blob
const known = new Set<string>(); // "crate path" with a line, ported or not
const documented = new Set<string>(); // crates with a PORTING.md
for (const file of files) {
  const crate = crateOf(file);
  if (!crate || basename(file) !== "PORTING.md") continue;
  documented.add(crate);
  for (const line of readFileSync(join(root, file), "utf8").split("\n")) {
    const [path, second] = sourcesIn(line);
    if (!path || second) continue;
    const [copied, other] = [...new Set(line.match(BLOB) ?? [])];
    if (NOT_PORTED.test(line)) known.add(`${crate} ${path}`);
    else if (copied && !other) {
      known.add(`${crate} ${path}`);
      lines.set(`${dirname(file)} ${path} ${copied}`, { state: "current", scope: dirname(file), path, copied });
    }
  }
}

// A ported module is a source that a module header (`//!`) names, by path or by a file name only one desktop/
// module has, or, in a native/crates crate with a PORTING.md whose header names no script at all, the desktop/
// module with the Rust file's own name. Each one without a line in its crate is listed. A crate outside
// native/crates counts once it has a PORTING.md.
const unrecorded = new Map<string, Entry>();
for (const file of files) {
  const crate = crateOf(file);
  if (!crate || !file.endsWith(".rs") || !file.includes("/src/")) continue;
  const inWorkspace = crate.startsWith("native/crates/");
  if (!inWorkspace && !documented.has(crate)) continue;
  const header = readFileSync(join(root, file), "utf8").split("\n").filter((l) => l.startsWith("//!")).join("\n");
  const named: string[] = header.match(NAMED) ?? [];
  let sources = [...sourcesIn(header), ...named.filter((n) => !n.includes("/")).flatMap(only)];
  const stem = basename(file, ".rs");
  if (!named.some((n) => /\.tsx?$/.test(n)) && inWorkspace && documented.has(crate) && !["lib", "main", "mod"].includes(stem)) sources = only(stem);
  for (const path of sources) {
    if (!known.has(`${crate} ${path}`)) unrecorded.set(`${crate} ${path}`, { state: "unrecorded", scope: crate, path });
  }
}

/** Where a path that is gone from the ref went, or that it was deleted. */
function gone(entry: Entry): void {
  const removal = git("log", "-1", "--no-renames", "--diff-filter=D", "--format=%H", ref, "--", entry.path);
  if (!removal) {
    entry.state = "deleted";
    entry.note = `never in ${ref}`;
    return;
  }
  const renamed = git("diff-tree", "-r", "-M", "--no-commit-id", "--name-status", removal)
    .split("\n")
    .map((l) => l.split("\t"))
    .find(([status, from]) => status?.startsWith("R") && from === entry.path);
  entry.state = renamed ? "moved" : "deleted";
  entry.note = renamed ? `now ${renamed[2]}` : undefined;
  entry.commits = [git("log", "-1", "--oneline", removal)];
}

/** The commits that touched a changed path after the one that brought in the copied blob. */
function changed(entry: Entry): void {
  entry.state = "changed";
  // The oldest commit whose diff of this path has the copied blob on either side, as `--find-object` picks them.
  // Read from `--raw`: `--find-object` reads file contents, which a clone without blobs fetches one by one.
  let commit = "";
  let introduced = "";
  const history = git("log", "--full-history", "--diff-merges=first-parent", "--no-renames", "--raw", "--no-abbrev", "--format=%H", ref, "--", entry.path);
  for (const line of history.split("\n")) {
    if (!line.startsWith(":")) commit = line || commit;
    else if (entry.copied && line.split(" ").slice(2, 4).includes(entry.copied)) introduced = commit;
  }
  if (!introduced) {
    entry.note = `the copied blob is not in ${ref} history`;
    return;
  }
  entry.commits = git("log", "--oneline", "--no-merges", `${introduced}..${ref}`, "--", entry.path).split("\n").filter(Boolean);
}

for (const entry of lines.values()) {
  const now = tree.get(entry.path);
  if (!now) gone(entry);
  else if (now !== entry.copied) changed(entry);
}

const all = [...lines.values(), ...unrecorded.values()].sort((a, b) => a.scope.localeCompare(b.scope) || a.path.localeCompare(b.path));
let shown = all;
console.log(`port drift against ${ref} (${at})`);
if (values.since) {
  const touched = new Set(git("diff", "--name-only", `${values.since}...HEAD`).split("\n").map(crateOf));
  shown = all.filter((e) => touched.has(crateOf(`${e.scope}/`)));
  console.log(`only the crates changed since ${values.since}: ${shown.length} of ${all.length} modules`);
}
for (const e of shown) {
  const copied = e.copied ? ` (copied ${e.copied.slice(0, 10)})` : "";
  console.log(`${e.state.padEnd(10)} ${e.scope}  ${e.path}${copied}${e.note ? `: ${e.note}` : ""}`);
  for (const c of e.commits?.slice(0, MAX_COMMITS) ?? []) console.log(`    ${c}`);
  const more = (e.commits?.length ?? 0) - MAX_COMMITS;
  if (more > 0) console.log(`    and ${more} more`);
}
console.log(STATES.map((s) => `${all.filter((e) => e.state === s).length} ${s}`).join(", "));
