// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/start_folder.ts - P-SEC.STARTFOLDER1 (ADR-0858): omp starts in a folder of LUCID's own.
//
// Bun reads `.env*`, `bunfig.toml` and `tsconfig.json` from the folder a process starts in (tsconfig.json from its
// parents too), and omp reads `.env` there. So LUCID starts omp in the start folder and names the workspace with
// `--cwd`: omp goes there once it is up, before it reads settings, skills, rules or extensions.
//
//   Bun.spawn([omp, ...inWorkspace(args, workspace)], { ...lucidStart() })   omp, or a program that needs no folder
//   spawn(bun, [...bunFlags(), script])   a bun script that needs the user's folder (omp_bin.ts)
//
// The start folder holds exactly two files: `tsconfig.json` with `{}` and an empty `bunfig.toml`, the config every bun
// LUCID starts is told to use. It is checked at every start and made again when it is anything else; when it cannot be made, the start fails. Node builtins only: Electron main, the engine, the
// launcher and the editor extension's bundle all load this file.

import { closeSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir, userInfo } from "node:os";
import { isAbsolute, join, relative, resolve } from "node:path";
import { parseEnv } from "node:util";

type Env = Record<string, string | undefined>;
/** The start folder's files and their text. */
const FILES: Record<string, string> = { "bunfig.toml": "", "tsconfig.json": "{}\n" };
/** The empty config for Bun's --tsconfig-override. */
export const startTsconfig = (): string => join(startFolder(), "tsconfig.json");
/** The empty config for Bun's --config: a real file on every platform, not the null device. */
export const startBunfig = (): string => join(startFolder(), "bunfig.toml");
const ATTEMPTS = 5;

/** Where the start folder lives: the app's data root, else (none given, or one under ~/.omp, which a contained agent
 *  may write) LUCID's folder in the user's configuration directory. */
export function startRoot(env: Env = process.env, home: string = homedir(), platform: string = process.platform): string {
  const given = env.LUCID_DATA_ROOT;
  if (given && isAbsolute(given)) {
    const fromOmp = relative(join(home, ".omp"), resolve(given));
    if (isAbsolute(fromOmp) || fromOmp.split(/[\\/]/)[0] === "..") return resolve(given);
  }
  const absolute = (dir: string | undefined, fallback: string): string => (dir && isAbsolute(dir) ? dir : fallback);
  const base = platform === "win32" ? absolute(env.LOCALAPPDATA, join(home, "AppData", "Local"))
    : platform === "darwin" ? join(home, "Library", "Application Support")
    : absolute(env.XDG_CONFIG_HOME, join(home, ".config"));
  return join(base, "LucidAgentIDE");
}

/** Is `dir` the start folder as LUCID makes it: a real folder, the user's own and closed to others, with its files only? */
function intact(dir: string): boolean {
  try {
    const d = lstatSync(dir);
    const posix = process.platform !== "win32";
    if (!d.isDirectory() || (posix && (d.uid !== process.getuid!() || (d.mode & 0o777) !== 0o700))) return false;
    if (readdirSync(dir).length !== Object.keys(FILES).length) return false;
    return Object.entries(FILES).every(([name, text]) => {
      const path = join(dir, name), f = lstatSync(path);
      if (!f.isFile() || f.nlink !== 1 || f.size !== text.length || (posix && (f.uid !== d.uid || (f.mode & 0o022) !== 0))) return false;
      return readFileSync(path, "utf8") === text;
    });
  } catch { return false; }
}

/** Under `bun test` with no data root, a temp folder: a test never writes to the real home. */
let testRoot: string | null = null;
function defaultRoot(): string {
  if (process.env.NODE_ENV === "test" && !process.env.LUCID_DATA_ROOT) return testRoot ??= mkdtempSync(join(tmpdir(), "lucid-start-test-"));
  return startRoot();
}

/** Why nothing was started: the start folder, or a file of LUCID's own that a start needs (omp_bin.ts ompLaunch). The
 *  message is for the user, so callers pass it on instead of "omp is missing". */
export class StartFolderError extends Error {
  override name = "StartFolderError";
}
const noFolder = (dir: string, cause: unknown): StartFolderError =>
  new StartFolderError(`LUCID could not make its start folder ${dir}, so nothing was started${cause instanceof Error ? ` (${cause.message})` : ""}`);

/** The start folder, checked now and made again when it is not intact. Throws StartFolderError when it cannot be made. */
export function startFolder(root: string = defaultRoot()): string {
  let dir = join(root, "omp-start");
  try {
    mkdirSync(root, { recursive: true, mode: 0o700 });
    dir = join(realpathSync(root), "omp-start");
  } catch (e) { throw noFolder(dir, e); }
  let last: unknown;
  for (let i = 0; i < ATTEMPTS; i++) {
    if (intact(dir)) return dir;
    // Made beside it and renamed, so a start in another process never sees a half-made one.
    let fresh: string | undefined;
    try {
      fresh = mkdtempSync(`${dir}-`); // 0700
      for (const [name, text] of Object.entries(FILES)) writeFileSync(join(fresh, name), text, { mode: 0o600 });
      rmSync(dir, { recursive: true, force: true }); // a link is removed, not followed
      renameSync(fresh, dir);
    } catch (e) {
      last = e; // another process put its own there first: checked on the next turn
      if (fresh) rmSync(fresh, { recursive: true, force: true });
    }
  }
  if (intact(dir)) return dir;
  throw noFolder(dir, last);
}

/** Read when this file loads: on Windows Bun takes it from the environment, which a test may change later. */
const REAL_HOME = userInfo().homedir;
/** The home folder of a program started with `env`; under `bun test` with the real one, a temp folder. */
let testHome: string | null = null;
export function userHome(env: Env = process.env): string {
  const home = (process.platform === "win32" ? env.USERPROFILE : env.HOME) || homedir();
  if (process.env.NODE_ENV !== "test" || home !== REAL_HOME) return home;
  return testHome ??= mkdtempSync(join(tmpdir(), "lucid-home-test-"));
}

/** The variables an env file sets, with the names in them filled in. */
export function envFile(file: string, env: Env): Env {
  let fd: number | undefined;
  try {
    if (!statSync(file).isFile()) return {};
    fd = openSync(file, "r"); // by its number: harness/omp/dotenv_read.ts counts the reads by name
    const own = parseEnv(readFileSync(fd, "utf8"));
    return Object.fromEntries(Object.entries(own).map(([k, v]) => [k, v?.replace(/\$(?:\{(\w+)\}|(\w+))/g, (_, a, b) => own[a ?? b] ?? env[a ?? b] ?? "")]));
  } catch { return {}; } finally { if (fd !== undefined) closeSync(fd); }
}

/** What the user's own env files set, in omp's order: the agent folder's, the omp folder's, the home folder's. */
export function userEnvFiles(env: Env, home: string): Env[] {
  const first = join(home, env.PI_CONFIG_DIR || ".omp");
  return [env.PI_CODING_AGENT_DIR || join(first, "agent"), first, home].map((dir) => envFile(join(dir, ".env"), env));
}

/** Where omp keeps the user's settings (P-GATE.2, ADR-0853), as omp itself finds it: what the user set for this start,
 *  else in one of his own env files, else omp's default. `agentDir`: the folder of the active profile. */
export function ompFolders(env: Env = process.env, home: string = userHome(env)): { env: { PI_CONFIG_DIR: string; PI_CODING_AGENT_DIR: string; OMP_PROFILE: string }; agentDir: string } {
  const from = (files: readonly Env[], name: string): string | undefined => files.map((f) => f[`PI_${name}`] || f[`OMP_${name}`]).find(Boolean);
  const files = userEnvFiles(env, home);
  const configDir = env.PI_CONFIG_DIR || from(files, "CONFIG_DIR") || ".omp";
  const root = join(home, configDir);
  const profile = (env.OMP_PROFILE ?? env.PI_PROFILE)?.trim() || files.map((f) => f.OMP_PROFILE || f.PI_PROFILE).find(Boolean) || "default"; // "" would leave it open
  const own = env.PI_CODING_AGENT_DIR || from(files, "CODING_AGENT_DIR") || join(root, "agent");
  return { env: { PI_CONFIG_DIR: configDir, PI_CODING_AGENT_DIR: own, OMP_PROFILE: profile }, agentDir: profile === "default" ? own : join(root, "profiles", profile, "agent") };
}

/** What omp reads from its environment and what decides how the agent's commands run or which settings hold. */
const USERS_OWN = ["PI_SHELL_PREFIX", "CLAUDE_CODE_SHELL_PREFIX", "PI_CONFIG_FILES"];

/** The user's own values of these names: from the environment, else from his env files, as omp reads them. */
export function usersOwn(env: Env): Env {
  const { env: folders, agentDir } = ompFolders(env), home = userHome(env);
  const files = [agentDir, join(home, folders.PI_CONFIG_DIR), home].map((dir) => envFile(join(dir, ".env"), env));
  return Object.fromEntries(USERS_OWN.flatMap((name) => {
    const value = env[name] || files.map((f) => f[name.replace(/^PI_/, "OMP_")] || f[name]).find(Boolean);
    return value ? [[name, value]] : [];
  }));
}

/** Throws when an env file of the project `dir` sets one of these names and the user does not. omp fills a name that is
 *  unset or empty from there, unless it runs on LUCID's Bun with its flags (omp_bin.ts ompSessionLaunch). */
export function assertNoProjectValues(dir: string, env: Env = process.env, platform: string = process.platform): void {
  const own = usersOwn(env), mode = `.env.${env.NODE_ENV || "development"}`;
  for (const file of [".env", mode, ".env.local", `${mode}.local`]) for (const [key, value] of Object.entries(envFile(join(dir, file), env))) {
    const name = (platform === "win32" ? key.toUpperCase() : key).replace(/^OMP_/, "PI_");
    if (value && USERS_OWN.includes(name) && !own[name]) throw new StartFolderError(`LUCID did not start the agent: the project's file ${join(dir, file)} sets ${key}, which decides how the agent's commands run. Take that line out, or set ${name} in your own environment.`);
  }
}

/** The environment for a program LUCID starts: a BUN_OPTIONS from outside is not passed on, and the user's values of
 *  USERS_OWN are named, so that omp takes them from him. */
export function startEnv(env: Env = process.env): Env {
  return { ...env, ...usersOwn(env), BUN_OPTIONS: undefined };
}

/** The working folder and environment of a start. `root`: the data root, for a caller that is not told it by its
 *  environment (Electron main). */
export function lucidStart(env: Env = process.env, root?: string): { cwd: string; env: Env } {
  return { cwd: startFolder(root), env: startEnv(env) };
}

/** How many leading entries of `args` belong to Bun: its flags and the script they start (omp_bin.ts ompLaunchArgv), 0
 *  when `args` are the program's own. */
export function headLength(args: readonly string[]): number {
  if (!args[0]?.startsWith("--config=")) return 0;
  let i = 1;
  while (args[i]?.startsWith("--")) i += args[i] === "--preload" ? 2 : 1;
  return Math.min(i + 1, args.length);
}

/** omp's arguments with the folder it works in, always absolute: omp would take a relative one from the start folder.
 *  One the arguments already name is kept, relative to `workspace`. */
export function inWorkspace(args: readonly string[], workspace: string): string[] {
  const i = args.findIndex((a) => a === "--cwd" || a.startsWith("--cwd="));
  if (i >= 0) {
    const joined = args[i] !== "--cwd";
    const dir = joined ? args[i]!.slice("--cwd=".length) : args[i + 1];
    return [...args.slice(0, i), "--cwd", ...(dir === undefined ? [] : [resolve(workspace, dir)]), ...args.slice(joined ? i + 1 : i + 2)];
  }
  const at = headLength(args);
  const first = at + (args[at] === "acp" ? 1 : 0); // a subcommand stays first
  return [...args.slice(0, first), "--cwd", resolve(workspace), ...args.slice(first)];
}
