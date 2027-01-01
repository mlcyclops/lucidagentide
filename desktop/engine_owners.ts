// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/engine_owners.ts - which groups of routes and files this engine owns while the Rust engine runs beside it.
// docs/parity/engine-owners.json names the groups; the engine's start line (engine_handoff.ts, `owners`) says who owns
// each one for this run, and only `lucid-engine-rs` writes that field. Without it this engine owns everything and
// nothing here has an effect.
//
// A group this engine does not own: its requests are answered with an error that names the owner, the modules that write
// its files refuse (`mustOwn`), and its timers do not start (`owns`). Appending to the events, audit and blocks files and
// recording a new incident is always allowed. tools/engine_owners.ts checks that every module the table names asks.
//
// Node-safe and without packages: Electron main bundles modules that import it, and tools/engine_owners.ts runs in a CI
// job that installs nothing.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import type { FileLock } from "./common_lock.ts";

export const TABLE = "docs/parity/engine-owners.json";

export interface Group { name: string; step: number; owner: "typescript" | "rust"; routes: string[]; lent?: string[]; files: { file: string; by: string[] }[] }
export interface Table { version: 1; groups: Group[] }

const ROOTS = ["data", "settings", "personal", "omp", "agent", "home", "workspace", "temp", "os", "user"];
const ROUTE = /^(GET|HEAD|POST|PUT|PATCH|DELETE|ANY) (\/[\w.\-/*]*)$/;

const LENT = /^(GET|POST) \/[\w.\-/]*$/;
const lends = (route: string, lent: string): boolean => {
  const [m, p] = route.split(" ") as [string, string], [lm, lp] = lent.split(" ") as [string, string];
  return (m === lm || m === "ANY") && covers(p ?? "", lp);
};

/** Parse the table strictly: an unknown key, a wrong type or a malformed entry is a problem. */
export function parseTable(text: string): { table: Table | null; problems: string[] } {
  const problems: string[] = [];
  let json: unknown;
  try { json = JSON.parse(text); } catch (e) { return { table: null, problems: [`${TABLE}: not JSON: ${e instanceof Error ? e.message : String(e)}`] }; }
  const keys = (o: unknown, want: string[], at: string, may = ""): o is Record<string, unknown> => {
    const ok = typeof o === "object" && o !== null && !Array.isArray(o) && Object.keys(o).filter((k) => k !== may).sort().join() === [...want].sort().join();
    if (!ok) problems.push(`${at}: needs exactly the keys ${want.join(", ")}`);
    return ok;
  };
  const strings = (a: unknown): a is string[] => Array.isArray(a) && a.every((x) => typeof x === "string");
  if (!keys(json, ["version", "groups"], TABLE)) return { table: null, problems };
  if (json.version !== 1 || !Array.isArray(json.groups)) return { table: null, problems: [`${TABLE}: version must be 1 and groups a list`] };
  const names = new Set<string>();
  json.groups.forEach((g: unknown, n: number) => {
    if (!keys(g, ["name", "step", "owner", "routes", "files"], `group ${n}`, "lent")) return;
    const at = `group ${String(g.name)}`;
    if (typeof g.name !== "string" || !/^[a-z][a-z0-9-]{0,31}$/.test(g.name) || names.has(g.name)) problems.push(`${at}: name must be unique, lower case, at most 32 characters`);
    else names.add(g.name);
    if (!Number.isInteger(g.step) || (g.step as number) < 0 || (g.step as number) > 5) problems.push(`${at}: step must be 0 to 5`);
    if (g.owner !== "typescript" && g.owner !== "rust") problems.push(`${at}: owner must be "typescript" or "rust"`);
    if (!strings(g.routes)) problems.push(`${at}: routes must be a list of strings`);
    else for (const r of g.routes) {
      const path = ROUTE.exec(r)?.[2];
      if (!path || path.includes("//") || path.replace(/\/\*\*$/, "/").includes("**")) problems.push(`${at}: "${r}" is not "METHOD /path" with * or a last /**`);
    }
    // A lent route is one request of the group's own, spelled out.
    if ("lent" in g && !(strings(g.lent) && strings(g.routes) && g.lent.every((l) => LENT.test(l) && !l.includes("//") && (g.routes as string[]).some((r) => lends(r, l))))) problems.push(`${at}: lent must be a list of "GET /path" or "POST /path" without *, each a route of the group`);
    if (!Array.isArray(g.files)) return void problems.push(`${at}: files must be a list`);
    for (const f of g.files as unknown[]) {
      if (!keys(f, ["file", "by"], at)) continue;
      const [root, ...rest] = typeof f.file === "string" ? f.file.split(":") : [""];
      if (!ROOTS.includes(root!) || rest.length !== 1 || !rest[0] || /\s|\\|^\/|\*\*(?!$)/.test(rest[0])) problems.push(`${at}: "${String(f.file)}" is not root:relative/path (roots: ${ROOTS.join(", ")})`);
      if (!strings(f.by) || f.by.length === 0) problems.push(`${at}: ${String(f.file)}: "by" must name at least one module`);
    }
  });
  return { table: problems.length ? null : (json as unknown as Table), problems };
}

/** Whether `pattern` matches `path`: `*` is any run of characters but `/`, a last `/**` is that folder and all below. */
export function covers(pattern: string, path: string): boolean {
  const deep = pattern.endsWith("**");
  const body = (deep ? pattern.slice(0, -2) : pattern).replace(/[.+?^${}()|[\]\\]/g, "\\$&").replaceAll("*", "[^/]*");
  return new RegExp(`^${body}${deep ? "" : "$"}`).test(path);
}

/** The group that owns a request: of the entries for its method (or ANY) that match the path, an exact path beats a
 *  pattern, then the longer text before the first `*` wins, then the method beats ANY. Null when none matches. */
export function ownerOf(table: Table, method: string, path: string): Group | null {
  let best: [number, Group] | null = null;
  for (const g of table.groups) {
    for (const r of g.routes) {
      const [m, p] = r.split(" ") as [string, string];
      if ((m !== method && m !== "ANY") || !covers(p, path)) continue;
      const star = p.indexOf("*");
      const rank = (star < 0 ? 1_000_000 : star * 2) + (m === method ? 1 : 0);
      if (!best || rank > best[0]) best = [rank, g];
    }
  }
  return best?.[1] ?? null;
}

// ---------------------------------------------------------------- this engine's part

export type EngineName = Group["owner"];
const NAMES: Record<EngineName, string> = { typescript: "TypeScript", rust: "Rust" };

/** Chat, agents and everything that shares memory with them. Their writers do not ask yet, so an engine that is to run
 *  without this group does not start. */
const BOUND = "center";

/** Why this engine cannot start with the owners it was given. */
export class OwnersError extends Error {
  constructor(message: string) { super(message); this.name = "OwnersError"; }
}

/** A write to, or a request for, a group that another engine owns. The message is written for the user. */
export class NotOwner extends Error {
  constructor(readonly group: string, readonly owner: EngineName) {
    super(`This engine does not own the group "${group}". The ${NAMES[owner]} engine does, and nothing was changed.`);
    this.name = "NotOwner";
  }
}

/** The table's text, from the folder that holds the engine's sources and assets. */
export function readOwnerTable(root: string): string {
  try { return readFileSync(join(root, TABLE), "utf8"); } catch (e) {
    throw new OwnersError(`the owner table ${join(root, TABLE)} could not be read (${(e as NodeJS.ErrnoException).code ?? "error"})`);
  }
}

let part: { table: Table; lost: Map<string, EngineName>; held: Set<string>; taken?: true } | null = null;

/** Take the part this run was given: `owners` names one engine for every group of the table and nothing else. Throws
 *  OwnersError, and then the engine must not start. */
export function takeOwners(owners: Readonly<Record<string, string>>, tableText: string): void {
  const { table, problems } = parseTable(tableText);
  if (!table) throw new OwnersError(`the owner table cannot be used: ${problems[0]}`);
  const known = new Set(table.groups.map((g) => g.name));
  for (const name of Object.keys(owners)) if (!known.has(name)) throw new OwnersError(`the start line names the group ${JSON.stringify(name)}, which the owner table does not have`);
  const lost = new Map<string, EngineName>();
  const held = new Set<string>();
  for (const name of known) {
    const owner = Object.hasOwn(owners, name) ? owners[name] : undefined;
    if (owner === "typescript") held.add(name);
    else if (owner === "rust") lost.set(name, owner);
    else throw new OwnersError(`the start line gives the group "${name}" to no engine`);
  }
  if (lost.has(BOUND)) throw new OwnersError(`this engine cannot run without the group "${BOUND}"`);
  part = { table, lost, held };
}

/** Whether the Rust engine runs beside this one, so that a group of files can go to it. */
export function sharesGroups(): boolean { return part !== null; }

/** The groups this engine has taken, for the program that started it. Null in an engine that takes none. */
export function takenGroups(): string[] | null { return part?.taken ? [...part.held] : null; }

/** Whether this engine owns the group: may write its files and run its timers. A name the table does not have is owned
 *  by nobody. */
export function owns(group: string): boolean { return part === null || part.held.has(group); }

/** Before a write to a file of the group. */
export function mustOwn(group: string): void {
  if (!owns(group)) throw new NotOwner(group, part!.lost.get(group) ?? "rust");
}

/** Whether a lent list holds the request. The other methods of a lent path go with it: this engine answers them as it
 *  did while it owned the group. */
function isLent(lent: readonly string[], method: string, path: string): boolean {
  if (method === "GET" || method === "POST") return lent.includes(`${method} ${path}`);
  return lent.some((l) => l.slice(l.indexOf(" ") + 1) === path);
}

/** The refusal of a request that belongs to a group another engine owns, or null. `byOwner`: the request came with the
 *  token of the Rust engine, which may still ask for the routes the table lends it. */
export function refusedRequest(method: string, path: string, byOwner = false): NotOwner | null {
  if (!part?.lost.size) return null;
  const group = ownerOf(part.table, method, path);
  const owner = group && part.lost.get(group.name);
  if (owner && byOwner && isLent(group.lent ?? [], method, path)) return null;
  return owner ? new NotOwner(group.name, owner) : null;
}

export const NOT_OWNER_STATUS = 409;
export function notOwnerReply(e: NotOwner): Response {
  return Response.json({ ok: false, error: e.message, code: "not_owner", group: e.group, owner: e.owner }, { status: NOT_OWNER_STATUS });
}

/** What the user can do about a lock. */
const FREE_IT = "Quit every LUCID that uses this folder and start again";
/** How often the holder looks after the access rights of its lock file. */
const SHUT_EVERY_MS = 5_000;

/** Take the lock of this engine, `engine-<port>`, for its whole run (docs/parity/common-lock.md), and make sure that no other
 *  program holds one of its groups. The Rust side takes the lock of a group first and then looks for the locks of engines, so
 *  one of the two always sees the other. Engines on other ports share their groups, as they always did. `folder` is the
 *  data folder. Throws OwnersError when a lock is still held after `waitMs`. */
export async function takeGroups(folder: string, port: number, waitMs: number): Promise<void> {
  if (!part) return;
  const { groupLock, isHeld, shutLockFile } = await import("./common_lock.ts");
  const own = `engine-${port}`;
  const end = performance.now() + waitMs;
  const left = (): number => Math.max(0, end - performance.now());
  let lock: FileLock | null = null;
  try {
    lock = await groupLock(folder, own, waitMs);
    if (!lock) throw new OwnersError(`another engine of LUCID on port ${port} still runs on ${folder}. ${FREE_IT}`);
    for (const group of part.held) {
      // Without a file nobody has ever locked it.
      if (!isFile(join(folder, "locks", `${group}.lock`))) continue;
      if (await isHeld(folder, group, left())) throw new OwnersError(`another LUCID still holds the group "${group}" in ${folder}. ${FREE_IT}`);
    }
  } catch (e) {
    lock?.release();
    throw e instanceof OwnersError ? e : new OwnersError(`the locks in ${join(folder, "locks")} cannot be used: ${e instanceof Error ? e.message : String(e)}. ${FREE_IT}; if that does not help, delete that folder before you start`);
  }
  part.taken = true;
  if (process.platform !== "win32") setInterval(() => shutLockFile(folder, own), SHUT_EVERY_MS).unref();
}

const isFile = (path: string): boolean => { try { return statSync(path).isFile(); } catch { return false; } };

/** The locks of a program in front of an engine and of the engine behind it, for the port of their app. Each holds its own
 *  for its whole run. */
const RUNS = /^(front-door|engine)-\d+$/;

/** For an engine that was given no part and so owns every group: takes the first free lock `alone-<n>` (n = 0, 1, ...) for
 *  its whole run (so there are never more files than such engines ran at once), so that the Rust side gives no group to
 *  anybody while it runs, then throws OwnersError when another engine still holds one of the
 *  groups after `waitMs`. Engines like it share the folder, as they always did. Whatever else lies in the folder for the
 *  locks is none; where no folder for the locks can be made nobody can lock a group, and it takes nothing. `table` gives
 *  the text of the owner table. Returns its lock, or null. */
export async function noGroupHeld(folder: string, waitMs: number, table: () => string): Promise<FileLock | null> {
  const locks = join(folder, "locks");
  const { groupLock, isHeld, shutLockFile } = await import("./common_lock.ts");
  let own = "", lock: FileLock | null = null;
  try {
    for (let n = 0; !lock; n++) lock = await groupLock(folder, own = `alone-${n}`, 0);
  } catch (e) {
    const { code } = e as NodeJS.ErrnoException;
    if (code === "ENOTDIR" || code === "EEXIST") return null;
    throw new OwnersError(`the locks in ${locks} cannot be used: ${e instanceof Error ? e.message : String(e)}. ${FREE_IT}`);
  }
  try {
    // The Rust side takes the lock of a group first and then looks for the locks of engines, so one of the two sees the other.
    const there = readdirSync(locks).flatMap((f) => { const name = /^([a-z0-9-]{1,64})\.lock$/.exec(f)?.[1]; return name && isFile(join(locks, f)) ? [name] : []; });
    const known = new Set(parseTable(table()).table?.groups.map((g) => g.name));
    const end = performance.now() + waitMs;
    // While such a program runs, the groups are not even tried.
    for (const group of [...there.filter((g) => RUNS.test(g)), ...there.filter((g) => known.has(g))]) {
      let held: boolean;
      try { held = await isHeld(folder, group, Math.max(0, end - performance.now())); } catch (e) {
        throw new OwnersError(`nobody can tell whether another LUCID engine uses ${folder}, because ${join(locks, `${group}.lock`)} cannot be used: ${e instanceof Error ? e.message : String(e)}. ${FREE_IT}; if that does not help, delete that file before you start`);
      }
      if (held) throw new OwnersError(`another LUCID runs on ${folder}${RUNS.test(group) ? "" : ` and holds the group "${group}"`}. ${FREE_IT}`);
    }
  } catch (e) {
    lock.release();
    throw e instanceof OwnersError ? e : new OwnersError(`${locks} could not be read: ${e instanceof Error ? e.message : String(e)}. Make sure that your user may read it`);
  }
  if (process.platform !== "win32") setInterval(() => shutLockFile(folder, own), SHUT_EVERY_MS).unref();
  return lock;
}

/** Test-only: own everything again. */
export function _resetOwnersForTest(): void { part = null; }
