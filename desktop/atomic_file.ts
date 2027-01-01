// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/atomic_file.ts
//
// The crash-safe write shared by the settings store (P-SETTINGS.1, ADR-0439) and the engine vault
// (P-VAULT-KEYS.1, ADR-0472): temp file + fsync + rename, so a reader sees the old bytes or the new
// bytes, never a torn file, and the result is user-only (0600; best-effort on Windows).

import { closeSync, fchmodSync, fchownSync, fstatSync, fsyncSync, openSync, readlinkSync, renameSync, statSync, unlinkSync, writeFileSync, type Stats } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";

export const errCode = (e: unknown): string | undefined => (e as NodeJS.ErrnoException | undefined)?.code;

/** Windows briefly refuses an open or a rename while another handle (antivirus, OneDrive, a second
 *  reader) holds the file; retry a few times before treating the failure as real. */
export const RETRYABLE = ["EPERM", "EBUSY", "EACCES"];
export function withRetry<T>(op: () => T): T {
  for (let attempt = 0; ; attempt++) {
    try { return op(); } catch (e) {
      if (attempt >= 9 || !RETRYABLE.includes(errCode(e) ?? "")) throw e;
      Bun.sleepSync(15);
    }
  }
}

/** Write `data` to `path` atomically (temp + fsync + rename). Returns the written file's stat. `rename`
 *  is injectable so the settings store's test seam can refuse it on cue. */
export function writeAtomic(path: string, data: string | Uint8Array, rename: (from: string, to: string) => void = renameSync): { mtimeMs: number; size: number } {
  const tmp = `${path}.${process.pid}.${crypto.randomUUID().slice(0, 8)}.tmp`;
  try {
    const fd = openSync(tmp, "w", 0o600);
    let st: { mtimeMs: number; size: number };
    try {
      writeFileSync(fd, data);
      try { fchmodSync(fd, 0o600); } catch { /* best-effort on Windows */ }
      fsyncSync(fd);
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
    target = resolve(dirname(target), next);
  }
  return target;
}

/** Replace the content of a user's file, or make it. The new content is written beside the file and renamed onto it,
 *  so the file holds the old or the new content at every moment. Mode and owner stay, and a link stays a link.
 *  `unchanged` is asked directly before the file changes; false writes nothing and returns false. Throws as a plain
 *  write would (no such right, a folder, no space). A file that cannot be replaced is written where it is: one whose
 *  folder takes no new file, and on Windows one that another program holds open. */
export function replaceFile(path: string, data: string | Uint8Array, unchanged: () => boolean = () => true): boolean {
  const target = linkTarget(path);
  let old: Stats | undefined;
  try { old = statSync(target); } catch (e) { if (errCode(e) !== "ENOENT") throw e; }
  // A file the user may not write stays as it is: a rename would replace it all the same.
  if (old) closeSync(openSync(target, "r+"));
  const tmp = join(dirname(target), `.${basename(target).slice(0, 64)}.${crypto.randomUUID().slice(0, 8)}.tmp`);
  const refused = (e: unknown): boolean => !!old && ["EACCES", "EPERM", "EBUSY"].includes(errCode(e) ?? "");
  let beside = false;
  try {
    let fd: number;
    try { fd = openSync(tmp, "wx", old ? 0o600 : 0o666); } catch (e) {
      if (!refused(e)) throw e;
      if (!unchanged()) return false;
      writeFileSync(target, data);
      return true;
    }
    beside = true;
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
    try { withRetry(() => renameSync(tmp, target)); } catch (e) {
      if (!refused(e)) throw e;
      writeFileSync(target, data);
      unlinkSync(tmp);
    }
    return true;
  } catch (e) {
    if (beside) { try { unlinkSync(tmp); } catch { /* already renamed */ } }
    throw e;
  }
}
