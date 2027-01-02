// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/atomic_file.ts
//
// The crash-safe write shared by the settings store (P-SETTINGS.1, ADR-0439) and the engine vault
// (P-VAULT-KEYS.1, ADR-0472): temp file + fsync + rename, so a reader sees the old bytes or the new
// bytes, never a torn file, and the result is user-only (0600; best-effort on Windows).

import { closeSync, fchmodSync, fchownSync, fstatSync, fsyncSync, openSync, readlinkSync, renameSync, realpathSync, statSync, unlinkSync, writeFileSync, type Stats } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";

export const errCode = (e: unknown): string | undefined => (e as NodeJS.ErrnoException | undefined)?.code;

/** Windows briefly refuses an open or a rename while another handle (antivirus, OneDrive, a second
 *  reader) holds the file; retry a few times before treating the failure as real. */
export const RETRYABLE = ["EPERM", "EBUSY", "EACCES"];
export function withRetry<T>(op: () => T): T {
  for (let attempt = 0; ; attempt++) {
    try { return op(); } catch (e) {
      if (attempt >= 9 || !RETRYABLE.includes(errCode(e) ?? "")) throw e;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 15); // Electron main (Node) has no Bun.sleepSync
    }
  }
}

/** Write `data` to `path` atomically (temp + fsync + rename). Returns the written file's stat. `rename` and
 *  `sync` are injectable for the settings store's test seam. */
export function writeAtomic(path: string, data: string | Uint8Array, rename: (from: string, to: string) => void = renameSync, sync: (fd: number) => void = fsyncSync): { mtimeMs: number; size: number } {
  const tmp = `${path}.${process.pid}.${crypto.randomUUID().slice(0, 8)}.tmp`;
  try {
    const fd = openSync(tmp, "w", 0o600);
    let st: { mtimeMs: number; size: number };
    try {
      writeFileSync(fd, data);
      try { fchmodSync(fd, 0o600); } catch { /* best-effort on Windows */ }
      sync(fd);
      st = fstatSync(fd); // rename keeps mtime + size, so this keys a memo for the final file
    } finally { closeSync(fd); }
    withRetry(() => rename(tmp, path));
    return st;
  } catch (e) {
    try { unlinkSync(tmp); } catch { /* already renamed or never created */ }
    throw e;
  }
}

/** The file a path leads to: a link stays a link, its target is what is replaced. */
function linkTarget(path: string): string {
  let target = path;
  for (let hop = 0; hop < 32; hop++) {
    let next: string;
    try { next = readlinkSync(target); } catch { break; }
    // The folder as the system finds it: `..` in a link is taken from there, not from the words of the path.
    target = resolve(realpathSync(dirname(target)), next);
  }
  return target;
}

/** Attributes a new file gets by itself, so that a replacement loses nothing. */
const GIVEN_BY_THE_SYSTEM = new Set(["security.selinux", "com.apple.provenance"]);

type Symbols = Record<string, (...args: unknown[]) => unknown>;
let cLibrary: { symbols: Symbols; ptr: (b: Uint8Array) => unknown } | undefined;

/** Whether the file at `path` has an ACL or extended attributes, which a replacement would not have. True where
 *  the system cannot be asked. */
function carriesMore(path: string): boolean {
  if (process.platform !== "linux" && process.platform !== "darwin") return false;
  const mac = process.platform === "darwin";
  try {
    if (!cLibrary) {
      // Loaded on first use: Electron bundles this module for Node, which has no bun:ffi.
      const spec = "bun:ffi";
      const { dlopen, ptr, FFIType: t } = require(spec);
      const list = { args: mac ? [t.ptr, t.ptr, t.u64, t.i32] : [t.ptr, t.ptr, t.u64], returns: t.i64 };
      const acl = { acl_get_file: { args: [t.ptr, t.i32], returns: t.ptr }, acl_free: { args: [t.ptr], returns: t.i32 } };
      cLibrary = { symbols: dlopen(mac ? "/usr/lib/libSystem.B.dylib" : "libc.so.6", { listxattr: list, ...(mac ? acl : {}) }).symbols, ptr };
    }
    const { symbols, ptr } = cLibrary;
    const name = ptr(Buffer.from(`${path}\0`));
    const names = Buffer.alloc(4096);
    const length = Number(symbols.listxattr!(name, ptr(names), names.length, ...(mac ? [0] : [])));
    // A file system without attributes answers with an error, as does a list too long to hold.
    if (length > 0 && names.toString("utf8", 0, length).split("\0").some((n) => n && !GIVEN_BY_THE_SYSTEM.has(n))) return true;
    if (!mac) return false;
    const acl = symbols.acl_get_file!(name, 0x100 /* ACL_TYPE_EXTENDED */);
    if (acl) symbols.acl_free!(acl);
    return !!acl;
  } catch {
    return true;
  }
}

/** Puts `tmp` in the place of `target` on Windows, which keeps the target's ACL and attributes. Throws where that
 *  is refused. */
function replaceOnWindows(target: string, tmp: string): void {
  const { dlopen, ptr, FFIType: t } = require("bun:ffi");
  const { ReplaceFileW } = dlopen("kernel32.dll", { ReplaceFileW: { args: [t.ptr, t.ptr, t.ptr, t.u32, t.ptr, t.ptr], returns: t.i32 } }).symbols;
  const wide = (s: string) => Buffer.from(`${s}\0`, "utf16le");
  const [to, from] = [wide(target), wide(tmp)];
  if (!ReplaceFileW(ptr(to), ptr(from), null, 0, null, null)) throw Object.assign(new Error("the file could not be replaced"), { code: "EPERM" });
}

/** Replace the content of a user's file, or make it. The new content is written beside the file and renamed onto it,
 *  so the file holds the old or the new content at every moment. Mode and owner stay, and a link stays a link.
 *  `unchanged` is asked directly before the file changes, again before each further try; false writes nothing and
 *  returns false. Throws as a plain write would (no such right, a folder, no space). A file that a replacement would change in another way is written
 *  where it is: one with a second name, an ACL or extended attributes, one whose folder takes no new file, and on
 *  Windows one that another program holds open. */
export function replaceFile(path: string, data: string | Uint8Array, unchanged: () => boolean = () => true): boolean {
  const target = linkTarget(path);
  let old: Stats | undefined;
  try { old = statSync(target); } catch (e) { if (errCode(e) !== "ENOENT") throw e; }
  // A file the user may not write stays as it is: a rename would replace it all the same.
  if (old) closeSync(openSync(target, "r+"));
  const tmp = join(dirname(target), `.${basename(target).slice(0, 64)}.${crypto.randomUUID().slice(0, 8)}.tmp`);
  const refused = (e: unknown): boolean => !!old && ["EACCES", "EPERM", "EBUSY"].includes(errCode(e) ?? "");
  const inPlace = (): boolean => { if (!unchanged()) return false; writeFileSync(target, data); return true; };
  if (old && (old.nlink > 1 || carriesMore(target))) return inPlace();
  let beside = false;
  try {
    let fd: number;
    try { fd = openSync(tmp, "wx", old ? 0o600 : 0o666); } catch (e) {
      if (!refused(e)) throw e;
      return inPlace();
    }
    beside = true;
    // A folder with a default ACL gives it to the new file, which could then reach more people than the old one.
    if (old && carriesMore(tmp)) { closeSync(fd); unlinkSync(tmp); return inPlace(); }
    let owned = true;
    try {
      writeFileSync(fd, data);
      if (old) {
        const made = fstatSync(fd);
        if (made.uid !== old.uid || made.gid !== old.gid) { try { fchownSync(fd, old.uid, old.gid); } catch { owned = false; } }
        try { fchmodSync(fd, old.mode & 0o7777); } catch { /* best-effort on Windows */ }
      }
      fsyncSync(fd);
    } finally { closeSync(fd); }
    if (!unchanged()) { unlinkSync(tmp); return false; }
    // Another user's file that cannot be given back to them is written where it is, and stays theirs.
    if (!owned) { writeFileSync(target, data); unlinkSync(tmp); return true; }
    // Who held the file may have written to it before it came free.
    let again = false, done = true;
    try {
      withRetry(() => {
        if (again && !unchanged()) { done = false; return; }
        again = true;
        if (old && process.platform === "win32") replaceOnWindows(target, tmp); else renameSync(tmp, target);
      });
    } catch (e) {
      if (!refused(e)) throw e;
      done = inPlace();
    }
    try { unlinkSync(tmp); } catch { /* renamed, or taken by a refused replacement */ }
    return done;
  } catch (e) {
    if (beside) { try { unlinkSync(tmp); } catch { /* already renamed */ } }
    throw e;
  }
}
