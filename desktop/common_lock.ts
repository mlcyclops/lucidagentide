// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/common_lock.ts
//
// One lock protocol for the Electron app, the Bun engine and the Rust app (docs/parity/common-lock.md; the Rust side
// is native/crates/lucid-base/src/common_lock.rs). engine_owners.ts takes the group locks, the front door
// (native/crates/lucid-engine) one of its own, and the engine takes `controller-lanes` (dev.ts) and `settings-file` (settings_store.ts); nothing calls the app lock yet.
//
// The lock is an operating system lock on a file, so it ends with the process, however that ends. Node has no call for
// one, but SQLite takes one: an open BEGIN EXCLUSIVE on an empty database holds a write lock on fixed bytes of the file
// (fcntl on Linux and macOS, LockFileEx on Windows), and nothing is ever written to it. The Rust side locks the same bytes.
//
// - Never delete a lock file: a second file under the same name is a second lock.
// - Never open a held lock file elsewhere in the holding process.
//
// Runs under Bun, Node and Electron: no Bun globals here.

import { chmodSync, closeSync, constants, fstatSync, mkdirSync, openSync, readdirSync, readSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { type AddressInfo, connect, createServer, type Socket } from "node:net";
import { basename, dirname, join } from "node:path";

export const APP_LOCK = "lucid-app.lock";
/** Where the holder of the app lock listens: `{"v":1,"port":..,"hello":..,"key":..}`. Only means something while the lock is held. */
export const APP_ENDPOINT = "lucid-app.endpoint";
/** How long the holder may take to greet, and a caller to send its arguments. */
const ANSWER_MS = 1000;
/** Largest message with arguments. */
const MESSAGE_MAX = 64 * 1024;
/** Largest address file worth reading; ours has about 170 bytes. */
const ENDPOINT_MAX = 4096;

export interface FileLock { release(): void }
export type AppLock =
  /** This process is the app. `unreachable` says why later launches cannot hand over and get "held": the address could
   *  not be published, on a full disk say. */
  | { kind: "primary"; unreachable?: Error; release(): void }
  /** Another app holds the lock and has taken our arguments: quit. */
  | { kind: "handed-over" }
  /** Another app holds the lock and did not answer in time: do not start, tell the user. */
  | { kind: "held" };

export interface Db { exec(sql: string): unknown; close(): void }
/** Garbage collection closes a database nobody refers to, and the lock with it. */
const heldDbs = new Set<Db>();

type OpenDb = new (path: string) => Db;
/** `sqlite` for a caller that cannot wait: a module of the runtime is there without a load. */
function sqliteNow(): OpenDb {
  const name = process.versions.bun ? "bun:sqlite" : "node:sqlite";
  return (process.getBuiltinModule(name) as unknown as Record<string, OpenDb>)[process.versions.bun ? "Database" : "DatabaseSync"]!;
}
async function sqlite(): Promise<OpenDb> {
  // The names are variables so that a bundler for one runtime leaves the other's module alone.
  const name: string = process.versions.bun ? "bun:sqlite" : "node:sqlite";
  const m = await import(name) as Record<string, OpenDb>;
  return m[process.versions.bun ? "Database" : "DatabaseSync"]!;
}

function openLockFile(Sqlite: OpenDb, path: string): Db {
  // Owner-only from the start. "wx" never opens a file that is already there.
  try { closeSync(openSync(path, "wx", 0o600)); } catch (e) { if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e; }
  return new Sqlite(path);
}

/** The low byte of SQLite's error, or 0. */
const sqliteCode = (e: unknown): number => {
  const { errcode, errno } = e as { errcode?: number; errno?: number };
  return (errcode ?? errno ?? 0) & 0xff;
};

function lockDb(db: Db): FileLock | null {
  try {
    // The change makes a read-only file an error. It stays in memory, because nobody commits it.
    db.exec("PRAGMA busy_timeout=0; PRAGMA journal_mode=MEMORY; BEGIN EXCLUSIVE; PRAGMA user_version=1");
  } catch (e) {
    db.close();
    if (sqliteCode(e) === 5) return null; // SQLITE_BUSY
    throw e;
  }
  heldDbs.add(db);
  return { release: () => { if (heldDbs.delete(db)) db.close(); } };
}

/** One attempt. Null when it is held, or when another process is just trying: callers retry, see `groupLock`. */
export async function tryFileLock(path: string): Promise<FileLock | null> {
  return lockDb(openLockFile(await sqlite(), path));
}

/** `tryFileLock` without a wait, for a caller that has the runtime's SQLite class at hand (controller/store.ts). */
export function tryFileLockWith(Database: OpenDb, path: string): FileLock | null {
  return lockDb(openLockFile(Database, path));
}

/** Random, so that two processes trying at once do not keep refusing each other. */
const pauseMs = () => 5 + Math.random() * 20;
const pause = () => new Promise<void>((r) => setTimeout(r, pauseMs()));

const lockFile = (folder: string, group: string): string => join(folder, "locks", `${group}.lock`);

/** Takes a group's lock file its access rights, where the file system has any. Opens nothing, so a held lock stays. */
export function shutLockFile(folder: string, group: string): void { shut(lockFile(folder, group)); }
function shut(path: string): void {
  if (process.platform === "win32") return; // it ties a lock to its handle
  try { const file = statSync(path); if (file.isFile() && (file.mode & 0o777) !== 0) chmodSync(path, 0); } catch { /* it has none, or is not ours */ }
}

const isShut = (path: string): boolean => { try { return (statSync(path).mode & 0o777) === 0; } catch { return false; } };

/** One attempt on a group's lock file. On Linux and macOS the file has no access rights except while somebody opens it for
 *  its lock: the holder must not open it a second time, and like this it cannot. "crossed" when the open was refused and
 *  that is shown to be another try's doing: somebody shut the file between our giving it its rights and the open. */
function tryGroupLock(Sqlite: OpenDb, path: string): FileLock | null | "crossed" {
  let db: Db, hadRights = false;
  // Nothing waits in here, which keeps the moment short.
  try {
    if (process.platform !== "win32") try {
      if ((statSync(path).mode & 0o777) === 0) chmodSync(path, 0o600);
      hadRights = true;
    } catch { /* the open says why */ }
    db = openLockFile(Sqlite, path);
  } catch (e) {
    // SQLITE_CANTOPEN. Asked before our own shut.
    if (hadRights && sqliteCode(e) === 14 && isShut(path)) return "crossed";
    throw e;
  } finally { shut(path); }
  // Rights that come back between SQLite's two opens give a read-only database, which shows nothing of the kind.
  return lockDb(db);
}

/** A refusal that comes back for this long, with no answer and no crossed try in between, is real. After the deadline,
 *  crossed tries go on for at most as long. */
const ERRORS_MS = 250;

/** The writer lock of one group of files, or null when another process still holds it, or still tries for it, after
 *  `waitMs`: then do not write. `folder` is where the files lie, so everybody who shares them meets at the same lock. */
export async function groupLock(folder: string, group: string, waitMs: number): Promise<FileLock | null> {
  const Sqlite = await sqlite();
  for (const attempt = groupTries(Sqlite, folder, group, waitMs); ;) {
    const lock = attempt();
    if (lock !== undefined) return lock;
    await pause();
  }
}

/** `groupLock` for a caller that writes in one go: the process does nothing else while it waits. */
export function groupLockSync(folder: string, group: string, waitMs: number): FileLock | null {
  for (const attempt = groupTries(sqliteNow(), folder, group, waitMs); ;) {
    const lock = attempt();
    if (lock !== undefined) return lock;
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, pauseMs());
  }
}

/** The tries of one `groupLock`: each gives its result, or undefined for "pause and try again". */
function groupTries(Sqlite: OpenDb, folder: string, group: string, waitMs: number): () => FileLock | null | undefined {
  if (!/^[a-z0-9-]{1,64}$/.test(group)) throw new Error(`bad lock group name ${JSON.stringify(group)}`);
  mkdirSync(join(folder, "locks"), { recursive: true });
  let errorsSince: number | undefined;
  const deadline = performance.now() + waitMs;
  return () => {
    try {
      const lock = tryGroupLock(Sqlite, lockFile(folder, group));
      // Crossed: somebody else is at the lock, and may not have it yet.
      if (lock === "crossed") { if (performance.now() >= deadline + ERRORS_MS) return null; }
      else if (lock || performance.now() >= deadline) return lock;
      errorsSince = undefined;
    } catch (e) {
      errorsSince ??= performance.now();
      if (performance.now() - errorsSince >= ERRORS_MS) throw e;
    }
    return undefined;
  };
}

/** Whether another process still holds the lock after `waitMs`. Takes it for a moment. */
export async function isHeld(folder: string, group: string, waitMs: number): Promise<boolean> {
  let lock: FileLock | null;
  try { lock = await groupLock(folder, group, waitMs); } catch (e) {
    if (sqliteCode(e) === 26) return false; // SQLITE_NOTADB: a file with content. SQLite reads it only when nobody holds it.
    throw e;
  }
  lock?.release();
  return !lock;
}

/** Become the one app of `dataDir`, or hand `argv` to the one that is running. `onSecond` gets the arguments of later
 *  launches and returns whether it took them. On false (still starting, already quitting) or a throw the later launch gets
 *  no answer and tries again until its time is up, so it takes over if this process ends meanwhile. `onSecond` only puts
 *  the arguments in a queue and returns at once: a launch whose time runs out while it waits gets "held" although its
 *  arguments are still used. */
export async function appLock(dataDir: string, argv: string[], onSecond: (argv: string[]) => boolean, waitMs = 5000): Promise<AppLock> {
  // A lone surrogate is not valid JSON for the Rust side.
  const message = JSON.stringify({ argv: argv.map((a) => a.toWellFormed()) });
  const fits = Buffer.byteLength(message) <= MESSAGE_MAX;
  mkdirSync(dataDir, { recursive: true });
  const endpoint = join(dataDir, APP_ENDPOINT);
  for (const deadline = performance.now() + waitMs; ;) {
    const lock = await tryFileLock(join(dataDir, APP_LOCK));
    if (lock) return serve(lock, endpoint, onSecond);
    if (fits && await handOver(endpoint, message, deadline)) return { kind: "handed-over" };
    if (performance.now() >= deadline) {
      if (!fits) throw new Error("arguments too long to hand over");
      return { kind: "held" };
    }
    await pause();
  }
}

const same = (a: string, b: string) => {
  const [x, y] = [Buffer.from(a), Buffer.from(b)];
  return x.length === y.length && timingSafeEqual(x, y);
};

async function serve(lock: FileLock, endpoint: string, onSecond: (argv: string[]) => boolean): Promise<AppLock> {
  const hello = randomBytes(32).toString("hex"), key = randomBytes(32).toString("hex");
  const open = new Set<Socket>();
  const server = createServer((s) => {
    open.add(s);
    const timer = setTimeout(() => s.destroy(), ANSWER_MS);
    s.on("close", () => { clearTimeout(timer); open.delete(s); });
    s.on("error", () => { /* the caller went away */ });
    s.setEncoding("utf8");
    let got = "";
    s.on("data", (d) => {
      got += d;
      const [sentKey, message, rest] = got.split("\n");
      if (got.length > MESSAGE_MAX + key.length + 2 || (message !== undefined && !same(sentKey!, key))) return void s.destroy();
      if (rest === undefined) return;
      s.removeAllListeners("data");
      const argv = parseArgv(message!);
      if (!argv) return void s.destroy();
      let taken = false;
      try { taken = onSecond(argv); } catch (e) { console.error("onSecond failed:", e); }
      if (taken) s.end("ok\n"); else s.destroy();
    });
    s.write(`${hello}\n`);
  });
  const stop = () => { server.close(); for (const s of open) s.destroy(); };
  // From here on this process is the app, whether or not later launches can reach it.
  let text: string | undefined, unreachable: Error | undefined;
  try {
    // The listener for errors stays: one after the start must not end the process.
    await new Promise<void>((ok, fail) => { server.on("error", fail); server.listen(0, "127.0.0.1", ok); });
    server.unref(); // the lock does not keep the process alive
    text = JSON.stringify({ v: 1, port: (server.address() as AddressInfo).port, hello, key });
    await publish(endpoint, text);
  } catch (e) { stop(); text = undefined; unreachable = e as Error; }
  let released = false;
  return {
    kind: "primary",
    unreachable,
    release() {
      if (released) return;
      released = true;
      // The lock goes last: until then nobody else can publish an address in this folder. In a folder that was replaced
      // the address belongs to the next holder.
      try { if (text !== undefined && readEndpoint(endpoint) === text) rmSync(endpoint, { force: true }); } finally { stop(); lock.release(); }
    },
  };
}

async function publish(endpoint: string, text: string): Promise<void> {
  const tmp = `${endpoint}.${process.pid}.tmp`;
  try {
    try { rmSync(endpoint, { force: true }); } catch { /* what a crashed holder left; the rename replaces it or fails */ }
    removeOldTempFiles(endpoint);
    writeFileSync(tmp, text, { mode: 0o600 });
    for (let left = 9; ; left--) {
      try { return renameSync(tmp, endpoint); } catch (e) {
        // Windows refuses for a moment while another start has the old file open.
        if (left === 0 || !["EPERM", "EBUSY", "EACCES"].includes((e as NodeJS.ErrnoException).code ?? "")) throw e;
      }
      await new Promise((r) => setTimeout(r, 15));
    }
  } catch (e) { rmSync(tmp, { force: true }); throw e; }
}

/** Deletes what holders that were killed while they wrote their address left behind. Only the holder of the lock writes
 *  such files, so none of them is in use. */
function removeOldTempFiles(endpoint: string): void {
  const dir = dirname(endpoint);
  try {
    for (const f of readdirSync(dir)) if (f.startsWith(`${basename(endpoint)}.`) && f.endsWith(".tmp")) rmSync(join(dir, f), { force: true });
  } catch { /* they do no harm */ }
}

/** The address file, or null when it is missing or not a small regular file. Never waits, whatever lies there. */
function readEndpoint(path: string): string | null {
  let fd: number | undefined;
  try {
    // Without O_NONBLOCK (Windows has none) the open of a pipe without a writer would block.
    fd = openSync(path, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0));
    if (!fstatSync(fd).isFile()) return null;
    const buf = Buffer.alloc(ENDPOINT_MAX + 1);
    const n = readSync(fd, buf);
    return n > ENDPOINT_MAX ? null : buf.toString("utf8", 0, n);
  } catch { return null; } finally { if (fd !== undefined) closeSync(fd); }
}

function parseArgv(message: string): string[] | null {
  try {
    const { argv } = JSON.parse(message) as { argv?: unknown };
    return Array.isArray(argv) && argv.every((a) => typeof a === "string") ? argv : null;
  } catch { return null; }
}

/** True once the holder has confirmed it took `message`. */
function handOver(endpoint: string, message: string, deadline: number): Promise<boolean> {
  let to: { v: number; port: number; hello: string; key: string };
  try { to = JSON.parse(readEndpoint(endpoint) ?? "null"); } catch { return Promise.resolve(false); } // not published yet
  if (to?.v !== 1 || !Number.isInteger(to.port) || to.port < 1 || to.port > 65535 || typeof to.hello !== "string" || typeof to.key !== "string") return Promise.resolve(false);
  return new Promise((resolve) => {
    const s = connect(to.port, "127.0.0.1");
    const done = (ok: boolean) => { clearTimeout(timer); s.destroy(); resolve(ok); };
    const left = () => Math.max(1, deadline - performance.now());
    let timer = setTimeout(() => done(false), Math.min(ANSWER_MS, left()));
    s.on("error", () => done(false));
    s.on("close", () => done(false));
    s.setEncoding("utf8");
    let got = "", greeted = false;
    s.on("data", (d) => {
      got += d;
      if (!greeted) {
        // The port may belong to a stranger by now: it learns nothing unless it shows the greeting from the file.
        if (got.length > to.hello.length + 1) return done(false);
        if (!got.endsWith("\n")) return;
        if (!same(got.slice(0, -1), to.hello)) return done(false);
        greeted = true; got = "";
        // Sent once, so wait for the answer to the end: a second try could deliver the arguments twice.
        clearTimeout(timer);
        timer = setTimeout(() => done(false), left());
        s.write(`${to.key}\n${message}\n`);
      } else if (got.length >= 3) done(got === "ok\n");
    });
  });
}
