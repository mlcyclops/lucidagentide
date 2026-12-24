// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/session_guard_extension.ts - the last extension of every LUCID session (P-GATE.2, ADR-0853).
//
// 1. A session needs every extension that protects it. omp is started with LUCID's own extension files as its complete
//    list (`--trusted-extension`, harness/launcher/omp_start.ts) and ends the session when one does not load, but its
//    message does not say which. This one does: it runs after the others and names each file that did not register, and
//    each file that is not one of LUCID's. For each main session it reports the parts that registered, on stderr. The
//    engine and the launcher send no prompt before that report has every part (desktop/session_start.ts).
// 2. A sub-agent registers the same extensions again, and omp goes on when one of them fails there. Then this one denies
//    every tool call of that sub-agent.
// 3. An extension that never finishes loading ends omp after WAIT_MS, with the names of the ones that are missing.
// 4. Slash commands written as program code (`commands/<name>/index.ts` in the project's `.omp` folder or the user's omp
//    folder) are not used in LUCID. omp has no setting for it and looks for them each time it opens a session for a
//    sub-agent, so that one listing answers with plain files only: no folder and no link, whatever its name and
//    whenever it appears, and so nothing to import. Text commands are plain files, or linked ones that omp finds
//    another way, and stay. desktop/extension_loading.test.ts holds this on every omp version LUCID starts.

import * as fs from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { extensionPaths, forgetRecent, GUARD, loadedMarks, PARTS, partsGiven, recentMarks, START_ENV, STARTED } from "./loaded_marks.ts";
import { protectionRefusal } from "./protection_refusal.ts";
import { writeStderrNotice } from "./stderr_notice.ts";

const INSTALLED = Symbol.for("lucid.commandFoldersLeftOut");
/** Every file LUCID passes to omp as `--trusted-extension` (omp_start.ts; a test compares the two). */
export const LUCID_TRUSTED: readonly string[] = [...PARTS, GUARD];
/** How long omp may wait for the next extension. The app gives up on a session after 30 s and quotes omp's last line. */
const WAIT_MS = 25_000;

/** PURE: is `dir` a folder omp looks in for command modules: `<project>/.omp/commands`, or `commands` in omp's agent
 *  folder, which a profile or an environment variable can place elsewhere? omp builds both paths itself. */
export function isCommandsFolder(dir: string, agentDir: string): boolean {
  const owner = dirname(resolve(dir));
  return basename(dir) === "commands" && (basename(owner) === ".omp" || owner === resolve(agentDir));
}

/** Leave the folders and links out of omp's listing of its command folders. Once per process. */
export function leaveOutCommandModules(agentDir: string): void {
  const g = globalThis as { [INSTALLED]?: Set<string> };
  if (g[INSTALLED]) { g[INSTALLED].add(agentDir); return; }
  const agentDirs = (g[INSTALLED] = new Set([agentDir]));
  const list = fs.promises.readdir as (...args: unknown[]) => Promise<unknown[]>;
  Object.assign(fs.promises, {
    readdir: async (...args: unknown[]): Promise<unknown[]> => {
      const entries = await list.apply(fs.promises, args);
      const dir = args[0];
      if (typeof dir !== "string" || ![...agentDirs].some((a) => isCommandsFolder(dir, a))) return entries;
      return entries.filter((e) => !(e instanceof fs.Dirent) || e.isFile());
    },
  });
}

/** PURE: the names of omp's extensions, in the order omp registers them. */
const trustedNames = (argv: readonly string[]): string[] => extensionPaths(argv).map((p) => basename(p).replace(/\.ts$/, ""));

/** PURE: the files among omp's extensions that are not LUCID's: another folder than `own`, or a name LUCID does not pass. */
export function foreignPaths(argv: readonly string[], own: string): string[] {
  return extensionPaths(argv).filter((p) => dirname(resolve(p)) !== resolve(own) || !LUCID_TRUSTED.includes(basename(p).replace(/\.ts$/, "")));
}

interface Pi {
  events?: object;
  on?(event: "tool_call", handler: () => { block: true; reason: string } | undefined): void;
  on?(event: "session_start", handler: (event: unknown, ctx: { sessionManager: { getSessionId(): string } }) => void): void;
  pi?: { getAgentDir?: () => string };
}

// The engine's value for this omp process. It is taken out of the environment as this file is read, so no program omp
// starts for a session inherits it. Empty, not deleted: Bun keeps a deleted variable in the environment omp's shell
// starts from. omp evaluates this file again for each main session, so what writes the line stays on globalThis.
const REPORT = Symbol.for("lucid.reportStarted");
const g = globalThis as { [REPORT]?: (session: string, parts: string[]) => void };
const start = process.env[START_ENV];
if (start !== undefined) process.env[START_ENV] = "";
g[REPORT] ??= start ? (session, parts) => writeStderrNotice(`\n${STARTED}${JSON.stringify({ start, session, parts })}\n`) : () => {};

// omp evaluates this file once for a main session and calls the function below again for each of its sub-agents.
let mainSessionLoaded = false;
let waiting: ReturnType<typeof setInterval> | undefined;
if (extensionPaths(process.argv).length > 0) {
  const since = Date.now();
  waiting = setInterval(() => {
    const recent = recentMarks();
    if (Date.now() - Math.max(since, recent.at) < WAIT_MS) return;
    // omp loads all files at once and then registers them in order: after the first mark, the first one without a mark is
    // the one it waits for; before that it can be any of them.
    const missing = trustedNames(process.argv).filter((n) => n !== GUARD && !recent.names.has(n));
    const text = recent.names.size > 0 ? protectionRefusal(missing.length > 0 ? missing.slice(0, 1) : [GUARD]) : protectionRefusal(missing, "one of");
    try { fs.writeSync(2, `\n${text}\n`); } catch { /* the reader is gone */ }
    process.exit(1);
  }, 1000);
  waiting.unref?.();
}

const missingParts = (loaded: ReadonlySet<string>): string[] => partsGiven(process.argv).filter((n) => !loaded.has(n));

/** Every tool call of a sub-agent is denied until its parts are known to be there. omp goes on without an extension that
 *  throws, and drops what it registered, so nothing here may throw. */
function guardSubAgent(pi: Pi): void {
  let why: string | null = protectionRefusal([GUARD]);
  pi.on?.("tool_call", () => (why === null ? undefined : { block: true, reason: why }));
  try {
    clearInterval(waiting);
    forgetRecent();
    const absent = missingParts(loadedMarks(pi));
    why = absent.length > 0 ? protectionRefusal(absent) : null;
  } catch { /* the calls stay denied */ }
}

export default function sessionGuardExtension(pi: Pi): void {
  if (mainSessionLoaded) return guardSubAgent(pi);
  clearInterval(waiting);
  forgetRecent();
  const loaded = loadedMarks(pi);
  const absent = missingParts(loaded);
  const foreign = foreignPaths(process.argv, import.meta.dir);
  if (foreign.length > 0) throw new Error(protectionRefusal(foreign.map((p) => basename(p)), "foreign"));
  if (absent.length > 0) throw new Error(protectionRefusal(absent));
  const agentDir = pi.pi?.getAgentDir?.();
  if (!agentDir) throw new Error(protectionRefusal([GUARD]));
  leaveOutCommandModules(agentDir);
  mainSessionLoaded = true;
  pi.on?.("session_start", (_event, ctx) => g[REPORT]?.(ctx.sessionManager.getSessionId(), [...loaded]));
}
