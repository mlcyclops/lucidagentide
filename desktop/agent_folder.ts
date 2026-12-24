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
// and can be stopped until it is checked. One change at a time in the whole app.
//
// Transactional: a copy is made beside the new folder and renamed into place only once it matches the original. The
// state is written only after the disk change has happened; if that write fails the disk change is undone. After the
// state is written nothing can throw: repointing the files is best effort per file, and a move by copy deletes the old
// folder last. A journal (folder-change.json in the engine's data folder) names the step in progress, so an engine
// killed mid-change finishes or undoes it at the next start (recoverFolderChange): it never leaves the folder in one
// place and LUCID's state in the other.
//
// Fail-closed: a folder LUCID must not write or delete (a drive root, a folder that holds the home folder, the home
// folder itself, LUCID's own data, the system's folders) is refused; copy and move never write into a folder that has
// files; a linked git worktree is never copied (the copy would share the original repository's HEAD and index). Main's
// agent is stopped, and its exit confirmed, before Main's own folder is moved (Windows will not rename a folder a live
// process works in). Git: a moved repository or worktree is repaired with `git worktree repair`; a copied repository
// drops the original's worktree records (they belong to the original).

import { closeSync, constants, existsSync, fstatSync, lstatSync, mkdirSync, openSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync, type Dirent, type Stats } from "node:fs";
import { chmod, copyFile, lstat, mkdir, open, readdir, readFile, readlink, rename, rm, rmdir, stat, symlink, utimes, writeFile } from "node:fs/promises";
import { randomUUID } from "node:crypto";
import { homedir, tmpdir, uptime } from "node:os";
import { basename, dirname, isAbsolute, join, parse, resolve } from "node:path";
import { hostGit, hostRepoPaths } from "./host_git.ts";
import { engineDataRoot } from "./incident_store.ts";
import { listProcesses, type ProcRow } from "./leftover_reaper.ts";
import { realOf } from "./real_path.ts";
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
  /** "repaired": a moved repository's linked worktrees now find it; "dropped": a copy left the original's worktrees;
   *  "kept": a moved repository's worktree records were left as they were, because one of them names a folder whose
   *  `.git` does not point back at this repository. */
  worktrees: "repaired" | "dropped" | "kept" | null;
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
  /** `from` is the real path; `typed` the old folder as the change was asked with (what the Agent's tile stores). */
  from: string; to: string; typed?: string; mode: FolderMode; phase: FolderPhase;
  files: number; bytes: number; totalFiles: number; totalBytes: number;
  cancellable: boolean;
}

/** A message the user reads as it is. Any other error is a raw system error and is worded by `errorText`. */
export class FolderError extends Error {}

const WIN = process.platform === "win32";
/** Paths compare case-folded where the usual file system ignores case: Windows and macOS. */
export const caseless = (platform: NodeJS.Platform = process.platform): boolean => platform === "win32" || platform === "darwin";
const CASELESS = caseless();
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
/** One comparison everywhere: separators folded, trailing separator dropped, case folded on Windows and macOS. */
export function samePathKey(p: string, fold_case = CASELESS): string {
  const s = fold(p);
  return fold_case ? s.toLowerCase() : s;
}
/** `child` is `parent` or inside it. */
export function within(child: string, parent: string, fold_case = CASELESS): boolean {
  const c = samePathKey(child, fold_case), p = samePathKey(parent, fold_case);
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
/** The real path of `p` (absolute), or null when it cannot be read (see realOf). */
const real = (p: string): string | null => realOf(resolve(p));
/** Writing or deleting here would hit a drive root, a folder that holds the home folder, the home folder itself, or a
 *  protected folder (or one inside it, except the home folder's own children: ~/projects/app is fine, ~/.omp/x is not).
 *  A folder inside the system's temp folder is the user's to use (the temp folder itself is not), when that temp
 *  folder is neither a root nor holds the home folder; so is a project LUCID cloned for the user under `clones`
 *  (~/.omp/lucid-workspaces/<name>, the folder itself is not). Every path is judged by its real path: a link leads
 *  where it points. */
export function unsafeFolder(path: string, protect: readonly string[] = protectedFolders(), homePath = homedir(), tempPath = tmpdir(), clonesPath = CLONE_ROOT()): string | null {
  const p = real(path);
  if (p === null) return "a folder LUCID cannot read";
  const home = real(homePath) ?? homePath, temp = real(tempPath) ?? tempPath, clones = real(clonesPath) ?? clonesPath;
  if (isRoot(p)) return "a drive or disk root";
  if (samePathKey(p) === samePathKey(temp)) return "the system's temp folder itself";
  const reals = protect.map((x) => [x, real(x) ?? x] as const);
  // The home folder's own protected folders (~/.omp, ~/Library) stay protected even when the temp folder is in one,
  // except Windows' standard temp folder, AppData\Local\Temp.
  const winTemp = join(home, "AppData", "Local", "Temp");
  const tempIsStandard = (rx: string): boolean => within(temp, winTemp) && within(winTemp, rx);
  const homeOwn = (rx: string): boolean => within(rx, home) && samePathKey(rx) !== samePathKey(home);
  const inHomeProtected = reals.some(([, rx]) => homeOwn(rx) && within(p, rx) && !tempIsStandard(rx));
  const tempIsProtectedTop = reals.some(([, rx]) => samePathKey(rx) === samePathKey(temp));
  if (!isRoot(temp) && !within(home, temp) && !inHomeProtected && !tempIsProtectedTop && within(p, temp)) return null;
  if (within(home, p) && samePathKey(home) !== samePathKey(p)) return "a folder that holds your home folder";
  if (within(p, clones) && samePathKey(p) !== samePathKey(clones)) return null;
  for (const [x, rx] of reals) {
    if (samePathKey(rx) === samePathKey(home)) { if (samePathKey(p) === samePathKey(home)) return "your home folder itself"; continue; }
    // On macOS /tmp is /private/tmp: a folder there is the user's, as one under /tmp is; the rest of /private is not.
    if (samePathKey(rx) === samePathKey("/private") && within(p, "/private/tmp") && samePathKey(p) !== samePathKey("/private/tmp")) continue;
    if (within(p, rx)) return `a folder LUCID or the system owns (${x})`;
  }
  return null;
}

/** The entry at `p`, or null when there is none. Any other error (no permission, a loop) throws: it is not "nothing
 *  there". */
function entry(p: string, link = false): Stats | null {
  try { return link ? lstatSync(p) : statSync(p); } catch (e) { if (errCode(e) === "ENOENT") return null; throw e; }
}
const isDir = (p: string): boolean => entry(p)?.isDirectory() ?? false;
const isEmptyDir = (p: string): boolean => readdirSync(p).length === 0;
/** "repo": `.git` is a folder; "worktree": `.git` is a file (a linked worktree of another repository). */
function gitKind(root: string): "repo" | "worktree" | null {
  const st = entry(join(root, ".git"), true);
  return st?.isDirectory() ? "repo" : st?.isFile() ? "worktree" : null;
}
const hasWorktrees = (root: string): boolean => gitKind(root) === "repo" && isDir(join(root, ".git", "worktrees")) && !isEmptyDir(join(root, ".git", "worktrees"));
/** After the state is written nothing may throw: an unreadable entry there reads as none. */
const quietly = (f: () => boolean): boolean => { try { return f(); } catch { return false; } };

export const LINKED_WORKTREE_COPY = "This folder is a git worktree of another repository, so a copy would share that repository's branch and staging area. Choose Move or Point at, or make a new worktree with git.";

/** PURE apart from reading the disk: why this change cannot run, or null. */
export function checkFolderChange(req: FolderChangeRequest, protect?: readonly string[]): string | null {
  const r = resolveFolderChange(req, protect);
  return "error" in r ? r.error : null;
}

/** The change's two folders as real paths (each link resolved, the part that does not exist yet appended), with
 *  every check judged on them; or why it cannot run. The real paths are the ones the change then uses. */
export function resolveFolderChange(req: FolderChangeRequest, protect?: readonly string[]): { from: string; to: string } | { error: string } {
  if (!FOLDER_MODES.includes(req.mode)) return { error: "Choose point, copy or move." };
  const from = req.from.trim(), to = req.to.trim();
  if (!from || !to) return { error: "Choose the new folder first." };
  if (!isAbsolute(from) || !isAbsolute(to)) return { error: "Use a full folder path (for example C:\\Users\\you\\projects\\app)." };
  // Point at reads and writes nothing at the old folder: a link whose target was moved by hand is that folder.
  const f = real(from) ?? (req.mode === "point" && quietly(() => !!entry(resolve(from), true)?.isSymbolicLink()) ? resolve(from) : null), t = real(to);
  if (f === null || t === null) return { error: `LUCID cannot read ${f === null ? from : to} (a folder on the way cannot be opened, or a link leads nowhere). Nothing changed.` };
  if (req.mode === "move" && quietly(() => !!entry(resolve(from), true)?.isSymbolicLink())) return { error: `${from} is a link to ${f}. Move ${f} itself, or choose Copy or Point at.` };
  try {
    const bad = checkReal(req, f, t, protect);
    return bad ? { error: bad } : { from: f, to: t };
  } catch (e) {
    return { error: `LUCID cannot read a folder this change needs (${errCode(e) ?? "error"}). Nothing changed.` };
  }
}

function checkReal(req: FolderChangeRequest, f: string, t: string, protect?: readonly string[]): string | null {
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
  if (entry(t, true) && !(isDir(t) && isEmptyDir(t))) return "That folder already has files in it. Choose a new or empty folder, or choose Point at to use it as it is.";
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
  // The home folder as named and as its real path: a folder under a linked home keeps its ~ spelling.
  for (const h of new Set([fold(home), fold(realOf(home) ?? home)])) {
    if (h && within(f, h, win) && samePathKey(f, win) !== samePathKey(h, win) && within(t, h, win)) {
      add(`~/${f.slice(h.length + 1)}`, `~/${t.slice(h.length + 1)}`);
    }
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
    let made = false;
    try {
      const out = await open(tmp, "wx", 0o600); // owner-only until it has its mode
      made = true;
      try { await out.writeFile(next, "utf8"); await out.sync(); } finally { await out.close(); }
      if (!WIN) await chmod(tmp, mode);
      await rename(tmp, abs);
      changed.push(rel);
    } catch {
      if (made) await rm(tmp, { force: true }).catch(() => {}); // only a file this write made
      failed.push(rel);
    }
  }
  return { changed, failed };
}

// ── copy and move ────────────────────────────────────────────────────────────────────────────────────────

/** One entry under a folder: its relative path (forward slashes), kind, size (files) and times. */
export interface TreeEntry { rel: string; kind: "dir" | "file" | "link"; size: number; atimeMs: number; mtimeMs: number; mode?: number; ctimeMs?: number; dev?: number; ino?: number }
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
      out.push({ rel: r, kind, size: kind === "file" ? st.size : 0, atimeMs: st.atimeMs, mtimeMs: st.mtimeMs, mode: st.mode & 0o7777, ctimeMs: st.ctimeMs, dev: st.dev, ino: st.ino });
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

/** A new folder of a copy starts owner-only and gets its own mode once everything in it is written. */
const NEW_DIR_MODE = 0o700;
/** The file in a stage folder that names the change which made it: recovery removes only a stage that carries it. */
export const STAGE_MARK = ".lucid-folder-change";
/** Create the stage folder owner-only, whatever the umask; the folders on the way may exist. Throws EEXIST when the
 *  stage itself already exists: only a folder LUCID made here is its stage. */
export async function makeStage(stage: string): Promise<void> {
  await mkdir(dirname(stage), { recursive: true });
  await mkdir(stage, { mode: NEW_DIR_MODE });
  if (!WIN) await chmod(stage, NEW_DIR_MODE);
}

/** Copy `entries` of `from` into the existing folder `to`: folders first (owner-only), then files and links in
 *  batches, then the folders' modes and times (writing into a folder changes its own). Files keep their mode and
 *  times; links are copied as links, never followed. */
async function copyEntries(from: string, to: string, entries: readonly TreeEntry[], prog: FolderProgress, signal: AbortSignal, flush: boolean): Promise<void> {
  const dirs = entries.filter((e) => e.kind === "dir");
  for (const e of dirs) { signal.throwIfAborted(); await mkdir(at(to, e.rel), { mode: NEW_DIR_MODE }); }
  await inBatches(entries.filter((e) => e.kind !== "dir"), async (e) => {
    const src = at(from, e.rel), dst = at(to, e.rel);
    if (e.kind === "link") {
      const target = await readlink(src);
      const toDir = await stat(src).then((s) => s.isDirectory(), () => false);
      await symlink(target, dst, toDir ? "dir" : "file");
    } else {
      await copyListedFile(src, dst, e);
      if (WIN && flush) await flushWritable(dst); // a copy that replaces the original; Windows flushes only through a handle that can write
      if (e.mode !== undefined && (!WIN || (e.mode & 0o200) === 0)) await chmod(dst, e.mode);
      await utimes(dst, e.atimeMs / 1000, e.mtimeMs / 1000).catch(() => {});
    }
    prog.files++;
    prog.bytes += e.size;
  }, signal);
  for (const e of [...dirs].reverse()) {
    if (!WIN && e.mode !== undefined) await chmod(at(to, e.rel), e.mode);
    await utimes(at(to, e.rel), e.atimeMs / 1000, e.mtimeMs / 1000).catch(() => {});
  }
}

/** Copy the file the listing saw, with the file system's own copy (a clone where it can). The source must be the same
 *  regular file, by size and times, right before and right after. On Linux the copy reads from the handle that was
 *  looked at. */
export async function copyListedFile(src: string, dst: string, e: TreeEntry): Promise<void> {
  const flags = constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE;
  const same = (st: Stats | null): boolean => !!st && st.isFile() && st.size === e.size && st.mtimeMs === e.mtimeMs
    && (e.ctimeMs === undefined || st.ctimeMs === e.ctimeMs) && (WIN || (st.dev === e.dev && st.ino === e.ino));
  const changed = (): FolderError => new FolderError(`${e.rel} changed while it was being copied. Nothing changed: the copy was removed.`);
  if (process.platform === "linux") {
    const fh = await open(src, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK).catch((err: unknown) => {
      if (errCode(err) === "ENOENT" || errCode(err) === "ELOOP") return null; // gone, or now a link
      throw err;
    });
    if (!fh) throw changed();
    try {
      if (!same(await fh.stat())) throw changed();
      await copyFile(`/proc/self/fd/${fh.fd}`, dst, flags);
      if (!same(await fh.stat())) throw changed();
    } finally { await fh.close(); }
    return;
  }
  const look = (): Promise<Stats | null> => lstat(src).catch((err: unknown) => { if (errCode(err) === "ENOENT") return null; throw err; });
  if (!same(await look())) throw changed();
  await copyFile(src, dst, flags);
  if (!same(await look())) throw changed();
}

/** The folder of the first git repository under `root` whose config sets core.worktree to a full path, or null. */
function pinnedWorkFolder(root: string, entries: readonly TreeEntry[]): string | null {
  for (const e of entries) {
    if (e.kind !== "file" || !/(^|\/)\.git\/config$/.test(e.rel)) continue;
    const text = readSmallFile(at(root, e.rel)) ?? "";
    let core = false;
    for (const line of text.split(/\r?\n/)) {
      const sec = /^\s*\[([^\]\s"]+)/.exec(line);
      if (sec) { core = sec[1]!.toLowerCase() === "core"; continue; }
      const m = core ? /^\s*worktree\s*=\s*"?([^"]*)"?\s*$/i.exec(line) : null;
      if (m && (isAbsolute(m[1]!) || /^[A-Za-z]:[\\/]/.test(m[1]!) || m[1]!.startsWith("~"))) return dirname(at(root, e.rel.replace(/\/config$/, "")));
    }
  }
  return null;
}

/** Linux's mount table for this process, or "" elsewhere or when it cannot be read. */
function readMountTable(): string {
  if (process.platform !== "linux") return "";
  try { return readFileSync("/proc/self/mountinfo", "utf8"); } catch { return ""; }
}
/** PURE: the first mount point strictly below `dir` in a /proc/self/mountinfo text (a bind mount of the same file
 *  system included), or null. */
export function mountBelow(dir: string, table: string): string | null {
  for (const line of table.split("\n")) {
    const raw = line.split(" ")[4];
    if (!raw) continue;
    const point = raw.replace(/\\([0-7]{3})/g, (_m, o: string) => String.fromCharCode(Number.parseInt(o, 8)));
    if (within(point, dir) && samePathKey(point) !== samePathKey(dir)) return point;
  }
  return null;
}

/** Flush a file through a handle that can write (made writable for the flush; the caller sets its mode after). */
async function flushWritable(p: string): Promise<void> {
  await chmod(p, 0o600);
  const fh = await open(p, "r+");
  try { await fh.sync(); } finally { await fh.close(); }
}

/** Remove a copy LUCID made, its read-only folders included (a copy keeps the original's modes). */
async function removeCopy(p: string): Promise<void> {
  if (!WIN) {
    await chmod(p, NEW_DIR_MODE).catch(() => {});
    for (const e of await walkTree(p).catch(() => [])) if (e.kind === "dir") await chmod(at(p, e.rel), NEW_DIR_MODE).catch(() => {});
  }
  await rm(p, { recursive: true, force: true });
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
 *  the undo (remove the copy, give back the empty folder the user chose) and the entries the copy was checked
 *  against. */
async function copyStaged(from: string, to: string, top: string | null, prog: FolderProgress, signal: AbortSignal, id: string, made: (stage: string) => void, deletesOld: boolean): Promise<{ undo: () => Promise<void>; entries: TreeEntry[] }> {
  const stage = stageFor(to);
  const inTheWay = new FolderError(`A folder named ${stage} is in the way. Remove it and try again. Nothing changed.`);
  if (entry(stage, true)) throw inTheWay;
  const hadTo = !!entry(to, true);
  let entries: TreeEntry[];
  let ours = false;
  try {
    prog.phase = "counting";
    entries = await walkTree(from, signal);
    if (entries.some((e) => e.rel === STAGE_MARK)) throw new FolderError(`LUCID cannot copy this folder: it holds a file named ${STAGE_MARK} at its top, the name LUCID gives its own copies. Rename that file and try again. Nothing changed.`);
    const rootDev = (await lstat(from)).dev;
    // A move that copies deletes the old folder after: one that holds another volume is not deleted through it.
    const otherDev = deletesOld && !WIN ? entries.find((e) => e.dev !== undefined && e.dev !== rootDev) : undefined;
    const other = otherDev ? at(from, otherDev.rel) : deletesOld ? mountBelow(from, readMountTable()) : null;
    if (other) throw new FolderError(`LUCID will not move this folder by copying it: it holds another volume (${other}). Choose Copy instead, or move that volume out of the folder first. Nothing changed.`);
    if (!deletesOld) {
      const pinned = pinnedWorkFolder(from, entries);
      if (pinned) throw new FolderError(`LUCID will not copy this folder: the git repository in ${pinned} names its work folder by a full path, so the copy would change the original's files. Remove core.worktree from that repository, or choose Move or Point at. Nothing changed.`);
    }
    for (const e of entries) if (e.kind !== "dir") { prog.totalFiles++; prog.totalBytes += e.size; }
    try { await makeStage(stage); } catch (e) { if (errCode(e) === "EEXIST") throw inTheWay; throw e; }
    ours = true;
    await writeFile(join(stage, STAGE_MARK), id, { flag: "wx", mode: 0o600 });
    made(stage); // journaled only now: the stage is LUCID's own
    prog.phase = "copying";
    await copyEntries(from, stage, entries, prog, signal, deletesOld);
    prog.phase = "verifying";
    const diff = treeDiff(entries, (await walkTree(stage, signal)).filter((e) => e.rel !== STAGE_MARK));
    if (diff) throw new FolderError(`The copy does not match the original (${diff}). Nothing changed: the copy was removed.`);
    signal.throwIfAborted();
    await rm(join(stage, STAGE_MARK));
    if (!WIN) await chmod(stage, (await stat(from)).mode & 0o7777);
    prog.cancellable = false;
    if (hadTo) await rmdir(to); // checkFolderChange allowed only an empty folder here
    try { await rename(stage, to); } catch (e) { if (hadTo && !existsSync(to)) await mkdir(to).catch(() => {}); throw e; }
  } catch (e) {
    if (ours) await removeCopy(stage).catch(() => {});
    await pruneEmpty(dirname(to), top);
    if (ours && existsSync(stage)) {
      const cause = signal.aborted ? "It was stopped." : e instanceof FolderError ? `${e.message.replace(/\s*Nothing changed.*$/s, "").replace(/\.?$/, ".")}` : `It failed (${errCode(e) ?? (e instanceof Error ? e.message : String(e))}).`;
      throw new FolderError(`The copy did not finish. ${cause} The old folder is as it was, but the partial copy at ${stage} could not be removed: delete it yourself.`);
    }
    if (signal.aborted) throw new FolderError(STOPPED_MSG);
    if (e instanceof FolderError) throw e;
    throw new FolderError(`The copy failed (${errCode(e) ?? (e instanceof Error ? e.message : String(e))}). Nothing changed: the partial copy was removed.`);
  }
  const undo = async (): Promise<void> => {
    await removeCopy(to);
    if (hadTo) await mkdir(to).catch(() => {});
    await pruneEmpty(dirname(to), top);
  };
  return { undo, entries };
}

/** Delete the old folder of a move by copy, only what the copy was checked against: each entry is looked at again
 *  right before it goes (kind, size, times), deepest first, and the first difference stops the delete.
 *  Null: all gone. Otherwise why it stopped, and whether anything was deleted before. */
async function removeOld(from: string, checked: readonly TreeEntry[], to: string, rewritten: ReadonlySet<string>): Promise<{ why: string; started: boolean; newer: boolean; broken?: boolean } | null> {
  const now = real(from);
  if (now === null || samePathKey(now) !== samePathKey(from)) return { why: "it is no longer the folder that was copied", started: false, newer: false };
  let started = false;
  const stop = (why: string, newer = false): { why: string; started: boolean; newer: boolean } => ({ why, started, newer });
  /** The entry's copy at the new place: there, same kind, same size (a file LUCID rewrote may differ in size). */
  const copied = async (e: TreeEntry): Promise<boolean> => {
    const st = await lstat(at(to, e.rel)).catch(() => null);
    if (!st) return false;
    const kind = st.isSymbolicLink() ? "link" : st.isDirectory() ? "dir" : st.isFile() ? "file" : null;
    return kind === e.kind && (e.kind !== "file" || rewritten.has(e.rel) || st.size === e.size);
  };
  // A file with more than one name, once one name is deleted, is judged by its size and modified time.
  const gone = new Set<string>();
  for (const e of [...checked].reverse()) {
    const p = at(from, e.rel);
    let st: Stats;
    try { st = await lstat(p); } catch (err) { if (errCode(err) === "ENOENT") continue; return stop(`${e.rel} could not be read (${errCode(err) ?? "error"})`); }
    const kind = st.isSymbolicLink() ? "link" : st.isDirectory() ? "dir" : st.isFile() ? "file" : null;
    if (kind !== e.kind) return stop(`${e.rel} changed after the copy`, true);
    if (!(await copied(e))) return { why: `${e.rel} is missing or different there`, started, newer: false, broken: true };
    try {
      if (kind === "dir") await rmdir(p);
      else {
        const id = `${st.dev}:${st.ino}`;
        const same = st.size === (kind === "file" ? e.size : st.size) && st.mtimeMs === e.mtimeMs && (gone.has(id) || st.ctimeMs === e.ctimeMs) && (WIN || (st.ino === e.ino && st.dev === e.dev));
        if (!same) return stop(`${e.rel} changed after the copy`, true);
        await rm(p);
        if (st.nlink > 1) gone.add(id);
      }
      started = true;
    } catch (err) {
      const added = errCode(err) === "ENOTEMPTY" || errCode(err) === "EEXIST";
      return stop(added ? `${e.rel} holds something new since the copy` : `${e.rel} could not be deleted (${errCode(err) ?? "error"})`, added);
    }
  }
  try { await rmdir(from); } catch (err) {
    const added = errCode(err) === "ENOTEMPTY" || errCode(err) === "EEXIST";
    return stop(added ? "the folder holds something new since the copy" : `it could not be deleted (${errCode(err) ?? "error"})`, added);
  }
  return null;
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

/** A path a git file names, resolved against the file's folder. A `..` segment throws: git follows it on disk, past
 *  any link, while the text resolution here would not. */
const gitPath = (base: string, raw: string): string => {
  if (raw.split(/[\\/]+/).includes("..")) throw new Error("a git path with ..");
  return resolve(base, raw);
};
const gitdirOf = async (file: string): Promise<string> => gitPath(dirname(file), (await readFile(file, "utf8")).trim().replace(/^gitdir:\s*/, ""));

/** True when `git worktree repair` may run: it rewrites the `.git` file of the folder every worktree record of the
 *  repository names, so each record must name a folder that is gone, or one whose `.git` file already points back at
 *  `<oldCommon>/worktrees/<name>`. `self` is the record of a moved worktree: it must name `<old folder>/.git`. */
async function worktreesProven(records: string, oldCommon: string, self?: { name: string; gitFile: string }): Promise<boolean> {
  try {
    for (const name of await readdir(records)) {
      const rec = join(records, name);
      const gitFile = gitPath(rec, (await readFile(join(rec, "gitdir"), "utf8")).trim());
      if (self && name === self.name) { if (samePathKey(gitFile) !== samePathKey(self.gitFile)) return false; continue; }
      if (!entry(dirname(gitFile))) continue; // the folder is gone: repair only notes the record
      if (!entry(gitFile, true)?.isFile()) return false;
      if (samePathKey(await gitdirOf(gitFile)) !== samePathKey(join(oldCommon, "worktrees", name))) return false;
    }
    return true;
  } catch { return false; }
}
/** The same proof for the folder moved from `from` to `to`: a repository (its own records) or a linked worktree (the
 *  records of the repository its `.git` file names). */
async function repairProven(from: string, to: string): Promise<boolean> {
  // Git takes the records it rewrites from the repository git itself finds (a `commondir` file can name another).
  const found = await hostRepoPaths(to).catch(() => null);
  if (!found || "err" in found) return false;
  if (quietly(() => hasWorktrees(to))) {
    return samePathKey(found.commonDir) === samePathKey(join(to, ".git")) && worktreesProven(join(to, ".git", "worktrees"), join(from, ".git"));
  }
  try {
    const own = await gitdirOf(join(to, ".git")); // <common>/worktrees/<name>
    const common = dirname(dirname(own));
    if (samePathKey(found.commonDir) !== samePathKey(common)) return false;
    return worktreesProven(join(common, "worktrees"), common, { name: basename(own), gitFile: join(from, ".git") });
  } catch { return false; }
}

/** A moved repository's linked worktrees that lie inside the moved folder moved with it: each record and the
 *  worktree's `.git` file are pointed at the new place, so git never writes into the old folder. Returns the files
 *  written, relative to `to`. */
async function moveInsideWorktrees(from: string, to: string): Promise<string[]> {
  const written: string[] = [];
  if (!quietly(() => hasWorktrees(to))) return written;
  const records = join(to, ".git", "worktrees");
  for (const name of await readdir(records).catch(() => [] as string[])) {
    try {
      const rec = join(records, name);
      const gitFile = gitPath(rec, (await readFile(join(rec, "gitdir"), "utf8")).trim());
      if (!within(gitFile, from)) continue;
      const moved = rebase(gitFile, from, to);
      // Only a worktree's own `.git` file at the new place, reached without a link, that still names this record.
      if (!entry(moved, true)?.isFile() || samePathKey(real(moved) ?? "") !== samePathKey(moved) || !within(moved, to)) continue;
      if (samePathKey(await gitdirOf(moved)) !== samePathKey(join(from, ".git", "worktrees", name))) continue;
      await writeFile(moved, `gitdir: ${rec}\n`);
      await writeFile(join(rec, "gitdir"), `${moved}\n`);
      const rel = (p: string): string => fold(p).slice(fold(to).length + 1);
      written.push(rel(moved), rel(join(rec, "gitdir")));
    } catch { /* that record is left to git worktree repair */ }
  }
  return written;
}

/** `git worktree repair` in `cwd`, through hostGit (ADR-0804: the repository's config is checked, hooks and
 *  fsmonitor are off). False when git failed or was refused (git can still be repaired by hand). */
async function gitRepair(cwd: string): Promise<boolean> {
  return (await hostGit(cwd, ["worktree", "repair"], { timeoutMs: 20_000 })).ok;
}

/** Flush one file or folder to the disk. */
const syncPath = async (p: string): Promise<void> => { const fh = await open(p, "r"); try { await fh.sync(); } finally { await fh.close(); } };
/** What a file system answers when it has no flush for folders. */
const FOLDER_SYNC_UNSUPPORTED: Readonly<Record<string, true>> = { EINVAL: true, ENOTSUP: true, EOPNOTSUPP: true, EBADF: true };
/** Write every copied file, then every folder, then the folders on the way up to `upTo` (the first that already
 *  existed, which holds the new name) to the disk before the original goes. A file that cannot be flushed fails. */
export async function syncTree(root: string, entries: readonly TreeEntry[], sync: (p: string, dir: boolean) => Promise<void> = syncPath, platform: NodeJS.Platform = process.platform, upTo?: string): Promise<void> {
  if (platform === "win32") return; // each file was flushed as it was copied; a folder cannot be flushed there
  await inBatches(entries.filter((e) => e.kind === "file"), (e) => sync(at(root, e.rel), false));
  const dir = (p: string): Promise<void> => sync(p, true).catch((e) => { if (!FOLDER_SYNC_UNSUPPORTED[errCode(e) ?? ""]) throw e; });
  await inBatches(entries.filter((e) => e.kind === "dir"), (e) => dir(at(root, e.rel)));
  await dir(root);
  if (upTo === undefined) return;
  for (let d = dirname(root); ; d = dirname(d)) {
    await dir(d);
    if (samePathKey(d) === samePathKey(upTo) || dirname(d) === d) return;
  }
}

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
export function repointState<S extends FolderState, J extends JobLike>(s: S, jobs: readonly J[], from: string, to: string, mode: FolderMode, fromGone: boolean, win = WIN, realPath: (p: string) => string | null = () => null): { settings: S; jobs: J[]; mainMoved: boolean; jobsMoved: number } {
  if (mode === "copy") return { settings: s, jobs: [...jobs], mainMoved: false, jobsMoved: 0 };
  const follow = mode === "move" || fromGone;
  const fc = win || CASELESS; // case folds on macOS too; `win` also picks the separator
  /** The record as written when it names the folder, else its real path when that does, else null. */
  const hit = (p: string): string | null => { if (within(p, from, fc)) return p; const r = realPath(p); return r && within(r, from, fc) ? r : null; };
  const map = (p: string): string => { const h = hit(p); return h ? rebase(h, from, to, win) : p; };
  const follows = (p: string): boolean => hit(p) !== null;
  const dedupe = (xs: string[]): string[] => xs.filter((p, i) => xs.findIndex((q) => samePathKey(q, fc) === samePathKey(p, fc)) === i);
  const next: S = { ...s };
  let mainMoved = false;
  if (follow) {
    if (s.workspace && follows(s.workspace)) { next.workspace = map(s.workspace); mainMoved = true; }
    if (s.recentWorkspaces) next.recentWorkspaces = dedupe(s.recentWorkspaces.map(map));
    if (s.reportRepos) next.reportRepos = dedupe(s.reportRepos.map(map));
    if (s.workspaceSetupAsked) next.workspaceSetupAsked = Object.fromEntries(Object.entries(s.workspaceSetupAsked).map(([k, v]) => [map(k), v]));
  }
  let jobsMoved = 0;
  const nextJobs = jobs.map((j) => {
    if (!follows(j.target.cwd)) return j;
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
  /** The change's id, also written in its stage folder's mark. */
  id?: string;
  /** The engine process that wrote it, and when it started (ms since 1970): recovery leaves the journal of a live
   *  engine alone. */
  pid?: number;
  pidStartedAt?: number;
  /** The old folder as the user named it, when that is not its real path (a link on the way): state recorded under
   *  that spelling follows too, to `typedTo` (the new folder as the user named it). */
  typed?: string;
  typedTo?: string;
  at: number;
}
/** `<engine data root>/folder-change.json`; null: no data root. The journal lives in the engine's own data folder. */
export const FOLDER_JOURNAL_PATH = (dataRoot: string | null = engineDataRoot()): string | null => (dataRoot ? join(dataRoot, "folder-change.json") : null);
/** Where earlier versions kept the journal. It is only named to the user, never acted on. */
export const OLD_FOLDER_JOURNAL_PATH = (home = homedir()): string => join(home, ".omp", "lucid-folder-change.json");
/** What the user is told about a journal an earlier version left in ~/.omp, or null when there is none. */
export function oldJournalNotice(home = homedir()): string | null {
  const file = OLD_FOLDER_JOURNAL_PATH(home);
  try { lstatSync(file); } catch { return null; }
  return `An earlier version of LUCID left a record of a folder change at ${file}, and LUCID did not act on it. If an Agent's folder moved, choose Point at on that Agent and pick the folder it is in now. Then delete that file.`;
}

/** A small regular file's text, read without following a link and without waiting on a pipe; null otherwise. */
function readSmallFile(file: string, max = 1024 * 1024): string | null {
  let fd: number;
  try { fd = openSync(file, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0)); } catch { return null; }
  try {
    const st = fstatSync(fd);
    return st.isFile() && st.size <= max ? readFileSync(fd, "utf8") : null;
  } catch { return null; } finally { closeSync(fd); }
}

export function readFolderJournal(file: string | null = FOLDER_JOURNAL_PATH()): FolderJournal | null {
  if (!file) return null;
  let o: unknown;
  try { o = JSON.parse(readSmallFile(file) ?? ""); } catch { return null; }
  if (!o || typeof o !== "object") return null;
  const j = o as Record<string, unknown>;
  const phases = ["renaming", "copying", "commit", "committed"];
  if (j.v !== 1 || typeof j.from !== "string" || typeof j.to !== "string" || !FOLDER_MODES.includes(j.mode as FolderMode) || typeof j.phase !== "string" || !phases.includes(j.phase)) return null;
  if (!isAbsolute(j.from) || !isAbsolute(j.to)) return null;
  return {
    v: 1, from: j.from, to: j.to, mode: j.mode as FolderMode, rewrite: j.rewrite === true, phase: j.phase as FolderJournal["phase"],
    ...(j.how === "rename" || j.how === "copy" ? { how: j.how } : {}),
    ...(typeof j.stage === "string" ? { stage: j.stage } : {}),
    ...(typeof j.id === "string" ? { id: j.id } : {}),
    ...(Number.isSafeInteger(j.pid) && (j.pid as number) > 0 ? { pid: j.pid as number } : {}),
    ...(typeof j.pidStartedAt === "number" && Number.isFinite(j.pidStartedAt) && j.pidStartedAt > 0 ? { pidStartedAt: j.pidStartedAt } : {}),
    ...(typeof j.typed === "string" && isAbsolute(j.typed) ? { typed: j.typed } : {}),
    ...(typeof j.typedTo === "string" && isAbsolute(j.typedTo) ? { typedTo: j.typedTo } : {}),
    at: typeof j.at === "number" ? j.at : 0,
  };
}
/** The journal file's path when a file is there that this version cannot understand, else null. */
export function unreadJournal(file: string | null = FOLDER_JOURNAL_PATH()): string | null {
  if (!file) return null;
  try { lstatSync(file); } catch { return null; }
  return readFolderJournal(file) ? null : file;
}
/** Move a journal this version cannot understand beside the journal (kept for the user), returning its new path. */
export function setJournalAside(file: string | null = FOLDER_JOURNAL_PATH()): string | null {
  if (!file) return null;
  const aside = `${file}.unread-${Date.now()}`;
  try { renameSync(file, aside); return aside; } catch { return null; }
}

/** Write the journal (a new temp file, owner-only, then a rename), or remove it (null). Throws when it cannot be
 *  written. No file (no data root): nothing is written. */
export function writeFolderJournal(j: FolderJournal | null, file: string | null = FOLDER_JOURNAL_PATH()): void {
  if (!file) return;
  if (!j) { rmSync(file, { force: true }); return; }
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  rmSync(tmp, { force: true }); // a leftover of this pid (a link is removed, never followed)
  writeFileSync(tmp, JSON.stringify(j), { mode: 0o600, flag: "wx" });
  renameSync(tmp, file);
}

// ── running a change ─────────────────────────────────────────────────────────────────────────────────────

export interface FolderLane { name: string; cwd: string; status: string }

/** Everything outside the folder a change touches, injected so the route, the start-up recovery and the tests share
 *  one path. */
export interface FolderRunDeps<S extends FolderState = FolderState, J extends JobLike = JobLike> {
  /** The git executable (sandbox_exec.gitExe in production). */
  git(): string;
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
  settings: { load(): S; save(s: S): void };
  jobs: { load(): J[]; save(jobs: J[]): void };
  /** Re-key the chat sessions whose recorded folder `map` moves (sessions.rekeySessions). */
  sessions(map: (cwd: string) => string | null): Promise<{ moved: number; failed: number }>;
  /** Append the lane ledger lines that carry its lanes to the new folder (timeline.relocateLaneLedger). */
  ledger(map: (cwd: string) => string | null): number;
  /** `unread`: the journal file's path when one is there that `read` cannot understand (another version's), else null.
   *  `setAside`: move such a file beside the journal, kept, and return its new path. */
  journal: { read(): FolderJournal | null; write(j: FolderJournal | null): void; unread?(): string | null; setAside?(): string | null };
  /** One SecurityEvent, metadata only. */
  audit(e: { mode: FolderMode; ok: boolean; reason: string }): void;
  /** Test seam: the rename a move tries first (EXDEV makes it copy). */
  rename?(from: string, to: string): Promise<void>;
  /** Test seam: whether the process that wrote a journal still runs (default: signal 0). */
  alive?(pid: number, startedAt?: number): boolean | null | Promise<boolean | null>;
}

type StateMoved = { mainMoved: boolean; jobsMoved: number; sessionsMoved: number };

/** Write LUCID's state for a change whose disk part has happened. Throws only before anything is half written: a
 *  failed jobs write puts the settings back. Sessions and the ledger are best effort (a session left behind is still
 *  on disk, under the old folder). Idempotent: run again, nothing more moves. */
async function commitState<S extends FolderState, J extends JobLike>(from: string, to: string, mode: FolderMode, deps: FolderRunDeps<S, J>, typed?: { from: string; to: string }, realPath: (p: string) => string | null = real): Promise<StateMoved> {
  const fromGone = !existsSync(from);
  const prev = deps.settings.load();
  // The spelling a record uses is kept: one under the typed folder follows to the typed new folder; any other is judged
  // by its real path.
  const byTyped = typed ? repointState(prev, deps.jobs.load(), typed.from, typed.to, mode, fromGone) : null;
  const byReal = repointState(byTyped?.settings ?? prev, byTyped?.jobs ?? deps.jobs.load(), from, to, mode, fromGone, WIN, realPath);
  const next = byTyped ? { ...byReal, mainMoved: byReal.mainMoved || byTyped.mainMoved, jobsMoved: byReal.jobsMoved + byTyped.jobsMoved } : byReal;
  if (mode !== "copy") deps.settings.save(next.settings);
  if (next.jobsMoved) {
    try { deps.jobs.save(next.jobs); } catch (e) {
      if (mode !== "copy") { try { deps.settings.save(prev); } catch { /* the error below is what the user sees */ } }
      throw e;
    }
  }
  let sessionsMoved = 0;
  if (mode === "move" || (mode === "point" && fromGone)) {
    const map = (p: string): string | null => {
      if (typed && within(p, typed.from)) return rebase(p, typed.from, typed.to);
      if (within(p, from)) return rebase(p, from, to);
      const r = realPath(p);
      return r && within(r, from) ? rebase(r, from, to) : null;
    };
    try { sessionsMoved = (await deps.sessions(map)).moved; } catch { /* best effort, see above */ }
    try { deps.ledger(map); } catch { /* fail-quiet, like every ledger write */ }
  }
  return { mainMoved: next.mainMoved, jobsMoved: next.jobsMoved, sessionsMoved };
}

const BUSY_MSG = "Another folder change is running. Wait for it to finish.";

/** Why the change must wait for an agent, or null. A move needs every Fleet lane in the folder (or its
 *  `.lucid-worktrees`) stopped; a copy needs none mid-turn there; any change needs Main idle when Main works in the
 *  folder or its saved folder is in it (a point away from a gone folder restarts Main in its fallback folder). */
async function whyBusy<S extends FolderState, J extends JobLike>(mode: FolderMode, from: string, deps: FolderRunDeps<S, J>): Promise<string | null> {
  // Each folder an agent works in is judged by its real path.
  const inFrom = (p: string): boolean => { const r = real(p) ?? p; return within(r, from) || within(r, `${from}.lucid-worktrees`); };
  if (mode !== "point") {
    const here = (await deps.lanes()).filter((l) => l.status !== "stopped" && inFrom(l.cwd));
    const busy = here.filter((l) => l.status === "working" || l.status === "needs-approval");
    const names = (ls: readonly FolderLane[]): string => ls.map((l) => l.name).join(", ");
    if (mode === "move" && here.length) return `Stop the Fleet lane${here.length > 1 ? "s" : ""} in this folder first (${names(here)}), then move it.`;
    if (busy.length) return `An agent is working in this folder (${names(busy)}). Copy it when its turn ends.`;
  }
  const saved = deps.settings.load().workspace;
  if (inFrom(deps.main.folder()) || (!!saved && inFrom(saved))) {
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
  // The folders as the user named them: state and files that use that spelling keep it.
  const typedFrom = resolve(req.from.trim()), typedTo = resolve(req.to.trim());
  const alias = samePathKey(typedFrom) === samePathKey(from) && samePathKey(typedTo) === samePathKey(to) ? undefined : { from: typedFrom, to: typedTo };
  const base = { v: 1 as const, from, to, mode, rewrite: req.rewrite, pid: process.pid, ...await engineStartedAt().then((t) => (t === undefined ? {} : { pidStartedAt: t })), ...(alias ? { typed: alias.from, typedTo: alias.to } : {}) };
  /** After the disk has changed a journal write is best effort: failing it must not leave the state behind. */
  const note = (j: FolderJournal | null): void => { try { deps.journal.write(j); } catch { /* the change goes on */ } };
  if (signal.aborted) throw new FolderError(STOPPED_EARLY_MSG);
  // Stored folders resolved before the disk changes: one saved as a link to the folder itself leads nowhere after.
  const saved = deps.settings.load();
  const before = new Map<string, string | null>([
    ...[saved.workspace, ...(saved.recentWorkspaces ?? []), ...(saved.reportRepos ?? []), ...Object.keys(saved.workspaceSetupAsked ?? {})],
    ...deps.jobs.load().map((j) => j.target.cwd),
  ].filter((p): p is string => !!p && isAbsolute(p)).map((p) => [p, real(p)]));
  // So are the folders of the chats and of the lane ledger: one pass that moves nothing (the map answers null).
  if (mode === "move") {
    const see = (p: string): null => { if (isAbsolute(p) && !before.has(p)) before.set(p, real(p)); return null; };
    try { await deps.sessions(see); } catch { /* best effort, as the move of the chats is */ }
    try { deps.ledger(see); } catch { /* as above */ }
  }
  const top = mode === "point" ? null : firstMissing(dirname(to));
  let how: "rename" | "copy" | null = null;
  let undo: (() => Promise<void>) | null = null;
  let checked: TreeEntry[] = [];
  if (mode === "move") {
    prog.phase = "moving";
    prog.cancellable = false; // one rename: nothing to stop part way
    deps.journal.write({ ...base, phase: "renaming", at: Date.now() }); // throws: nothing ran
    const doRename = deps.rename ?? ((a: string, b: string) => rename(a, b));
    let renamed: boolean;
    const hadTo = existsSync(to);
    try { renamed = await renameInto(from, to, top, doRename); } catch (e) { note(null); throw e; }
    if (renamed) {
      how = "rename";
      undo = async () => { await doRename(to, from); if (hadTo) await mkdir(to).catch(() => {}); await pruneEmpty(dirname(to), top); };
    }
  }
  if (!how && mode !== "point") {
    prog.cancellable = true; // another volume: the copy can be stopped until it is checked
    const id = randomUUID();
    const made = (stage: string): void => { deps.journal.write({ ...base, phase: "copying", stage, id, at: Date.now() }); }; // throws: the copy stops
    let copied: { undo: () => Promise<void>; entries: TreeEntry[] };
    try { copied = await copyStaged(from, to, top, prog, signal, id, made, mode === "move"); } catch (e) { note(null); throw e; } // a move's renaming journal too
    undo = copied.undo;
    checked = copied.entries;
    how = "copy";
  }
  // The disk has changed (or a point needs none): from here LUCID's state follows, or the disk goes back.
  prog.cancellable = false;
  prog.phase = "saving";
  if (how) note({ ...base, phase: "commit", how, at: Date.now() });
  let moved: StateMoved;
  try { moved = await commitState(from, to, mode, deps, alias, (p) => (before.has(p) ? before.get(p)! : real(p))); } catch (e) {
    const back = undo ? await undo().then(() => true, () => false) : true;
    // A copy leaves the original whole, so the original counts whatever the undo did. After a rename the journal stays
    // when the folder could not go back: the next start writes the state for where the folder is.
    if (back || how === "copy") note(null);
    const why = errCode(e) ?? (e instanceof Error ? e.message : String(e));
    throw new FolderError(back
      ? `LUCID could not save the Agent's new folder (${why}), so the change was undone. Nothing changed.`
      : how === "copy"
        ? `LUCID could not save the Agent's new folder (${why}). The Agent still uses ${from}, which is as it was. A partial copy is left at ${to}: delete it.`
        : `LUCID could not save the Agent's new folder (${why}) and could not put the folder back. It is at ${to}: choose Point at to use it there.`);
  }
  if (how) note({ ...base, phase: "committed", how, at: Date.now() });
  // Nothing below throws: the change has happened and LUCID knows it.
  prog.phase = "repointing";
  let worktrees: FolderChangeResult["worktrees"] = null;
  if (mode === "copy" && quietly(() => hasWorktrees(to))) worktrees = await rm(join(to, ".git", "worktrees"), { recursive: true, force: true }).then(() => "dropped" as const, () => null);
  let insideRewritten: string[] = [];
  if (mode === "move" && quietly(() => hasWorktrees(to) || gitKind(to) === "worktree")) {
    if (!(await repairProven(from, to))) worktrees = "kept";
    else {
      insideRewritten = await moveInsideWorktrees(from, to);
      worktrees = await gitRepair(to) ? "repaired" : null;
    }
  }
  const files = req.rewrite ? await repointBoth(to, from, alias) : { changed: [], failed: [] };
  let leftover: string | undefined;
  if (mode === "move" && how === "copy") {
    prog.phase = "removing";
    const synced = await syncTree(to, checked, syncPath, process.platform, top ? dirname(top) : dirname(to)).then(() => null, (e) => (errCode(e) === "ENOENT"
      ? { why: "a file of the copy is missing there", started: false, newer: false, broken: true as boolean }
      : { why: `the copy could not be written to the disk (${errCode(e) ?? "error"})`, started: false, newer: false, broken: true as boolean }));
    const keep = synced ?? await removeOld(from, checked, to, new Set([...files.changed, ...insideRewritten]));
    const kept = keep?.started ? "Part of the old folder was kept" : "The old folder was kept";
    if (keep?.broken) {
      leftover = `The new folder ${to} is not whole: ${keep.why}. Keep the old folder at ${from}: ${keep.started ? "what is left of it" : "it"} is the copy to trust. LUCID stopped deleting it.`;
    } else if (keep) {
      leftover = keep.newer
        ? `The Agent uses the new folder. ${keep.why.charAt(0).toUpperCase()}${keep.why.slice(1)}, so that is only in ${from}. ${kept}: copy what you need from it, then delete it yourself.`
        : `The Agent uses the new folder. ${kept} because ${keep.why}: check ${from} and delete it yourself.`;
    }
  }
  if (how) note(null);
  return { path: to, mode, files: files.changed, unchanged: files.failed, worktrees, removedOld: mode === "move" && !existsSync(from), ...(leftover ? { leftover } : {}), ...moved };
}

/** Repoint the Agent's files under `to` for the old folder's real path and, when the user named the folders through a
 *  link, from that spelling to the new folder in the same spelling. */
async function repointBoth(to: string, from: string, typed: { from: string; to: string } | undefined): Promise<{ changed: string[]; failed: string[] }> {
  const b = typed ? await rewriteAgentFiles(to, typed.from, typed.to) : { changed: [], failed: [] };
  const a = await rewriteAgentFiles(to, from, to);
  if (!typed) return a;
  const changed = [...new Set([...a.changed, ...b.changed])].sort();
  return { changed, failed: [...new Set([...a.failed, ...b.failed])].filter((f) => !b.changed.includes(f)).sort() };
}

/** The engine's folder changes: one at a time in the whole app, with its progress and its stop. */
export class FolderChanges {
  readonly #live = new Set<Live>();

  /** Every running change, as the module's progress line reads it. */
  progress(): FolderProgress[] { return [...this.#live].map((l) => ({ ...l.progress })); }

  /** Stop the change of `from` while its copy is still being made or checked. False: none running, or past that. */
  cancel(from: string): boolean {
    if (!from.trim() || !isAbsolute(from.trim())) return false;
    const key = samePathKey(real(from.trim()) ?? resolve(from.trim()));
    for (const l of this.#live) {
      if (samePathKey(l.from) === key && l.progress.cancellable) { l.ctl.abort(); return true; }
    }
    return false;
  }

  async run<S extends FolderState, J extends JobLike>(req: FolderChangeRequest, deps: FolderRunDeps<S, J>): Promise<{ ok: true; data: FolderChangeView } | { ok: false; error: string }> {
    // One change at a time in the whole app: the journal describes one change.
    if (this.#live.size) return { ok: false, error: BUSY_MSG };
    // An unfinished change's journal (or one of another version): only Point at on that change's Agent goes on, and
    // it settles the record once it has succeeded. Pointing the Agent at the folder it uses settles it at once.
    const earlier = deps.journal.read();
    const strange = earlier ? null : deps.journal.unread?.() ?? null;
    let settle: (() => void) | null = null;
    if (earlier || strange) {
      if (earlier?.pid && earlier.pid !== process.pid && (await ownerOf(earlier, deps)) === true) {
        return { ok: false, error: `Another LUCID is changing ${earlier.from}. Wait for it to finish, or close other LUCID windows and start LUCID again.` };
      }
      const asked = resolve(req.from.trim());
      const same = (a: string, b: string): boolean => samePathKey(a) === samePathKey(b) || samePathKey(real(a) ?? a) === samePathKey(real(b) ?? b);
      const mine = !earlier || [earlier.from, earlier.to, earlier.typed ?? ""].some((p) => !!p && same(p, asked));
      if (req.mode !== "point" || !mine) {
        return { ok: false, error: earlier
          ? `An earlier folder change (${earlier.from} to ${earlier.to}) is not finished yet. Restart LUCID so it can finish it, or choose Point at on that Agent and pick the folder it is in now.`
          : `A folder change record written by another version of LUCID is at ${strange}. LUCID does not start a copy or a move while it is there. Choose Point at on the Agent it was for and pick the folder it is in now.` };
      }
      settle = earlier ? () => { try { deps.journal.write(null); } catch { /* the next start names it */ } } : () => { deps.journal.setAside?.(); };
      if (same(asked, resolve(req.to.trim())) && quietly(() => isDir(asked))) {
        settle();
        const path = real(asked) ?? asked;
        return { ok: true, data: { path, mode: "point", files: [], unchanged: [], worktrees: null, removedOld: false, mainMoved: false, jobsMoved: 0, sessionsMoved: 0 } };
      }
    }
    const first = resolveFolderChange(req);
    if ("error" in first) return { ok: false, error: first.error };
    const { from, to } = first;
    const live: Live = { from, to, ctl: new AbortController(), progress: { from, to, typed: resolve(req.from.trim()), mode: req.mode, phase: "waiting", files: 0, bytes: 0, totalFiles: 0, totalBytes: 0, cancellable: true } };
    this.#live.add(live);
    try {
      const why = await whyBusy(req.mode, from, deps);
      if (why) return { ok: false, error: why };
      // The folders may have changed while the lanes were asked: checked again, and they must still lead to the
      // same real paths, which are the ones the change uses.
      const again = resolveFolderChange(req);
      if ("error" in again) return { ok: false, error: again.error };
      if (samePathKey(again.from) !== samePathKey(from) || samePathKey(again.to) !== samePathKey(to)) return { ok: false, error: "A folder of this change moved while it was being checked. Nothing changed. Try again." };
      if (live.ctl.signal.aborted) return { ok: false, error: STOPPED_EARLY_MSG };
      const work = (): Promise<FolderChangeView> => applyChange(req, from, to, deps, live);
      const mainIn = within(real(deps.main.folder()) ?? deps.main.folder(), from);
      const data = req.mode === "move" && mainIn ? await deps.main.hold(work) : await work();
      settle?.();
      if (data.mainMoved) deps.main.restart();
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
  if (!j) {
    const strange = deps.journal.unread?.() ?? null;
    return strange ? { done: `a folder change record written by another version of LUCID is at ${strange}. LUCID did not act on it. If an Agent's folder moved, choose Point at on that Agent and pick the folder it is in now`, mainMoved: false } : null;
  }
  if (j.pid && j.pid !== process.pid) {
    const owner = await ownerOf(j, deps);
    if (owner === true) return { done: `another LUCID is changing ${j.from}, so this one left that change alone`, mainMoved: false };
    if (owner === null) {
      return { done: `LUCID could not tell whether another LUCID is still changing ${j.from}, so it changed nothing. Close other LUCID windows and start LUCID again, or choose Point at on that Agent and pick the folder it is in now.`, mainMoved: false };
    }
  }
  const clear = (): void => { try { deps.journal.write(null); } catch { /* the next start tries again */ } };
  const there = (p: string): boolean => quietly(() => !!entry(p, true));
  // This engine takes the change over: a later start sees it as this engine's (the stopped one's pid stays in `j`).
  const started = await engineStartedAt();
  try { deps.journal.write({ ...j, pid: process.pid, pidStartedAt: started, at: Date.now() }); } catch { /* recovery goes on */ }
  if (j.phase === "copying") {
    // Only a stage LUCID made: a real folder (not a link) holding a regular file with this change's mark.
    const isStage = !!j.stage && !!j.id && samePathKey(j.stage) === samePathKey(stageFor(j.to)) && quietly(() => !!entry(j.stage!, true)?.isDirectory());
    const mark = isStage ? readSmallFile(join(j.stage!, STAGE_MARK), 1024) : null;
    if (mark !== null && mark === j.id) {
      await removeCopy(j.stage!).catch(() => {});
      clear(); // after the delete: a start stopped during it finds the journal and names what is left
      if (existsSync(j.stage!)) return { done: `an interrupted copy stopped; nothing else had changed. LUCID could not delete ${j.stage}: delete it yourself.`, mainMoved: false };
      deps.audit({ mode: j.mode, ok: false, reason: `${j.mode}: an interrupted copy was removed at start` });
      return { done: "an interrupted copy was removed; nothing else had changed", mainMoved: false };
    }
    clear(); // whatever is found: a journal that is never cleared would hold every later change
    const left = j.stage && existsSync(j.stage) ? ` LUCID did not delete ${j.stage}: check it and delete it yourself.` : "";
    const landed = !left && there(j.to) ? ` A copy is at ${j.to}: check it, then use it with Point at or delete it.` : "";
    deps.audit({ mode: j.mode, ok: false, reason: `${j.mode}: an interrupted copy ${left || landed ? "was left" : "was cleared"} at start` });
    return { done: `an interrupted copy stopped. The Agent still uses ${j.from}.${left}${landed}`, mainMoved: false };
  }
  // Neither folder is there (both on a drive that is not connected): the journal stays for the next start.
  if (j.phase === "renaming" && !there(j.from) && !there(j.to)) return { done: `an interrupted folder change could not be finished: LUCID cannot find ${j.from} or ${j.to}. If they are on a drive that is not connected, connect it and restart LUCID.`, mainMoved: false };
  if (j.phase === "renaming" && existsSync(j.from) && quietly(() => isDir(j.to) && !isEmptyDir(j.to))) {
    clear();
    return { done: `an interrupted move left two folders: ${j.from} and ${j.to}. The Agent still uses ${j.from}, but its files may be in ${j.to}. Check both, then choose Point at on the Agent if they are in ${j.to}`, mainMoved: false };
  }
  if (j.phase === "renaming" && (existsSync(j.from) || !existsSync(j.to))) {
    clear();
    const stage = stageFor(j.to);
    return { done: `an interrupted move had not started${there(stage) ? `. A folder named ${stage} is there: check it and delete it yourself` : ""}`, mainMoved: false };
  }
  // The new folder is not there (a drive that is not connected): the journal stays for the next start.
  if (!quietly(() => isDir(j.to))) return { done: `an interrupted folder change could not be finished: LUCID cannot find ${j.to}. If it is on a drive that is not connected, connect it and restart LUCID.`, mainMoved: false };
  // One folder under both names (the new name is a link to the old folder): nothing is written or deleted through it.
  const realFrom = real(j.from), realTo = real(j.to);
  if (realFrom && realTo && samePathKey(realFrom) === samePathKey(realTo)) {
    clear();
    deps.audit({ mode: j.mode, ok: false, reason: `${j.mode}: an interrupted change was not finished at start, both names lead to one folder` });
    return { done: `an interrupted folder change was not finished: ${j.from} and ${j.to} are the same folder (${realFrom}). The Agent still uses ${j.from}.`, mainMoved: false };
  }
  if (unsafeFolder(j.to)) { clear(); return { done: `an interrupted folder change was not finished: LUCID does not write into ${j.to}. The Agent still uses ${j.from}.`, mainMoved: false }; }
  const typed = j.typed ? { from: j.typed, to: j.typedTo ?? j.to } : undefined;
  let mainMoved = false;
  if (j.phase !== "committed") {
    try { mainMoved = (await commitState(j.from, j.to, j.mode, deps, typed)).mainMoved; } catch (e) {
      return { done: `an interrupted folder change could not be saved (${errCode(e) ?? "error"}). LUCID tries again at the next start.`, mainMoved: false }; // the journal stays
    }
    try { deps.journal.write({ ...j, phase: "committed" }); } catch { /* the state is saved; a repeat finds it saved */ }
  }
  // The git part the change did not reach: a copy drops the original's worktree records, a move repairs them.
  if (j.mode === "copy" && quietly(() => hasWorktrees(j.to))) await dropCopiedRecords(j.from, j.to);
  if (j.mode === "move" && quietly(() => hasWorktrees(j.to) || gitKind(j.to) === "worktree") && await repairProven(j.from, j.to)) {
    await moveInsideWorktrees(j.from, j.to);
    await gitRepair(j.to);
  }
  if (j.pid && j.pid !== process.pid) await removeRepointTemps(j.to, j.pid);
  if (j.rewrite) await repointBoth(j.to, j.from, typed);
  clear();
  if (mainMoved) deps.main.restart();
  deps.audit({ mode: j.mode, ok: true, reason: `${j.mode}: an interrupted change was finished at start` });
  if (j.mode === "copy") return { done: `an interrupted copy was finished: the copy is at ${j.to}, and the Agent still uses ${j.from}`, mainMoved };
  const oldLeft = there(j.from) ? ` The old folder is still at ${j.from}: check it and delete it yourself.` : "";
  return { done: `an interrupted change was finished: LUCID now uses the new folder${oldLeft ? `.${oldLeft}` : ""}`, mainMoved };
}

/** Remove the worktree records a copy brought from the original: only a record whose worktree's `.git` file names the
 *  original's record; any other record (a worktree the user made in the copy since, one that cannot be read) stays. */
async function dropCopiedRecords(from: string, to: string): Promise<void> {
  const records = join(to, ".git", "worktrees");
  for (const name of await readdir(records).catch(() => [] as string[])) {
    const rec = join(records, name);
    // Only a record whose worktree's .git names the original's record came with the copy; anything else is kept.
    const copied = await (async () => {
      try { return samePathKey(await gitdirOf(gitPath(rec, (await readFile(join(rec, "gitdir"), "utf8")).trim()))) === samePathKey(join(from, ".git", "worktrees", name)); } catch { return false; }
    })();
    if (copied) await rm(rec, { recursive: true, force: true }).catch(() => {});
  }
  await rmdir(records).catch(() => {}); // only when nothing is left
}

/** Remove the repoint temp files a stopped engine (`pid`) left beside the Agent's files under `root`. */
async function removeRepointTemps(root: string, pid: number): Promise<void> {
  for (const rel of await agentFiles(root)) {
    const tmp = `${join(root, ...rel.split("/"))}.lucid-repoint-${pid}`;
    if (quietly(() => !!entry(tmp, true)?.isFile())) await rm(tmp).catch(() => {});
  }
}

/** Whether `pid` names a running process (signal 0 tests without sending; EPERM means it runs as someone else). */
function processAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (e) { return errCode(e) === "EPERM"; }
}

/** Whether the engine that wrote `j` still runs (null: cannot be told). A journal written before this machine last
 *  started has no running owner. */
async function ownerOf(j: FolderJournal, deps: { alive?: FolderRunDeps["alive"] }): Promise<boolean | null> {
  if (!j.pid) return false;
  // Without a start time to compare, a journal written before this machine started has no running owner.
  if (j.pidStartedAt === undefined && j.at > 0 && j.at < Date.now() - uptime() * 1000 - PID_START_TOLERANCE_MS) return false;
  return (deps.alive ?? ownerAlive)(j.pid, j.pidStartedAt);
}

/** How close a process's start time must be to the one the journal holds to be the same process. */
const PID_START_TOLERANCE_MS = 2000;
/** Whether the engine that wrote a journal still runs: a process with `pid` that started at `startedAt` (when the
 *  journal has it). Null: it cannot be told. */
async function ownerAlive(pid: number, startedAt?: number): Promise<boolean | null> {
  if (!processAlive(pid)) return false;
  if (startedAt === undefined) return true;
  let rows: ProcRow[];
  try { rows = await listProcesses(process.platform, pid); } catch { return null; }
  const row = rows.find((r) => r.pid === pid);
  if (!row) return false;
  if (row.startedAt === null) return null;
  return Math.abs(row.startedAt - startedAt) <= PID_START_TOLERANCE_MS;
}

let ownStart: Promise<number | undefined> | null = null;
/** This engine's start time, as the process listing reports it (the same clock `ownerAlive` compares with), or
 *  undefined when the listing cannot tell (then the pid alone counts). */
function engineStartedAt(): Promise<number | undefined> {
  ownStart ??= listProcesses(process.platform, process.pid)
    .then((rows) => rows.find((r) => r.pid === process.pid)?.startedAt ?? undefined, () => undefined);
  return ownStart;
}
