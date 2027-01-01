// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_folder.ts - P-AGENT.FOLDER1 (ADR-0806): change the folder a right-rail Agent lives in.
//
// Three ways, the user's choice in the Agent's module:
//   point  the Agent uses another folder; nothing on disk moves (also how a folder moved by hand is found again);
//   copy   everything is copied to a new or empty folder and the new Agent lives there; the old folder stays;
//   move   a rename when both sit on one volume (atomic, nothing doubled), else a copy that is checked entry by entry
//          (every path, its kind and its size) before the old folder is deleted.
// Then the paths the Agent's own instructions name are repointed IN PLACE in the folder it now uses: every
// AGENTS.md / CLAUDE.md / GEMINI.md / SKILL.md / HANDOFF.md, and the text files under its agent settings folders
// (.agents, .claude, .omp, .lucid, .codex, .gemini, .cursor, a top-level skills/) and .mcp.json, wherever they name the
// old folder (native, forward-slash, JSON-escaped, UNC, file URL, %20 and ~ spellings). Nothing outside that set is
// edited. LUCID's own state follows for point and move: Main's folder (move, or a point away from a folder that is
// gone), the recent folders, the report repos, the setup-asked marks, the scheduled jobs that target the folder, the
// chat sessions recorded in it and the Fleet lane ledger.
//
// Never on the engine's event loop: every walk, copy, check, delete and git call is async, the copy reports progress
// and can be stopped until it is checked. One change at a time per folder.
//
// Transactional: a copy is made beside the new folder and renamed into place only once it matches the original. The
// state is written only after the disk change has happened; if that write fails the disk change is undone. After the
// state is written nothing can throw: repointing the files is best effort per file, and a move by copy deletes the old
// folder last. A journal (~/.omp/lucid-folder-change.json) names the step in progress, so an engine killed mid-change
// finishes or undoes it at the next start (recoverFolderChange): it never leaves the folder in one place and LUCID's
// state in the other.
//
// Fail-closed: a folder LUCID must not write or delete (a drive root, a folder that holds the home folder, the home
// folder itself, LUCID's own data, the system's folders) is refused; copy and move never write into a folder that has
// files; a linked git worktree is never copied (the copy would share the original repository's HEAD and index). Main's
// agent is stopped, and its exit confirmed, before Main's own folder is moved (Windows will not rename a folder a live
// process works in). Git: a moved repository or worktree is repaired with `git worktree repair`; a copied repository
// drops the original's worktree records (they belong to the original).

import { constants, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync, type Dirent } from "node:fs";
import { chmod, copyFile, lstat, mkdir, open, readdir, readFile, readlink, rename, rm, rmdir, stat, symlink, utimes, writeFile } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { dirname, isAbsolute, join, parse, resolve } from "node:path";
import { hostGit } from "./host_git.ts";
import { CLONE_ROOT } from "./workspace.ts";

export type FolderMode = "point" | "copy" | "move";
export const FOLDER_MODES: readonly FolderMode[] = ["point", "copy", "move"];

export interface FolderChangeRequest { from: string; to: string; mode: FolderMode; rewrite: boolean }

export interface FolderChangeResult {
  /** The folder the Agent uses now (resolved). */
  path: string;
  mode: FolderMode;
  /** Agent files whose paths were repointed, relative to `path` with forward slashes. */
  files: string[];
  /** Agent files that name the old folder but could not be rewritten (read-only or locked): they still name it. */
  unchanged: string[];
  /** "repaired": a moved repository's linked worktrees now find it; "dropped": a copy left the original's worktrees. */
  worktrees: "repaired" | "dropped" | null;
  /** Move only: true when the old folder is gone. */
  removedOld: boolean;
  /** Move only, when the copy landed but part of the old folder could not be deleted. */
  leftover?: string;
}

/** What the route answers: the disk result plus the LUCID state that followed it. */
export interface FolderChangeView extends FolderChangeResult { mainMoved: boolean; jobsMoved: number; sessionsMoved: number }

/** Where a running change is. `cancellable` holds until the copy has been checked; after that the change finishes. */
export type FolderPhase = "waiting" | "moving" | "counting" | "copying" | "verifying" | "saving" | "repointing" | "removing";
export interface FolderProgress {
  from: string; to: string; mode: FolderMode; phase: FolderPhase;
  files: number; bytes: number; totalFiles: number; totalBytes: number;
  cancellable: boolean;
}

/** A message the user reads as it is. Any other error is a raw system error and is worded by `errorText`. */
export class FolderError extends Error {}

const WIN = process.platform === "win32";
const errCode = (e: unknown): string | undefined => (e && typeof e === "object" && "code" in e && typeof e.code === "string" ? e.code : undefined);
const errorText = (e: unknown): string => {
  if (e instanceof FolderError) return e.message;
  const code = errCode(e);
  return code ? `The folder change did not run (${code}). Nothing changed.` : e instanceof Error ? e.message : String(e);
};

/** Separators folded to `/`, a UNC path's leading `//` kept, the trailing separator dropped (a drive root keeps its). */
function fold(p: string): string {
  const t = p.trim();
  const unc = /^[\\/]{2}[^\\/]/.test(t);
  let s = t.replace(/[\\/]+/g, "/");
  if (unc) s = `/${s}`;
  if (s.length > 1 && !/^[A-Za-z]:\/$/.test(s)) s = s.replace(/\/$/, "");
  return s;
}
/** One comparison everywhere: separators folded, trailing separator dropped, case folded on Windows. */
export function samePathKey(p: string, win = WIN): string {
  const s = fold(p);
  return win ? s.toLowerCase() : s;
}
/** `child` is `parent` or inside it. */
export function within(child: string, parent: string, win = WIN): boolean {
  const c = samePathKey(child, win), p = samePathKey(parent, win);
  return c === p || c.startsWith(p.endsWith("/") ? p : `${p}/`);
}
/** `p` with its `from` prefix replaced by `to` (p must be within from), in `to`'s own separator. */
export function rebase(p: string, from: string, to: string, win = WIN): string {
  const rest = fold(p).slice(fold(from).length).replace(/^\//, "");
  if (!rest) return to;
  const sep = /\\/.test(to) ? "\\" : /\//.test(to) ? "/" : win ? "\\" : "/";
  return `${to.replace(/[\\/]+$/, "")}${sep}${rest.split("/").join(sep)}`;
}

/** Folders LUCID never writes into or deletes for this feature. */
export function protectedFolders(env: NodeJS.ProcessEnv = process.env, home = homedir()): string[] {
  const out = [home, join(home, ".omp"), join(home, ".lucid"), join(home, "AppData"), join(home, "Library")];
  if (WIN) {
    for (const k of ["SystemRoot", "windir", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData", "APPDATA", "LOCALAPPDATA"]) if (env[k]) out.push(env[k]!);
  } else {
    out.push("/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/opt", "/proc", "/root", "/sbin", "/sys", "/usr", "/var", "/System", "/Library", "/Applications", "/private");
  }
  return out;
}
const isRoot = (p: string): boolean => parse(p).root.replace(/[\\/]+$/, "") === p.replace(/[\\/]+$/, "");
/** Writing or deleting here would hit a drive root, a folder that holds the home folder, the home folder itself, or a
 *  protected folder (or one inside it, except the home folder's own children: ~/projects/app is fine, ~/.omp/x is not).
 *  A folder inside the system's temp folder is the user's to use (the temp folder itself is not), and so is a project
 *  LUCID cloned for the user under `clones` (~/.omp/lucid-workspaces/<name>, the folder itself is not). */
export function unsafeFolder(p: string, protect: readonly string[] = protectedFolders(), home = homedir(), temp = tmpdir(), clones = CLONE_ROOT()): string | null {
  if (isRoot(p)) return "a drive or disk root";
  if (samePathKey(p) === samePathKey(temp)) return "the system's temp folder itself";
  if (within(p, temp)) return null;
  if (within(home, p) && samePathKey(home) !== samePathKey(p)) return "a folder that holds your home folder";
  if (within(p, clones) && samePathKey(p) !== samePathKey(clones)) return null;
  for (const x of protect) {
    if (samePathKey(x) === samePathKey(home)) { if (samePathKey(p) === samePathKey(home)) return "your home folder itself"; continue; }
    if (within(p, x)) return `a folder LUCID or the system owns (${x})`;
  }
  return null;
}

const isDir = (p: string): boolean => { try { return statSync(p).isDirectory(); } catch { return false; } };
const isEmptyDir = (p: string): boolean => { try { return readdirSync(p).length === 0; } catch { return false; } };
/** "repo": `.git` is a folder; "worktree": `.git` is a file (a linked worktree of another repository). */
function gitKind(root: string): "repo" | "worktree" | null {
  try { const st = lstatSync(join(root, ".git")); return st.isDirectory() ? "repo" : st.isFile() ? "worktree" : null; } catch { return null; }
}
const hasWorktrees = (root: string): boolean => gitKind(root) === "repo" && isDir(join(root, ".git", "worktrees")) && !isEmptyDir(join(root, ".git", "worktrees"));

export const LINKED_WORKTREE_COPY = "This folder is a git worktree of another repository, so a copy would share that repository's branch and staging area. Choose Move or Point at, or make a new worktree with git.";

/** PURE apart from reading the disk: why this change cannot run, or null. */
export function checkFolderChange(req: FolderChangeRequest, protect?: readonly string[]): string | null {
  if (!FOLDER_MODES.includes(req.mode)) return "Choose point, copy or move.";
  const from = req.from.trim(), to = req.to.trim();
  if (!from || !to) return "Choose the new folder first.";
  if (!isAbsolute(from) || !isAbsolute(to)) return "Use a full folder path (for example C:\\Users\\you\\projects\\app).";
  const f = resolve(from), t = resolve(to);
  if (samePathKey(f) === samePathKey(t)) return "That is already this Agent's folder.";
  const toBad = unsafeFolder(t, protect);
  if (req.mode === "point") {
    if (!isDir(t)) return "That folder does not exist. Point at a folder that is there, or choose Copy or Move to make it.";
    if (req.rewrite && toBad) return `LUCID will not edit files in ${toBad}. Turn off updating the paths, or choose a folder of your own.`;
    return null;
  }
  if (!isDir(f)) return "The Agent's current folder is not there any more, so there is nothing to copy. Choose Point at to use the new folder.";
  if (toBad) return `LUCID will not write into ${toBad}. Choose a folder of your own.`;
  if (req.mode === "move") { const fromBad = unsafeFolder(f, protect); if (fromBad) return `LUCID will not remove ${fromBad}. Choose Copy instead.`; }
  if (within(t, f)) return "The new folder cannot be inside the folder it is copied from.";
  if (within(f, t)) return "The new folder cannot contain the folder it is copied from.";
  if (existsSync(t) && !(isDir(t) && isEmptyDir(t))) return "That folder already has files in it. Choose a new or empty folder, or choose Point at to use it as it is.";
  if (req.mode === "copy" && gitKind(f) === "worktree") return LINKED_WORKTREE_COPY;
  return null;
}

// ── repointing the Agent's own files ────────────────────────────────────────────────────────────────────

/** Instruction files, wherever they sit in the folder. */
const CONTEXT_FILES: Readonly<Record<string, true>> = {
  "agents.md": true, "claude.md": true, "gemini.md": true, "skill.md": true, "skills.md": true, "handoff.md": true,
  ".cursorrules": true, "copilot-instructions.md": true, ".mcp.json": true,
};
/** Agent settings folders at the top of the folder: their text files are the Agent's to repoint. */
const AGENT_DIRS: Readonly<Record<string, true>> = { ".agents": true, ".claude": true, ".omp": true, ".lucid": true, ".codex": true, ".gemini": true, ".cursor": true, skills: true };
const TEXT_EXT: Readonly<Record<string, true>> = {
  ".md": true, ".markdown": true, ".txt": true, ".json": true, ".jsonc": true, ".yaml": true, ".yml": true, ".toml": true, ".ini": true,
  ".sh": true, ".ps1": true, ".cmd": true, ".bat": true, ".py": true, ".js": true, ".mjs": true, ".cjs": true, ".ts": true, "": true,
};
/** Never walked: dependencies, build output, git internals, LUCID's worktree folders. */
const SKIP_DIRS: Readonly<Record<string, true>> = {
  node_modules: true, ".git": true, dist: true, build: true, out: true, target: true, vendor: true, ".venv": true, venv: true,
  __pycache__: true, ".next": true, ".turbo": true, ".cache": true,
};
export const MAX_FILE_BYTES = 2 * 1024 * 1024;
const MAX_FILES = 20_000;
const MAX_DEPTH = 12;

/** Is `rel` (forward slashes, relative to the Agent's folder) one of the Agent's own instruction files? */
export function isAgentFile(rel: string): boolean {
  const parts = rel.split("/");
  const name = parts[parts.length - 1]!.toLowerCase();
  if (CONTEXT_FILES[name]) return true;
  if (parts.length < 2 || !AGENT_DIRS[parts[0]!.toLowerCase()]) return false;
  const dot = name.lastIndexOf(".");
  return !!TEXT_EXT[dot > 0 ? name.slice(dot) : ""];
}

const escRe = (s: string): string => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** Every spelling of `from` an instruction file may hold, each with `to` in the same spelling. Longest first. A UNC
 *  folder keeps its leading double separator in every spelling. */
export function pathSpellings(from: string, to: string, home = homedir(), win = WIN): { find: string; put: string }[] {
  const back = (p: string): string => fold(p).replace(/\//g, "\\");
  const pairs: { find: string; put: string }[] = [];
  const add = (find: string, put: string): void => { if (find && !pairs.some((x) => x.find === find)) pairs.push({ find, put }); };
  const f = fold(from), t = fold(to);
  if (win || /\\/.test(from)) { add(back(from).replace(/\\/g, "\\\\"), back(to).replace(/\\/g, "\\\\")); add(back(from), back(to)); }
  add(f, t);
  if (/ /.test(f)) add(f.replace(/ /g, "%20"), t.replace(/ /g, "%20"));
  const h = fold(home);
  if (h && within(f, h, win) && samePathKey(f, win) !== samePathKey(h, win) && within(t, h, win)) {
    add(`~/${f.slice(h.length + 1)}`, `~/${t.slice(h.length + 1)}`);
  }
  return pairs.sort((a, b) => b.find.length - a.find.length);
}

/** A letter or digit in any script, or `_`: what continues a path segment. */
const WORD = "\\p{L}\\p{N}_";
/** Replace every spelling of the old folder in `text`. A match must end the path segment: `C:/a/app` is not
 *  rewritten inside `C:/a/app2` or `C:/a/app.old`, but is inside `C:/a/app/skills` and before a sentence's period. A
 *  spelling that starts with a separator (POSIX `/app`, UNC `\\srv\app`) must also start the path: never after `.`,
 *  `~`, `}`, `$`, `%`, a backslash or another `/` (so `./app`, `../app`, `~/app` and `${HOME}/app` stay), except the
 *  third slash of `file:///`. */
export function repointText(text: string, spellings: readonly { find: string; put: string }[], win = WIN): string {
  let out = text;
  for (const { find, put } of spellings) {
    const before = /^[\\/]/.test(find) ? `(?<![${WORD}.~}$%\\\\])(?<!(?<!file:\\/)\\/)` : `(?<![${WORD}])`;
    const re = new RegExp(`${before}${escRe(find)}(?![${WORD}-]|\\.[${WORD}])`, win ? "giu" : "gu");
    out = out.replace(re, () => put);
  }
  return out;
}

/** The Agent's instruction files under `root` (relative, forward slashes). Async: a large repository is walked off
 *  the event loop. */
export async function agentFiles(root: string): Promise<string[]> {
  const out: string[] = [];
  // Build-output names are skipped only outside the agent settings folders: a skill may well be called "build".
  const skip = (name: string, inAgent: boolean): boolean => name === "node_modules" || name === ".git" || name.endsWith(".lucid-worktrees") || (!inAgent && !!SKIP_DIRS[name]);
  const walk = async (dir: string, rel: string, depth: number, inAgent: boolean): Promise<void> => {
    if (depth > MAX_DEPTH || out.length >= MAX_FILES) return;
    let ents: Dirent[];
    try { ents = await readdir(dir, { withFileTypes: true }); } catch { return; }
    for (const e of ents) {
      const abs = join(dir, e.name), r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isSymbolicLink()) continue;
      const low = e.name.toLowerCase();
      if (e.isDirectory()) {
        const agent = inAgent || (depth === 0 && !!AGENT_DIRS[low]);
        if (!skip(low, agent)) await walk(abs, r, depth + 1, agent);
      } else if (e.isFile() && isAgentFile(r)) {
        try { if ((await lstat(abs)).size <= MAX_FILE_BYTES) out.push(r); } catch { /* gone meanwhile */ }
      }
    }
  };
  await walk(root, "", 0, false);
  return out.sort();
}

/** Repoint the old folder's paths in the Agent's files under `root`. Best effort per file, never throws: `changed` is
 *  what was rewritten, `failed` what names the old folder but could not be written (read-only, locked); its temp file
 *  is removed. A file that is not UTF-8 text is left alone. A UTF-8 BOM, the line endings and the file's mode (an
 *  executable script stays executable) are kept. */
export async function rewriteAgentFiles(root: string, from: string, to: string, home = homedir(), win = WIN): Promise<{ changed: string[]; failed: string[] }> {
  const spellings = pathSpellings(from, to, home, win);
  const changed: string[] = [];
  const failed: string[] = [];
  const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
  for (const rel of await agentFiles(root)) {
    const abs = join(root, ...rel.split("/"));
    let text: string;
    let mode: number;
    try {
      // One handle for the mode and the bytes, so both describe the same file.
      const fh = await open(abs, "r");
      let bytes: Buffer;
      try {
        mode = (await fh.stat()).mode & 0o7777;
        bytes = await fh.readFile();
      } finally { await fh.close(); }
      if (bytes.subarray(0, 8192).includes(0)) continue;
      text = decoder.decode(bytes);
    } catch { continue; }
    const next = repointText(text, spellings, win);
    if (next === text) continue;
    const tmp = `${abs}.lucid-repoint-${process.pid}`;
    try {
      await writeFile(tmp, next, { encoding: "utf8", flag: "wx" });
      if (!WIN) await chmod(tmp, mode);
      await rename(tmp, abs);
      changed.push(rel);
    } catch {
      await rm(tmp, { force: true }).catch(() => {});
      failed.push(rel);
    }
  }
  return { changed, failed };
}

// ── copy and move ────────────────────────────────────────────────────────────────────────────────────────

/** One entry under a folder: its relative path (forward slashes), kind, size (files) and times. */
export interface TreeEntry { rel: string; kind: "dir" | "file" | "link"; size: number; atimeMs: number; mtimeMs: number }
/** Entries listed or copied concurrently: enough to keep the disk busy, bounded so a huge folder never opens
 *  thousands of handles at once. */
const BATCH = 32;

async function inBatches<T, R>(xs: readonly T[], f: (x: T) => Promise<R>, signal?: AbortSignal): Promise<R[]> {
  const out: R[] = [];
  for (let i = 0; i < xs.length; i += BATCH) {
    signal?.throwIfAborted();
    out.push(...await Promise.all(xs.slice(i, i + BATCH).map(f)));
  }
  return out;
}

/** Every entry under `root`, each folder before what it holds. Links are listed, never followed. A device, socket or
 *  pipe is refused: it cannot be copied as a file. */
export async function walkTree(root: string, signal?: AbortSignal): Promise<TreeEntry[]> {
  const out: TreeEntry[] = [];
  const walk = async (dir: string, rel: string): Promise<void> => {
    signal?.throwIfAborted();
    const names = await readdir(dir);
    const sts = await inBatches(names, (n) => lstat(join(dir, n)), signal);
    for (let i = 0; i < names.length; i++) {
      const n = names[i]!, st = sts[i]!, r = rel ? `${rel}/${n}` : n;
      const kind = st.isSymbolicLink() ? "link" : st.isDirectory() ? "dir" : st.isFile() ? "file" : null;
      if (!kind) throw new FolderError(`LUCID cannot copy ${r}: it is a device, socket or pipe, not a file or folder. Nothing changed.`);
      out.push({ rel: r, kind, size: kind === "file" ? st.size : 0, atimeMs: st.atimeMs, mtimeMs: st.mtimeMs });
      if (kind === "dir") await walk(join(dir, n), r);
    }
  };
  await walk(root, "");
  return out;
}

/** PURE: why the copy `b` does not match the original `a` (a missing entry, another kind, another size, an extra
 *  entry), or null when every path matches. */
export function treeDiff(a: readonly TreeEntry[], b: readonly TreeEntry[]): string | null {
  const got = new Map(b.map((e) => [e.rel, e]));
  for (const e of a) {
    const g = got.get(e.rel);
    if (!g) return `${e.rel} is missing`;
    if (g.kind !== e.kind) return `${e.rel} is a ${g.kind}, not a ${e.kind}`;
    if (g.size !== e.size) return `${e.rel} has ${g.size} of ${e.size} bytes`;
  }
  return b.length === a.length ? null : `the copy has ${b.length - a.length} entries the original does not`;
}

const at = (root: string, rel: string): string => join(root, ...rel.split("/"));

/** Copy `entries` of `from` into the existing folder `to`: folders first, then files and links in batches, then the
 *  folders' times (writing into a folder changes its own). Files keep their mode and times; links are copied as links. */
async function copyEntries(from: string, to: string, entries: readonly TreeEntry[], prog: FolderProgress, signal: AbortSignal): Promise<void> {
  const dirs = entries.filter((e) => e.kind === "dir");
  for (const e of dirs) { signal.throwIfAborted(); await mkdir(at(to, e.rel)); }
  await inBatches(entries.filter((e) => e.kind !== "dir"), async (e) => {
    const src = at(from, e.rel), dst = at(to, e.rel);
    if (e.kind === "link") {
      const target = await readlink(src);
      const toDir = await stat(src).then((s) => s.isDirectory(), () => false);
      await symlink(target, dst, toDir ? "dir" : "file");
    } else {
      await copyFile(src, dst, constants.COPYFILE_EXCL);
      await utimes(dst, e.atimeMs / 1000, e.mtimeMs / 1000).catch(() => {});
    }
    prog.files++;
    prog.bytes += e.size;
  }, signal);
  for (const e of [...dirs].reverse()) await utimes(at(to, e.rel), e.atimeMs / 1000, e.mtimeMs / 1000).catch(() => {});
}

/** The folder a copy is built in, beside the new folder (same volume, so it lands with one rename). */
export const stageFor = (to: string): string => `${to}.lucid-copying`;
/** The highest folder on the way to `p` that does not exist yet (null: `p` exists). Removed again after a failure. */
function firstMissing(p: string): string | null {
  let top: string | null = null;
  for (let d = p; !existsSync(d); d = dirname(d)) { top = d; if (dirname(d) === d) break; }
  return top;
}
/** Remove the now-empty folders this change created on the way to the new folder, up to `top`. */
async function pruneEmpty(start: string, top: string | null): Promise<void> {
  if (!top) return;
  for (let d = start; within(d, top); d = dirname(d)) {
    try { await rmdir(d); } catch { return; }
    if (samePathKey(d) === samePathKey(top) || dirname(d) === d) return;
  }
}

export const STOPPED_MSG = "Stopped. Nothing changed: the partial copy was removed and the old folder is as it was.";
export const STOPPED_EARLY_MSG = "Stopped. Nothing changed.";
const LOCKED_MSG = "Windows would not move the folder: a program has it open (an editor, a terminal or File Explorer inside it). Close it and try again, or choose Copy.";

/** Copy `from` to `to` through the stage folder: count, copy, check every entry, then one rename into place. Any
 *  failure or a stop removes the stage and the folders it created, and leaves `from` and `to` as they were. Returns
 *  the undo (remove the copy, give back the empty folder the user chose). */
async function copyStaged(from: string, to: string, top: string | null, prog: FolderProgress, signal: AbortSignal): Promise<() => Promise<void>> {
  const stage = stageFor(to);
  if (existsSync(stage)) throw new FolderError(`A folder named ${stage} is in the way. Remove it and try again. Nothing changed.`);
  const hadTo = existsSync(to);
  try {
    prog.phase = "counting";
    const entries = await walkTree(from, signal);
    for (const e of entries) if (e.kind !== "dir") { prog.totalFiles++; prog.totalBytes += e.size; }
    await mkdir(stage, { recursive: true });
    prog.phase = "copying";
    await copyEntries(from, stage, entries, prog, signal);
    prog.phase = "verifying";
    const diff = treeDiff(entries, await walkTree(stage, signal));
    if (diff) throw new FolderError(`The copy does not match the original (${diff}). Nothing changed: the copy was removed.`);
    signal.throwIfAborted();
    prog.cancellable = false;
    if (hadTo) await rmdir(to); // checkFolderChange allowed only an empty folder here
    try { await rename(stage, to); } catch (e) { if (hadTo && !existsSync(to)) await mkdir(to).catch(() => {}); throw e; }
  } catch (e) {
    await rm(stage, { recursive: true, force: true }).catch(() => {});
    await pruneEmpty(dirname(to), top);
    if (signal.aborted) throw new FolderError(STOPPED_MSG);
    if (e instanceof FolderError) throw e;
    throw new FolderError(`The copy failed (${errCode(e) ?? (e instanceof Error ? e.message : String(e))}). Nothing changed: the partial copy was removed.`);
  }
  return async () => {
    await rm(to, { recursive: true, force: true });
    if (hadTo) await mkdir(to).catch(() => {});
    await pruneEmpty(dirname(to), top);
  };
}

/** Try the one-volume move. True: renamed. False: another volume (EXDEV), so the caller copies. Anything else is
 *  refused with the reason, nothing changed. */
async function renameInto(from: string, to: string, top: string | null, doRename: (a: string, b: string) => Promise<void>): Promise<boolean> {
  await mkdir(dirname(to), { recursive: true });
  const hadTo = existsSync(to);
  if (hadTo) await rmdir(to); // checkFolderChange allowed only an empty folder here
  try { await doRename(from, to); return true; } catch (e) {
    if (hadTo && !existsSync(to)) await mkdir(to).catch(() => {}); // give back the empty folder the user chose
    const code = errCode(e);
    if (code === "EXDEV") return false;
    await pruneEmpty(dirname(to), top);
    throw new FolderError(code === "EPERM" || code === "EBUSY" || code === "EACCES" ? LOCKED_MSG : `The folder could not be moved (${code ?? String(e)}). Nothing changed.`);
  }
}

/** `git worktree repair` in `cwd`, through host_git.ts. False when git failed or was not run on this repository (the
 *  folder moved; git can still be repaired by hand). */
const gitRepair = async (cwd: string): Promise<boolean> => (await hostGit(cwd, ["worktree", "repair"], { timeoutMs: 20_000, top: true })).ok;

// ── LUCID's own state ────────────────────────────────────────────────────────────────────────────────────

export interface FolderState {
  workspace?: string;
  recentWorkspaces?: string[];
  reportRepos?: string[];
  workspaceSetupAsked?: Record<string, number>;
}
export interface JobLike { target: { cwd: string; laneId?: string } }

/** PURE: settings and jobs after the Agent's folder changed. Main's folder follows a move, or a point away from a
 *  folder that is gone; the lists follow too (deduplicated, order kept). Jobs that target the folder (or a folder
 *  inside it) follow a point or a move and lose their `laneId`: the lane they named worked in the old folder, so the
 *  scheduler finds (or recovers) the lane by its name and new folder instead. A copy changes nothing: the original
 *  Agent keeps its own state. */
export function repointState<S extends FolderState, J extends JobLike>(s: S, jobs: readonly J[], from: string, to: string, mode: FolderMode, fromGone: boolean, win = WIN): { settings: S; jobs: J[]; mainMoved: boolean; jobsMoved: number } {
  if (mode === "copy") return { settings: s, jobs: [...jobs], mainMoved: false, jobsMoved: 0 };
  const follow = mode === "move" || fromGone;
  const map = (p: string): string => (within(p, from, win) ? rebase(p, from, to, win) : p);
  const dedupe = (xs: string[]): string[] => xs.filter((p, i) => xs.findIndex((q) => samePathKey(q, win) === samePathKey(p, win)) === i);
  const next: S = { ...s };
  let mainMoved = false;
  if (follow) {
    if (s.workspace && within(s.workspace, from, win)) { next.workspace = map(s.workspace); mainMoved = true; }
    if (s.recentWorkspaces) next.recentWorkspaces = dedupe(s.recentWorkspaces.map(map));
    if (s.reportRepos) next.reportRepos = dedupe(s.reportRepos.map(map));
    if (s.workspaceSetupAsked) next.workspaceSetupAsked = Object.fromEntries(Object.entries(s.workspaceSetupAsked).map(([k, v]) => [map(k), v]));
  }
  let jobsMoved = 0;
  const nextJobs = jobs.map((j) => {
    if (!within(j.target.cwd, from, win)) return j;
    jobsMoved++;
    const { laneId: _lane, ...target } = j.target;
    return { ...j, target: { ...target, cwd: map(j.target.cwd) } } as J;
  });
  return { settings: next, jobs: nextJobs, mainMoved, jobsMoved };
}

// ── the journal: an interrupted change is finished or undone at the next start ──────────────────────────

/** `renaming`: a one-volume move is under way. `copying`: a copy is being built in `stage`. `commit`: the disk has
 *  changed and LUCID's state is being written. `committed`: the state is written; only the files' paths and (move by
 *  copy) the old folder are left. */
export interface FolderJournal {
  v: 1; from: string; to: string; mode: FolderMode; rewrite: boolean;
  phase: "renaming" | "copying" | "commit" | "committed";
  how?: "rename" | "copy";
  stage?: string;
  at: number;
}
export const FOLDER_JOURNAL_PATH = (): string => join(homedir(), ".omp", "lucid-folder-change.json");

export function readFolderJournal(file = FOLDER_JOURNAL_PATH()): FolderJournal | null {
  let o: unknown;
  try { o = JSON.parse(readFileSync(file, "utf8")); } catch { return null; }
  if (!o || typeof o !== "object") return null;
  const j = o as Record<string, unknown>;
  const phases = ["renaming", "copying", "commit", "committed"];
  if (j.v !== 1 || typeof j.from !== "string" || typeof j.to !== "string" || !FOLDER_MODES.includes(j.mode as FolderMode) || typeof j.phase !== "string" || !phases.includes(j.phase)) return null;
  if (!isAbsolute(j.from) || !isAbsolute(j.to)) return null;
  return {
    v: 1, from: j.from, to: j.to, mode: j.mode as FolderMode, rewrite: j.rewrite === true, phase: j.phase as FolderJournal["phase"],
    ...(j.how === "rename" || j.how === "copy" ? { how: j.how } : {}),
    ...(typeof j.stage === "string" ? { stage: j.stage } : {}),
    at: typeof j.at === "number" ? j.at : 0,
  };
}
/** Write the journal (temp file + rename, owner-only), or remove it (null). Throws when it cannot be written. */
export function writeFolderJournal(j: FolderJournal | null, file = FOLDER_JOURNAL_PATH()): void {
  if (!j) { rmSync(file, { force: true }); return; }
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(j), { mode: 0o600 });
  renameSync(tmp, file);
}

// ── running a change ─────────────────────────────────────────────────────────────────────────────────────

export interface FolderLane { name: string; cwd: string; status: string }

/** Everything outside the folder a change touches, injected so the route, the start-up recovery and the tests share
 *  one path. */
export interface FolderRunDeps<S extends FolderState = FolderState, J extends JobLike = JobLike> {
  /** The live Fleet lanes. */
  lanes(): Promise<readonly FolderLane[]>;
  main: {
    /** The folder Main works in now. */
    folder(): string;
    /** Why Main must not be disturbed now (a turn, a goal loop, an automation), or null. */
    busy(): string | null;
    /** Stop Main's agents, confirm their exit, run `work`, and let Main start again only after it (in the folder the
     *  state then names). Throws, and runs nothing, when the exit cannot be confirmed. */
    hold<T>(work: () => Promise<T>): Promise<T>;
    /** Restart Main in the folder the settings name now. */
    restart(): void;
  };
  /** `saved` resolves once a save is on disk (another program may own the file); `undo` puts back what differs between
   *  the settings before and after this change. */
  settings: { load(): S; save(s: S): void; undo?(before: S, after: S): void; saved?(): Promise<void> };
  /** `save` writes the moved jobs; where another program owns the list it asks that one. `ready`: why that cannot be
   *  done now, or null; asked before anything is changed. */
  jobs: { load(): J[]; save(jobs: J[]): void | Promise<void>; ready?(): Promise<string | null> };
  /** Re-key the chat sessions whose recorded folder `map` moves (sessions.rekeySessions). */
  sessions(map: (cwd: string) => string | null): Promise<{ moved: number; failed: number }>;
  /** Append the lane ledger lines that carry its lanes to the new folder (timeline.relocateLaneLedger). */
  ledger(map: (cwd: string) => string | null): number;
  journal: { read(): FolderJournal | null; write(j: FolderJournal | null): void };
  /** One SecurityEvent, metadata only. */
  audit(e: { mode: FolderMode; ok: boolean; reason: string }): void;
  /** Test seam: the rename a move tries first (EXDEV makes it copy). */
  rename?(from: string, to: string): Promise<void>;
}

type StateMoved = { mainMoved: boolean; jobsMoved: number; sessionsMoved: number };

/** The settings may name the new folder and are not known to be set back: their save was not confirmed, or the jobs
 *  could not be saved and the way back for the settings was not confirmed. */
class SettingsNotSetBack extends Error {}

/** Write LUCID's state for a change whose disk part has happened. Throws only before anything is half written: a
 *  failed jobs write puts the settings back and waits until that is on disk; when it is not, or when the save of the
 *  settings itself is not confirmed, it throws SettingsNotSetBack and the caller leaves the folder where the settings
 *  may name it. Sessions and the ledger are best
 *  effort (a session left behind is still on disk, under the old folder). Idempotent: run again, nothing more moves. */
async function commitState<S extends FolderState, J extends JobLike>(from: string, to: string, mode: FolderMode, deps: FolderRunDeps<S, J>): Promise<StateMoved> {
  const fromGone = !existsSync(from);
  const prev = deps.settings.load();
  const next = repointState(prev, deps.jobs.load(), from, to, mode, fromGone);
  if (mode !== "copy") {
    deps.settings.save(next.settings); // throws: nothing was written
    try { if (deps.settings.saved) await deps.settings.saved(); } catch (e) {
      throw new SettingsNotSetBack(errCode(e) ?? (e instanceof Error ? e.message : String(e)), { cause: e });
    }
  }
  const { jobs, jobsMoved } = repointState(prev, deps.jobs.load(), from, to, mode, fromGone); // read after the wait: others change jobs too
  if (jobsMoved) {
    try { await deps.jobs.save(jobs); } catch (e) {
      if (mode !== "copy") {
        try {
          if (deps.settings.undo) deps.settings.undo(prev, next.settings); else deps.settings.save(prev);
          if (deps.settings.saved) await deps.settings.saved();
        } catch { throw new SettingsNotSetBack(errCode(e) ?? (e instanceof Error ? e.message : String(e)), { cause: e }); }
      }
      throw e;
    }
  }
  let sessionsMoved = 0;
  if (mode === "move" || (mode === "point" && fromGone)) {
    const map = (p: string): string | null => (within(p, from) ? rebase(p, from, to) : null);
    try { sessionsMoved = (await deps.sessions(map)).moved; } catch { /* best effort, see above */ }
    try { deps.ledger(map); } catch { /* fail-quiet, like every ledger write */ }
  }
  return { mainMoved: next.mainMoved, jobsMoved, sessionsMoved };
}

const BUSY_MSG = "Another folder change is running on this folder. Wait for it to finish.";

/** Why the change must wait for an agent, or null. A move needs every Fleet lane in the folder (or its
 *  `.lucid-worktrees`) stopped; a copy needs none mid-turn there; any change needs Main idle when Main works in the
 *  folder or its saved folder is in it (a point away from a gone folder restarts Main in its fallback folder). */
async function whyBusy<S extends FolderState, J extends JobLike>(mode: FolderMode, from: string, deps: FolderRunDeps<S, J>): Promise<string | null> {
  if (mode !== "point") {
    const here = (await deps.lanes()).filter((l) => l.status !== "stopped" && (within(l.cwd, from) || within(l.cwd, `${from}.lucid-worktrees`)));
    const busy = here.filter((l) => l.status === "working" || l.status === "needs-approval");
    const names = (ls: readonly FolderLane[]): string => ls.map((l) => l.name).join(", ");
    if (mode === "move" && here.length) return `Stop the Fleet lane${here.length > 1 ? "s" : ""} in this folder first (${names(here)}), then move it.`;
    if (busy.length) return `An agent is working in this folder (${names(busy)}). Copy it when its turn ends.`;
  }
  const saved = deps.settings.load().workspace;
  if (within(deps.main.folder(), from) || (!!saved && within(saved, from))) {
    const why = deps.main.busy();
    if (why) return `Main is working in this folder (${why}). Try again when it is done.`;
  }
  return null;
}

interface Live { from: string; to: string; ctl: AbortController; progress: FolderProgress }

/** The disk change, then the state, then the files. See the header for the order and why. */
async function applyChange<S extends FolderState, J extends JobLike>(req: FolderChangeRequest, from: string, to: string, deps: FolderRunDeps<S, J>, live: Live): Promise<FolderChangeView> {
  const { mode } = req;
  const prog = live.progress, signal = live.ctl.signal;
  const base = { v: 1 as const, from, to, mode, rewrite: req.rewrite };
  /** After the disk has changed a journal write is best effort: failing it must not leave the state behind. */
  const note = (j: FolderJournal | null): void => { try { deps.journal.write(j); } catch { /* the change goes on */ } };
  if (signal.aborted) throw new FolderError(STOPPED_EARLY_MSG);
  const top = mode === "point" ? null : firstMissing(dirname(to));
  let how: "rename" | "copy" | null = null;
  let undo: (() => Promise<void>) | null = null;
  if (mode === "move") {
    prog.phase = "moving";
    prog.cancellable = false; // one rename: nothing to stop part way
    deps.journal.write({ ...base, phase: "renaming", at: Date.now() }); // throws: nothing ran
    const doRename = deps.rename ?? ((a: string, b: string) => rename(a, b));
    let renamed: boolean;
    try { renamed = await renameInto(from, to, top, doRename); } catch (e) { note(null); throw e; }
    if (renamed) { how = "rename"; undo = async () => { await doRename(to, from); await pruneEmpty(dirname(to), top); }; }
  }
  if (!how && mode !== "point") {
    prog.cancellable = true; // another volume: the copy can be stopped until it is checked
    try { deps.journal.write({ ...base, phase: "copying", stage: stageFor(to), at: Date.now() }); } catch (e) { note(null); throw e; }
    try { undo = await copyStaged(from, to, top, prog, signal); } catch (e) { note(null); throw e; }
    how = "copy";
  }
  // The disk has changed (or a point needs none): from here LUCID's state follows, or the disk goes back.
  prog.cancellable = false;
  prog.phase = "saving";
  if (how) note({ ...base, phase: "commit", how, at: Date.now() });
  let moved: StateMoved;
  try { moved = await commitState(from, to, mode, deps); } catch (e) {
    // The settings may still name the new folder: it stays there, and so does the journal.
    if (e instanceof SettingsNotSetBack) throw new FolderError(`LUCID could not save the Agent's new folder (${e.message}) and could not set its settings back. The folder is at ${to}: choose Point at to use it there.`);
    const back = undo ? await undo().then(() => true, () => false) : true;
    // Else the journal stays: the next start writes the state for where the folder is. A change that wrote none
    // (Point at) leaves the one an earlier change left.
    if (back && how) note(null);
    const why = errCode(e) ?? (e instanceof Error ? e.message : String(e));
    throw new FolderError(back
      ? `LUCID could not save the Agent's new folder (${why}), so the change was undone. Nothing changed.`
      : `LUCID could not save the Agent's new folder (${why}) and could not put the folder back. It is at ${to}: choose Point at to use it there.`);
  }
  if (how) note({ ...base, phase: "committed", how, at: Date.now() });
  // Nothing below throws: the change has happened and LUCID knows it.
  prog.phase = "repointing";
  let worktrees: FolderChangeResult["worktrees"] = null;
  if (mode === "copy" && hasWorktrees(to)) worktrees = await rm(join(to, ".git", "worktrees"), { recursive: true, force: true }).then(() => "dropped" as const, () => null);
  if (mode === "move" && (hasWorktrees(to) || gitKind(to) === "worktree") && await gitRepair(to)) worktrees = "repaired";
  const files = req.rewrite ? await rewriteAgentFiles(to, from, to) : { changed: [], failed: [] };
  let leftover: string | undefined;
  if (mode === "move" && how === "copy") {
    prog.phase = "removing";
    try { await rm(from, { recursive: true, force: false, maxRetries: 3, retryDelay: 200 }); } catch (e) {
      leftover = `The Agent uses the new folder; part of the old one could not be deleted (${errCode(e) ?? "error"}). Delete ${from} yourself when nothing has it open.`;
    }
  }
  if (how) note(null);
  return { path: to, mode, files: files.changed, unchanged: files.failed, worktrees, removedOld: mode === "move" && !existsSync(from), ...(leftover ? { leftover } : {}), ...moved };
}

/** The engine's folder changes: one at a time per folder, each with its progress and its stop. */
export class FolderChanges {
  readonly #live = new Set<Live>();

  /** Every running change, as the module's progress line reads it. */
  progress(): FolderProgress[] { return [...this.#live].map((l) => ({ ...l.progress })); }

  /** Stop the change of `from` while its copy is still being made or checked. False: none running, or past that. */
  cancel(from: string): boolean {
    if (!from.trim() || !isAbsolute(from.trim())) return false;
    const key = samePathKey(resolve(from.trim()));
    for (const l of this.#live) {
      if (samePathKey(l.from) === key && l.progress.cancellable) { l.ctl.abort(); return true; }
    }
    return false;
  }

  async run<S extends FolderState, J extends JobLike>(req: FolderChangeRequest, deps: FolderRunDeps<S, J>): Promise<{ ok: true; data: FolderChangeView } | { ok: false; error: string }> {
    const bad = checkFolderChange(req);
    if (bad) return { ok: false, error: bad };
    const from = resolve(req.from.trim()), to = resolve(req.to.trim());
    const touches = (a: string, b: string): boolean => within(a, b) || within(b, a);
    for (const l of this.#live) if ([l.from, l.to].some((a) => touches(a, from) || touches(a, to))) return { ok: false, error: BUSY_MSG };
    const live: Live = { from, to, ctl: new AbortController(), progress: { from, to, mode: req.mode, phase: "waiting", files: 0, bytes: 0, totalFiles: 0, totalBytes: 0, cancellable: true } };
    this.#live.add(live);
    try {
      const why = await whyBusy(req.mode, from, deps);
      if (why) return { ok: false, error: why };
      if (req.mode !== "copy" && deps.jobs.ready && deps.jobs.load().some((j) => within(j.target.cwd, from))) {
        const no = await deps.jobs.ready();
        if (no) return { ok: false, error: `This folder's scheduled jobs cannot follow it right now (${no}). Nothing changed.` };
      }
      const again = checkFolderChange(req); // the folders may have changed while the lanes were asked
      if (again) return { ok: false, error: again };
      if (live.ctl.signal.aborted) return { ok: false, error: STOPPED_EARLY_MSG };
      const work = (): Promise<FolderChangeView> => applyChange(req, from, to, deps, live);
      const data = req.mode === "move" && within(deps.main.folder(), from) ? await deps.main.hold(work) : await work();
      // Point at a folder the settings already name, after a move whose state was not confirmed: Main still runs
      // in the folder that is gone.
      if (data.mainMoved || (req.mode === "point" && !existsSync(from) && within(deps.main.folder(), to))) deps.main.restart();
      deps.audit({ mode: req.mode, ok: true, reason: `${req.mode}: ${data.files.length} agent files repointed${data.unchanged.length ? `, ${data.unchanged.length} not writable` : ""}, ${data.jobsMoved} jobs and ${data.sessionsMoved} sessions followed${data.removedOld ? ", old folder removed" : ""}` });
      return { ok: true, data };
    } catch (e) {
      deps.audit({ mode: req.mode, ok: false, reason: `${req.mode}: did not run (${e instanceof FolderError ? "refused or undone" : errCode(e) ?? "error"})` });
      return { ok: false, error: errorText(e) };
    } finally {
      this.#live.delete(live);
    }
  }
}

/** At engine start: finish or undo a change the last engine was killed in. A copy in progress is removed (only the
 *  stage folder this feature names, never anything else); a move whose rename happened, or whose state was being
 *  written, gets its state written now; the files' paths are repointed again (a no-op when done). The old folder of a
 *  move by copy is never deleted here: the user is not watching, so it is left for them. Null: there was nothing to do. */
export async function recoverFolderChange<S extends FolderState, J extends JobLike>(deps: FolderRunDeps<S, J>): Promise<{ done: string; mainMoved: boolean } | null> {
  const j = deps.journal.read();
  if (!j) return null;
  const clear = (): void => { try { deps.journal.write(null); } catch { /* the next start tries again */ } };
  if (j.phase === "copying") {
    if (j.stage && samePathKey(j.stage) === samePathKey(stageFor(j.to)) && existsSync(j.stage)) await rm(j.stage, { recursive: true, force: true }).catch(() => {});
    clear();
    deps.audit({ mode: j.mode, ok: false, reason: `${j.mode}: an interrupted copy was removed at start` });
    return { done: "an interrupted copy was removed; nothing else had changed", mainMoved: false };
  }
  if (j.phase === "renaming" && (existsSync(j.from) || !existsSync(j.to))) { clear(); return { done: "an interrupted move had not started", mainMoved: false }; }
  if (!isDir(j.to) || unsafeFolder(j.to)) { clear(); return null; }
  let mainMoved = false;
  if (j.phase !== "committed") {
    try { mainMoved = (await commitState(j.from, j.to, j.mode, deps)).mainMoved; } catch { return null; } // the journal stays: next start
  }
  if (j.rewrite) await rewriteAgentFiles(j.to, j.from, j.to);
  clear();
  if (mainMoved) deps.main.restart();
  deps.audit({ mode: j.mode, ok: true, reason: `${j.mode}: an interrupted change was finished at start` });
  return { done: "an interrupted change was finished: LUCID's state follows the new folder", mainMoved };
}
