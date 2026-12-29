// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.0 (ADR-0419): the engine discovery seam - how a terminal client (Herd, `lucid herd`, docs/TUI.md)
// finds a running engine without guessing ports or re-spawning one that already exists.
//
// The engine publishes one small JSON file per launch: port, per-launch nonce, the UI token, pid,
// version and flavor. A client reads the newest file, then PROVES the engine behind it is ours by
// fetching /api/health and running the answer through port_guard's healthVerdict (ADR-0305): only a
// process that was handed this launch's nonce can echo it back, so a stale file, a recycled port or
// a squatter all fail the handshake instead of being trusted. Fail-closed throughout: any parse,
// read, fetch or shape problem is "no engine", never "probably fine".
//
// Security posture: the file carries the UI token, so it is written 0600 (owner-only) into
// ~/.lucid-engine (0700, ADR-R014), the one folder every sandbox plan covers whole: a contained
// session neither reads nor writes in it, whenever a file there is written. Each data folder
// (LUCID_DATA_ROOT, else ~/.omp) has a folder of its own in it, so a client finds the engine of the
// install it means. No client reads a token file anywhere else. The token is per-launch and dies with
// the process; the engine removes the file on exit, and a leftover file verifies as dead the moment
// anyone checks it against /api/health.
//
// ADR-0503: the engine ALSO publishes a nonce-only record, engine-nonce-<port>.json: the same
// coordinates WITHOUT the UI token. It is what a controller client (one that holds only a controller
// token, ADR-0438) reads to find and health-verify the engine, so that client never needs read access
// to the token-bearing file and can run as its own OS user. By default it sits beside the token file,
// 0600, exactly the desktop posture. An operator who runs the controller client as another user names
// a directory (LUCID_DISCOVERY_NONCE_DIR) and a group (LUCID_DISCOVERY_NONCE_GROUP, a name or a gid);
// the record is then chowned to that group and made 0640. The token file never changes: 0600, owner.

import { createHash } from "node:crypto";
import { chmodSync, chownSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { healthVerdict } from "./port_guard.ts";
import { isUserOnly, restrictToUser } from "./secret_fallback.ts";

/** The nonce-only record (ADR-0503): enough to find and prove the engine, nothing that opens a route. */
export interface EngineNonceRecord {
  /** Shape version. Bump only with a migration note in DECISIONS.md. */
  v: 1;
  pid: number;
  port: number;
  /** The per-launch health nonce (LUCID_ENGINE_NONCE). Non-secret; the handshake's proof-of-launch. */
  nonce: string;
  version: string;
  flavor: string;
  startedAt: string;
}

/** The token-bearing discovery file (ADR-0419): the nonce record plus the UI token. Human/UI clients only. */
export interface EngineDiscovery extends EngineNonceRecord {
  /** The per-launch UI token (x-lucid-token). Secret at the same-user boundary; opens every /api route. */
  token: string;
}

const FILE_RE = /^engine-discovery-(\d+)\.json$/;
const NONCE_FILE_RE = /^engine-nonce-(\d+)\.json$/;
/** Exactly the keys a nonce record may carry: a record with a `token` (or anything else) is off-shape. */
const NONCE_KEYS = ["v", "pid", "port", "nonce", "version", "flavor", "startedAt"] as const;

/** The engine's data folder: the install's userData when Electron launched us, else ~/.omp. It tells one of the
 *  user's engines from another. The token files lie in engineFilesDir. */
export function engineDataDir(env: Readonly<Record<string, string | undefined>>, home: string = homedir()): string {
  return env.LUCID_DATA_ROOT || join(home, ".omp");
}

/** The folder of every engine's token files (ADR-R014). Directly in the home folder: a sandbox mounts that one, so
 *  no folder on the way can be renamed from inside. */
export function engineFilesDir(home: string = homedir()): string {
  return join(home, ".lucid-engine");
}

/** Make engineFilesDir (0700; on Windows the user is its only entry, also in one that is there) when it is not there,
 *  for the engine that writes in it and for a sandbox that covers it: an absent folder cannot be covered. Null when
 *  there is no home folder to hold it. Throws when it cannot be made or restricted, or something else has its name. */
export function makeEngineFilesDir(home: string = homedir()): string | null {
  if (!existsSync(home)) return null;
  const dir = engineFilesDir(home);
  let made = true;
  try { mkdirSync(dir, { mode: 0o700 }); } catch (e) { if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e; made = false; }
  if (!lstatSync(dir).isDirectory()) throw new Error(`${dir} is not a folder; remove it`);
  if (process.platform === "win32" && (made || !isUserOnly(dir, "win32"))) {
    try { restrictToUser(dir, "win32", "engine folder"); } catch (e) {
      if (made) try { rmdirSync(dir); } catch { /* something is in it by now */ }
      throw e;
    }
  }
  return dir;
}

/** The name of a data folder in engineFilesDir: 16 hex digits of the SHA-256 of its real path, in lower case where the
 *  file system ignores case. The Rust clients compute the same (lucid-models engine_discovery.rs). */
export function dataDirKey(realDir: string, platform: string = process.platform): string {
  let p = platform === "win32" ? realDir.replace(/\\/g, "/") : realDir;
  p = p.replace(/\/+$/, "");
  if (platform === "win32" || platform === "darwin") p = p.toLowerCase();
  return createHash("sha256").update(p).digest("hex").slice(0, 16);
}

/** Where the token files of the engines on this data folder live. The engine makes its data folder before it asks: the
 *  real path of a folder that is not there cannot be told. */
export function discoveryDir(env: Readonly<Record<string, string | undefined>>, home: string = homedir()): string {
  let real = engineDataDir(env, home);
  try { real = realpathSync.native(real); } catch { /* not there: no engine runs on it */ }
  return join(engineFilesDir(home), dataDirKey(real));
}

/** The engine's own port when a program in front of it listens on `publicPort`: the one PORT names (0 lets the system
 *  pick one), which must differ; null when it listens on a socket file. `env` then names the public port, for the
 *  programs the engine starts. */
export function takeOwnPort(env: Record<string, string | undefined>, publicPort: number, onSocket: boolean): number | null {
  const own = onSocket ? null : Number(env.PORT);
  if (!onSocket && !env.PORT) throw new Error("[engine] a public port needs PORT, the engine's own port");
  if (own === publicPort) throw new Error(`[engine] PORT and the public port are both ${publicPort}; the engine's own port must differ`);
  env.PORT = String(publicPort);
  return own;
}

/** One file per given-out port, so Agent (5319) and Creator (5320) engines coexist without clobbering. */
export function discoveryPath(dir: string, port: number): string {
  return join(dir, `engine-discovery-${port}.json`);
}

/** Where the nonce-only record lives: LUCID_DISCOVERY_NONCE_DIR when the operator names one, else beside
 *  the token file. */
export function nonceDir(env: Readonly<Record<string, string | undefined>>, home: string = homedir()): string {
  return env.LUCID_DISCOVERY_NONCE_DIR || discoveryDir(env, home);
}

/** One nonce record per given-out port, named apart from the token file so no reader can confuse the two. */
export function noncePath(dir: string, port: number): string {
  return join(dir, `engine-nonce-${port}.json`);
}

/** The shared field checks; null when any is off-shape. */
function parseFields(d: Record<string, unknown>): EngineNonceRecord | null {
  if (d.v !== 1) return null;
  if (typeof d.pid !== "number" || !Number.isInteger(d.pid) || d.pid <= 0) return null;
  if (typeof d.port !== "number" || !Number.isInteger(d.port) || d.port <= 0 || d.port > 65535) return null;
  for (const k of ["nonce", "version", "flavor", "startedAt"] as const)
    if (typeof d[k] !== "string" || !(d[k] as string).trim()) return null;
  return {
    v: 1, pid: d.pid, port: d.port, nonce: d.nonce as string,
    version: d.version as string, flavor: d.flavor as string, startedAt: d.startedAt as string,
  };
}

function parseObject(raw: string): Record<string, unknown> | null {
  let b: unknown;
  try { b = JSON.parse(raw); } catch { return null; }
  return typeof b === "object" && b !== null && !Array.isArray(b) ? (b as Record<string, unknown>) : null;
}

/** Parse + validate one file's content. Anything off-shape is null - a client never acts on a guess. */
export function parseDiscovery(raw: string): EngineDiscovery | null {
  const d = parseObject(raw);
  const fields = d ? parseFields(d) : null;
  const token = d?.token;
  if (!fields || typeof token !== "string" || !token.trim()) return null;
  return { ...fields, token };
}

/** Parse a nonce record. Exactly NONCE_KEYS: a record that carries a token (or any other key) is null, so a
 *  controller client can never pick a UI token up through this path. */
export function parseNonceRecord(raw: string): EngineNonceRecord | null {
  const d = parseObject(raw);
  if (!d || Object.keys(d).length !== NONCE_KEYS.length || !NONCE_KEYS.every((k) => Object.hasOwn(d, k))) return null;
  return parseFields(d);
}

/** Write the file 0600 via tmp + rename, so a concurrent reader sees the old file or the new one,
 *  never a torn write. The tmp name carries the pid: two engines on different ports never collide,
 *  and a crashed write leaves only a junk tmp that FILE_RE ignores. An engine that ends removes its empty folder
 *  (dev.ts), so a folder that vanished before the write is made once more. */
export function writeDiscovery(path: string, d: EngineDiscovery): void {
  const tmp = `${path}.tmp-${d.pid}`;
  const write = () => {
    mkdirSync(join(path, ".."), { recursive: true, mode: 0o700 });
    writeFileSync(tmp, JSON.stringify(d, null, 2) + "\n", { mode: 0o600 });
  };
  try { write(); } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
    write();
  }
  renameSync(tmp, path);
}

/** Write the nonce-only record via tmp + rename. Only NONCE_KEYS are serialized, whatever object the caller
 *  hands in, so an EngineDiscovery passed here still writes no token. `gid` null: 0600, owner only (the
 *  desktop default). A gid: the tmp file is chowned to that group and made 0640 BEFORE the rename, so the
 *  record never appears with the wrong group; a chown the OS refuses throws and leaves no record. */
export function writeNonceRecord(path: string, r: EngineNonceRecord, gid: number | null): void {
  mkdirSync(join(path, ".."), { recursive: true });
  const tmp = `${path}.tmp-${r.pid}`;
  const body = { v: r.v, pid: r.pid, port: r.port, nonce: r.nonce, version: r.version, flavor: r.flavor, startedAt: r.startedAt };
  writeFileSync(tmp, JSON.stringify(body, null, 2) + "\n", { mode: 0o600 });
  try {
    if (gid !== null) {
      chownSync(tmp, -1, gid);
      chmodSync(tmp, 0o640);
    }
    renameSync(tmp, path);
  } catch (err) {
    rmSync(tmp, { force: true });
    throw err;
  }
}

/** The gid the nonce record is shared with: null when no group is configured; a numeric spec as is; a name
 *  looked up in the group database file. An unknown name throws (the engine then publishes no record and
 *  says why) rather than falling back to owner-only or to some other group. */
export function resolveNonceGroup(spec: string | undefined, groupFile = "/etc/group"): number | null {
  const s = spec?.trim();
  if (!s) return null;
  if (/^\d+$/.test(s)) return Number(s);
  let text: string;
  try { text = readFileSync(groupFile, "utf8"); } catch { throw new Error(`cannot read ${groupFile} to resolve group "${s}"`); }
  for (const line of text.split("\n")) {
    const [name, , gid] = line.split(":");
    if (name === s && gid !== undefined && /^\d+$/.test(gid)) return Number(gid);
  }
  throw new Error(`group "${s}" is not in ${groupFile}`);
}

/** Read one discovery file; unreadable or off-shape is null. */
export function readDiscovery(path: string): EngineDiscovery | null {
  try { return parseDiscovery(readFileSync(path, "utf8")); } catch { return null; }
}

/** Read one nonce record; unreadable or off-shape (a token in it included) is null. */
export function readNonceRecord(path: string): EngineNonceRecord | null {
  try { return parseNonceRecord(readFileSync(path, "utf8")); } catch { return null; }
}

/** POSIX: a record (or its dir) owned by another user, or writable by others, may be forged to point a client
 *  at a foreign port, which would then receive the token or a job's wake nonce. Never trusted. A file must not
 *  be group-writable either; a dir may be: a group member can add files there, but never one this uid owns, and
 *  every file is checked. */
function trustedOnPosix(path: string, mask: number = 0o022): boolean {
  if (process.platform === "win32") return true;
  try {
    const s = statSync(path);
    return s.uid === process.getuid?.() && (s.mode & mask) === 0;
  } catch { return false; }
}

/** Parseable entries of `dir` whose names match `re`, newest launch first. Junk and torn files drop out.
 *  `ownerOnly`: the dir and every file must pass trustedOnPosix (the token-bearing files). */
function listNewestFirst<T extends EngineNonceRecord>(dir: string, re: RegExp, read: (p: string) => T | null, ownerOnly: boolean): { path: string; record: T }[] {
  let names: string[];
  try { names = readdirSync(dir); } catch { return []; }
  if (ownerOnly && !trustedOnPosix(dir, 0o002)) return [];
  return names
    .filter((n) => re.test(n) && (!ownerOnly || trustedOnPosix(join(dir, n))))
    .map((n) => ({ path: join(dir, n), record: read(join(dir, n)) }))
    .filter((e): e is { path: string; record: T } => e.record !== null)
    .sort((a, b) => b.record.startedAt.localeCompare(a.record.startedAt));
}

/** Every parseable discovery file in `dir`, newest launch first. Human/UI clients only: it carries the token, and
 *  a client hands that token (or a job's wake nonce) to the port it names, so only owner-held files count. */
export function listDiscoveries(dir: string): { path: string; discovery: EngineDiscovery }[] {
  return listNewestFirst(dir, FILE_RE, readDiscovery, true).map((e) => ({ path: e.path, discovery: e.record }));
}

/** Every parseable nonce record in `dir`, newest launch first. What a controller client reads. No owner check:
 *  ADR-0503's controller client may run as another OS user and read a group-shared 0640 record; a record carries
 *  no secret, and the client still proves the engine with the nonce handshake (verifyDiscovery). */
export function listNonceRecords(dir: string): { path: string; record: EngineNonceRecord }[] {
  return listNewestFirst(dir, NONCE_FILE_RE, readNonceRecord, false);
}

/** Prove the engine behind a discovery file or nonce record is alive AND ours: fetch /api/health and demand
 *  the record's own nonce back (healthVerdict "ours", ADR-0305). Any error, timeout, non-200 or foreign
 *  answer is false - the fail-closed law: "someone answered" is not "my engine is up". */
export async function verifyDiscovery(
  d: Pick<EngineNonceRecord, "port" | "nonce">,
  fetchImpl: typeof fetch = fetch,
): Promise<boolean> {
  try {
    const res = await fetchImpl(`http://127.0.0.1:${d.port}/api/health`, { signal: AbortSignal.timeout(2000) });
    const body: unknown = await res.json();
    return healthVerdict(d.nonce, res.ok, body) === "ours";
  } catch {
    return false;
  }
}

/** Remove the engine's own file on exit. Best-effort and idempotent: a file that is already gone,
 *  or a dir that vanished, is fine - a leftover file fails verifyDiscovery anyway. */
export function removeDiscovery(path: string): void {
  try { rmSync(path, { force: true }); } catch { /* verification catches leftovers */ }
}

/** The exit-time removal of a discovery or nonce file: only while it still names this process. Another engine that
 *  started since under the same given-out port owns the file now. */
export function removeOwnDiscovery(path: string, pid: number = process.pid): void {
  try { if (parseObject(readFileSync(path, "utf8"))?.pid !== pid) return; } catch { return; }
  removeDiscovery(path);
}

/** Whether a process with this pid exists: signal 0 probes without signaling, and EPERM means it
 *  exists but belongs to someone else. */
export function pidAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (e) { return (e as NodeJS.ErrnoException).code === "EPERM"; }
}

/** A file left by an engine that was killed (no exit handler ran: SIGKILL, taskkill /F, any kill on
 *  Windows) stays inert, but piles up with its token in it. Call only after verifyDiscovery failed:
 *  the file goes when its process is gone; a live pid (an engine still booting, or a reused pid) keeps
 *  it, so pruning can never remove a running engine's file. Returns whether the file was removed. */
export function pruneStaleDiscovery(path: string, d: EngineDiscovery, alive: (pid: number) => boolean = pidAlive): boolean {
  if (alive(d.pid)) return false;
  removeDiscovery(path);
  return true;
}
