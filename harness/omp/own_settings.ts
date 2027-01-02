// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/own_settings.ts - whether a call changes the files that decide what the agent may do: LUCID's own settings
// and those of omp. The sandbox leaves the home folder open, so a person is asked, whatever else is allowed. A path is
// compared where it leads, links followed. A command is read as text; one that hides the name of the file is not found
// here and is rated as any other. Rust: native/crates/lucid-session/src/agent_turn/own_settings.rs, with the same cases
// (own_settings_cases.json).

import { type Dirent, readdirSync, readlinkSync, realpathSync, statSync } from "node:fs";
import { delimiter, dirname, isAbsolute, join, parse, posix, resolve, sep } from "node:path";
import { ompFolders, userHome } from "../../desktop/start_folder.ts";

type Env = Record<string, string | undefined>;

/** For the person and for the agent. */
export const CHANGES_SETTINGS = "it changes the settings of LUCID or of the agent";
/** LUCID's own: anywhere but in the project. */
const LUCIDS = /^lucid-(?:exec|egress|whitelist|gui)\.json$/;
/** In a folder `.omp`, or in an agent folder below one. */
const OTHERS = /^(?:lucid-.*\.json|gui\.json|settings\.json|config\.ya?ml)$/;
/** Only in the user's own folders of omp, not in a project's: its MCP servers, its models, its environment. */
const USERS = /^(?:mcp\.json|models\.ya?ml|\.env)$/;
/** The arguments that name what a tool changes. */
const PLACES = ["path", "paths", "rename", "file_path", "destination", "file", "new_name", "target_file", "uri", "filename", "source", "to"] as const;
/** The file a line of patch text names. */
const PATCH_FILE = /^[^\w\n]{0,16}(?:(?:Add|Update|Delete) File:|Move to:|open )(.*)$|^\s{0,16}[[\u00b6](.*)$/gim;
const DOT_OMP = /(?:^|\/)\.omp(?:\/|$)/;
/** What the tool `lsp` does without changing a file. */
const LSP_READS = /^(?:diagnostics|definition|type_definition|implementation|references|hover|symbols|status|capabilities)$/;

const slashed = (path: string): string => path.replaceAll("\\", "/").replace(/\/(?:\.?\/)+/g, "/").toLowerCase();
const inside = (path: string, folder: string): boolean => path === folder || path.startsWith(`${folder}/`);

/** The file a path leads to, links followed, also to one that is not there yet. */
function real(path: string): string {
  let done = parse(path).root, rest = path.slice(done.length).split(sep).filter(Boolean), hops = 0;
  while (rest.length) {
    const next = join(done, rest.shift()!);
    let link: string | null = null;
    try { link = readlinkSync(next); } catch (e) {
      const why = (e as NodeJS.ErrnoException).code;
      if (why === "ENOENT" || why === "ENOTDIR") return join(next, ...rest); // nothing below what is not there is a link
    }
    if (link === null || ++hops > 40) { done = next; continue; }
    const target = resolve(done, link);
    done = parse(target).root;
    rest = [...target.slice(done.length).split(sep).filter(Boolean), ...rest];
  }
  return done;
}
const WINDOWS = process.platform === "win32";
/** What Windows opens by `path`: it drops dots and spaces at the end of a name, and `a.yml::$DATA` is `a.yml`. */
const opened = (path: string): string => (WINDOWS ? path.slice(0, 2) + path.slice(2).replace(/:[^\\/]*/g, "").replace(/[. ]+(?=[\\/]|$)/g, "") : path);
/** `path` with the long names for short ones (`CONFIG~1.YML`), as far as it is there. */
function long(path: string): string {
  if (!WINDOWS || !/~\d/.test(path)) return path;
  for (let at = path; ; at = dirname(at)) {
    try { return join(realpathSync.native(at), path.slice(at.length)); } catch { if (dirname(at) === at) return path; }
  }
}
/** A place as written and where it leads, ready to compare. */
const both = (path: string): string[] => [...new Set([slashed(opened(path)), slashed(long(real(opened(path))))])];

/** `written` as omp reads the path of a tool (its `expandPath` and `normalizeWindowsDriveAliasPath`), but for a `~` at
 *  the start, which `fromHome` reads. */
function asOmpReads(written: string): string {
  let path = written.trim().replace(/^\[(.*?)(?:#[0-9A-Za-z]*)?\]$/, "$1").replace(/^:(?=[/\\~]|\.\.?[/\\]|[A-Za-z]:)/, "").replace(/^@/, "");
  if (/^file:\/\//i.test(path)) {
    path = path.slice("file://".length);
    try { path = decodeURIComponent(path); } catch { /* as it is written */ }
    if (!path.startsWith("/")) path = `//${path}`; // another computer's
  }
  if (!WINDOWS) return path;
  path = path.replace(/^[\\/](?:[\\/][?.]|\?\?)[\\/](?:(UNC)[\\/])?/i, (_, unc?: string) => (unc ? "\\\\" : ""));
  return path.replace(/^\/(?:mnt\/)?([a-z])(?=\/|$)/i, "$1:/").replace(/^\/(?=[a-z]:[\\/])/i, "");
}
/** `path` from `base`. To omp `~name` is `name` in the home folder. */
const fromHome = (base: string, path: string, home: string): string => (path.startsWith("~") ? join(home, path.slice(1)) : resolve(base, path));

interface Places {
  home: string;
  /** The session's folder. */
  folder: string[];
  /** The user's folders of omp and LUCID. */
  users: string[];
  /** Single files that count wherever they are. */
  files: string[];
  /** The folder of LUCID's settings file, when it has one of its own. */
  settings: string[];
}
function places(folder: string, env: Env): Places {
  const home = userHome(env), omp = ompFolders(env);
  const gui = env.LUCID_GUI_SETTINGS_FILE?.trim(), policy = env.LUCID_MANAGED_CONFIG?.trim();
  // omp puts these over its own settings (bash_rules.ts theirFiles).
  const more = (env.PI_CONFIG_FILES ?? "").split(delimiter).filter(Boolean).map((p) => fromHome(folder, p, home));
  return {
    home,
    folder: both(resolve(folder)),
    users: [...new Set([join(home, ".omp"), join(home, omp.env.PI_CONFIG_DIR), omp.agentDir].flatMap((p) => both(resolve(p))))],
    files: [gui, policy, ...more].flatMap((p) => (p ? both(resolve(p)) : [])),
    settings: gui ? both(dirname(resolve(gui))) : [],
  };
}
function isOwn(path: string, own: Places): boolean {
  const slash = path.lastIndexOf("/"), name = path.slice(slash + 1), dir = path.slice(0, Math.max(slash, 0));
  if (own.files.includes(path)) return true;
  // Another name of the user's folder too, as a share of this computer.
  if ((OTHERS.test(name) || (USERS.test(name) && !own.folder.some((f) => inside(path, f)))) && /(?:^|\/)\.omp(?:\/(?:.*\/)?agent)?$/.test(dir)) return true;
  if ((OTHERS.test(name) || USERS.test(name)) && own.users.some((u) => dir === u || (inside(dir, u) && dir.endsWith("/agent")))) return true;
  return LUCIDS.test(name) && (own.settings.includes(dir) || !own.folder.some((f) => inside(path, f)));
}

/** Whether a folder, or what a pattern can match below `at`, holds or lies in the user's settings. */
function reaches(at: string, own: Places): boolean {
  if ([...own.users, ...own.files].some((u) => inside(u, at))) return true;
  // A project below the user's folder (a clone) is a project: only what is below it counts.
  const project = own.folder.find((f) => inside(at, f));
  return project === undefined ? DOT_OMP.test(at) || own.users.some((u) => inside(at, u)) : DOT_OMP.test(at.slice(project.length + 1));
}

/** Whether one argument of a tool that changes files leads to one of them. */
function leadsThere(written: string, many: boolean, folder: string, own: Places, moved = false): boolean {
  const plain = asOmpReads(written);
  if (plain === "") return false;
  const parts = plain.replaceAll("\\", "/").split("/");
  const wild = many ? parts.findIndex((p) => /[*?[{]/.test(p)) : -1;
  const start = wild < 0 ? plain : parts.slice(0, wild).join("/") || (plain.startsWith("/") ? "/" : ".");
  const full = fromHome(folder, start, own.home);
  const led = both(full);
  if (wild < 0 && led.some((p) => isOwn(p, own))) return true;
  // The plain spelling too, for a scheme that names a file of another machine.
  if (/^[a-z][a-z0-9+.-]+:\/\//i.test(plain) && DOT_OMP.test(slashed(plain)) && OTHERS.test(slashed(plain).split("/").pop()!)) return true;
  if (!many) return false;
  if (wild < 0 && !moved) {
    try { if (!statSync(full).isDirectory()) return false; } catch { return false; }
  }
  return led.some((p) => reaches(p, own));
}

const texts = (v: unknown): string[] => (Array.isArray(v) ? v.flatMap(texts) : typeof v === "string" ? [v] : []);

/** Whether a tool that changes files gets to one of them with these arguments. It works in `folder`. */
export function changesSettings(tool: string, input: unknown, folder: string, env: Env = process.env): boolean {
  const args = (input && typeof input === "object" ? input : {}) as Record<string, unknown>;
  // Only of `lsp` does an argument say what a call does: omp hands on arguments a tool does not know and runs it, so on
  // any other tool an `action` says nothing. A reading action of `lsp` leaves its `file` as it is; every other place
  // of the call counts as always.
  const action = tool === "lsp" && typeof args.action === "string" ? args.action : "";
  const reads = LSP_READS.test(action) || (action === "code_actions" && args.apply !== true);
  // A folder that is renamed takes what is in it along, and brings it where it goes.
  const moved = action === "rename_file";
  const named = PLACES.filter((k) => !(reads && k === "file")).flatMap((k) => texts(args[k]).map((text) => ({ text, many: k === "paths" })));
  if (moved) {
    const from = typeof args.file === "string" ? args.file.trim() : "";
    let folderMoved = false;
    try { folderMoved = from !== "" && statSync(resolve(folder, from)).isDirectory(); } catch { /* not there */ }
    if (folderMoved) for (const end of named) end.many = true;
  }
  for (const patch of [args.input, args._input].flatMap(texts)) {
    for (const m of patch.matchAll(PATCH_FILE)) named.push({ text: (m[1] ?? m[2]!).split("#")[0]!.trim().replace(/\]+\s*$/, ""), many: false });
  }
  if (!named.length) return false;
  const own = places(folder, env);
  return named.some(({ text, many }) => leadsThere(text, many, folder, own, moved && many));
}

/** The session's folder, unless it is the home folder or the user's own of omp: a clone below `~/.omp` is a project. */
const projectsOf = (own: Places): string[] => {
  const home = slashed(own.home).replace(/\/+$/, "");
  return own.folder.filter((f) => f.replace(/\/+$/, "") !== home && !own.users.includes(f));
};

/** `flat` without the project's own path in each word, so that a clone below `~/.omp` does not look like the user's
 *  settings. A word that may climb out of the project stays. */
function besideProject(flat: string, projects: string[]): string {
  return flat.split(/([\s"'`;&|()<>,=]+)/).map((word) => {
    if (word.includes("..")) return word;
    for (const p of projects) {
      if (word === p) return "";
      word = word.replaceAll(`${p}/`, "");
    }
    return word;
  }).join("");
}

/** How far one command is followed: the names of folders looked up on the disk, and the longest path the system takes.
 *  Beyond either, the command counts as one that points there: the engine answers nobody while it looks, and a limit
 *  must never mean "nothing found". */
const MAX_WALK = 50_000, MAX_PATH = 4096;

/** Whether a word of a command leads into the user's own folder: a path as written, read from the session's folder
 *  and from every folder the command `cd`s to. A project below the user's folder (a clone) is not the user's. */
function wordsLeadThere(text: string, folder: string, own: Places): boolean {
  const here = resolve(folder);
  const projects = projectsOf(own);
  let left = MAX_WALK;
  const looked = new Map<string, { places: string[]; theirs: boolean }>();
  /** A path as written and where it leads, each path looked up once; `theirs` also beyond the limit. */
  const look = (path: string): { places: string[]; theirs: boolean } => {
    let found = looked.get(path);
    if (found) return found;
    if (path.length > MAX_PATH || (left -= path.split(sep).length) < 0) return { places: [], theirs: true };
    const places = both(path);
    found = { places, theirs: places.some((p) => own.users.some((u) => inside(p, u)) && !projects.some((f) => inside(p, f))) };
    looked.set(path, found);
    return found;
  };
  // Split as a shell would, near enough: a path holds no quote and no operator.
  const spelled = text.replaceAll(/\$\{?PWD\b\}?/g, here).replaceAll(/\$\{?HOME\b\}?/gi, own.home);
  const commands = spelled.split(/[;&|()\r\n]+/).map((c) => c.split(/[\s<>"'`=,]+/).filter(Boolean));
  const full = (base: string, word: string): string => fromHome(base, asOmpReads(word), own.home);

  // The folders the command stands in, each once.
  const folders = new Set([here]);
  if (look(here).theirs) return true;
  let at = here;
  for (const words of commands) {
    let flags = 0; // where the next word that is no flag is looked for: never twice over the same words
    for (const [i, word] of words.entries()) {
      if (word !== "cd" && word !== "pushd" && word !== "-C") continue;
      for (flags = Math.max(flags, i + 1); words[flags]?.startsWith("-"); flags++);
      const to = words[flags];
      if (to === undefined && word !== "cd") continue;
      at = to === undefined ? own.home : full(at, to); // `cd` alone goes home
      if (look(at).theirs) return true;
      folders.add(at);
    }
  }

  // Every word, each once: a path may stand after any number of others.
  const names = new Set<string>(), paths: string[] = [];
  for (const word of new Set(commands.flat())) {
    if (word.startsWith("-")) continue;
    if (word.startsWith("~") || isAbsolute(word)) { if (look(full(here, word)).theirs) return true; }
    else if (word === "." || word === ".." || /[\\/]/.test(word)) paths.push(word);
    else names.add(word.toLowerCase());
  }
  // A plain name leads there only when it is the user's folder itself, or a link: no name against every folder.
  const stood = new Set([...folders].flatMap((f) => look(f).places));
  if (own.users.some((u) => stood.has(posix.dirname(u)) && names.has(posix.basename(u)))) return true;
  for (const base of folders) {
    let entries: Dirent[];
    try { entries = readdirSync(base, { withFileTypes: true }); } catch (e) {
      const why = (e as NodeJS.ErrnoException).code;
      if (why === "ENOENT" || why === "ENOTDIR") continue; // not there
      return true; // there, and its links cannot be read
    }
    if ((left -= 1 + (entries.length >> 4)) < 0) return true;
    for (const e of entries) if (e.isSymbolicLink() && names.has(e.name.toLowerCase()) && look(join(base, e.name)).theirs) return true;
  }
  return paths.some((word) => [...folders].some((base) => look(resolve(base, word)).theirs));
}

/** The text of a command with the folder its call names: `cwd` is a `cd` before it. */
export function inItsFolder(input: unknown, text: string): string {
  const cwd = (input as { cwd?: unknown } | null | undefined)?.cwd;
  return typeof cwd === "string" && cwd.trim() ? `cd "${cwd.trim()}/"\n${text}` : text;
}

/** Whether a call is a person's to decide as a change of the settings: the places it changes, or a command that names
 *  one. A command that only may (a commit message, a file of the project) is not held while full auto is on. `exec` is
 *  what the command rating made of the call. */
export function settingsCall(tool: string, exec: { cls: { risk: string }; shown: string } | null, input: unknown, folder: string, fullAuto: boolean): boolean {
  if (changesSettings(tool, input, folder)) return true;
  if (!exec || exec.cls.risk === "safe") return false;
  const named = namesSettings(inItsFolder(input, exec.shown), folder);
  return named === "points" || (named === "doubt" && !fullAuto);
}

/** A command or a piece of code that names one of them: `points` when it reaches into the user's own folder, `doubt`
 *  when only the name says so, as in a commit message or a file of the project. Null when it names none. */
export function namesSettings(text: string, folder: string, env: Env = process.env): "points" | "doubt" | null {
  const own = places(folder, env);
  // `HOME` may end in a separator.
  const home = slashed(own.home).replace(/\/+$/, ""), flat = slashed(text).replaceAll("~/", `${home}/`).replaceAll("$home/", `${home}/`).replaceAll("${home}/", `${home}/`);
  const policy = env.LUCID_MANAGED_CONFIG?.trim();
  if ((policy && flat.includes(slashed(policy))) || own.files.some((f) => flat.includes(f))) return "points";
  const beside = besideProject(flat, projectsOf(own));
  const one = /lucid-|gui\.json|settings\.json|config\.ya?ml|mcp\.json|models\.ya?ml|\.env\b/i.test(text);
  // By the folder's own name too: omp's folder need not be called `.omp`.
  if (one && (own.users.some((u) => beside.includes(`${u}/`)) || wordsLeadThere(text, folder, own))) return "points";
  // Word by word: one expression over the whole text would take the square of its length.
  const pattern = beside.split(/[\s"']+/).some((word) => { const at = word.indexOf(".omp"); return at >= 0 && /[*?{]/.test(word.slice(at)); });
  const dotOmp = beside.includes(".omp");
  if (!/lucid-(?:exec|egress|whitelist|gui)\.json/i.test(text) && !pattern && !(one && dotOmp)) return null;
  if (own.users.some((u) => beside.includes(`${u}/`))) return "points";
  const reachesHome = /(?:^|[\s"'=:(])~(?=$|[\s"';&|/])|\bHOME\b|\bdirname\b|USERPROFILE|homedir|expanduser|Path\.home|Dir\.home/.test(text)
    || own.folder.some((f) => f.replace(/\/+$/, "") === home || own.users.includes(f));
  return reachesHome && dotOmp ? "points" : "doubt";
}
