// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/left_out.ts - the user's and the project's program code for omp that LUCID does not load (P-GATE.2,
// ADR-0853): extensions, hooks, custom tools, slash commands written as modules, omp plugins, and the language servers a
// project defines (session_config.yml). A LUCID session has
// LUCID's own extensions only (omp_start.ts), so this list is for the reader: a note when it changes, and the Skills
// view. Nothing here is imported or run, and nothing depends on the list being complete: the search reads plain files of
// a normal size only and ends after LIMIT_MS with what it has.

import { constants } from "node:fs";
import { mkdir, open, readdir, stat, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { ompFolders } from "../../desktop/start_folder.ts";

export type LeftOutKind = "extension" | "hook" | "tool" | "command" | "plugin" | "language server";
export interface LeftOut { kind: LeftOutKind; path: string }

const LIMIT_MS = 3000;
const MAX_BYTES = 1024 * 1024;
const MAX_NAMES = 500; // per folder

const record = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {});
const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x !== "") : []);

async function names(dir: string): Promise<string[]> {
  try { return (await readdir(dir)).filter((n) => !n.startsWith(".")).sort().slice(0, MAX_NAMES); } catch { return []; }
}
async function isDir(p: string): Promise<boolean> {
  try { return (await stat(p)).isDirectory(); } catch { return false; }
}
async function parsed(file: string, parse: (text: string) => unknown = JSON.parse): Promise<Record<string, unknown>> {
  try {
    await using f = await open(file, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0)); // a pipe opens at once and is not read
    const s = await f.stat();
    return s.isFile() && s.size <= MAX_BYTES ? record(parse(await f.readFile("utf8"))) : {};
  } catch { return {}; }
}
/** Folders in `dir` that hold one of `files`. */
async function foldersWith(dir: string, files: readonly string[]): Promise<string[]> {
  const out: string[] = [];
  for (const n of await names(dir)) if ((await names(join(dir, n))).some((f) => files.includes(f))) out.push(join(dir, n));
  return out;
}
async function modules(dir: string, ending: RegExp): Promise<string[]> {
  const out: string[] = [];
  for (const n of await names(dir)) if (ending.test(n) && !n.endsWith(".d.ts") && !(await isDir(join(dir, n)))) out.push(join(dir, n));
  return out;
}

async function tools(dir: string): Promise<LeftOut[]> {
  return [...await modules(dir, /\.(?:[cm]?js|ts)$/), ...await foldersWith(dir, ["index.ts"])].map((path) => ({ kind: "tool", path }));
}
/** Hooks and custom tools under `root`: an omp folder, or an installed marketplace plugin. */
async function hooksAndTools(root: string): Promise<LeftOut[]> {
  const hooks = [...await modules(join(root, "hooks", "pre"), /\.[tj]s$/), ...await modules(join(root, "hooks", "post"), /\.[tj]s$/)];
  return [...hooks.map((path) => ({ kind: "hook" as const, path })), ...await tools(join(root, "tools"))];
}

async function plugins(root: string, add: (items: LeftOut[]) => void): Promise<void> {
  const installed = record((await parsed(join(root, "omp-plugins.lock.json"))).plugins);
  for (const name of new Set([...Object.keys(record((await parsed(join(root, "package.json"))).dependencies)), ...Object.keys(installed)])) {
    const path = join(root, "node_modules", name);
    const manifest = await parsed(join(path, "package.json"));
    if ((manifest.omp || manifest.pi) && record(installed[name]).enabled !== false) add([{ kind: "plugin", path }]);
  }
  for (const entries of Object.values(record((await parsed(join(root, "installed_plugins.json"))).plugins))) {
    for (const e of Array.isArray(entries) ? entries : []) {
      const { installPath } = record(e);
      if (typeof installPath === "string" && isAbsolute(installPath)) add(await hooksAndTools(installPath));
    }
  }
}

/** What omp itself would load for a session in `workspace`, and a LUCID session does not. Names are for reading: a
 *  character that does not print is shown as "?". */
export async function findLeftOut(workspace: string, agentDir: string = ompFolders().agentDir, limitMs = LIMIT_MS): Promise<LeftOut[]> {
  const found = new Map<string, LeftOut>();
  const add = (items: LeftOut[]): void => {
    for (const x of items) { const path = x.path.replace(/[\p{Cc}\p{Cf}\u2028\u2029]/gu, "?"); found.set(path, { kind: x.kind, path }); }
  };
  const search = async (): Promise<void> => {
    for (const root of [agentDir, join(workspace, ".omp")]) {
      const ext = join(root, "extensions");
      add([...await modules(ext, /\.[tj]s$/), ...await foldersWith(ext, ["index.ts", "index.js", "package.json"])].map((path) => ({ kind: "extension", path })));
      for (const raw of strings((await parsed(join(root, "config.yml"), Bun.YAML.parse)).extensions)) {
        add([{ kind: "extension", path: raw.startsWith("~") ? join(homedir(), raw.slice(1)) : resolve(workspace, raw) }]);
      }
      add(await hooksAndTools(root));
      add((await foldersWith(join(root, "commands"), ["index.ts", "index.js", "index.mjs", "index.cjs"])).map((path) => ({ kind: "command", path })));
    }
    add((await names(workspace)).filter((n) => /^lsp\.(?:json|ya?ml)$/.test(n)).map((n) => ({ kind: "language server", path: join(workspace, n) })));
    add((await names(join(workspace, ".omp"))).filter((n) => /^lsp\.(?:json|ya?ml)$/.test(n)).map((n) => ({ kind: "language server", path: join(workspace, ".omp", n) })));
    for (const root of [homedir(), workspace]) add(await tools(join(root, ".claude", "tools")));
    await plugins(join(dirname(agentDir), "plugins"), add);
    await plugins(join(workspace, ".omp", "plugins"), add);
  };
  const { promise, resolve: late } = Promise.withResolvers<void>();
  const timer = setTimeout(late, limitMs);
  await Promise.race([search(), promise]);
  clearTimeout(timer);
  return [...found.values()];
}

/** PURE: the note for a set of files. */
export function leftOutNote(items: readonly LeftOut[]): string {
  const shown = items.slice(0, 3).map((x) => `${basename(x.path)} (${x.kind})`).join(", ");
  return `LUCID runs only its own program code in the agent, so it does not use ${items.length === 1 ? "this file" : `these ${items.length} files`} made for omp: ${shown}${items.length > 3 ? ` and ${items.length - 3} more` : ""}. In omp itself they work as before.`;
}

/** Remembers which sets of files the user was told about, in `<dir>/lucid-left-out.json`. */
export class LeftOutMemory {
  constructor(private readonly dir: string = process.env.LUCID_DATA_ROOT || join(homedir(), ".omp")) {}
  private get file(): string { return join(this.dir, "lucid-left-out.json"); }
  private key(items: readonly LeftOut[]): string { return Bun.hash(items.map((x) => x.path).sort().join("\n")).toString(36); }
  async isNew(items: readonly LeftOut[]): Promise<boolean> {
    return items.length > 0 && !strings((await parsed(this.file)).told).includes(this.key(items));
  }
  /** Best effort: when it cannot be written, the note shows again. */
  async told(items: readonly LeftOut[]): Promise<void> {
    const before = strings((await parsed(this.file)).told).filter((k) => k !== this.key(items));
    try {
      await mkdir(this.dir, { recursive: true });
      await writeFile(this.file, JSON.stringify({ told: [...before.slice(-199), this.key(items)] }));
    } catch { /* told again next time */ }
  }
}
