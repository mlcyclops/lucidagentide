// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Tests for the in-app editor's gated read/write (ADR-0036). The load-bearing properties:
//   - paths are confined to the workspace (no arbitrary read/write),
//   - a save with a >=high finding is BLOCKED and never reaches disk (the gate, fail-closed),
//   - conflict detection refuses to clobber a file that drifted on disk (or a Save-As onto an
//     existing file) unless the caller explicitly overwrites.
// The scanner is injected (deps.scanner) so these run offline without the Python sidecar.
import { dlopen, FFIType, ptr } from "bun:ffi";
import { afterAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, lstatSync, linkSync, mkdtempSync, readdirSync, statSync, symlinkSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { homedir } from "node:os";
import { join } from "node:path";
import type { ScannerClient } from "../harness/security/scanner_client.ts";
import { readEditorFile, saveEditorFile } from "./editor.ts";
import { replaceFile } from "./atomic_file.ts";

// A temp dir UNDER home, so pathWithin(homedir, …) passes (the GUI file boundary, ADR-0023).
const root = mkdtempSync(join(homedir(), ".lucid-edit-test-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const sha256 = (s: string) => createHash("sha256").update(s, "utf8").digest("hex");

// Extended attributes, asked of the C library: a test machine need not have the attr and acl tools. Linux only.
interface Libc {
  setxattr: (path: unknown, name: unknown, value: unknown, size: number, flags: number) => number;
  getxattr: (path: unknown, name: unknown, value: unknown, size: number) => number | bigint;
}
let libc: Libc | undefined;
function openLibc(): Libc {
  return dlopen("libc.so.6", {
    setxattr: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.u64, FFIType.i32], returns: FFIType.i32 },
    getxattr: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.u64], returns: FFIType.i64 },
  }).symbols as unknown as Libc; // bun:ffi types every symbol loosely; the table above is the contract
}
const cString = (s: string) => Buffer.from(`${s}\0`);
function setAttribute(path: string, name: string, value: Uint8Array): void {
  expect((libc ??= openLibc()).setxattr(ptr(cString(path)), ptr(cString(name)), ptr(value), value.length, 0)).toBe(0);
}
/** The attribute's value, or null when the file has none of that name. */
function attribute(path: string, name: string): Buffer | null {
  const value = Buffer.alloc(256);
  const length = Number((libc ??= openLibc()).getxattr(ptr(cString(path)), ptr(cString(name)), ptr(value), value.length));
  return length < 0 ? null : value.subarray(0, length);
}
/** A default ACL that names `uid`, as the system keeps it: version 2, then tag, permissions and id of each entry. */
function defaultAclFor(uid: number): Buffer {
  const entries: [number, number, number][] = [[0x01, 7, 0xffffffff], [0x02, 7, uid], [0x04, 5, 0xffffffff], [0x10, 7, 0xffffffff], [0x20, 5, 0xffffffff]];
  const acl = Buffer.alloc(4 + entries.length * 8);
  acl.writeUInt32LE(2, 0);
  entries.forEach(([tag, perm, id], i) => { acl.writeUInt16LE(tag, 4 + i * 8); acl.writeUInt16LE(perm, 6 + i * 8); acl.writeUInt32LE(id, 8 + i * 8); });
  return acl;
}

// Fake scanners: clean (no findings) vs poison (a high-severity finding when the text contains POISON).
const fake = (findings: (t: string) => unknown[]): ScannerClient =>
  ({ scan: async (t: string) => ({ findings: findings(t), scanner_version: "test" }) }) as unknown as ScannerClient;
const cleanScanner = fake(() => []);
const poisonScanner = fake((t) => (/POISON/.test(t) ? [{ type: "zero-width", codepoint: "U+200B", index: 0, severity: "high" }] : []));

describe("readEditorFile", () => {
  test("reads a workspace file with mtime + content hash", () => {
    const p = join(root, "a.ts"); writeFileSync(p, "export const x = 1;\n");
    const r = readEditorFile(p);
    expect(r.ok).toBe(true);
    expect(r.content).toBe("export const x = 1;\n");
    expect(r.sha256).toBe(sha256("export const x = 1;\n"));
    expect(typeof r.mtime).toBe("number");
  });
  test("rejects a path outside home", () => {
    const r = readEditorFile("/etc/passwd");
    expect(r.ok).toBe(false);
    expect(r.error).toMatch(/outside your home folder/i);
  });
  test("a missing file reports doesn't-exist", () => {
    const r = readEditorFile(join(root, "ghost.ts"));
    expect(r.ok).toBe(false);
    expect(r.error).toMatch(/doesn't exist/i);
  });
});

describe("saveEditorFile (gated)", () => {
  test("clean content writes and returns the new hash", async () => {
    const p = join(root, "clean.ts");
    const r = await saveEditorFile({ path: p, content: "const y = 2;\n" }, { scanner: cleanScanner });
    expect(r.ok).toBe(true);
    expect(existsSync(p)).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("const y = 2;\n");
    expect(r.sha256).toBe(sha256("const y = 2;\n"));
  });

  test("a >=high finding BLOCKS the save — nothing reaches disk (fail-closed gate)", async () => {
    const p = join(root, "poison.ts");
    const r = await saveEditorFile({ path: p, content: "const a = 1; // POISON\n" }, { scanner: poisonScanner });
    expect(r.ok).toBe(false);
    expect(r.blocked).toBe(true);
    expect(existsSync(p)).toBe(false); // the buffer never landed
  });

  test("rejects a save outside home", async () => {
    const r = await saveEditorFile({ path: "/etc/lucid-escape.ts", content: "x" }, { scanner: cleanScanner });
    expect(r.ok).toBe(false);
    expect(r.error).toMatch(/inside your home folder/i);
  });

  test("conflict: on-disk hash drifted since open → refuse without overwrite, then overwrite forces", async () => {
    const p = join(root, "conflict.ts"); writeFileSync(p, "v1\n");
    const r1 = await saveEditorFile({ path: p, content: "v2\n", baseSha: sha256("WRONG") }, { scanner: cleanScanner });
    expect(r1.ok).toBe(false);
    expect(r1.conflict).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("v1\n"); // untouched
    const r2 = await saveEditorFile({ path: p, content: "v2\n", baseSha: sha256("WRONG"), overwrite: true }, { scanner: cleanScanner });
    expect(r2.ok).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("v2\n");
  });

  test("Save-As onto an existing file with no baseSha is a conflict (no silent clobber)", async () => {
    const p = join(root, "exists.ts"); writeFileSync(p, "original\n");
    const r = await saveEditorFile({ path: p, content: "new\n" }, { scanner: cleanScanner });
    expect(r.ok).toBe(false);
    expect(r.conflict).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("original\n");
  });

  test("saving with the correct baseSha succeeds (no false conflict)", async () => {
    const p = join(root, "match.ts"); writeFileSync(p, "base\n");
    const r = await saveEditorFile({ path: p, content: "next\n", baseSha: sha256("base\n") }, { scanner: cleanScanner });
    expect(r.ok).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("next\n");
  });
});

// P-IDE.6: the full editor lifecycle through BOTH functions — the round-trip the renderer drives
// (open → edit → save → re-save) and the conflict cycle (open → external change → conflict → overwrite).
describe("editor lifecycle (read ↔ save)", () => {
  test("save → read round-trip: the read's hash matches what save reported", async () => {
    const p = join(root, "rt.ts");
    const saved = await saveEditorFile({ path: p, content: "const v = 1;\n" }, { scanner: cleanScanner });
    expect(saved.ok).toBe(true);
    const read = readEditorFile(p);
    expect(read.ok).toBe(true);
    expect(read.content).toBe("const v = 1;\n");
    expect(read.sha256).toBe(saved.sha256); // the hash the editor would carry forward as baseSha
  });

  test("open → external change → conflict → overwrite → reopen reflects the overwrite", async () => {
    const p = join(root, "life.ts"); writeFileSync(p, "v1\n");
    const opened = readEditorFile(p);                       // editor opens the file (carries baseSha)
    expect(opened.ok).toBe(true);
    writeFileSync(p, "external edit\n");                    // someone changes it on disk
    const blocked = await saveEditorFile({ path: p, content: "my edit\n", baseSha: opened.sha256 }, { scanner: cleanScanner });
    expect(blocked.conflict).toBe(true);                    // editor refuses to clobber
    expect(blocked.currentSha).toBe(sha256("external edit\n"));
    const forced = await saveEditorFile({ path: p, content: "my edit\n", baseSha: opened.sha256, overwrite: true }, { scanner: cleanScanner });
    expect(forced.ok).toBe(true);
    const reopened = readEditorFile(p);
    expect(reopened.content).toBe("my edit\n");
    expect(reopened.sha256).toBe(forced.sha256);
  });

  test("consecutive in-editor saves chain cleanly (each save's hash becomes the next baseSha)", async () => {
    const p = join(root, "chain.ts");
    const s1 = await saveEditorFile({ path: p, content: "a\n" }, { scanner: cleanScanner });        // Save As (no baseSha, new file)
    expect(s1.ok).toBe(true);
    const s2 = await saveEditorFile({ path: p, content: "b\n", baseSha: s1.sha256 }, { scanner: cleanScanner }); // edit again with the prior hash
    expect(s2.ok).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("b\n");
  });
});

describe("what a save leaves on disk", () => {
  test("a file that is not UTF-8 text is not opened", () => {
    const p = join(root, "latin1.txt"); writeFileSync(p, Buffer.from([0x63, 0x61, 0x66, 0xe9]));
    const r = readEditorFile(p);
    expect(r.ok).toBe(false);
    expect(r.error).toMatch(/not UTF-8/);
    expect([...readFileSync(p)]).toEqual([0x63, 0x61, 0x66, 0xe9]);
  });
  test.skipIf(process.platform === "win32")("a new file takes the place of the old one, and its link and mode stay", async () => {
    const dir = join(root, "swap"); mkdirSync(dir);
    const file = join(dir, "run.sh"), link = join(dir, "link.sh");
    writeFileSync(file, "one\n"); chmodSync(file, 0o750); symlinkSync("run.sh", link);
    const before = statSync(file).ino;
    const r = await saveEditorFile({ path: link, content: "two\n", overwrite: true }, { scanner: cleanScanner });
    expect(r.ok).toBe(true);
    // A write into the file would keep it, and an interrupted one would leave a part of the new text.
    expect(statSync(file).ino).not.toBe(before);
    expect(statSync(file).mode & 0o7777).toBe(0o750);
    expect(lstatSync(link).isSymbolicLink()).toBe(true);
    expect(readFileSync(file, "utf8")).toBe("two\n");
    expect(readdirSync(dir).sort()).toEqual(["link.sh", "run.sh"]);
  });
  test.skipIf(process.platform === "win32")("a file in a folder that takes no new one is still saved", async () => {
    const dir = join(root, "closed"); mkdirSync(dir);
    const p = join(dir, "a.txt"); writeFileSync(p, "one\n");
    chmodSync(dir, 0o555);
    try {
      expect((await saveEditorFile({ path: p, content: "two\n", baseSha: sha256("one\n") }, { scanner: cleanScanner })).ok).toBe(true);
      expect(readFileSync(p, "utf8")).toBe("two\n");
    } finally {
      chmodSync(dir, 0o755);
    }
  });
  test.skipIf(process.platform === "win32")("a link with dots in it is followed from the folder it is in", async () => {
    const dir = join(root, "dots"); mkdirSync(join(dir, "real", "deep", "dir"), { recursive: true });
    writeFileSync(join(dir, "real", "deep", "b.txt"), "old\n");
    writeFileSync(join(dir, "b.txt"), "other\n");
    symlinkSync("real/deep/dir", join(dir, "short"));
    symlinkSync("../b.txt", join(dir, "real", "deep", "dir", "a.txt"));
    const r = await saveEditorFile({ path: join(dir, "short", "a.txt"), content: "mine\n", baseSha: sha256("old\n") }, { scanner: cleanScanner });
    expect(r.ok).toBe(true);
    expect(readFileSync(join(dir, "real", "deep", "b.txt"), "utf8")).toBe("mine\n");
    expect(readFileSync(join(dir, "b.txt"), "utf8")).toBe("other\n");
  });
  test.skipIf(process.platform !== "linux")("a second name and extended attributes stay", () => {
    const dir = join(root, "kept"); mkdirSync(dir);
    const [file, other, marked] = [join(dir, "a.txt"), join(dir, "b.txt"), join(dir, "m.txt")];
    writeFileSync(file, "one\n"); linkSync(file, other);
    expect(replaceFile(file, "two\n")).toBe(true);
    expect(readFileSync(other, "utf8")).toBe("two\n");
    writeFileSync(marked, "one\n");
    setAttribute(marked, "user.tag", Buffer.from("x"));
    expect(replaceFile(marked, "two\n")).toBe(true);
    expect(attribute(marked, "user.tag")?.toString()).toBe("x");
    expect(replaceFile(marked, "three\n", () => false)).toBe(false);
    expect(readFileSync(marked, "utf8")).toBe("two\n");
  });
  test.skipIf(process.platform !== "linux")("a default ACL of the folder reaches no saved file", () => {
    const dir = join(root, "default-acl"); mkdirSync(dir);
    const file = join(dir, "a.txt"); writeFileSync(file, "one\n");
    setAttribute(dir, "system.posix_acl_default", defaultAclFor(process.getuid!()));
    expect(replaceFile(file, "two\n")).toBe(true);
    expect(attribute(file, "system.posix_acl_access")).toBeNull();
  });
  test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("a file the user may not write stays", async () => {
    const p = join(root, "read-only.ts"); writeFileSync(p, "one\n"); chmodSync(p, 0o444);
    const r = await saveEditorFile({ path: p, content: "two\n", baseSha: sha256("one\n") }, { scanner: cleanScanner });
    expect(r.ok).toBe(false);
    expect(readFileSync(p, "utf8")).toBe("one\n");
  });
  test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("a file written where it is keeps a change made meanwhile", () => {
    const dir = join(root, "closed-meanwhile"); mkdirSync(dir);
    const p = join(dir, "a.txt"); writeFileSync(p, "theirs\n");
    chmodSync(dir, 0o555);
    try {
      expect(replaceFile(p, "mine\n", () => false)).toBe(false);
      expect(readFileSync(p, "utf8")).toBe("theirs\n");
    } finally {
      chmodSync(dir, 0o755);
    }
  });
  test("a change made while the save is scanned is kept", async () => {
    const p = join(root, "meanwhile.ts"); writeFileSync(p, "one\n");
    const writes = fake(() => { writeFileSync(p, "theirs\n"); return []; });
    const r = await saveEditorFile({ path: p, content: "mine\n", baseSha: sha256("one\n") }, { scanner: writes });
    expect(r.conflict).toBe(true);
    expect(readFileSync(p, "utf8")).toBe("theirs\n");
  });
});
