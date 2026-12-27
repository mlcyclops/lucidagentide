// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/report_copy.ts - P-REPORT.12 (ADR-0851): the report's own copy of a repository's remote.
//
// A report never writes into the user's repository. It fetches into a bare repository LUCID keeps per report
// repository, `report-copies/<hash>.git` in the app's data folder (engineDataRoot; LUCID's own folder for an engine that
// has none), 0700, its config written by LUCID before every fetch:
//
//   address   written into the copy's config for the fetch (it can hold a login), checked by repo_activity.remoteAddress
//             to be https or ssh. A redirect is not followed.
//   settings  the user's own login helpers, http and ssh settings as git finds them for the user's folder (userSettings),
//             never the repository's. In the copy's config for the fetch only. Each copy's config is its plain format at
//             the engine's start (cleanCopies).
//   refspec   fixed here: every remote branch into refs/remotes/origin/*, no tags, no FETCH_HEAD, no maintenance.
//   objects   the user's `objects` folder is read as an alternate, and the user's branch tips are offered to the
//             server, so only new objects are downloaded. Not for a partial clone, which lacks objects itself.
//   ssh       the user's command, with the options that tell it not to ask (OwnGitOptions.network).
//
// Each report removes the copies whose repository left the report list and those not used for 30 days. A copy is made
// again when it has collected MAX_PACKS packs. The user's `git gc` can drop an object only the user's folder held; a
// fetch that then fails for a missing object makes the copy again, once.

import { createHash } from "node:crypto";
import { chmodSync, closeSync, constants, existsSync, fstatSync, lstatSync, mkdirSync, openSync, readdirSync, readSync, realpathSync, rmSync, writeFileSync, type Stats } from "node:fs";
import { readdir, rm, rmdir } from "node:fs/promises";
import { basename, join } from "node:path";
import { errCode, writeAtomic } from "./atomic_file.ts";
import { mustOwn, owns } from "./engine_owners.ts";
import { hostGit, ownGit, type HostGitResult } from "./host_git.ts";
import { engineDataRoot } from "./incident_store.ts";
import { readRepoFile, type GitConfigEntry, type RepoOrigin } from "./repo_fs.ts";
import { personalBaseDir } from "./settings_store.ts";

export const COPY_MAX_IDLE_MS = 30 * 86_400_000;
const MAX_PACKS = 50; // every fetch that brings something adds one
const COPY_NAME = /^[0-9a-f]{64}\.git$/;
const EMPTY_NAME = "empty.git";

export const reportCopiesDir = (): string => join(engineDataRoot() ?? personalBaseDir(), "report-copies");

/** What stands at `p` itself, never what a link there leads to. null when nothing does. */
function at(p: string): Stats | null { try { return lstatSync(p); } catch { return null; } }
const isFolder = (p: string): boolean => !!at(p)?.isDirectory();
/** The names in the copies' folder; none when there is no such folder or it is a link. */
function copyNames(): string[] {
  try { return isFolder(reportCopiesDir()) ? readdirSync(reportCopiesDir()).filter((n) => COPY_NAME.test(n)) : []; } catch { return []; }
}
function privateFolder(dir: string): void {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  if (!isFolder(dir)) throw new Error(`${basename(dir)} is a link, not a folder`);
  chmodSync(dir, 0o700);
}

/** The copy's folder name for the repository at `repo`: one per real path and object format. */
export function copyName(repo: string, sha256: boolean): string {
  let real = repo;
  try { real = realpathSync.native(repo); } catch { /* gone: its spelling is all there is */ }
  return `${createHash("sha256").update(`${sha256 ? "sha256" : "sha1"}\0${real}`).digest("hex")}.git`;
}

// Logins, http and ssh settings, and the user's object checks with the exceptions they made (fetch.fsck.*).
const wanted = (key: string, e: GitConfigEntry): boolean =>
  /^(credential|http|ssh|url)$/.test(e.section) ? e.name !== "followredirects" : /^(core\.sshcommand|(transfer|fetch)\.fsckobjects|fetch\.fsck\..+)$/.test(key);

/** The user's own (global and system) settings a fetch and its address need, as git finds them for the folder `repo`: an
 *  included file, also one for this folder or this origin only, counts. Null when git gave no answer or not all of
 *  it: the caller does not fetch then. */
export async function userSettings(repo: string, timeoutMs: number): Promise<GitConfigEntry[] | null> {
  const r = await hostGit(repo, ["config", "--show-scope", "--includes", "--list", "-z"], { timeoutMs, top: true });
  if (!r.ok || r.capped) return null;
  const out: GitConfigEntry[] = [], fields = r.out.split("\0");
  for (let i = 0; i + 1 < fields.length; i += 2) {
    if (fields[i] !== "global" && fields[i] !== "system") continue;
    const text = fields[i + 1]!, eol = text.indexOf("\n"), key = eol < 0 ? text : text.slice(0, eol);
    const from = key.indexOf("."), to = key.lastIndexOf(".");
    const e = { section: key.slice(0, from), sub: to > from ? key.slice(from + 1, to) : null, name: key.slice(to + 1), value: eol < 0 ? null : text.slice(eol + 1) };
    if (wanted(key, e)) out.push(e);
  }
  return out;
}

const quoted = (s: string): string => `"${s.replace(/[\\"]/g, "\\$&").replaceAll("\n", "\\n")}"`;
const configText = (entries: readonly GitConfigEntry[]): string =>
  entries.map((e) => `[${e.section}${e.sub === null ? "" : ` ${quoted(e.sub)}`}]\n\t${e.name}${e.value === null ? "" : ` = ${quoted(e.value)}`}\n`).join("");

const formatText = (sha256: boolean): string =>
  `[core]\n\trepositoryformatversion = ${sha256 ? 1 : 0}\n\tbare = true\n\tlogallrefupdates = false\n${sha256 ? "[extensions]\n\tobjectformat = sha256\n" : ""}`;

/** Make (or complete) a bare repository at `dir`, and write its config: the format, and `more`. */
function makeBare(dir: string, sha256: boolean, more: readonly GitConfigEntry[] = []): void {
  mustOwn("reports");
  for (const d of [reportCopiesDir(), dir]) privateFolder(d);
  for (const d of ["objects", "refs"]) mkdirSync(join(dir, d), { recursive: true });
  if (!existsSync(join(dir, "HEAD"))) writeFileSync(join(dir, "HEAD"), "ref: refs/heads/none\n");
  writeAtomic(join(dir, "config"), `${formatText(sha256)}${configText(more)}`);
}

/** The engine's start: each copy's config is its plain format. A config younger than `busyMs` can belong to a fetch of
 *  another engine on this data folder, so it is looked at once more after that time. A clean config is not touched: its
 *  date is the copy's last use. Only regular files in a copy's own folder are read or written, and none is waited for.
 *  Never throws. */
export function cleanCopies(busyMs = 60_000): void {
  if (!owns("reports")) return; // the copies are their owner's to clean
  let again = false;
  for (const name of copyNames()) {
    const dir = join(reportCopiesDir(), name);
    if (queue.has(name) || !isFolder(dir)) continue;
    try {
      // "config" and the temp files a cut-short writeAtomic of it leaves
      for (const file of readdirSync(dir).filter((f) => /^config(\..*\.tmp)?$/.test(f))) {
        const path = join(dir, file), whole = file === "config";
        if (!at(path)?.isFile()) continue;
        const { head, mtimeMs } = headOf(path), format = formatText(head.startsWith(formatText(true)));
        if (whole && head === format) continue;
        if (Math.abs(Date.now() - mtimeMs) < busyMs) { again = true; continue; } // a date well after now is no fetch's
        if (whole) writeAtomic(path, format); else rmSync(path, { force: true });
      }
    } catch (e) { console.error(`[report] could not clean the copy ${name}: ${errCode(e) ?? "unknown error"}`); }
  }
  if (again) setTimeout(cleanCopies, busyMs, busyMs).unref();
}

/** The date of a copy's config and its first bytes, more than any formatText has. */
function headOf(path: string): { head: string; mtimeMs: number } {
  const fd = openSync(path, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0) | (constants.O_NOFOLLOW ?? 0));
  try {
    const bytes = Buffer.alloc(256);
    return { mtimeMs: fstatSync(fd).mtimeMs, head: bytes.toString("latin1", 0, readSync(fd, bytes, 0, bytes.length, 0)) };
  } finally { closeSync(fd); }
}

/** The engine's start: copies are kept in the app's data folder, so the ones in LUCID's own folder are removed. A link is
 *  removed as a link, and anything that is not a copy stays. Never throws. */
export async function removeOldCopies(): Promise<void> {
  const dir = join(personalBaseDir(), "report-copies");
  if (!owns("reports") || dir === reportCopiesDir() || !isFolder(dir)) return;
  try {
    for (const name of await readdir(dir)) if (COPY_NAME.test(name) || name === EMPTY_NAME) await rm(join(dir, name), { recursive: true, force: true });
    await rmdir(dir);
  } catch (e) { if (errCode(e) !== "ENOTEMPTY") console.error(`[report] could not remove the old copies: ${errCode(e) ?? "unknown error"}`); }
}

let empty: string | null = null;
/** A bare repository with nothing in it: git reads another repository's commits through it (as an alternate) without
 *  reading that repository's config. */
export function emptyRepo(): string {
  const dir = join(reportCopiesDir(), EMPTY_NAME);
  if (empty !== dir || !existsSync(join(dir, "config"))) { makeBare(dir, false); empty = dir; }
  return dir;
}

const queue = new Map<string, Promise<unknown>>();
/** Run `work` on the copy named `name` after any earlier work on it: two reports never write one copy at once. */
export async function withCopy<T>(name: string, work: (dir: string) => Promise<T>): Promise<T> {
  const mine = (queue.get(name) ?? Promise.resolve()).then(() => work(join(reportCopiesDir(), name)));
  const settled = mine.catch(() => {});
  queue.set(name, settled);
  try { return await mine; } finally { if (queue.get(name) === settled) queue.delete(name); }
}

/** Remove the copies whose name is not in `keep` and those unused for COPY_MAX_IDLE_MS. One in use stays. */
export function pruneCopies(keep: ReadonlySet<string>, now = Date.now()): void {
  if (!owns("reports")) return;
  for (const name of copyNames()) {
    if (queue.has(name)) continue;
    const dir = join(reportCopiesDir(), name);
    const used = (isFolder(dir) && at(join(dir, "config"))?.mtimeMs) || 0; // 0: a link, or a copy that was never finished
    if (keep.has(name) && now - used <= COPY_MAX_IDLE_MS) continue;
    try { rmSync(dir, { recursive: true, force: true }); } catch { /* in use on Windows: the next report removes it */ }
  }
}

/** What git says when the copy itself cannot be used: an object its branches need is gone, or a lock an interrupted
 *  fetch left. */
const BROKEN_COPY = /bad object|did not send all necessary objects|unable to read|missing (?:blob|tree|commit|object)|invalid sha1 pointer|\.lock': File exists/i;

/** Fetch every branch of `address` into the copy at `dir`, with the user's settings `user` (userSettings). `tips` are
 *  the commits of the user's branches. */
export async function fetchCopy(dir: string, origin: RepoOrigin, address: string, user: readonly GitConfigEntry[], tips: readonly string[], timeoutMs: number): Promise<HostGitResult> {
  const objects = origin.partial ? undefined : join(origin.common, "objects");
  const remote = (name: string, value: string): GitConfigEntry => ({ section: "remote", sub: "origin", name, value });
  // The address has the user's insteadOf applied already, and git applies it once.
  const settings = [...user.filter((e) => e.section !== "url" && e.section !== "core"), remote("url", address), remote("followRemoteHEAD", "never")];
  const ssh = user.findLast((e) => e.section === "core")?.value ?? "";
  const once = async (): Promise<HostGitResult> => {
    makeBare(dir, origin.sha256, settings);
    // A shallow clone's history ends at the commits its `shallow` file names; the copy reads the same objects.
    const shallow = (objects && await readRepoFile(join(origin.common, "shallow"))) || "";
    if (/^(?:[0-9a-f]{40,64}\r?\n)+$/.test(shallow)) writeAtomic(join(dir, "shallow"), shallow);
    else rmSync(join(dir, "shallow"), { force: true });
    const tipsFile = join(dir, "tips");
    writeAtomic(tipsFile, objects ? tips.map((t) => `${t}\n`).join("") : "");
    return await ownGit(dir, [
      // git asks an alternate for its branch tips by running a command there. This one prints the tips read already,
      // so git never starts in the user's repository.
      "-c", 'core.alternateRefsCommand=cat "$LUCID_REPORT_TIPS" #',
      // Always keep the received pack: unpacking could touch an object file the alternate already has.
      "-c", "fetch.unpackLimit=1", "-c", "transfer.unpackLimit=1", "-c", "fetch.writeCommitGraph=false",
      "fetch", "--quiet", "--prune", "--no-tags", "--no-write-fetch-head", "--no-auto-maintenance", "--no-recurse-submodules",
      "--end-of-options", "origin", "+refs/heads/*:refs/remotes/origin/*",
    ], { objects, network: { ssh }, timeoutMs, env: { LUCID_REPORT_TIPS: tipsFile.replaceAll("\\", "/") } });
  };
  privateFolder(reportCopiesDir());
  let packs = 0;
  try { packs = readdirSync(join(dir, "objects", "pack")).filter((f) => f.endsWith(".pack")).length; } catch { /* no copy yet */ }
  if (packs > MAX_PACKS) rmSync(dir, { recursive: true, force: true });
  try {
    const first = await once();
    // A "remote:" line is the server's text, not git's.
    if (first.ok || !BROKEN_COPY.test(first.err.replace(/^remote:.*$/gm, ""))) return first;
    rmSync(dir, { recursive: true, force: true });
    return await once();
  } finally { makeBare(dir, origin.sha256); } // the login and the settings do not stay
}
