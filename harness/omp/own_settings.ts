// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/own_settings.ts - whether a call changes the files that decide what the agent may do: LUCID's own settings
// and those of omp. The sandbox leaves the home folder open, so a person is asked, whatever else is allowed. A path is
// compared where it leads, links followed. A command is read as text; one that hides the name of the file is not found
// here and is rated as any other. Rust: native/crates/lucid-session/src/agent_turn/own_settings.rs, with the same cases
// (own_settings_cases.json).

import { readlinkSync, statSync } from "node:fs";
import { dirname, join, parse, resolve, sep } from "node:path";
import { ompFolders, userHome } from "../../desktop/start_folder.ts";

type Env = Record<string, string | undefined>;

/** For the person and for the agent. */
export const CHANGES_SETTINGS = "it changes the settings of LUCID or of the agent";
/** LUCID's own: anywhere but in the project. */
const LUCIDS = /^lucid-(?:exec|egress|whitelist|gui)\.json$/;
/** In a folder `.omp`, or in an agent folder below one. */
const OTHERS = /^(?:lucid-.*\.json|gui\.json|settings\.json|config\.ya?ml)$/;
/** Only in the user's own folders of omp: its MCP servers, its models, its environment. */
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
    try { link = readlinkSync(next); } catch { /* no link, or not there */ }
    if (link === null || ++hops > 40) { done = next; continue; }
    const target = resolve(done, link);
    done = parse(target).root;
    rest = [...target.slice(done.length).split(sep).filter(Boolean), ...rest];
  }
  return done;
}
/** A place as written and where it leads, ready to compare. */
const both = (path: string): string[] => [...new Set([slashed(path), slashed(real(path))])];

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
  return {
    home,
    folder: both(resolve(folder)),
    users: [...new Set([join(home, ".omp"), join(home, omp.env.PI_CONFIG_DIR), omp.agentDir].flatMap((p) => both(resolve(p))))],
    files: [gui, policy].flatMap((p) => (p ? both(resolve(p)) : [])),
    settings: gui ? both(dirname(resolve(gui))) : [],
  };
}
function isOwn(path: string, own: Places): boolean {
  const slash = path.lastIndexOf("/"), name = path.slice(slash + 1), dir = path.slice(0, Math.max(slash, 0));
  if (own.files.includes(path)) return true;
  if (OTHERS.test(name) && /(?:^|\/)\.omp(?:\/(?:.*\/)?agent)?$/.test(dir)) return true;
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
  const plain = written.trim().replace(/^\[(.*?)(?:#[0-9A-Za-z]*)?\]$/, "$1").replace(/^@/, "").replace(/^file:\/\//, "");
  if (plain === "") return false;
  const parts = plain.replaceAll("\\", "/").split("/");
  const wild = many ? parts.findIndex((p) => /[*?[{]/.test(p)) : -1;
  const start = wild < 0 ? plain : parts.slice(0, wild).join("/") || (plain.startsWith("/") ? "/" : ".");
  const full = start === "~" || start.startsWith("~/") ? join(own.home, start.slice(2)) : resolve(folder, start);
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

/** Whether a word of a command leads into the user's own folder: a path as written, read from the session's folder
 *  and from every folder the command `cd`s to. A project below the user's folder (a clone) is not the user's. */
function wordsLeadThere(text: string, folder: string, own: Places): boolean {
  const here = resolve(folder);
  // Split as a shell would, near enough: a path holds no quote and no operator.
  const spelled = text.replaceAll(/\$\{?PWD\b\}?/g, here).replaceAll(/\$\{?HOME\b\}?/gi, own.home);
  const commands = spelled.split(/[;&|()\r\n]+/).map((c) => c.split(/[\s<>"'`=,]+/).filter(Boolean));
  const full = (base: string, word: string): string => (word === "~" || word.startsWith("~/") ? join(own.home, word.slice(2)) : resolve(base, word));
  const bases = new Set([here]);
  let at = here;
  for (const words of commands) words.forEach((word, i) => {
    if (!/^(?:cd|pushd|-C)$/.test(word)) return;
    const to = words.slice(i + 1).find((w) => !w.startsWith("-"));
    if (to === undefined && word !== "cd") return;
    at = to === undefined ? own.home : full(at, to); // `cd` alone goes home
    bases.add(at);
  });
  const home = slashed(own.home).replace(/\/+$/, "");
  const projects = own.folder.filter((f) => f.replace(/\/+$/, "") !== home && !own.users.includes(f));
  // Every word, each once: a path may stand after any number of others.
  return [...new Set(commands.flat())].some((word) => !word.startsWith("-") && [...bases].some((base) => both(full(base, word)).some((path) =>
    own.users.some((u) => inside(path, u)) && !projects.some((f) => inside(path, f)))));
}

/** Whether a call is a person's to decide as a change of the settings: the places it changes, or a command that names
 *  one. A command that only may (a commit message, a file of the project) is not held while full auto is on. `exec` is
 *  what the command rating made of the call. */
export function settingsCall(tool: string, exec: { cls: { risk: string }; shown: string } | null, input: unknown, folder: string, fullAuto: boolean): boolean {
  if (changesSettings(tool, input, folder)) return true;
  if (!exec || exec.cls.risk === "safe") return false;
  const named = namesSettings(exec.shown, folder);
  return named === "points" || (named === "doubt" && !fullAuto);
}

/** A command or a piece of code that names one of them: `points` when it reaches into the user's own folder, `doubt`
 *  when only the name says so, as in a commit message or a file of the project. Null when it names none. */
export function namesSettings(text: string, folder: string, env: Env = process.env): "points" | "doubt" | null {
  const own = places(folder, env);
  // `HOME` may end in a separator.
  const home = slashed(own.home).replace(/\/+$/, ""), flat = slashed(text).replaceAll("~/", `${home}/`).replaceAll("$home/", `${home}/`).replaceAll("${home}/", `${home}/`);
  const policy = env.LUCID_MANAGED_CONFIG?.trim();
  if (policy && flat.includes(slashed(policy))) return "points";
  const one = /lucid-|gui\.json|settings\.json|config\.ya?ml|mcp\.json|models\.ya?ml|\.env\b/i.test(text);
  // By the folder's own name too: omp's folder need not be called `.omp`.
  if (one && (own.users.some((u) => flat.includes(`${u}/`)) || wordsLeadThere(text, folder, own))) return "points";
  const pattern = /\.omp[^\s"']*[*?{]/i.test(text);
  if (!/lucid-(?:exec|egress|whitelist|gui)\.json/i.test(text) && !pattern && !(one && /\.omp/i.test(text))) return null;
  if (own.users.some((u) => flat.includes(`${u}/`))) return "points";
  const fromHome = /(?:^|[\s"'=:(])~(?=$|[\s"';&|/])|\bHOME\b|\bdirname\b|USERPROFILE|homedir|expanduser|Path\.home|Dir\.home/.test(text)
    || own.folder.some((f) => f.replace(/\/+$/, "") === home || own.users.includes(f));
  return fromHome && /\.omp/i.test(text) ? "points" : "doubt";
}
