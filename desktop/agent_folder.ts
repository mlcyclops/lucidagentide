// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_folder.ts - P-AGENT.FOLDER1 (ADR-0806): change the folder a right-rail Agent lives in.
//
// Three ways, the user's choice in the Agent's module:
//   point  the Agent uses another folder; nothing on disk moves (also how a folder moved by hand is found again);
//   copy   everything is copied to a new or empty folder and the new Agent lives there; the old folder stays;
//   move   copy plus removing the old folder: a rename when both sit on one volume (atomic, nothing doubled), else a
//          copy that is checked file by file and byte by byte before the old folder is deleted.
// Then the paths the Agent's own instructions name are repointed IN PLACE in the folder it now uses: every
// AGENTS.md / CLAUDE.md / GEMINI.md / SKILL.md / HANDOFF.md, and the text files under its agent settings folders
// (.agents, .claude, .omp, .lucid, .codex, .gemini, .cursor, a top-level skills/) and .mcp.json, wherever they name the
// old folder (native, forward-slash, JSON-escaped, file URL, %20 and ~ spellings). Nothing outside that set is edited.
// LUCID's own state follows for point and move: Main's folder (move, or a point away from a folder that is gone), the
// recent folders, the report repos, the setup-asked marks and the scheduled jobs that target the folder.
//
// Fail-closed: a folder LUCID must not write or delete (a drive root, the home folder itself, LUCID's own data, the
// system's folders) is refused; copy and move never write into a folder that has files; a copy that does not match
// its source is removed and the old folder is left alone. Git: a moved repository's linked worktrees are repaired to
// find it; a copied one drops the old repository's worktree records (they belong to the original).

import { cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, rmdirSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, isAbsolute, join, parse, resolve } from "node:path";
import { execFileSync } from "node:child_process";

export type FolderMode = "point" | "copy" | "move";
export const FOLDER_MODES: readonly FolderMode[] = ["point", "copy", "move"];

export interface FolderChangeRequest { from: string; to: string; mode: FolderMode; rewrite: boolean }

export interface FolderChangeResult {
  /** The folder the Agent uses now (resolved). */
  path: string;
  mode: FolderMode;
  /** Agent files whose paths were repointed, relative to `path` with forward slashes. */
  files: string[];
  /** "repaired": a moved repository's linked worktrees now find it; "dropped": a copy left the original's worktrees. */
  worktrees: "repaired" | "dropped" | null;
  /** Move only: true when the old folder is gone. */
  removedOld: boolean;
  /** Move only, when the copy landed but part of the old folder could not be deleted. */
  leftover?: string;
}

const WIN = process.platform === "win32";
/** One comparison everywhere: separators folded, trailing separator dropped, case folded on Windows. */
export function samePathKey(p: string, win = WIN): string {
  let s = p.trim().replace(/[\\/]+/g, "/");
  if (s.length > 1 && !/^[A-Za-z]:\/$/.test(s)) s = s.replace(/\/$/, "");
  return win ? s.toLowerCase() : s;
}
/** `child` is `parent` or inside it. */
export function within(child: string, parent: string, win = WIN): boolean {
  const c = samePathKey(child, win), p = samePathKey(parent, win);
  return c === p || c.startsWith(p.endsWith("/") ? p : `${p}/`);
}
/** `p` with its `from` prefix replaced by `to` (p must be within from), in `to`'s own spelling. */
export function rebase(p: string, from: string, to: string, win = WIN): string {
  const rest = p.trim().replace(/[\\/]+/g, "/").slice(samePathKey(from, win).length).replace(/^\//, "");
  return rest ? join(to, ...rest.split("/")) : to;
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
/** Writing or deleting here would hit a drive root, the home folder itself, or a protected folder (or one inside it,
 *  except the home folder's own children: ~/projects/app is fine, ~/.omp/x is not). A folder inside the system's temp
 *  folder is the user's to use (the temp folder itself is not). */
export function unsafeFolder(p: string, protect: readonly string[] = protectedFolders(), home = homedir(), temp = tmpdir()): string | null {
  if (isRoot(p)) return "a drive or disk root";
  if (samePathKey(p) === samePathKey(temp)) return "the system's temp folder itself";
  if (within(p, temp)) return null;
  for (const x of protect) {
    if (samePathKey(x) === samePathKey(home)) { if (samePathKey(p) === samePathKey(home)) return "your home folder itself"; continue; }
    if (within(p, x)) return `a folder LUCID or the system owns (${x})`;
  }
  return null;
}

const isDir = (p: string): boolean => { try { return statSync(p).isDirectory(); } catch { return false; } };
const isEmptyDir = (p: string): boolean => { try { return readdirSync(p).length === 0; } catch { return false; } };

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
/** Every spelling of `from` an instruction file may hold, each with `to` in the same spelling. Longest first. */
export function pathSpellings(from: string, to: string, home = homedir(), win = WIN): { find: string; put: string }[] {
  const fwd = (p: string): string => p.replace(/[\\/]+/g, "/").replace(/\/$/, "");
  const back = (p: string): string => fwd(p).replace(/\//g, "\\");
  const pairs: { find: string; put: string }[] = [];
  const add = (find: string, put: string): void => { if (find && !pairs.some((x) => x.find === find)) pairs.push({ find, put }); };
  const f = fwd(from), t = fwd(to);
  if (win || /\\/.test(from)) { add(back(from).replace(/\\/g, "\\\\"), back(to).replace(/\\/g, "\\\\")); add(back(from), back(to)); }
  add(f, t);
  if (/ /.test(f)) add(f.replace(/ /g, "%20"), t.replace(/ /g, "%20"));
  const h = fwd(home);
  if (h && within(f, h, win) && samePathKey(f, win) !== samePathKey(h, win) && within(t, h, win)) {
    add(`~/${f.slice(h.length + 1)}`, `~/${t.slice(h.length + 1)}`);
  }
  return pairs.sort((a, b) => b.find.length - a.find.length);
}

/** Replace every spelling of the old folder in `text`. A match must end the path segment: `C:/a/app` is not
 *  rewritten inside `C:/a/app2` or `C:/a/app.old`, but is inside `C:/a/app/skills` and before a sentence's period. */
export function repointText(text: string, spellings: readonly { find: string; put: string }[], win = WIN): string {
  let out = text;
  for (const { find, put } of spellings) {
    const re = new RegExp(`(?<![A-Za-z0-9_])${escRe(find)}(?![A-Za-z0-9_-]|\\.[A-Za-z0-9_])`, win ? "gi" : "g");
    out = out.replace(re, () => put);
  }
  return out;
}

/** The Agent's instruction files under `root` (relative, forward slashes). */
export function agentFiles(root: string): string[] {
  const out: string[] = [];
  // Build-output names are skipped only outside the agent settings folders: a skill may well be called "build".
  const skip = (name: string, inAgent: boolean): boolean => name === "node_modules" || name === ".git" || name.endsWith(".lucid-worktrees") || (!inAgent && !!SKIP_DIRS[name]);
  const walk = (dir: string, rel: string, depth: number, inAgent: boolean): void => {
    if (depth > MAX_DEPTH || out.length >= MAX_FILES) return;
    let names: string[];
    try { names = readdirSync(dir); } catch { return; }
    for (const n of names) {
      const abs = join(dir, n), r = rel ? `${rel}/${n}` : n;
      let st;
      try { st = lstatSync(abs); } catch { continue; }
      if (st.isSymbolicLink()) continue;
      const low = n.toLowerCase();
      if (st.isDirectory()) { const agent = inAgent || (depth === 0 && !!AGENT_DIRS[low]); if (!skip(low, agent)) walk(abs, r, depth + 1, agent); }
      else if (st.isFile() && st.size <= MAX_FILE_BYTES && isAgentFile(r)) out.push(r);
    }
  };
  walk(root, "", 0, false);
  return out.sort();
}

/** Repoint the old folder's paths in the Agent's files under `root`. Returns the files it changed. A file that is
 *  not UTF-8 text is left alone. Line endings and everything else in the file are kept. */
export function rewriteAgentFiles(root: string, from: string, to: string): string[] {
  const spellings = pathSpellings(from, to);
  const changed: string[] = [];
  const decoder = new TextDecoder("utf-8", { fatal: true });
  for (const rel of agentFiles(root)) {
    const abs = join(root, ...rel.split("/"));
    let text: string;
    try {
      const bytes = readFileSync(abs);
      if (bytes.subarray(0, 8192).includes(0)) continue;
      text = decoder.decode(bytes);
    } catch { continue; }
    const next = repointText(text, spellings);
    if (next === text) continue;
    const tmp = `${abs}.lucid-repoint-${process.pid}`;
    writeFileSync(tmp, next, "utf8");
    renameSync(tmp, abs);
    changed.push(rel);
  }
  return changed;
}

// ── copy and move ────────────────────────────────────────────────────────────────────────────────────────

/** Files, folders and bytes under `root` (links counted, never followed). */
export function treeStats(root: string): { files: number; dirs: number; bytes: number } {
  const s = { files: 0, dirs: 0, bytes: 0 };
  const walk = (dir: string): void => {
    for (const n of readdirSync(dir)) {
      const abs = join(dir, n);
      const st = lstatSync(abs);
      if (st.isDirectory()) { s.dirs++; walk(abs); } else { s.files++; s.bytes += st.isFile() ? st.size : 0; }
    }
  };
  walk(root);
  return s;
}

function copyTree(from: string, to: string): void {
  const fresh = !existsSync(to);
  try {
    mkdirSync(dirname(to), { recursive: true });
    cpSync(from, to, { recursive: true, errorOnExist: true, force: false, verbatimSymlinks: true, preserveTimestamps: true });
    const a = treeStats(from), b = treeStats(to);
    if (a.files !== b.files || a.dirs !== b.dirs || a.bytes !== b.bytes) {
      throw new Error(`the copy does not match the original (${b.files} of ${a.files} files, ${b.bytes} of ${a.bytes} bytes)`);
    }
  } catch (e) {
    // Undo only what this copy made: the new folder, or the contents of the empty one the user chose.
    try { if (fresh) rmSync(to, { recursive: true, force: true }); else for (const n of readdirSync(to)) rmSync(join(to, n), { recursive: true, force: true }); } catch { /* reported below */ }
    throw e;
  }
}

const gitDir = (root: string): string | null => (isDir(join(root, ".git")) ? join(root, ".git") : null);
const hasWorktrees = (root: string): boolean => { const g = gitDir(root); return !!g && isDir(join(g, "worktrees")) && !isEmptyDir(join(g, "worktrees")); };

export interface FolderChangeDeps {
  /** The git executable (sandbox_exec.gitExe in production). */
  git(): string;
}

const lockedMsg = "Windows would not move the folder: a program has it open (an editor, a terminal or File Explorer inside it). Close it and try again, or choose Copy.";

/** Run the change on disk. Throws an Error whose message is shown to the user. The caller has checked
 *  checkFolderChange and that no agent works in the folder. */
export function applyFolderChange(req: FolderChangeRequest, deps: FolderChangeDeps): FolderChangeResult {
  const from = resolve(req.from.trim()), to = resolve(req.to.trim());
  let worktrees: FolderChangeResult["worktrees"] = null;
  let removedOld = false;
  let leftover: string | undefined;
  if (req.mode === "copy") {
    copyTree(from, to);
    if (hasWorktrees(to)) { rmSync(join(to, ".git", "worktrees"), { recursive: true, force: true }); worktrees = "dropped"; }
  } else if (req.mode === "move") {
    mkdirSync(dirname(to), { recursive: true });
    const hadTo = existsSync(to);
    if (hadTo) rmdirSync(to); // checkFolderChange allowed only an empty folder here
    let renamed = false;
    try { renameSync(from, to); renamed = true; } catch (e) {
      const code = (e as NodeJS.ErrnoException).code;
      if (hadTo && !existsSync(to)) mkdirSync(to); // give back the empty folder the user chose
      if (code !== "EXDEV") {
        throw new Error(code === "EPERM" || code === "EBUSY" || code === "EACCES" ? lockedMsg : `The folder could not be moved (${code ?? String(e)}).`);
      }
    }
    if (!renamed) {
      copyTree(from, to);
      try { rmSync(from, { recursive: true, force: false, maxRetries: 3, retryDelay: 200 }); } catch (e) {
        leftover = `The Agent uses the copy; part of the old folder could not be deleted (${(e as NodeJS.ErrnoException).code ?? "error"}). Delete ${from} yourself when nothing has it open.`;
      }
    }
    removedOld = !existsSync(from);
    if (hasWorktrees(to)) {
      try { execFileSync(deps.git(), ["worktree", "repair"], { cwd: to, stdio: "ignore", timeout: 20_000, windowsHide: true }); worktrees = "repaired"; } catch { /* the folder moved; git can still be repaired by hand */ }
    }
  }
  const files = req.rewrite ? rewriteAgentFiles(to, from, to) : [];
  return { path: to, mode: req.mode, files, worktrees, removedOld, ...(leftover ? { leftover } : {}) };
}

// ── LUCID's own state ────────────────────────────────────────────────────────────────────────────────────

export interface FolderState {
  workspace?: string;
  recentWorkspaces?: string[];
  reportRepos?: string[];
  workspaceSetupAsked?: Record<string, number>;
}
export interface JobLike { target: { cwd: string } }

/** PURE: settings and jobs after the Agent's folder changed. Main's folder follows a move, or a point away from a
 *  folder that is gone; the lists follow too (deduplicated, order kept). Jobs that target the folder (or a folder
 *  inside it) follow a point or a move. A copy changes nothing: the original Agent keeps its own state. */
export function repointState<S extends FolderState, J extends JobLike>(s: S, jobs: readonly J[], from: string, to: string, mode: FolderMode, fromGone: boolean): { settings: S; jobs: J[]; mainMoved: boolean; jobsMoved: number } {
  if (mode === "copy") return { settings: s, jobs: [...jobs], mainMoved: false, jobsMoved: 0 };
  const follow = mode === "move" || fromGone;
  const map = (p: string): string => (within(p, from) ? rebase(p, from, to) : p);
  const dedupe = (xs: string[]): string[] => xs.filter((p, i) => xs.findIndex((q) => samePathKey(q) === samePathKey(p)) === i);
  const next: S = { ...s };
  let mainMoved = false;
  if (follow) {
    if (s.workspace && within(s.workspace, from)) { next.workspace = map(s.workspace); mainMoved = true; }
    if (s.recentWorkspaces) next.recentWorkspaces = dedupe(s.recentWorkspaces.map(map));
    if (s.reportRepos) next.reportRepos = dedupe(s.reportRepos.map(map));
    if (s.workspaceSetupAsked) next.workspaceSetupAsked = Object.fromEntries(Object.entries(s.workspaceSetupAsked).map(([k, v]) => [map(k), v]));
  }
  let jobsMoved = 0;
  const nextJobs = jobs.map((j) => {
    if (!within(j.target.cwd, from)) return j;
    jobsMoved++;
    return { ...j, target: { ...j.target, cwd: map(j.target.cwd) } };
  });
  return { settings: next, jobs: nextJobs, mainMoved, jobsMoved };
}
